use crate::messages::*;

use serde::*;

use alloc::string::*;
use core::marker::{PhantomData};

///
/// Sub-programs that can send events should support this 'Subscribe' message (via a filter). This is a request that the
/// program should send its events to the sender of the message: this is useful for messages that work like events that
/// can be sent to multiple targets.
///
/// The type parameter is used to specify what type of message the subscription will return. This can be used to support
/// multiple subscriptions of different types, but this should generally be avoided if possible: it's more useful as
/// a way of ensuring that the expected events are subscribed to and to subscribe to events without knowing the source
/// (via, the `connect()` function in `Scene`)
///
/// It's better to use an output stream so that `connect()` can be most easily used to specify where the events are going.
///
#[derive(Clone)]
#[derive(Serialize, Deserialize)]
pub struct Subscribe<TMessageType: SceneMessage>(StreamTarget, PhantomData<TMessageType>);

impl<TMessageType: SceneMessage> SceneMessage for Subscribe<TMessageType> { 
    fn initialise(_scene: &mut impl InitialisationContext) {
        #[cfg(feature="json")]
        _scene.install_serializable_type(|msg: TMessageType| msg.to_json(), |json| TMessageType::from_json(json)).unwrap();
    }

    #[inline]
    fn message_type_name() -> String { format!("subscribe::{}", TMessageType::message_type_name()) }
}

impl<TMessageType: SceneMessage> Subscribe<TMessageType> { 
    ///
    /// Creates a 'subscribe' message that will send its requests to the specified target
    ///
    #[inline]
    pub fn with_target(target: StreamTarget) -> Self {
        Subscribe(target, PhantomData)
    }

    ///
    /// Retrieves the place where the messages for this subscription should be sent
    ///
    #[inline]
    pub fn target(&self) -> StreamTarget {
        self.0.clone()
    }
}

///
/// Creates a 'Subscribe' message that will return a particular type
///
#[inline]
pub fn subscribe<TMessageType: SceneMessage>(target: impl Into<StreamTarget>) -> Subscribe<TMessageType> {
    Subscribe::with_target(target.into())
}
