use super::command_response::*;
use super::command_stream::*;
use super::command_socket::*;
use super::json_command::*;
use super::command_parse_error::*;
use crate::socket::*;
use crate::parse_json::*;

use flo_scene::*;
use flo_scene::commands::*;
use flo_scene::programs::*;
use flo_scene::messages::*;

use flo_stream::*;

use futures::prelude::*;
use futures::{pin_mut};
use futures::future::{BoxFuture};
use futures::stream::{BoxStream};
use once_cell::sync::{Lazy};
use serde::*;

use std::collections::{HashMap};
use std::iter;
use std::sync::*;

/// Filter that maps the 'Query' message to a CommandSessionRequest message
static COMMAND_SESSION_VARIABLE_QUERY_FILTER: Lazy<FilterHandle> = Lazy::new(|| FilterHandle::for_filter(|stream: BoxSceneStream<Query<CommandVariable>>| stream.map(|msg| CommandSessionRequest::QueryAllVariables(msg.target()))));

///
/// A connection to a simple command program
///
/// The simple command program can just read and write command responses, and cannot provide direct access to the terminal
///
pub type CommandProgramSocketMessage = SocketMessage<CommandData, CommandData>;

///
/// Requests that can be made to an active command session
///
/// This is the message type accepted by the subprograms started by the `command_connection_program` subprogram
///
#[derive(Clone, Debug, PartialEq)]
#[derive(Serialize, Deserialize)]
pub enum CommandSessionRequest {
    /// Changes a variable in this session
    SetVariable(String, serde_json::Value),

    /// Queries a variable, sending a `QueryResponse<CommandVariable>` response to the specified target
    QueryVariable(String, StreamTarget),

    /// As for QueryVariable, except sends the values of all of the variables to the specified target as `QueryResponse<CommandVariable>` messages
    QueryAllVariables(StreamTarget),
}

///
/// Query response indicating the value of a variable in a command session
///
#[derive(Clone, Debug, PartialEq)]
#[derive(Serialize, Deserialize)]
pub struct CommandVariable(pub String, pub serde_json::Value);

impl SceneMessage for CommandSessionRequest {
    fn initialise(scene: &mut impl InitialisationContext) {
        scene.connect_programs(&*COMMAND_SESSION_VARIABLE_QUERY_FILTER, (), StreamId::with_message_type::<Query<CommandVariable>>()).unwrap();
    }

    #[inline]
    fn message_type_name() -> String { "flo_scene_pipe::CommandSessionRequest".into() }
}

impl SceneMessage for CommandVariable { 
    #[inline]
    fn message_type_name() -> String { "flo_scene_pipe::CommandVariable".into() }
}

///
/// The command program accepts connections from a socket and will generate command output messages
///
/// Commands will be sent to the command target (as `JsonCommand` requests). JsonCommand will create a default
/// dispatcher, which will send commands to whichever subprogram can respond: use `StreamTarget::Any` to target
/// this dispatcher.
///
/// (JsonCommands are a bit inefficient due to the need for a filter, but sending them will ensure that the dispatcher
/// is started)
///
pub async fn command_connection_program(input: InputStream<CommandProgramSocketMessage>, context: SceneContext, command_target: impl Into<StreamTarget>) {
    let command_target = command_target.into();
    let our_program_id = context.current_program_id().unwrap();

    context.i_am("Command connection program");
    let mut session_num = 1;

    // Spawn session tasks for each connection
    let mut input = input;
    while let Some(connection) = input.next().await {
        match connection {
            SocketMessage::Connection(connection) => {
                // Connect the command socket
                let socket          = CommandSocket::connect(connection);
                let command_target  = command_target.clone();

                // Spawn a subprogram to handle running the commands using the CommandSession
                let command_session_id  = SubProgramId::new();
                let this_session_num    = session_num;
                session_num += 1;
                context.send_message(SceneControl::start_child_program(
                    command_session_id,
                    our_program_id,
                    move |input, context| async move {
                        context.i_am(format!("Command session #{}", this_session_num));

                        let command_session = CommandSession::new(socket, command_target);
                        command_session.run(input, context).await;
                    },
                    0)).await.ok();
            }
        }
    }
}

