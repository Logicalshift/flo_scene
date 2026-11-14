use crate::messages::*;

use serde::*;

use alloc::borrow::{Cow};
use alloc::string::*;

/// The identifier for the standard scene error program
pub static ERROR_PROGRAM: StaticSubProgramId = StaticSubProgramId::called("flo_scene::error");

///
/// Message sent to indicate that an error has occurred with a subprogram
///
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Error {
    /// A non-fatal error has occurred from the specified subprogram
    Error { source: SubProgramId, message: Cow<'static, str> },

    /// An error has occurred and the error program should cause the scene to shut down
    Failure { source: SubProgramId, message: Cow<'static, str> },

    /// A subprogram has panicked and the scene will shut down and then itself panic
    Panic { source: SubProgramId, message: Cow<'static, str> },
}

///
/// Message sent to subscribe to error messages occurring within a scene
///
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ErrorSubscription {
    /// Send errors destined for the specified subprogram to the specified StreamTarget
    Subscribe(SubProgramId, StreamTarget),

    /// Send all errors to the specified stream target
    SubscribeToAll(StreamTarget),
}

impl SceneMessage for Error {
    fn default_target() -> StreamTarget {
        (*ERROR_PROGRAM).into()
    }

    #[inline]
    fn message_type_name() -> String { "flo_scene::Error".into() }
}

impl SceneMessage for ErrorSubscription {
    fn default_target() -> StreamTarget {
        (*ERROR_PROGRAM).into()
    }

    #[inline]
    fn message_type_name() -> String { "flo_scene::ErrorSubscription".into() }
}
