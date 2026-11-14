use super::text_output::*;
use crate::messages::*;

use serde::*;

use alloc::borrow::{Cow};
use alloc::string::*;
use alloc::vec::*;

/// The default program that receives `TextInput` messages
pub static STDIN_PROGRAM: StaticSubProgramId = StaticSubProgramId::called("flo_scene::stdin");

///
/// Text input programs read from an input stream and sends `TextInputResult` messages to a target program
///
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Serialize, Deserialize)]
pub enum TextInput {
    /// Reads a single character from an input stream and sends it as a TextInputResult to a target program
    RequestCharacter(SubProgramId),

    /// Reads a line of text from an input stream and sends it to a subprogram
    RequestLine(SubProgramId),

    /// Sends some data to the TextOutput program before requesting a line of text (the output will be deferred until the input is being read)
    PromptRequestLine(Vec<TextOutput>, SubProgramId),
}

///
/// The message that's sent as a response to a text input request
///
#[derive(Clone, PartialEq, PartialOrd, Ord, Eq, Hash, Debug)]
#[derive(Serialize, Deserialize)]
pub enum TextInputResult {
    /// The stream produced some characters as a result of a request
    Characters(Cow<'static, str>),

    /// The input stream was closed before the input could be generated
    Eof,
}

impl SceneMessage for TextInputResult {
    #[inline]
    fn message_type_name() -> String { "flo_scene::TextInputResult".into() }
}

impl SceneMessage for TextInput {
    fn default_target() -> StreamTarget { (*STDIN_PROGRAM).into() }

    #[inline]
    fn message_type_name() -> String { "flo_scene::TextInput".into() }
}