///
/// The command session reads commands from a socket and evaluates them
///
#[derive(Clone)]
pub struct CommandSession {
    /// The command socket connection (or none if the command is running)
    socket: Arc<Mutex<Option<CommandSocket>>>,

    /// The target where the commands should be run
    target: StreamTarget,

    /// The variables for this command session
    variables: Arc<Mutex<HashMap<String, serde_json::Value>>>,
}

impl CommandSession {
    ///
    /// Creates a new command processor that will send commands to the specified target
    ///
    pub fn new(socket: CommandSocket, target: StreamTarget) -> Self {
        let socket = Arc::new(Mutex::new(Some(socket)));
        let variables = Arc::new(Mutex::new(HashMap::new()));
        CommandSession { socket, target, variables }
    }

    ///
    /// Substitutes any variables found in a `ParsedJson` structure.
    ///
    /// Return value is the substituted variable or an error response
    ///
    pub fn substitute_variables<'a>(&'a self, parsed_json: ParsedJson, context: &'a SceneContext) -> BoxFuture<'a, Result<serde_json::Value, CommandResponse>> {
        async move {
            use ParsedJson::*;
            use serde_json::Value;

            match parsed_json {
                Null                => Ok(Value::Null),
                Bool(val)           => Ok(Value::Bool(val)),
                Number(num)         => Ok(Value::Number(num)),
                String(string)      => Ok(Value::String(string)),

                Array(array) => {
                    let mut substituted = Vec::with_capacity(array.len());

                    for val in array {
                        substituted.push(self.substitute_variables(val, context).await?);
                    }

                    Ok(Value::Array(substituted))
                }

                Object(map) => {
                    let mut substituted = serde_json::Map::new();

                    for (key, val) in map {
                        let val = self.substitute_variables(val, context).await?;
                        substituted.insert(key, val);
                    }

                    Ok(Value::Object(substituted))
                }

                Variable(variable) => {
                    if let Some(value) = self.variables.lock().unwrap().get(&variable).cloned() {
                        Ok(value)
                    } else {
                        Err(CommandResponse::Error(format!("Variable '{}' is not defined", variable)))
                    }
                }

                Command(request) => {
                    let request_copy = request.clone();

                    // Evaluate the command
                    let mut request_result = self.evaluate_request(*request, context).await;

                    // The argument is the first JSON response, if there is one
                    let mut error_response  = None;
                    let mut json_response   = None;

                    while let Some(response) = request_result.next().await {
                        match response {
                            CommandResponse::Json(value) => {
                                if json_response.is_none() {
                                    json_response = Some(value);
                                }
                            }

                            CommandResponse::Error(err) => {
                                error_response = Some(err);
                            }

                            _ => { /* Other response types (streams, messages, etc) are ignored and not output */ }
                        }
                    }

                    if let Some(error_response) = error_response {
                        Err(CommandResponse::Error(error_response))
                    } else if let Some(json_response) = json_response {
                        Ok(json_response)
                    } else {
                        Err(CommandResponse::Error(format!("Command '{}' used in a substitution did not produce a JSON result", request_copy.summary_description())))
                    }
                },

                ArrayAccess(value, index) => {
                    // Evaluate the LHS and the RHS
                    let value = self.substitute_variables(*value, context).await?;
                    let index = self.substitute_variables(*index, context).await?;

                    // Index should be a valid indexer into the value: behaviour depends on the type of value
                    use serde_json::Value;
                    match value {
                        Value::Array(array) => {
                            if let Some(index_num) = index.as_i64() {
                                if index_num < 0 {
                                    Err(CommandResponse::Error(format!("{:?} must be >0 to index an array", index)))
                                } else if index_num >= array.len() as _ {
                                    Err(CommandResponse::Error(format!("{:?} is out of bounds of the array (must be less than {})", index, array.len())))
                                } else {
                                    // TODO: mutating the array is wasted time here, but I don't think rust has a 'turn array into just this one value that we want' function
                                    let mut array = array;
                                    Ok(array.remove(index_num as usize))
                                }
                            } else {
                                Err(CommandResponse::Error(format!("{:?} must be a number to index an array", index)))
                            }
                        }

                        Value::Object(key_values) => {
                            if let Some(key_name) = index.as_str() {
                                let mut key_values = key_values;
                                if let Some(lookup_value) = key_values.remove(key_name) {
                                    Ok(lookup_value)
                                } else {
                                    Err(CommandResponse::Error(format!("{:?} was not found in the object", index)))
                                }
                            } else {
                                Err(CommandResponse::Error(format!("{:?} must be a string to lookup a value in an object", index)))
                            }
                        }

                        value => {
                            Err(CommandResponse::Error(format!("{:?} is not a valid type for an indexer", value)))
                        }
                    }
                },
            }
        }.boxed()
    }

