//!
//! # I/O messages
//!
//! These are messages that can be used to perform I/O. flo_scene allows for particularly expressive code when it
//! comes to IO tasks because it works as an abstraction layer (so there's no dependency on say being able to 
//! mount a filesystem to access files), and because connections are defined externally it's possible to write
//! to a file, write log messages or draw to a window without needing to pass around the exact dependencies.
//!

mod log;
mod text_input;
mod text_output;

pub use log::*;
pub use text_input::*;
pub use text_output::*;
