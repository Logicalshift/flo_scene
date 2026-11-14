#![no_std]

extern crate alloc;

use flo_scene_guest::*;
use flo_scene_guest::messages::*;
use serde::*;
use futures::prelude::*;

use alloc::string::{String};
use core::panic::{PanicInfo};

extern crate lol_alloc;

// Use `wee_alloc` as the global allocator.
#[global_allocator]
static ALLOC: lol_alloc::LockedAllocator<lol_alloc::FreeListAllocator> = lol_alloc::LockedAllocator::new(lol_alloc::FreeListAllocator::new());

// As this is a no_std crate, we need to supply our own panic handler. This also acts as a check that std isn't
// being linked in: if any dependency pulls in std, this will fail to build with a duplicate `panic_impl` lang item.
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

/// All the test program does is re-send the sample messages sent to it, which gives a basic test of a running subprogram
#[derive(Serialize, Deserialize, Debug)]
pub struct SampleMessage {
    value: String
}

impl SceneMessage for SampleMessage {
    fn message_type_name() -> String {
        "flo_scene_tests::guest_subprogram_tests::SimpleTestMessage".into()
    }
}

///
/// Creates a subprogram running in a guest runtime
///
#[no_mangle]
pub extern "C" fn start_test_subprogram() -> GuestRuntimeHandle {
    // Start a runtime with a default subprogram that just echoes messages back again
    let runtime = GuestRuntime::with_default_subprogram(SubProgramId::new(), |input, context| async move {
        let mut input   = input;
        let sender      = context.send::<SampleMessage>(());

        if let Ok(mut sender) = sender {
            while let Some(msg) = input.next().await {
                let msg: SampleMessage = msg;

                sender.send(msg).await.ok();
            }
        }
    });

    // Register using postcard as the encoding scheme
    register_runtime(runtime)
}
