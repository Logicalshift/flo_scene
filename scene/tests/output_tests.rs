use flo_scene::*;
use flo_scene::programs::*;
use flo_scene::messages::*;

use std::io::*;
use std::sync::*;

#[derive(Clone)]
struct SharedBuffer {
    data: Arc<Mutex<Vec<u8>>>,
}

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        self.data.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> Result<()> {
        self.data.lock().unwrap().flush()
    }
}

#[test]
pub fn send_output() {
    let scene = Scene::default();

    // Create an output program in the scene
    let output_buffer       = SharedBuffer { data: Arc::new(Mutex::new(vec![])) };
    let test_output_program = SubProgramId::new();
    scene.add_subprogram(test_output_program, |input, context| text_io_subprogram(output_buffer.clone(), input, context), 20);    

    // Connect it as the default IO program
    scene.connect_programs((), test_output_program, StreamId::with_message_type::<TextOutput>()).unwrap();

    // Send some test output to it
    TestBuilder::new()
        .send_message(TextOutput::Text(format!("Some").into()))
        .send_message(TextOutput::Text(format!(" text").into()))
        .send_message(TextOutput::Line(format!("A line").into()))
        .send_message(TextOutput::Line(format!("Another line ").into()))
        .send_message(TextOutput::Character('c'))
        .send_message(TextOutput::Character('h'))
        .send_message(TextOutput::Character('a'))
        .send_message(TextOutput::Character('r'))
        .send_message(TextOutput::Character('\n'))
        .send_message(TextOutput::Line(format!("Final line").into()))
        .run_in_scene_with_threads(&scene, SubProgramId::new(), 5);

    let result = String::from_utf8(output_buffer.data.lock().unwrap().clone()).unwrap();
    assert!(&result == "Some text\nA line\nAnother line char\nFinal line", "{}", result);
}
