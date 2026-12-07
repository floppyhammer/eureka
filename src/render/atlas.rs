use crate::render::TextureId;
use glam::{Vec2, Vec4};

/// A single renderable sub-region instance sampled from a texture atlas (e.g., a text glyph).
#[derive(Clone)]
pub struct AtlasInstance {
    /// Local 2D position offset relative to the layout origin (in pixels).
    pub(crate) position: Vec2,
    /// Width and height of the instance quad (in pixels).
    pub(crate) size: Vec2,
    /// Normalized UV coordinates within the atlas texture (`[0.0, 1.0]`).
    pub(crate) region: Vec4,
    /// RGBA tint color applied to the sampled texel.
    pub(crate) color: Vec4,
}

/// A texture atlas batch pairing a backing atlas texture with its render instances.
#[derive(Default, Clone)]
pub(crate) struct Atlas {
    /// Handle to the backing GPU atlas texture, if initialized.
    pub(crate) texture: Option<TextureId>,
    /// Sub-region instances to be drawn from `texture`.
    pub(crate) instances: Vec<AtlasInstance>,
}
