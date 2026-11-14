use crate::messages::*;

use serde::*;

use core::any::*;

///
/// Bytes in the guest message serialized format (this is Postcard in v0.3)
///
#[cfg(any(feature="postcard", target_family="wasm"))]
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct GuestMessage(pub Vec<u8>);

///
/// A message created by serializing another message
///
/// The type ID here can be used if it's necessary to deserialize the message again or determine the original type that was serialized.
///
#[derive(Debug, PartialEq)]
pub struct SerializedMessage<TSerializedType>(pub TSerializedType, pub TypeId);

impl<TSerializedType> SceneMessage for SerializedMessage<TSerializedType> 
where
    TSerializedType: 'static + Send + Unpin,
{
    fn serializable() -> bool { false }

    #[inline]
    fn message_type_name() -> String { format!("flo_scene::SerializedMessage<{}>", type_name::<TSerializedType>()) }
}

impl<TSerializedType> ser::Serialize for SerializedMessage<TSerializedType> {
    fn serialize<S>(&self, _: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::*;
        Err(S::Error::custom("SerializedMessage cannot be serialized"))
    }
}

impl<'a, TSerializedType> de::Deserialize<'a> for SerializedMessage<TSerializedType> {
    fn deserialize<D>(_: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'a>,
    {
        use serde::de::*;
        Err(D::Error::custom("SerializedMessage cannot be serialized"))
    }
}
