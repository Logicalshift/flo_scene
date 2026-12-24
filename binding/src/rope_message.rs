use flo_scene::*;
use flo_rope::*;

use serde::*;

use std::any::*;

///
/// An update from a rope binding
///
#[derive(Serialize, Deserialize)]
pub struct RopeBindingUpdate<TCell, TAttribute>(RopeAction<TCell, TAttribute>)
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default;

impl<TCell, TAttribute> SceneMessage for RopeBindingUpdate<TCell, TAttribute>
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq + Serialize + for<'de> Deserialize<'de>,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default + Serialize + for<'de> Deserialize<'de>,
{
    fn message_type_name() -> String { format!("flo_scene_binding::RopeBindingUpdate<{:?}, {:?}>", type_name::<TCell>(), type_name::<TAttribute>()) }
}
