mod gltf_loader;
mod obj_loader;

use crate::animation::{SkeletalAnimationClip, SkeletalAnimationState, Skeleton};
use crate::math::aabb::Aabb;
use crate::math::transform::Transform3d;
use crate::render::material::{MaterialCache, MaterialId, MaterialStandard};
use crate::render::mesh_allocator::MeshAllocator;
use crate::render::vertex::Vertex3d;
use crate::render::{
    Mesh, MeshCache, MeshId, RawTextureData, RenderContext, Texture, TextureCache,
};
use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct RawMeshData {
    pub name: String,
    pub vertices: Vec<Vertex3d>,
    pub indices: Vec<u32>,
    pub material_index: Option<usize>,
    pub aabb: Aabb,
    pub local_transform: Transform3d,
    pub skin_index: Option<usize>,
}

#[derive(Clone)]
pub struct RawMaterialData {
    pub name: String,
    pub base_color: [f32; 4],
    pub emissive: [f32; 3],
    pub emissive_strength: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub color_texture: Option<RawTextureData>,
    pub normal_texture: Option<RawTextureData>,
    pub metallic_roughness_texture: Option<RawTextureData>,
    pub occlusion_texture: Option<RawTextureData>,
    pub emissive_texture: Option<RawTextureData>,
    pub transparent: bool,
    pub alpha_cutoff: f32,
    pub alpha_mode: AlphaMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

#[derive(Clone)]
pub struct RawModelData {
    pub meshes: Vec<RawMeshData>,
    pub materials: Vec<RawMaterialData>,
    pub aabb: Aabb,
    pub skeleton: Option<Skeleton>,
    pub animations: Vec<SkeletalAnimationClip>,
}

pub struct Model {
    pub meshes: Vec<MeshId>,
    pub materials: Vec<Option<MaterialId>>,
    pub mesh_transforms: Vec<Transform3d>,
    pub mesh_skins: Vec<Option<usize>>,
    /// Previous rendered frame's world model matrices per submesh (for velocity buffer).
    pub prev_mesh_models: Vec<[[f32; 4]; 4]>,
    pub aabb: Aabb,
    pub skeleton: Option<Skeleton>,
    pub animations: Vec<SkeletalAnimationClip>,
    pub animation_state: SkeletalAnimationState,
}

/// 标记一个实体正在等待模型资产加载
pub struct AssetPending(pub PathBuf);

impl Model {
    /// Create a placeholder model that will be populated later.
    pub fn empty() -> Self {
        Self {
            meshes: Vec::new(),
            materials: Vec::new(),
            mesh_transforms: Vec::new(),
            mesh_skins: Vec::new(),
            prev_mesh_models: Vec::new(),
            aabb: Aabb::default(),
            skeleton: None,
            animations: Vec::new(),
            animation_state: SkeletalAnimationState::default(),
        }
    }

    pub fn play_animation(&mut self, clip_index: usize, looping: bool) {
        if clip_index < self.animations.len() {
            self.animation_state.active_clip = Some(clip_index);
            self.animation_state.time = 0.0;
            self.animation_state.looping = looping;
            self.animation_state.playing = true;
        }
    }

    pub fn play_animation_by_name(&mut self, name: &str, looping: bool) -> bool {
        if let Some(idx) = self.animations.iter().position(|a| a.name == name) {
            self.play_animation(idx, looping);
            true
        } else {
            false
        }
    }

    pub fn update_skeletal_animation(&mut self, dt: f32) {
        let Some(skeleton) = self.skeleton.as_mut() else {
            return;
        };
        if !self.animation_state.playing {
            return;
        }
        let Some(clip_idx) = self.animation_state.active_clip else {
            return;
        };
        let Some(clip) = self.animations.get(clip_idx) else {
            return;
        };

        self.animation_state.time += dt * self.animation_state.speed;
        if clip.duration > 1e-6 {
            if self.animation_state.looping {
                self.animation_state.time %= clip.duration;
                if self.animation_state.time < 0.0 {
                    self.animation_state.time += clip.duration;
                }
            } else if self.animation_state.time >= clip.duration {
                self.animation_state.time = clip.duration;
                self.animation_state.playing = false;
            }
        }

        skeleton.evaluate(Some(clip), self.animation_state.time);
    }

