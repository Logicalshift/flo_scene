use crate::errors::*;
use crate::messages::connect_result::*;
use crate::messages::stream_id::*;
use crate::messages::stream_source::*;
use crate::messages::stream_target::*;

///
/// Context passed into a message initialisation instruction
///
pub trait InitialisationContext {
    ///
    /// Retrieves the specified type from the initialisation context
    ///
    fn get_init_context<TContextType: 'static>(&mut self) -> Option<&mut TContextType>;

    ///
    /// Connects the output `stream` of the `source` program to the input of `target`
    ///
    fn connect_programs(&mut self, source: impl Into<StreamSource>, target: impl Into<StreamTarget>, stream: impl Into<StreamId>) -> Result<ConnectionResult, ConnectionError>;
}
