use super::binding_program::*;

use flo_binding::*;
use flo_rope::*;
use flo_scene::*;
use flo_scene::programs::*;
use flo_scene::messages::*;

use futures::prelude::*;
use futures::select_biased;
use futures::future::{BoxFuture};
use ::serde::*;

use std::marker::{PhantomData};

///
/// Describes the action to take in a rope binding program
///
/// The action is called each time the bound rope is changed. The 'value' supplied to the action is a 
/// `RopeAction` describing the edit that was made to the rope (rather than the whole value of the rope), 
/// so the action only needs to apply the change.
///
/// When the program starts, the action is also called with a set of actions describing the initial state 
/// of the rope; the receiver is assumed to start with an empty rope, so these actions insert each 
/// attribute range at the position reached so far.
///
pub struct RopeBindingAction<TCell, TAttribute, TFn, TFuture> {
    /// The action to take when the rope is changed
    action: TFn,

    /// The action to perform when the program is closed down
    on_stop: Option<Box<dyn 'static + Send + FnOnce(SceneContext) -> BoxFuture<'static, ()>>>,

    /// We'll stop tracking the rope whenever this program finishes
    parent_program: Option<SubProgramId>,

    /// When the binding action should be performed
    trigger: BindingTrigger,

    /// Cell, attribute and future are used by the function
    phantom: PhantomData<(TCell, TAttribute, TFuture)>,
}

///
/// Runs a rope binding program: this is a program that will perform the specified action any time the bound rope changes.
///
/// The rope binding action is defined with a function specifying which action to perform each time the rope is edited. The 
/// 'value' passed to the action is a `RopeAction` describing how the rope has changed, so the action can apply just the 
/// relevant edit instead of reprocessing the whole rope. It can be updated with a few options, such as whether or not to 
/// perform the action immediately or when the scene becomes idle, a 'parent program' that will cause the rope binding 
/// program to stop when the parent stops, and the action to perform when the rope binding program is shutting down.
///
/// When the program starts, the initial state of the rope is also sent as a set of actions (one per attribute range, 
/// inserted at the position reached so far) so that a receiver starting from an empty rope can be brought up to date. 
/// These initial actions are performed immediately, regardless of the trigger setting.
///
/// ```
/// # use flo_scene::*;
/// # use flo_scene_binding::*;
/// # use flo_binding::*;
/// # use flo_rope::*;
/// # let scene         = Scene::default();
/// # let program_id    = SubProgramId::new();
/// # let rope          = RopeBinding::<char, ()>::computed(|| Vec::<char>::new());
/// let action = RopeBindingAction::new(|change: RopeAction<char, ()>, _context| async move { println!("Rope changed: {:?}", change); });
/// scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, rope, action), 20);
/// ```
///
pub async fn rope_binding_program<TCell, TAttribute, TFn, TFuture>(
    input_stream:   InputStream<RopeBindingProgram>, 
    context:        SceneContext, 
    rope:           impl BoundRope<TCell, TAttribute> + 'static,
    action:         RopeBindingAction<TCell, TAttribute, TFn, TFuture>)
