use crate::host::*;

use super::control_ext::*;

use flo_scene_messages::prelude::*;

use futures::prelude::*;
use futures::{pin_mut};

use std::io::*;

///
/// The runtime for a text output subprogram, which will write messages to the specified target stream
///
pub async fn text_io_subprogram(target: impl Send + Write, messages: impl Stream<Item=TextOutput>, context: SceneContext) {
    context.i_am("TextOutput");
    context.tag(SceneProgramTag::Namespace("flo_scene".into())).ok();

    pin_mut!(messages);

    let mut target              = target;
    let mut at_start_of_line    = false;

    while let Some(output) = messages.next().await {
        use TextOutput::*;

        match output {
            Character(chr)  => { write!(target, "{}", chr).ok(); at_start_of_line = chr == '\n'; },
            Text(text)      => { write!(target, "{}", text).ok(); at_start_of_line = text.ends_with('\n'); },
            Line(text)      => {
                if at_start_of_line {
                    write!(target, "{}", text).ok();
                } else {
                    write!(target, "\n{}", text).ok();
                }

                at_start_of_line = text.ends_with('\n');
            },
        }

        target.flush().ok();
    }
}
