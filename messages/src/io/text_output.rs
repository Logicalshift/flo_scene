use crate::messages::*;
use crate::no_std::*;

use futures::prelude::*;
use serde::*;

use alloc::borrow::{Cow};
use alloc::string::*;

/// The default program that receives `TextOutput` messages
pub static STDOUT_PROGRAM: StaticSubProgramId = StaticSubProgramId::called("flo_scene::stdout");

/// The default program that receives `ErrorOutput` messages
pub static STDERR_PROGRAM: StaticSubProgramId = StaticSubProgramId::called("flo_scene::stderr");

/// Filter that converts `ErrorOutput` messages into `TextOutput` messages
static ERROR_TO_TEXT_FILTER: StaticLazy<FilterHandle> = StaticLazy::new(|| FilterHandle::for_filter(|stream: BoxSceneStream<ErrorOutput>| stream.map(|err| TextOutput::from(err))));

///
/// Messages for writing text to an output stream
///
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[derive(Serialize, Deserialize)]
pub enum TextOutput {
    /// Writes a single character to the output
    Character(char),

    /// Writes a string to the output
    Text(Cow<'static, str>),

    /// Writes some text at the start of a new line
    Line(Cow<'static, str>),
}

///
/// Messages for writing text to an error stream
///
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[derive(Serialize, Deserialize)]
pub enum ErrorOutput {
    /// Writes a single character to the output
    Character(char),

    /// Writes a string to the output
    Text(Cow<'static, str>),

    /// Writes some text at the start of a new line
    Line(Cow<'static, str>),
}

impl From<ErrorOutput> for TextOutput {
    fn from(error_output: ErrorOutput) -> TextOutput {
        match error_output {
            ErrorOutput::Character(chr)     => TextOutput::Character(chr),
            ErrorOutput::Text(txt)          => TextOutput::Text(txt),
            ErrorOutput::Line(line)         => TextOutput::Line(line),
        }
    }
}

impl SceneMessage for TextOutput {
    fn default_target() -> StreamTarget             { (*STDOUT_PROGRAM).into() }
    fn allow_thread_stealing_by_default() -> bool   { true }
    fn message_type_name() -> String                { "flo_scene::TextOutput".into() }
}

impl SceneMessage for ErrorOutput {
    fn default_target() -> StreamTarget             { (*STDERR_PROGRAM).into() }
    fn allow_thread_stealing_by_default() -> bool   { true }
    fn message_type_name() -> String                { "flo_scene::ErrorOutput".into() }

    fn initialise(scene: &mut impl InitialisationContext) {
        // Convert ErrorOutput into TextOutput when sending to STDERR
        scene.connect_programs((), StreamTarget::Filtered(ERROR_TO_TEXT_FILTER.clone(), *STDERR_PROGRAM), StreamId::with_message_type::<ErrorOutput>()).ok();
    }
}