where
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default,
    TFn:        Send + FnMut(RopeAction<TCell, TAttribute>, SceneContext) -> TFuture,
    TFuture:    Send + Future<Output=()>,
{
    let mut action          = action;

    // Need to know the program ID we've been assigned
    let our_program_id = context.current_program_id().unwrap();

    // Connect to the idle request program
    let mut idle_requests = context.send::<IdleRequest>(()).unwrap();

    // Subscribe to scene updates if there's a parent program
    if action.parent_program.is_some() {
        context.send_message(SceneControl::Subscribe(our_program_id.into())).await.ok();
    }

    // Read the initial state of the rope before starting to follow its changes.
    let initial_rope = rope.get();

    // Follow the changes to the rope: this stream supplies each editing action as it's made.
    // TODO: race condition if the rope changes between the 'get' and changes call here
    let changes = rope.follow_changes();

    // Send the initial state of the rope as a set of actions. The receiver is assumed to start with an
    // empty rope, so each attribute range is inserted at the position reached so far (the same way that
    // RopeBinding::get() materializes a copy of a rope).
    let mut pos = 0;
    let len     = initial_rope.len();

    while pos < len {
        let (attr, range) = initial_rope.read_attributes(pos);

        if range.len() == 0 {
            pos += 1;
            continue;
        }

        let attr      = attr.clone();
        let cells     = initial_rope.read_cells(range.clone()).cloned().collect::<Vec<TCell>>();
        let start     = pos;

        pos = range.end;

        (action.action)(RopeAction::ReplaceAttributes(start..start, cells, attr), context.clone()).await;
    }

    // Fuse the input and change streams so they can be polled together below
    let mut input_stream = input_stream.fuse();
    let mut changes      = changes.fuse();

    // Any changes that are waiting for the scene to become idle
    let mut pending_changes = vec![];

    loop {
        // Wait for either a message from the scene or a change to the rope
        select_biased! {
            msg = input_stream.next() => {
                match msg {
                    Some(RopeBindingProgram::Idle) => {
                        // The scene is idle: perform any actions that are waiting
                        for change in pending_changes.drain(..) {
                            (action.action)(change, context.clone()).await;
                        }
                    }

                    Some(RopeBindingProgram::Update(SceneUpdate::Stopped(prog_id))) => {
                        // Stop running this program if the parent program stops
                        if Some(prog_id) == action.parent_program {
                            break;
                        }
                    }

                    Some(_) => { /* Other updates are ignored */ }

                    None => break,
                }
            }

            change = changes.next() => {
                match change {
                    Some(change) => {
                        match action.trigger {
                            // Perform the action as soon as the rope is changed
                            BindingTrigger::Immediate => {
                                (action.action)(change, context.clone()).await;
                            }

                            // Wait until the scene is idle to perform the action
                            BindingTrigger::WaitForIdle => {
                                // Request an idle notification if one isn't already pending, then store the
                                // change. Only one idle request is outstanding at any time, so a batch of
                                // changes results in a single notification (the queue is only emptied when
                                // the notification arrives, or when the program shuts down).
                                if pending_changes.is_empty() {
                                    idle_requests.send(IdleRequest::WhenIdle(our_program_id)).await.ok();
                                }

                                pending_changes.push(change);
                            }
                        }
                    }

                    // The rope is no longer being tracked so we can't follow any more changes
                    None => break,
                }
            }
        }
    }

    // Perform any changes that are still waiting for the scene to become idle before shutting down,
    // so that the receiver doesn't miss the last edits to the rope.
    for change in pending_changes.drain(..) {
        (action.action)(change, context.clone()).await;
    }

    // Perform any shutdown actions when the program ends
    if let Some(on_stop) = action.on_stop.take() {
        (on_stop)(context.clone()).await;
    }
}

impl<TCell, TAttribute, TFn, TFuture> RopeBindingAction<TCell, TAttribute, TFn, TFuture>
where
    TFn:        Send + FnMut(RopeAction<TCell, TAttribute>, SceneContext) -> TFuture,
    TFuture:    Send + Future<Output=()>,
{
    ///
    /// Creates a new rope binding action, with the specified action to perform when the bound rope is changed
    ///
    pub fn new(action: TFn) -> Self {
        RopeBindingAction {
            action:         action,
            on_stop:        None,
            parent_program: None,
            trigger:        BindingTrigger::WaitForIdle,
            phantom:        PhantomData,
        }
    }

    ///
    /// Returns an updated action with the specified triggering style. This determines when the action will be performed after a notification that 
    /// something has changed.
    ///
    /// The default triggering style is 'WaitForIdle'.
    ///
    pub fn with_trigger(mut self, new_trigger: BindingTrigger) -> Self {
        self.trigger = new_trigger;
        self
    }

    ///
    /// Returns an updated rope binding action that will cause the rope binding program to stop when the parent program stops
    ///
    pub fn with_parent_program(mut self, parent_program: SubProgramId) -> Self {
        self.parent_program = Some(parent_program);
        self
    }

    ///
    /// Sets the action to perform when the rope binding program stops
    ///
    pub fn with_stop_action<TStopFuture>(mut self, on_stop: impl 'static + Send + FnOnce(SceneContext) -> TStopFuture) -> Self 
    where 
        TStopFuture: 'static + Send + Future<Output=()>,
    {
        self.on_stop = Some(Box::new(move |context| on_stop(context).boxed()));
        self
    }
}

///
/// Messages that can be sent to a rope binding program
///
/// There's no need to send these manually, they're all to do with managing the events generated by a rope binding.
///
#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum RopeBindingProgram {
    /// The scene is idle so any changes can be processed
    Idle,

    /// Something about the scene has changed
    Update(SceneUpdate),
}

