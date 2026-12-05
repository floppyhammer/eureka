use crate::render::TextureId;
use glam::{Vec2, Vec4};

#[derive(Clone)]
pub struct AtlasInstance {
    pub(crate) position: Vec2,
    pub(crate) size: Vec2,
    pub(crate) region: Vec4,
    pub(crate) color: Vec4,
}

#[derive(Default, Clone)]
pub(crate) struct Atlas {
    pub(crate) texture: Option<TextureId>,
    pub(crate) instances: Vec<AtlasInstance>,
}
