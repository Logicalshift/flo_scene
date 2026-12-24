use flo_scene::*;
use flo_rope::*;

use serde::*;

use std::any::*;
use std::ops::*;

///
/// An update from a rope binding
///
#[derive(Serialize, Deserialize)]
pub struct RopeBindingUpdate<TCell, TAttribute>(RopeAction<TCell, TAttribute>)
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default;

impl<TCell, TAttribute> From<RopeAction<TCell, TAttribute>> for RopeBindingUpdate<TCell, TAttribute>
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default,
{
    fn from(action: RopeAction<TCell, TAttribute>) -> Self {
        RopeBindingUpdate(action)
    }
}

impl<TCell, TAttribute> From<RopeBindingUpdate<TCell, TAttribute>> for RopeAction<TCell, TAttribute>
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default,
{
    fn from(update: RopeBindingUpdate<TCell, TAttribute>) -> Self {
        update.0
    }
}

impl<TCell, TAttribute> Deref for RopeBindingUpdate<TCell, TAttribute>
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default,
{
    type Target = RopeAction<TCell, TAttribute>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<TCell, TAttribute> DerefMut for RopeBindingUpdate<TCell, TAttribute>
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default,
{
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<TCell, TAttribute> SceneMessage for RopeBindingUpdate<TCell, TAttribute>
where 
    TCell:      'static + Send + Unpin + Clone + PartialEq + Serialize + for<'de> Deserialize<'de>,
    TAttribute: 'static + Send + Sync + Clone + Unpin + PartialEq + Default + Serialize + for<'de> Deserialize<'de>,
{
    fn message_type_name() -> String { format!("flo_scene_binding::RopeBindingUpdate<{:?}, {:?}>", type_name::<TCell>(), type_name::<TAttribute>()) }
}
