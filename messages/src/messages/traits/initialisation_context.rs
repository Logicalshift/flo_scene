use super::scene_message::*;
use crate::errors::*;
use crate::messages::connect_result::*;
use crate::messages::stream_id::*;
use crate::messages::stream_source::*;
use crate::messages::stream_target::*;

use alloc::sync::*;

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

    ///
    /// Returns a serialization function for changing a source type into a target type
    ///
    /// The function returned here will return the source value again if serialization fails.
    ///
    fn serialization_function<TSourceType, TTargetType>(&mut self) -> Result<Arc<impl 'static + Send + Sync + Fn(TSourceType) -> Result<TTargetType, TSourceType>>, &'static str>
    where
        TSourceType: 'static + SceneMessage,
        TTargetType: 'static + SceneMessage;

    ///
    /// Creates the data structures needed to serialize a particular type
    ///
    /// The type name supplied here must be unique inside the process. Using `crate_name::type_name` for this value
    /// is a reasonable way to guarantee uniqueness. This will return an error if a non-unique type name is used.
    ///
    /// As well as the main type, this will generate `query::{type_name}` and `subscribe::{type_name}` to allow
    /// querying or subscribing to messages of this type.
    ///
    /// The serializer must have previously been installed with `install_serializer` so that `flo_scene` knows how to
    /// create an instance of it. The type name must be unique and is associated with the serialized type: it's used
    /// when deciding how to deserialize a value.
    ///
    /// It's necessary to install a version of the serializable type for each serializer that's in use. The type name must
    /// identify a single message type and cannot be used for a different `TMessageType` 
    ///
    fn install_serializable_type<TMessageType, TSerializedType>(
        &mut self,
        serialize:   impl 'static + Send + Sync + Fn(TMessageType)     -> Result<TSerializedType, SceneSendError<TMessageType>>, 
        deserialize: impl 'static + Send + Sync + Fn(&TSerializedType) -> Result<TMessageType, SceneSendError<()>>) -> Result<(), &'static str>
    where
        TSerializedType:    'static + Send,
        TMessageType:       'static + SceneMessage;
}