    ///
    /// Evaluates a command request in this session
    ///
    pub fn evaluate_request<'a>(&'a self, request: CommandRequest, context: &'a SceneContext) -> BoxFuture<'a, BoxStream<'a, CommandResponse>> {
        async move {
            use CommandRequest::*;

            match request {
                Command     { command, argument } => { self.run_command(command, argument, &context).await }
                RawJson     { value }             => { self.raw_json(value, context).await }
                Pipe        { from, to }          => { self.pipe(from, to, context).await }
                Assign      { variable, from }    => {
                    let request_responses = self.evaluate_request(*from, context).await;
                    self.assign(variable, request_responses).await
                }
                ForTarget   { target, request }   => { self.for_target(target, request, context).await }
            }
        }.boxed()
    }

    ///
    /// Runs a command, returning the response
    ///
    pub async fn run_command<'a>(&'a self, command: CommandName, parameter: ParsedJson, context: &SceneContext) -> BoxStream<'a, CommandResponse> {
        let parameter = match self.substitute_variables(parameter, context).await {
            Ok(json) => json,
            Err(err) => { return stream::iter(iter::once(err)).boxed(); }
        };

        // Retrieve the target for the commands
        let target = self.target.clone();

        // Check for a variable matching this command name
        let variable_value = {
            let variables                   = self.variables.lock().unwrap();
            let CommandName(command_name)   = &command;
            variables.get(command_name).cloned()
        };

        if let Some(variable_value) = variable_value {
            if let serde_json::Value::Null = &parameter {
                // Variables replace commands (even with parameters), so if a variable is defined, this is the value
                stream::iter(iter::once(CommandResponse::Json(variable_value))).boxed()
            } else {
                // It's an error to pass an argument to a variable
                stream::iter(iter::once(CommandResponse::Error(format!("'{}' is a variable - it cannot be used with a parameter", command.0)))).boxed()
            }
        } else {
            // Create the command query
            let command = JsonCommand::new((), command, parameter, context.current_program_id());

            // Run the command and retrieve the first response if we can
            let command_result = context.spawn_query(ReadCommand::default(), command, target).await;

            match command_result {
                Err(err)            => stream::iter(iter::once(CommandResponse::Error(format!("Could not send command: {:?}", err)))).boxed(),
                Ok(result_stream)   => result_stream.boxed()
            }
        }
    }

    ///
    /// Evaluates a raw JSON request
    ///
    async fn raw_json(&self, value: ParsedJson, context: &SceneContext) -> BoxStream<'_, CommandResponse> {
        match self.substitute_variables(value, context).await {
            Ok(json) => stream::iter(iter::once(CommandResponse::Json(json))).boxed(),
            Err(err) => stream::iter(iter::once(err)).boxed(),
        }
    }

    ///
    /// Pipes the IoStream output of the 'from' command to the IoStream output of the 'to' command, combining the streams into
    /// a single IoStream
    ///
    /// For the 'from' command, if there's no IO stream, will use a background stream or the JSON results as the input to the 'to'
    /// command. 'to' commands must always supply an IoStream so we can connect the input
    ///
    async fn pipe<'a>(&'a self, from: Box<CommandRequest>, to: Box<CommandRequest>, context: &'a SceneContext) -> BoxStream<'a, CommandResponse> {
        // Run both commands
        let run_first_command   = self.evaluate_request(*from, context);
        let run_second_command  = self.evaluate_request(*to, context);

        // Wait for them to produce their responses. A pipe sends either JSON values or background streams from the first command to the second
        let (in_responses, out_responses) = future::join(run_first_command, run_second_command).await;

        // Result is a generator stream
        generator_stream(move |yield_value| async move {
            let mut in_responses    = in_responses;
            let mut out_responses   = out_responses;

            // Scan through the responses to figure out the IO stream
            let mut in_iostream             = None;
            let mut in_background_stream    = None;
            let mut in_json                 = vec![];
            let mut in_error                = vec![];

            while let Some(in_response) = in_responses.next().await {
                match in_response {
                    CommandResponse::IoStream(stream)           => in_iostream = Some(stream),
                    CommandResponse::BackgroundStream(stream)   => in_background_stream = Some(stream),
                    CommandResponse::Json(json)                 => in_json.push(json),
                    CommandResponse::Message(msg)               => yield_value(CommandResponse::Message(msg)).await,
                    CommandResponse::Markdown(msg)              => yield_value(CommandResponse::Markdown(msg)).await,
                    CommandResponse::InteractiveStream(stream)  => yield_value(CommandResponse::InteractiveStream(stream)).await,
                    CommandResponse::Error(err)                 => in_error.push(err)
                }
            }

            // Report errors, and don't connect the pipe if there are any
            if !in_error.is_empty() {
                for err in in_error.into_iter() {
                    yield_value(CommandResponse::Error(err)).await;
                }
                return;
            }

            // Scan through the responses to figure out the 'output' IO stream
            let mut out_iostream    = None;
            let mut out_error       = vec![];

            while let Some(out_response) = out_responses.next().await {
                match out_response {
                    CommandResponse::IoStream(stream)           => { out_iostream = Some(stream); break; },
                    CommandResponse::BackgroundStream(stream)   => yield_value(CommandResponse::BackgroundStream(stream)).await,
                    CommandResponse::Json(json)                 => yield_value(CommandResponse::Json(json)).await,
                    CommandResponse::Message(msg)               => yield_value(CommandResponse::Message(msg)).await,
                    CommandResponse::Markdown(msg)              => yield_value(CommandResponse::Markdown(msg)).await,
                    CommandResponse::InteractiveStream(stream)  => yield_value(CommandResponse::InteractiveStream(stream)).await,
                    CommandResponse::Error(err)                 => out_error.push(err)
                }
            }

            // Report errors, stop if there are any
            if !out_error.is_empty() {
                for err in in_error.into_iter() {
                    yield_value(CommandResponse::Error(err)).await;
                }
                return;
            }

            // There must be an IO stream on the output side, or we generate an error
            let out_iostream = if let Some(out_iostream) = out_iostream { 
                out_iostream
            } else {
                yield_value(CommandResponse::Error("Output side of a pipe must provide an IoStream".into())).await;
                return;
            };

            // Create a new IO stream that passes through from the input
            if let Some(in_iostream) = in_iostream {
                // Use the IO stream as the source for preference
                let pipe_iostream = Box::new(move |in_stream| {
                    let pipe_stream = in_iostream(in_stream);
                    let out_stream  = out_iostream(pipe_stream);

                    out_stream
                });

                yield_value(CommandResponse::IoStream(pipe_iostream)).await;
            } else {
                // Either use the background stream if there is one or the JSON from the input command if there's nothing else
                let alternative_stream = if let Some(in_background_stream) = in_background_stream {
                    in_background_stream
                } else {
                    stream::iter(in_json).boxed()
                };

                // We generate an IO stream, input is ignored
                let pipe_iostream = Box::new(move |in_stream: BoxStream<'static, serde_json::Value>| {
                    let out_stream = out_iostream(alternative_stream);

                    stream::unfold((Some(in_stream), out_stream), |(maybe_in_stream, out_stream)| async move {
                        let mut maybe_in_stream = maybe_in_stream;
                        let mut out_stream      = out_stream;

                        loop {
                            if let Some(in_stream) = &mut maybe_in_stream {
                                use future::Either;
                                match future::select(in_stream.next(), out_stream.next()).await {
                                    Either::Left((Some(_in), _))            => { }
                                    Either::Left((None, _))                 => { maybe_in_stream = None; }
                                    Either::Right((Some(next_value), _))    => { return Some((next_value, (maybe_in_stream, out_stream))); }
                                    Either::Right((None, _))                => { return None; }
                                }
                            } else {
                                // No more in stream, so just poll the out stream
                                if let Some(next_value) = out_stream.next().await {
                                    return Some((next_value, (None, out_stream)));
                                } else {
                                    // Stop once the out stream is exhausted
                                    return None;
                                }
                            }
                        }
                    }).boxed()
                });

                yield_value(CommandResponse::IoStream(pipe_iostream)).await;
            }

            // Pass on any remaining responses from the output command (these are generated once the IO stream is connected)
            while let Some(out_response) = out_responses.next().await {
                match out_response {
                    // Only one IO stream is supported per command
                    CommandResponse::IoStream(_)                => { },
                    out_response                                => yield_value(out_response).await,
                }
            }
        }).boxed()
    }

    ///
    /// Sends the responses to a command to a stream target, as a `QueryResponse<CommandResponse>` value.
    ///
    /// This is generally for where we want to evaluate commands using the query API, `ForTarget` requests are generated by calling `with_new_target()` on
    /// a `CommandRequest`.
    ///
    fn for_target<'a>(&'a self, target: StreamTarget, request: Box<CommandRequest>, context: &'a SceneContext) -> BoxFuture<'a, BoxStream<'a, CommandResponse>> {
        async move {
            generator_stream(move |yield_value| async move {
                // Send responses for the command to the requested target
                if let Ok(stream_target) = context.send(target.clone()) {
                    yield_value(CommandResponse::Message(format!("Sending to {:?}", target))).await;

                    // Evaluate the request
                    let request_responses = self.evaluate_request(*request, context).await;

                    // The responses we get are limited in life to 'a, so we need to copy them away to send to the target
                    yield_value(CommandResponse::Message("Reading responses".into())).await;
                    let request_responses = request_responses.collect::<Vec<_>>().await;

                    // Pass on to the stream target
                    let mut stream_target = stream_target;
                    stream_target.send(QueryResponse::with_stream(stream::iter(request_responses))).await.ok();

                    yield_value(CommandResponse::Message(format!("Result sent to {:?}", target))).await;
                } else {
                    yield_value(CommandResponse::Error(format!("Could not connect to {:?}", target))).await;
                };
            }).boxed()
        }.boxed()
    }

    ///
    /// Assigns the result of a response stream to a variable, returning a stream of results to pass on to the user or the next stage
    ///
    /// There are two types of response that can be assigned to a variable:
    ///
    ///   * A JSON result will just assign that value straight to the variable
    ///   * A JSON stream will initially assign 'null' to the variable and then assign whatever is the most recent message to the variable (so this can be used to 
    ///     represent an updating state). A message is generated to indicate that this has happened.
    ///
    /// Errors will short-circuit the assignment (ie, we'll display the error and any results will be left out)
    ///
    pub async fn assign<'a>(&'a self, variable: impl Into<String>, response: BoxStream<'a, CommandResponse>) -> BoxStream<'a, CommandResponse> {
        let variable = variable.into();

        // The assignment happens when the response reader reaches the appropriate point
        generator_stream(move |yield_value| async move {
            let mut responses = response;

            // Read until we can assign a variable
            loop {
                let response = responses.next().await;

                match response {
                    Some(CommandResponse::Json(value)) => {
                        // Assign this value to the variable
                        yield_value(CommandResponse::Message(format!("Result assigned to `{}`", variable))).await;
                        self.variables.lock().unwrap().insert(variable, value);
                        break;
                    }

                    Some(CommandResponse::Error(err)) => {
                        // If an error is generated before we get an assignment to make, 
                        yield_value(CommandResponse::Error(err)).await;
                        break;
                    }

                    Some(response) => {
                        // Default behaviour is to yield the response and carry out
                        yield_value(response).await;
                    }

                    None => {
                        // No value to assign: report an error and abort
                        yield_value(CommandResponse::Error("Command did not generate a value that can be assigned to this variable".into())).await;
                        return;
                    }
                }
            }

            // The variable is assigned or the assignment was aborted: all other responses are yielded directly
            while let Some(response) = responses.next().await {
                yield_value(response).await;
            }
        }).boxed()
    }

    ///
    /// Runs the command session program
    ///
    pub fn run<'a>(&'a self, input: impl 'static + Send + Stream<Item=CommandSessionRequest>, context: SceneContext) -> impl 'a + Send + Future<Output=()> {
        // Set up the session state
        let input_variables = Arc::clone(&self.variables);
        let run_context     = context;
        let input_context   = run_context.clone();

        // Take the socket from inside the object
        let mut socket = self.socket.lock().unwrap().take().unwrap();

        // Create a future that runs the commands received from the socket
        let run_commands = async move {
            let context     = run_context;

            loop {
                match socket.next_request().await {
                    Ok(next_command) => {
                        // Read the next command and decide on the response
                        let command_responses = self.evaluate_request(next_command, &context).await;

                        // Send the responses to the socket
                        if socket.send_responses(command_responses).await.is_err() {
                            break;
                        }
                    }

                    Err(CommandParseError::ExpectedMoreInput) => {
                        // EOF - stop receiving more commands from this socket
                        break;
                    }

                    Err(other_error) => {
                        // Describe the error and continue parsing
                        let error_message = other_error.describe();

                        if socket.send_response(CommandResponse::Error(error_message)).await.is_err() {
                            // Could not indicate the error
                            break;
                        }

                        if !socket.flush_after_error().await {
                            // Ran out of input after this error
                            break;
                        }
                    }
                }
            }
        };

        // Create another future that processes command requests
        let process_input = async move {
            let variables   = input_variables;
            let context     = input_context;

            pin_mut!(input);
            while let Some(request) = input.next().await {
                match request {
                    CommandSessionRequest::SetVariable(name, value) => {
                        // Just set the variable immediately
                        variables.lock().unwrap().insert(name, value);
                    }

                    CommandSessionRequest::QueryVariable(name, target) => {
                        // Read the variable value; we'll use null if the variable is not set
                        let value = variables.lock().unwrap().get(&name).cloned();
                        let value = value.unwrap_or(serde_json::Value::Null);

                        // Send the value as a query response
                        if let Ok(mut target) = context.send(target) {
                            target.send(QueryResponse::with_data(CommandVariable(name, value))).await.ok();
                        }
                    }

                    CommandSessionRequest::QueryAllVariables(target) => {
                        // Read all the variable values
                        let values = variables.lock().unwrap().iter()
                            .map(|(name, value)| CommandVariable(name.clone(), value.clone()))
                            .collect::<Vec<_>>();

                        // Send the list as a query response
                        if let Ok(mut target) = context.send(target) {
                            target.send(QueryResponse::with_iterator(values)).await.ok();
                        }
                    }
                }
            }
        };

        // The session runs until either of the two futures terminates
        future::select(Box::pin(run_commands), Box::pin(process_input))
            .map(|_| ())
    }
}
