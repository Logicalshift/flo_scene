use crate::messages::*;

use serde::*;

use alloc::string::*;
use core::time::{Duration};

///
/// ID of the program that handles timer requests by default
///
pub static TIMER_PROGRAM: StaticSubProgramId = StaticSubProgramId::called("flo_scene::timer");

///
/// The timer program can be used to sent one-off or recurring timer events
///
#[derive(Copy, Clone, Debug)]
#[derive(Serialize, Deserialize)]
pub enum TimerRequest {
    /// Sends a `TimeOut` message to a subprogram with the specified ID attached
    CallAfter(SubProgramId, usize, Duration),

    /// Sends a `TimeOut` message to a subprogram with the specified ID attached on a repeating basis
    CallEvery(SubProgramId, usize, Duration),

    /// Cancels all the timer events for a particular subprogram ID
    Cancel(SubProgramId, usize),
}

///
/// A message that is sent when a timer with a particular ID has finished
///
/// The ID is specified in the timer request that caused this message, and the
/// Duration is the true time since the first request was made
///
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
#[derive(Serialize, Deserialize)]
pub struct TimeOut(pub usize, pub Duration);

impl SceneMessage for TimerRequest {
    fn default_target() -> StreamTarget {
        (*TIMER_PROGRAM).into()
    }

    #[inline]
    fn message_type_name() -> String { "flo_scene::TimerRequest".into() }
}

impl SceneMessage for TimeOut {
    #[inline]
    fn message_type_name() -> String { "flo_scene::TimeOut".into() }
}
