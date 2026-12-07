pub(crate) mod atlas;
pub(crate) mod egui_debug;
pub(crate) mod light;
pub(crate) mod mesh;
pub(crate) mod mesh_allocator;
pub(crate) mod render_context;
pub(crate) mod render_graph;
pub(crate) mod texture;
pub(crate) mod vertex;

pub(crate) use mesh::{ExtractedMesh, Instance, InstanceRaw, MeshMetadata};
pub use mesh::{Mesh, MeshCache, MeshId};
pub use render_context::RenderContext;
pub(crate) use render_context::{
    create_render_pipeline, create_render_pipeline_with_depth_compare,
    create_render_pipeline_with_entry,
};
pub(crate) use texture::{RawTextureData, NEXT_RESOURCE_ID, NEXT_VIEW_ID};
pub use texture::{Texture, TextureCache, TextureId};

pub(crate) mod camera;
pub mod material;
mod render_backend;
pub mod render_world;
pub(crate) mod sky;
pub(crate) mod sprite;