impl SceneMessage for RopeBindingProgram {
    fn initialise(init_context: &mut impl InitialisationContext) {
        // The rope binding programs can receive idle notifications and scene updates
        init_context.connect_programs(StreamSource::Filtered(FilterHandle::for_filter(|scene_updates| scene_updates.map(|update| RopeBindingProgram::Update(update)))), (), StreamId::with_message_type::<SceneUpdate>()).ok();
        init_context.connect_programs(StreamSource::Filtered(FilterHandle::for_filter(|idle_updates| idle_updates.map(|_: IdleNotification| RopeBindingProgram::Idle))), (), StreamId::with_message_type::<IdleNotification>()).ok();
    }

    fn message_type_name() -> String { "flo_scene_binding::RopeBindingProgram".into() }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::rope_message::*;

    use std::sync::{Arc, Mutex};

    #[test]
    pub fn rope_changes_are_passed_to_the_action() {
        let scene = Scene::default();

        // Message that we send when the rope is changed
        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
        }

        impl SceneMessage for TestMessage { }

        // Create a rope binding that we can edit
        let rope_mut  = RopeBindingMut::<char, ()>::new();
        let rope      = RopeBinding::from(&rope_mut);

        // Set up the rope binding program: it sends a message for each change to the rope
        let program_id    = SubProgramId::called("RopeBindingSubProgram");
        let action        = RopeBindingAction::new(|change: RopeAction<char, ()>, context| async move {
            context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
        });

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, rope, action), 20);

        // Command that edits the rope while the scene is running
        struct EditRope(Arc<RopeBindingMut<char, ()>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                // Insert some text at the start of the rope
                self.0.replace(0..0, "Hi".chars());

                async {}
            }
        }

        // Test: expect the change to be sent to the action, which relays it as a message
        TestBuilder::new()
            .run_command(EditRope(Arc::new(rope_mut)), vec![], |_| Ok(()))
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        // Check that we received the expected change
                        if *update == RopeAction::Replace(0..0, "Hi".chars().collect()) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected change: {:?}", *update))
                        }
                    }
                }
            })
            .run_in_scene(&scene, SubProgramId::new());
    }

    #[test]
    pub fn initial_state_is_sent_when_the_program_starts() {
        let scene = Scene::default();

        // Message that we send when the rope is changed
        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
        }

        impl SceneMessage for TestMessage { }

        // Create a rope binding that already has some content in it
        let rope_mut = RopeBindingMut::<char, ()>::new();
        rope_mut.replace(0..0, "Hello".chars());

        // Set up the rope binding program: it sends a message for each action it performs.
        // (Pass a clone of the mutable rope directly so the initial state is already in the core)
        let program_id    = SubProgramId::called("RopeBindingSubProgram");
        let program_rope  = rope_mut.clone();
        let action        = RopeBindingAction::new(|change: RopeAction<char, ()>, context| async move {
            context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
        });

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // Command that edits the rope while the scene is running
        struct EditRope(Arc<RopeBindingMut<char, ()>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                // Append some text to the end of the rope
                self.0.replace(5..5, "X".chars());

                async {}
            }
        }

        // Test: the initial state is sent as an action when the program starts, and the subsequent edit 
        // is sent after it (with the initial state not being repeated by the change stream)
        TestBuilder::new()
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        // The first action should insert the initial content into the (empty) receiver
                        if *update == RopeAction::ReplaceAttributes(0..0, "Hello".chars().collect(), ()) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected initial action: {:?}", *update))
                        }
                    }
                }
            })
            .run_command(EditRope(Arc::new(rope_mut)), vec![], |_| Ok(()))
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        // The next action should be the edit, not a repeat of the initial state
                        if *update == RopeAction::Replace(5..5, vec!['X']) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected action after edit: {:?}", *update))
                        }
                    }
                }
            })
            .run_in_scene(&scene, SubProgramId::new());
    }

    #[test]
    pub fn initial_state_preserves_attributes() {
        let scene = Scene::default();

        // Message that we send when the rope is changed
        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, u32>),
        }

        impl SceneMessage for TestMessage { }

        // Reads the cells and attribute ranges of a rope so they can be compared
        fn rope_state(rope: &AttributedRope<char, u32>) -> (Vec<char>, Vec<(usize, usize, u32)>) {
            let len   = rope.len();
            let cells = rope.read_cells(0..len).cloned().collect::<Vec<_>>();

            let mut attrs = vec![];
            let mut pos   = 0;

            while pos < len {
                let (attr, range) = rope.read_attributes(pos);

                if range.len() == 0 {
                    pos += 1;
                    continue;
                }

                attrs.push((range.start, range.end, attr.clone()));
                pos = range.end;
            }

            (cells, attrs)
        }

        // Create a rope binding with content and attributes set in several ranges
        let rope_mut = RopeBindingMut::<char, u32>::new();
        rope_mut.replace(0..0, "Hello".chars());
        rope_mut.edit(RopeAction::SetAttributes(0..2, 7));
        rope_mut.edit(RopeAction::SetAttributes(3..5, 9));

        let rope_mut = Arc::new(rope_mut);

        // The action applies each action it receives to a mirror rope (starting empty) and relays it as a message
        let mirror      = Arc::new(Mutex::new(AttributedRope::<char, u32>::new()));
        let program_id  = SubProgramId::called("RopeBindingSubProgram");
        let program_rope = rope_mut.as_ref().clone();
        let action      = {
            let mirror = mirror.clone();

            RopeBindingAction::new(move |change: RopeAction<char, u32>, context| {
                let mirror = mirror.clone();

                async move {
                    mirror.lock().unwrap().edit(change.clone());
                    context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
                }
            }).with_trigger(BindingTrigger::Immediate)
        };

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // Command that edits the rope while the scene is running
        struct EditRope(Arc<RopeBindingMut<char, u32>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                // Append some text to the end of the rope
                self.0.replace(5..5, "X".chars());

                async {}
            }
        }

        // Test: the initial state is sent as one action per attribute range, and applying all of the 
        // actions in order to an empty rope reproduces the source rope exactly (cells and attributes)
        let mirror_check = mirror.clone();
        let rope_check   = rope_mut.clone();

        TestBuilder::new()
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        if *update == RopeAction::ReplaceAttributes(0..0, vec!['H', 'e'], 7) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected first initial action: {:?}", *update))
                        }
                    }
                }
            })
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        if *update == RopeAction::ReplaceAttributes(2..2, vec!['l'], 0) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected second initial action: {:?}", *update))
                        }
                    }
                }
            })
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        if *update == RopeAction::ReplaceAttributes(3..3, vec!['l', 'o'], 9) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected third initial action: {:?}", *update))
                        }
                    }
                }
            })
            .run_command(EditRope(rope_mut), vec![], |_| Ok(()))
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        // The last action should be the edit, and the mirror should now match the source rope
                        if *update != RopeAction::Replace(5..5, vec!['X']) {
                            return Err(format!("Unexpected action after edit: {:?}", *update));
                        }

                        let source_state = rope_state(&rope_check.get());
                        let mirror_state = rope_state(&mirror_check.lock().unwrap());

                        if mirror_state == source_state {
                            Ok(())
                        } else {
                            Err(format!("Mirror does not match source: mirror {:?}, source {:?}", mirror_state, source_state))
                        }
                    }
                }
            })
            .run_in_scene(&scene, SubProgramId::new());
    }

    #[test]
    pub fn pending_changes_are_sent_when_the_program_shuts_down() {
        // Use a scene with only the control program, so the standard idle program can be replaced with a
        // fake one (the control program is needed to shut the rope program down)
        let scene = Scene::with_standard_programs([*SCENE_CONTROL_PROGRAM]);

        // Messages that we send when the rope is changed or an idle callback is requested
        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
            IdleRequested,
        }

        impl SceneMessage for TestMessage { }

        // Create a rope binding that we can edit
        let rope_mut     = RopeBindingMut::<char, ()>::new();
        let program_id   = SubProgramId::called("RopeBindingSubProgram");
        let program_rope = rope_mut.clone();

        // Fake idle program: IdleRequest messages are routed to this program ID by default. It never sends
        // idle notifications, so queued changes stay pending until the rope program shuts down. It relays
        // the rope program's WhenIdle requests to the test program as a barrier: the request is sent in the
        // same poll that queues the change, so receiving it shows the change has been queued (without this,
        // the CloseProgram command below could overtake the change notification).
        scene.add_subprogram(*IDLE_NOTIFICATION_PROGRAM, move |input: InputStream<IdleRequest>, context| async move {
            let mut input = input;

            while let Some(request) = input.next().await {
                if let IdleRequest::WhenIdle(target) = request {
                    if target == program_id {
                        context.send_message(TestMessage::IdleRequested).await.ok();
                    }
                }
            }
        }, 100);

        // Set up the rope binding program with the default (WaitForIdle) trigger, so that changes are
        // queued up until the scene becomes idle. It sends a message for each action it performs.
        let action = RopeBindingAction::new(|change: RopeAction<char, ()>, context| async move {
            context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
        });

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // Command that edits the rope: the change will queue up in the program as it is never notified
        // that the scene has become idle
        struct EditRope(Arc<RopeBindingMut<char, ()>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                let rope = self.0.clone();

                async move {
                    // Edit the rope
                    rope.replace(0..0, "Hi".chars());
                }
            }
        }

        // Command that shuts down the rope binding program by closing its input stream
        struct CloseProgram(SubProgramId);

        impl Clone for CloseProgram {
            #[inline]
            fn clone(&self) -> Self {
                CloseProgram(self.0)
            }
        }

        impl Command for CloseProgram {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                let program_id = self.0;

                async move {
                    context.close_subprogram(program_id).ok();
                }
            }
        }

        // Test: the queued change is still sent to the action when the program shuts down, even though
        // the scene never became idle (so it would otherwise have been dropped). The IdleRequested message
        // is a barrier: it arrives once the rope program has queued the change, so the CloseProgram command
        // cannot race with the change notification.
        TestBuilder::new()
            .run_command(EditRope(Arc::new(rope_mut)), vec![], |_| Ok(()))
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::IdleRequested => Ok(()),
                    TestMessage::RopeChanged(update) => Err(format!("Change performed before the program shut down: {:?}", *update)),
                }
            })
            .run_command(CloseProgram(program_id), vec![], |_| Ok(()))
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::RopeChanged(update) => {
                        if *update == RopeAction::Replace(0..0, "Hi".chars().collect()) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected change: {:?}", *update))
                        }
                    }

                    TestMessage::IdleRequested => Err("Unexpected extra idle request".into()),
                }
            })
            .run_in_scene(&scene, SubProgramId::new());
    }

    #[test]
    pub fn only_one_idle_request_is_pending_at_a_time() {
        // Use a scene with only the control program, so the standard idle program can be replaced with a
        // fake one that counts requests (the control program is needed to shut the rope program down)
        let scene = Scene::with_standard_programs([*SCENE_CONTROL_PROGRAM]);

        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
            IdleRequested,
        }

        impl SceneMessage for TestMessage { }

        let rope_mut     = RopeBindingMut::<char, ()>::new();
        let program_id   = SubProgramId::called("RopeBindingSubProgram");
        let program_rope = rope_mut.clone();

        // Fake idle program: IdleRequest messages are routed to this program ID by default. It counts the
        // WhenIdle requests sent by the rope program and never sends notifications, so queued changes stay
        // pending until the rope program shuts down. It also relays each request to the test program as a
        // barrier: the request is sent in the same poll that queues the changes, so receiving it shows the
        // changes have been queued (without this, the CloseProgram command below could overtake the change
        // notification).
        let idle_request_count = Arc::new(Mutex::new(0usize));
        {
            let idle_request_count = idle_request_count.clone();

            scene.add_subprogram(*IDLE_NOTIFICATION_PROGRAM, move |input: InputStream<IdleRequest>, context| {
                let idle_request_count = idle_request_count.clone();

                async move {
                    let mut input = input;

                    while let Some(request) = input.next().await {
                        if let IdleRequest::WhenIdle(target) = request {
                            if target == program_id {
                                *idle_request_count.lock().unwrap() += 1;
                                context.send_message(TestMessage::IdleRequested).await.ok();
                            }
                        }
                    }
                }
            }, 100);
        }

        // The action applies each action it receives to a mirror rope (starting empty) and relays it as a message
        let mirror = Arc::new(Mutex::new(AttributedRope::<char, ()>::new()));
        let action = {
            let mirror = mirror.clone();

            RopeBindingAction::new(move |change: RopeAction<char, ()>, context| {
                let mirror = mirror.clone();

                async move {
                    mirror.lock().unwrap().edit(change.clone());
                    context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
                }
            })
        };

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // Command that inserts two characters into the rope in one go. Both edits are made in a single
        // command so that they are delivered to the rope program as a single batch of changes.
        struct EditRope(Arc<RopeBindingMut<char, ()>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                let rope = self.0.clone();

                async move {
                    rope.replace(0..0, std::iter::once('H'));
                    rope.replace(1..1, std::iter::once('i'));
                }
            }
        }

        // Command that shuts down the rope binding program by closing its input stream
        struct CloseProgram(SubProgramId);

        impl Clone for CloseProgram {
            #[inline]
            fn clone(&self) -> Self {
                CloseProgram(self.0)
            }
        }

        impl Command for CloseProgram {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                let program_id = self.0;

                async move {
                    context.close_subprogram(program_id).ok();
                }
            }
        }

        let rope_mut = Arc::new(rope_mut);

        // Test: two edits are queued (the fake idle program never sends a notification), then the program is
        // shut down, which performs the queued changes. The IdleRequested barrier ensures the CloseProgram
        // command is not sent until the rope program has queued the changes.
        TestBuilder::new()
            .run_command(EditRope(rope_mut.clone()), vec![], |_| Ok(()))
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::IdleRequested => Ok(()),
                    TestMessage::RopeChanged(update) => Err(format!("Change performed before the program shut down: {:?}", *update)),
                }
            })
            .run_command(CloseProgram(program_id), vec![], |_| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .run_in_scene(&scene, SubProgramId::new());

        // Both changes should have been performed, reconstructing the rope
        {
            let mirror = mirror.lock().unwrap();
            let cells: Vec<char> = mirror.read_cells(0..mirror.len()).cloned().collect();

            assert_eq!(cells.iter().collect::<String>(), "Hi", "mirror rope should contain both edits");
        }

        // ...and only one idle request should have been sent for the whole batch of changes
        assert_eq!(*idle_request_count.lock().unwrap(), 1, "expected a single idle request for the batch of changes");
    }

    #[test]
    pub fn changes_are_performed_when_the_scene_becomes_idle() {
        let scene = Scene::default();

        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
        }

        impl SceneMessage for TestMessage { }

        let rope_mut     = Arc::new(RopeBindingMut::<char, ()>::new());
        let program_id   = SubProgramId::called("RopeBindingSubProgram");
        let program_rope = rope_mut.as_ref().clone();

        // The action applies each action it receives to a mirror rope (starting empty) and relays it as a message
        let mirror = Arc::new(Mutex::new(AttributedRope::<char, ()>::new()));
        let action = {
            let mirror = mirror.clone();

            RopeBindingAction::new(move |change: RopeAction<char, ()>, context| {
                let mirror = mirror.clone();

                async move {
                    mirror.lock().unwrap().edit(change.clone());
                    context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
                }
            })
        };

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // Command that makes several edits to the rope in one go
        struct EditRope(Arc<RopeBindingMut<char, ()>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                let rope = self.0.clone();

                async move {
                    rope.replace(0..0, "H".chars());
                    rope.replace(1..1, "i".chars());
                    rope.replace(2..2, "!".chars());
                }
            }
        }

        // Test: with the default (WaitForIdle) trigger the changes are queued and then all performed when
        // the scene becomes idle, in an order that reconstructs the rope
        TestBuilder::new()
            .run_command(EditRope(rope_mut), vec![], |_| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .run_in_scene(&scene, SubProgramId::new());

        let mirror = mirror.lock().unwrap();
        let cells: Vec<char> = mirror.read_cells(0..mirror.len()).cloned().collect();

        assert_eq!(cells.iter().collect::<String>(), "Hi!", "mirror rope should reconstruct the edited rope");
    }

    #[test]
    pub fn immediate_trigger_performs_changes_without_waiting_for_idle() {
        let scene = Scene::default();

        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
        }

        impl SceneMessage for TestMessage { }

        let rope_mut     = Arc::new(RopeBindingMut::<char, ()>::new());
        let program_id   = SubProgramId::called("RopeBindingSubProgram");
        let program_rope = rope_mut.as_ref().clone();

        // The action applies each action it receives to a mirror rope (starting empty) and relays it as a message
        let mirror = Arc::new(Mutex::new(AttributedRope::<char, ()>::new()));
        let action = {
            let mirror = mirror.clone();

            RopeBindingAction::new(move |change: RopeAction<char, ()>, context| {
                let mirror = mirror.clone();

                async move {
                    mirror.lock().unwrap().edit(change.clone());
                    context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
                }
            }).with_trigger(BindingTrigger::Immediate)
        };

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // Command that suppresses idle notifications: with the WaitForIdle trigger nothing would ever be
        // performed, so any actions performed here must come from the Immediate trigger
        struct SuppressIdle;

        impl Clone for SuppressIdle {
            #[inline]
            fn clone(&self) -> Self {
                SuppressIdle
            }
        }

        impl Command for SuppressIdle {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                async move {
                    let mut idle_requests = context.send::<IdleRequest>(()).unwrap();
                    idle_requests.send(IdleRequest::SuppressNotifications).await.ok();
                }
            }
        }

        // Command that makes several edits to the rope in one go
        struct EditRope(Arc<RopeBindingMut<char, ()>>);

        impl Clone for EditRope {
            #[inline]
            fn clone(&self) -> Self {
                EditRope(Arc::clone(&self.0))
            }
        }

        impl Command for EditRope {
            type Input   = ();
            type Output  = ();
            type Message = ();

            fn run<'a>(&'a self, _command_input: impl 'static + Send + Stream<Item=()>, _: InputStream<()>, _context: SceneContext) -> impl 'a + Send + Future<Output=()> {
                let rope = self.0.clone();

                async move {
                    rope.replace(0..0, "H".chars());
                    rope.replace(1..1, "i".chars());
                    rope.replace(2..2, "!".chars());
                }
            }
        }

        // Test: the changes are performed even though idle notifications are suppressed
        TestBuilder::new()
            .run_command(SuppressIdle, vec![], |_| Ok(()))
            .run_command(EditRope(rope_mut), vec![], |_| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .expect_message(move |_msg: TestMessage| Ok(()))
            .run_in_scene(&scene, SubProgramId::new());

        let mirror = mirror.lock().unwrap();
        let cells: Vec<char> = mirror.read_cells(0..mirror.len()).cloned().collect();

        assert_eq!(cells.iter().collect::<String>(), "Hi!", "mirror rope should reconstruct the edited rope");
    }

    #[test]
    pub fn program_stops_when_the_parent_program_stops() {
        let scene = Scene::default();

        #[derive(Serialize, Deserialize)]
        enum TestMessage {
            RopeChanged(RopeBindingUpdate<char, ()>),
            Stopped,
        }

        impl SceneMessage for TestMessage { }

        // Input message type for the parent program (it runs until its input stream is closed)
        #[derive(Serialize, Deserialize)]
        struct ParentMsg;

        impl SceneMessage for ParentMsg { }

        let test_program_id = SubProgramId::new();
        let rope_mut     = Arc::new(RopeBindingMut::<char, ()>::new());
        let program_id   = SubProgramId::called("RopeBindingSubProgram");
        let parent_id    = SubProgramId::called("ParentProgram");
        let program_rope = rope_mut.as_ref().clone();

        // Pre-load the rope: the initial state action proves the program has started (and subscribed)
        rope_mut.replace(0..0, "Hi".chars());

        // Rope program: stops when the parent stops, and sends a message from its stop action
        let action = RopeBindingAction::new(|change: RopeAction<char, ()>, context| async move {
            context.send_message(TestMessage::RopeChanged(change.into())).await.ok();
        })
        .with_parent_program(parent_id)
        .with_stop_action(|context| async move {
            context.send_message(TestMessage::Stopped).await.ok();
        });

        scene.add_subprogram(program_id, move |input, context| rope_binding_program(input, context, program_rope, action), 20);

        // The parent program runs until its input stream is closed. It is started via SceneControl after
        // the rope program has subscribed: programs started before a subscription arrives are 'historic'
        // and their updates are not tracked by the control program.
        let start_parent = SceneProgramFn::start_program(parent_id, move |mut input: InputStream<ParentMsg>, _context| async move {
            input.next().await;
        }, 20);

        // Test: the rope program subscribes to scene updates when it starts; once the subscription is
        // registered (wait for idle), starting and then stopping the parent should shut the rope program
        // down and run its stop action
        TestBuilder::new()
            .expect_message(move |msg: TestMessage| {
                // The initial state of the rope is sent when the program starts (and subscribes)
                match msg {
                    TestMessage::RopeChanged(update) => {
                        if *update == RopeAction::ReplaceAttributes(0..0, "Hi".chars().collect(), ()) {
                            Ok(())
                        } else {
                            Err(format!("Unexpected initial action: {:?}", *update))
                        }
                    }

                    TestMessage::Stopped => Err("Stop action ran before the program started".into()),
                }
            })
            // Wait for the scene to become idle so the subscription is registered before the parent starts
            .send_message(IdleRequest::WhenIdle(test_program_id))
            .expect_message(move |_msg: IdleNotification| Ok(()))
            // Start the parent via SceneControl, then stop it by closing its input stream
            .send_message(SceneControl::Start(start_parent))
            .send_message(SceneControl::Close(parent_id))
            // The rope program should receive the 'stopped' update and run its stop action
            .expect_message(move |msg: TestMessage| {
                match msg {
                    TestMessage::Stopped => Ok(()),

                    TestMessage::RopeChanged(update) => Err(format!("Unexpected change: {:?}", *update)),
                }
            })
            .run_in_scene(&scene, test_program_id);
    }
}