    /// Pure CPU: Load and parse model data from disk.
    pub fn parse<P: AsRef<Path>>(path: P) -> Result<RawModelData> {
        let extension = path
            .as_ref()
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();

        match extension.as_str() {
            "obj" => Self::parse_obj(path),
            "gltf" | "glb" => Self::parse_gltf(path),
            _ => Err(anyhow!("Unsupported model extension: {}", extension)),
        }
    }

    /// Fill this model with actual GPU data.
    pub fn finalize(
        &mut self,
        raw: RawModelData,
        render_server: &RenderContext,
        global_texture_cache: &mut TextureCache,
        global_material_cache: &mut MaterialCache,
        global_mesh_cache: &mut MeshCache,
        global_mesh_allocator: &mut MeshAllocator,
    ) {
        let mut material_ids = Vec::new();

        for m in raw.materials {
            let mut upload_tex = |raw_tex: Option<RawTextureData>| {
                raw_tex.map(|t| {
                    Texture::from_raw(
                        &render_server.device,
                        &render_server.queue,
                        global_texture_cache,
                        t,
                    )
                })
            };
            let color_texture = upload_tex(m.color_texture);
            let normal_texture = upload_tex(m.normal_texture);
            let metallic_roughness_texture = upload_tex(m.metallic_roughness_texture);
            let occlusion_texture = upload_tex(m.occlusion_texture);
            let emissive_texture = upload_tex(m.emissive_texture);

            let alpha_mode = match m.alpha_mode {
                AlphaMode::Opaque => crate::render::material::AlphaMode::Opaque,
                AlphaMode::Mask => crate::render::material::AlphaMode::Mask,
                AlphaMode::Blend => crate::render::material::AlphaMode::Blend,
            };

            material_ids.push(global_material_cache.add(MaterialStandard {
                name: m.name,
                base_color: m.base_color,
                emissive: m.emissive,
                emissive_strength: m.emissive_strength,
                metallic: m.metallic,
                roughness: m.roughness,
                color_texture,
                normal_texture,
                metallic_roughness_texture,
                occlusion_texture,
                emissive_texture,
                transparent: m.transparent,
                alpha_cutoff: m.alpha_cutoff,
                alpha_mode,
            }));
        }

        for m in raw.meshes {
            let (v_offset, i_offset) = global_mesh_allocator.allocate(
                &render_server.device,
                &render_server.queue,
                &m.vertices,
                &m.indices,
            );

            let mesh_id = global_mesh_cache.add(Mesh::new(
                &m.name,
                v_offset,
                i_offset,
                m.indices.len() as u32,
                m.aabb,
            ));
            self.meshes.push(mesh_id);
            self.materials
                .push(m.material_index.map(|idx| material_ids[idx]));
            self.mesh_transforms.push(m.local_transform);
            self.mesh_skins.push(m.skin_index);
        }

        self.aabb = raw.aabb;
        self.skeleton = raw.skeleton;
        self.animations = raw.animations;
        if !self.animations.is_empty() {
            self.animation_state.active_clip = Some(0);
            self.animation_state.playing = true;
            self.animation_state.looping = true;
            if let (Some(skeleton), Some(clip)) = (self.skeleton.as_mut(), self.animations.first()) {
                skeleton.evaluate(Some(clip), 0.0);
            }
        }
    }

    pub fn get_world_aabb(&self, transform: &Transform3d) -> Aabb {
        self.aabb.transform(transform)
    }

    pub fn from_raw(
        raw: RawModelData,
        rs: &RenderContext,
        tc: &mut TextureCache,
        mc: &mut MaterialCache,
        msc: &mut MeshCache,
        ma: &mut MeshAllocator,
    ) -> Self {
        let mut model = Self::empty();
        model.finalize(raw, rs, tc, mc, msc, ma);
        model
    }

    pub fn from_primitive(
        primitive: crate::scene::d3::primitive::MeshPrimitive,
        rs: &RenderContext,
        tc: &mut TextureCache,
        mc: &mut MaterialCache,
        msc: &mut MeshCache,
        ma: &mut MeshAllocator,
    ) -> Self {
        let raw = primitive.generate_raw_data();
        Self::from_raw(raw, rs, tc, mc, msc, ma)
    }

    pub fn load<P: AsRef<Path>>(
        tc: &mut TextureCache,
        mc: &mut MaterialCache,
        msc: &mut MeshCache,
        ma: &mut crate::render::mesh_allocator::MeshAllocator,
        rs: &RenderContext,
        path: P,
    ) -> Result<Self> {
        let raw = Self::parse(path)?;
        Ok(Self::from_raw(raw, rs, tc, mc, msc, ma))
    }
}
