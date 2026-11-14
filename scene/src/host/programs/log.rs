use crate::host::input_stream::*;
use crate::host::scene_context::*;
use crate::host::commands::*;

use flo_scene_messages::prelude::*;

use super::control_ext::*;
use super::subscription::*;

use futures::prelude::*;
use serde::*;

use std::collections::*;

/// The log levels in order
const LOG_LEVELS: [LogLevel; 5] = [ LogLevel::Debug, LogLevel::Info, LogLevel::Warn, LogLevel::Error, LogLevel::Fatal ];

///
/// Message sent to the default log program
///
#[derive(Debug, Clone, Serialize, Deserialize)]
pub (crate) enum LogOrSubscription {
    Log(Log),
    Subscription(LogSubscription),
}

impl SceneMessage for LogOrSubscription {
    fn message_type_name() -> String {
        "LogOrSubscription".into()
    }

    fn initialise(scene: &mut impl InitialisationContext) {
        // Log messages, log subscriptions and log subscribe requests are all filtered into the log program's input stream
        scene.connect_programs(
            (), 
            StreamTarget::Filtered(FilterHandle::for_filter(|msgs| 
                msgs.map(|msg| LogOrSubscription::Log(msg))), *LOG_PROGRAM), 
            StreamId::with_message_type::<Log>()
        ).unwrap();

        scene.connect_programs(
            (), 
            StreamTarget::Filtered(FilterHandle::for_filter(|msgs: BoxSceneStream<Subscribe<Log>>| 
                msgs.map(|msg| LogOrSubscription::Subscription(LogSubscription::Subscribe(LogLevel::Debug, msg.target())))), *LOG_PROGRAM), 
            StreamId::with_message_type::<Subscribe<Log>>()
        ).unwrap();

        scene.connect_programs(
            (), 
            StreamTarget::Filtered(FilterHandle::for_filter(|msgs| 
                msgs.map(|msg| LogOrSubscription::Subscription(msg))), *LOG_PROGRAM), 
            StreamId::with_message_type::<LogSubscription>()
        ).unwrap();
    }
}

///
/// Subprogram that writes log messages to stderr
///
pub async fn stderr_log_output_program(input: InputStream<Log>, context: SceneContext) {
    context.i_am("Logging to stderr");

    let Ok(mut stderr) = context.send(()) else { return; };

    // Keep a list of program names (we query these when they're not known)
    let mut program_names = HashMap::new();

    let mut input = input.ready_chunks(100);

    // Read logging messages
    while let Some(msg_batch) = input.next().await {
        for msg in msg_batch {
            // Attempt to discover the program names, if this program hasn't been seen before
            if !program_names.contains_key(&msg.source()) {
                // Regenerate from scratch (removing any names that are no longer in the scene)
                program_names = HashMap::new();

                // Ensure the source name is present
                program_names.insert(msg.source(), None);

                // Query the names from the control program
                let mut current_scene_state = context.spawn_query(ReadCommand::default(), Query::<SceneUpdate>::with_no_target(), StreamTarget::Any).await.unwrap();
                while let Some(evt) = current_scene_state.next().await {
                    match evt {
                        SceneUpdate::Tagged(program_id, SceneProgramTag::Name(program_name)) => {
                            program_names.insert(program_id, Some(program_name.into()));
                        }

                        _ => { }
                    }
                }
            }

            // Write to stderr
            stderr.send(ErrorOutput::Line(format!("{}\n", msg.format_log_string(&program_names, 80, true)).into())).await.ok();
        }
    }
}

///
/// The default log subprogram
///
pub (crate) async fn default_log_program(input: InputStream<LogOrSubscription>, context: SceneContext) {
    context.i_am("Logging");
    context.tag(SceneProgramTag::Namespace("flo_scene".into())).ok();

    // Start the stderr logging program as a child program
    let stderr_logger       = SubProgramId::new();
    let mut stderr_logger   = if context.add_child_subprogram(stderr_logger, stderr_log_output_program, 100).is_ok() {
        context.send(stderr_logger).ok()
    } else {
        None
    };

    // Track the subscribers to this log program
    let mut subscribers = HashMap::new();

    // Process the input
    let mut input = input.ready_chunks(100);

    while let Some(msg_batch) = input.next().await {
        for msg in msg_batch {
            match msg {
                LogOrSubscription::Subscription(LogSubscription::Subscribe(level, target)) => {
                    subscribers.entry(level)
                        .or_insert_with(|| EventSubscribers::<Log>::new())
                        .subscribe(&context, target);
                }

                LogOrSubscription::Log(log_msg) => {
                    // If the log message is sent to the subscribers then we don't forward it to stderr (otherwise we do)
                    let mut sent_to_subscribers = false;
                    let msg_level               = log_msg.level();

                    for level in LOG_LEVELS.iter().copied() {
                        // If this logger should receive messages at this level, try sending to the subscribers (and remember if we did so)
                        if level <= msg_level {
                            if let Some(subscribers) = subscribers.get_mut(&level) {
                                sent_to_subscribers = subscribers.send(log_msg.clone()).await || sent_to_subscribers;
                            }
                        }
                    }

                    // If there were no subscribers for this log message, send to the stderr logger
                    if !sent_to_subscribers {
                        if let Some(stderr_logger) = stderr_logger.as_mut() {
                            stderr_logger.send(log_msg).await.ok();
                        }
                    }
                }
            }
        }
    }
}
