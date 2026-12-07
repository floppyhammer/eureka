use crate::animation::{
    SkeletalAnimationClip, SkeletalAnimationState, Skeleton, SkeletonNode, SkinData,
};
use crate::math::aabb::Aabb;
use crate::math::transform::Transform3d;
use crate::render::material::{MaterialCache, MaterialId, MaterialStandard};
use crate::render::mesh_allocator::MeshAllocator;
use crate::render::vertex::Vertex3d;
use crate::render::{
    Mesh, MeshCache, MeshId, RawTextureData, RenderContext, Texture, TextureCache,
};
use anyhow::Context;
use anyhow::*;
use glam::{Mat4, Quat, Vec2, Vec3};
use std::path::{Path, PathBuf};
use std::result::Result::Ok;
use tobj::LoadOptions;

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

    fn parse_obj<P: AsRef<Path>>(path: P) -> Result<RawModelData> {
        let (obj_meshes, obj_materials) = tobj::load_obj(
            path.as_ref(),
            &LoadOptions {
                triangulate: true,
                single_index: true,
                ..Default::default()
            },
        )?;

        let obj_materials = obj_materials?;
        let containing_folder = path.as_ref().parent().context("Directory has no parent")?;

        let mut raw_materials = Vec::new();
        for m in obj_materials {
            let color_texture = if let Some(ref tex_path) = m.diffuse_texture {
                Texture::decode_from_disk(containing_folder.join(tex_path)).ok()
            } else {
                None
            };

            let normal_texture = if let Some(ref tex_path) = m.normal_texture {
                Texture::decode_from_disk(containing_folder.join(tex_path)).ok()
            } else {
                None
            };

            raw_materials.push(RawMaterialData {
                name: m.name,
                base_color: [1.0, 1.0, 1.0, 1.0],
                emissive: [0.0, 0.0, 0.0],
                emissive_strength: 1.0,
                metallic: 0.0,
                roughness: 1.0,
                color_texture,
                normal_texture,
                metallic_roughness_texture: None,
                occlusion_texture: None,
                emissive_texture: None,
                transparent: false,
                alpha_cutoff: 0.5,
                alpha_mode: AlphaMode::Opaque,
            });
        }

        let mut raw_meshes = Vec::new();
        let mut model_aabb = Aabb::default();
        let mut first = true;

        for m in obj_meshes {
            let mut vertices = Vec::with_capacity(m.mesh.positions.len() / 3);
            for i in 0..m.mesh.positions.len() / 3 {
                vertices.push(Vertex3d {
                    position: [
                        m.mesh.positions[i * 3],
                        m.mesh.positions[i * 3 + 1],
                        m.mesh.positions[i * 3 + 2],
                    ],
                    uv: if !m.mesh.texcoords.is_empty() {
                        [m.mesh.texcoords[i * 2], 1.0 - m.mesh.texcoords[i * 2 + 1]]
                    } else {
                        [0.0, 0.0]
                    },
                    normal: if !m.mesh.normals.is_empty() {
                        [
                            m.mesh.normals[i * 3],
                            m.mesh.normals[i * 3 + 1],
                            m.mesh.normals[i * 3 + 2],
                        ]
                    } else {
                        [0.0, 1.0, 0.0]
                    },
                    tangent: [0.0; 3],
                    bi_tangent: [0.0; 3],
                    ..Default::default()
                });
            }

            // Calculate tangents...
            let indices = &m.mesh.indices;
            for c in indices.chunks(3) {
                let v0_idx = c[0] as usize;
                let v1_idx = c[1] as usize;
                let v2_idx = c[2] as usize;

                let pos0 = Vec3::from_array(vertices[v0_idx].position);
                let pos1 = Vec3::from_array(vertices[v1_idx].position);
                let pos2 = Vec3::from_array(vertices[v2_idx].position);
                let uv0 = Vec2::from_array(vertices[v0_idx].uv);
                let uv1 = Vec2::from_array(vertices[v1_idx].uv);
                let uv2 = Vec2::from_array(vertices[v2_idx].uv);

                let delta_pos1 = pos1 - pos0;
                let delta_pos2 = pos2 - pos0;
                let delta_uv1 = uv1 - uv0;
                let delta_uv2 = uv2 - uv0;

                let denom = delta_uv1.x * delta_uv2.y - delta_uv1.y * delta_uv2.x;
                if denom.abs() > f32::EPSILON {
                    let r = 1.0 / denom;
                    let tangent = (delta_pos1 * delta_uv2.y - delta_pos2 * delta_uv1.y) * r;
                    let bi_tangent = (delta_pos2 * delta_uv1.x - delta_pos1 * delta_uv2.x) * -r;

                    let v0_t = Vec3::from_array(vertices[v0_idx].tangent) + tangent;
                    let v1_t = Vec3::from_array(vertices[v1_idx].tangent) + tangent;
                    let v2_t = Vec3::from_array(vertices[v2_idx].tangent) + tangent;
                    vertices[v0_idx].tangent = v0_t.to_array();
                    vertices[v1_idx].tangent = v1_t.to_array();
                    vertices[v2_idx].tangent = v2_t.to_array();

                    let v0_bt = Vec3::from_array(vertices[v0_idx].bi_tangent) + bi_tangent;
                    let v1_bt = Vec3::from_array(vertices[v1_idx].bi_tangent) + bi_tangent;
                    let v2_bt = Vec3::from_array(vertices[v2_idx].bi_tangent) + bi_tangent;
                    vertices[v0_idx].bi_tangent = v0_bt.to_array();
                    vertices[v1_idx].bi_tangent = v1_bt.to_array();
                    vertices[v2_idx].bi_tangent = v2_bt.to_array();
                }
            }

            for v in &mut vertices {
                let t = Vec3::from_array(v.tangent);
                if t.length_squared() > f32::EPSILON {
                    v.tangent = t.normalize().to_array();
                }
                let bt = Vec3::from_array(v.bi_tangent);
                if bt.length_squared() > f32::EPSILON {
                    v.bi_tangent = bt.normalize().to_array();
                }
            }

            let aabb = Aabb::from_vertices(&vertices);
            if first {
                model_aabb = aabb;
                first = false;
            } else {
                model_aabb = model_aabb.union(&aabb);
            }

            raw_meshes.push(RawMeshData {
                name: m.name,
                vertices,
                indices: m.mesh.indices,
                material_index: m.mesh.material_id,
                aabb,
                local_transform: Transform3d::default(),
                skin_index: None,
            });
        }

        Ok(RawModelData {
            meshes: raw_meshes,
            materials: raw_materials,
            aabb: model_aabb,
            skeleton: None,
            animations: Vec::new(),
        })
    }

    /// Converts a decoded glTF image into `RawTextureData`.
    /// When `allow_r8` is true (e.g. occlusion maps that only sample `.r`), `R8` images
    /// are kept as `R8Unorm` without expanding to RGBA8.
    fn gltf_image_to_raw_texture(
        img: &gltf::image::Data,
        name: String,
        srgb: bool,
        allow_r8: bool,
    ) -> RawTextureData {
        if allow_r8 && img.format == gltf::image::Format::R8 {
            return RawTextureData {
                name,
                pixels: img.pixels.clone(),
                width: img.width,
                height: img.height,
                format: wgpu::TextureFormat::R8Unorm,
            };
        }

        let format = if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let pixel_count = img.width as usize * img.height as usize;

        let pixels = match img.format {
            gltf::image::Format::R8 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for &r in &img.pixels {
                    rgba.extend_from_slice(&[r, r, r, 255]);
                }
                rgba
            }
            gltf::image::Format::R8G8 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(2) {
                    rgba.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
                }
                rgba
            }
            gltf::image::Format::R8G8B8 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(3) {
                    rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
                }
                rgba
            }
            gltf::image::Format::R8G8B8A8 => img.pixels.clone(),
            gltf::image::Format::R16 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(2) {
                    let v = (u16::from_ne_bytes([c[0], c[1]]) >> 8) as u8;
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
                rgba
            }
            gltf::image::Format::R16G16 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(4) {
                    let r = (u16::from_ne_bytes([c[0], c[1]]) >> 8) as u8;
                    let a = (u16::from_ne_bytes([c[2], c[3]]) >> 8) as u8;
                    rgba.extend_from_slice(&[r, r, r, a]);
                }
                rgba
            }
            gltf::image::Format::R16G16B16 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(6) {
                    let r = (u16::from_ne_bytes([c[0], c[1]]) >> 8) as u8;
                    let g = (u16::from_ne_bytes([c[2], c[3]]) >> 8) as u8;
                    let b = (u16::from_ne_bytes([c[4], c[5]]) >> 8) as u8;
                    rgba.extend_from_slice(&[r, g, b, 255]);
                }
                rgba
            }
            gltf::image::Format::R16G16B16A16 => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(8) {
                    let r = (u16::from_ne_bytes([c[0], c[1]]) >> 8) as u8;
                    let g = (u16::from_ne_bytes([c[2], c[3]]) >> 8) as u8;
                    let b = (u16::from_ne_bytes([c[4], c[5]]) >> 8) as u8;
                    let a = (u16::from_ne_bytes([c[6], c[7]]) >> 8) as u8;
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
                rgba
            }
            gltf::image::Format::R32G32B32FLOAT => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(12) {
                    let r = (f32::from_ne_bytes([c[0], c[1], c[2], c[3]]).clamp(0.0, 1.0) * 255.0) as u8;
                    let g = (f32::from_ne_bytes([c[4], c[5], c[6], c[7]]).clamp(0.0, 1.0) * 255.0) as u8;
                    let b = (f32::from_ne_bytes([c[8], c[9], c[10], c[11]]).clamp(0.0, 1.0) * 255.0) as u8;
                    rgba.extend_from_slice(&[r, g, b, 255]);
                }
                rgba
            }
            gltf::image::Format::R32G32B32A32FLOAT => {
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for c in img.pixels.chunks_exact(16) {
                    let r = (f32::from_ne_bytes([c[0], c[1], c[2], c[3]]).clamp(0.0, 1.0) * 255.0) as u8;
                    let g = (f32::from_ne_bytes([c[4], c[5], c[6], c[7]]).clamp(0.0, 1.0) * 255.0) as u8;
                    let b = (f32::from_ne_bytes([c[8], c[9], c[10], c[11]]).clamp(0.0, 1.0) * 255.0) as u8;
                    let a = (f32::from_ne_bytes([c[12], c[13], c[14], c[15]]).clamp(0.0, 1.0) * 255.0) as u8;
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
                rgba
            }
        };

        RawTextureData {
            name,
            pixels,
            width: img.width,
            height: img.height,
            format,
        }
    }

    fn parse_gltf<P: AsRef<Path>>(path: P) -> Result<RawModelData> {
        log::info!("Starting background parse for glTF: {:?}", path.as_ref());
        let (document, buffers, images) = gltf::import(path.as_ref())?;

        let mut raw_materials = Vec::new();
        for m in document.materials() {
            let pbr = m.pbr_metallic_roughness();
            let base_color_factor = pbr.base_color_factor();

            let color_texture = pbr.base_color_texture().map(|t| {
                let img = &images[t.texture().source().index()];
                Self::gltf_image_to_raw_texture(
                    img,
                    format!("{}_color", m.name().unwrap_or("")),
                    true,
                    false,
                )
            });

            let normal_texture = m.normal_texture().map(|t| {
                let img = &images[t.texture().source().index()];
                Self::gltf_image_to_raw_texture(
                    img,
                    format!("{}_normal", m.name().unwrap_or("")),
                    false,
                    false,
                )
            });

            let metallic_roughness_texture = m
                .pbr_metallic_roughness()
                .metallic_roughness_texture()
                .map(|t| {
                    let img = &images[t.texture().source().index()];
                    Self::gltf_image_to_raw_texture(
                        img,
                        format!("{}_metallic_roughness", m.name().unwrap_or("")),
                        false,
                        false,
                    )
                });

            let occlusion_texture = m.occlusion_texture().map(|t| {
                let img = &images[t.texture().source().index()];
                Self::gltf_image_to_raw_texture(
                    img,
                    format!("{}_occlusion", m.name().unwrap_or("")),
                    false,
                    true,
                )
            });

            let emissive_texture = m.emissive_texture().map(|t| {
                let img = &images[t.texture().source().index()];
                Self::gltf_image_to_raw_texture(
                    img,
                    format!("{}_emissive", m.name().unwrap_or("")),
                    true,
                    false,
                )
            });

            let alpha_mode = m.alpha_mode();
            let alpha_cutoff = m.alpha_cutoff().unwrap_or(0.5);

            let is_transparent = match alpha_mode {
                gltf::material::AlphaMode::Blend => true,
                gltf::material::AlphaMode::Mask => false,
                gltf::material::AlphaMode::Opaque => base_color_factor[3] < 1.0,
            };

            let alpha_mode_enum = match alpha_mode {
                gltf::material::AlphaMode::Blend => AlphaMode::Blend,
                gltf::material::AlphaMode::Mask => AlphaMode::Mask,
                gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            };

            raw_materials.push(RawMaterialData {
                name: m.name().unwrap_or("").to_string(),
                base_color: base_color_factor,
                emissive: m.emissive_factor(),
                emissive_strength: 1.0, // Default for glTF
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                color_texture,
                normal_texture,
                metallic_roughness_texture,
                occlusion_texture,
                emissive_texture,
                transparent: is_transparent,
                alpha_cutoff,
                alpha_mode: alpha_mode_enum,
            });
        }

        let default_material_index = raw_materials.len();
        raw_materials.push(RawMaterialData {
            name: "Default glTF Material".to_string(),
            base_color: [1.0, 1.0, 1.0, 1.0],
            emissive: [0.0, 0.0, 0.0],
            emissive_strength: 1.0,
            metallic: 0.0,
            roughness: 1.0,
            color_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            occlusion_texture: None,
            emissive_texture: None,
            transparent: false,
            alpha_cutoff: 0.5,
            alpha_mode: AlphaMode::Opaque,
        });

        let mut skeleton_nodes = Vec::new();
        let mut gltf_to_node = std::collections::HashMap::new();
        for node in document.nodes() {
            let (t, r, s) = node.transform().decomposed();
            let idx = skeleton_nodes.len();
            gltf_to_node.insert(node.index(), idx);
            skeleton_nodes.push(SkeletonNode {
                name: node.name().unwrap_or("").to_string(),
                gltf_node_index: node.index(),
                parent: None,
                default_translation: Vec3::from_array(t),
                default_rotation: Quat::from_array(r).normalize(),
                default_scale: Vec3::from_array(s),
            });
        }
        for node in document.nodes() {
            let parent_idx = gltf_to_node[&node.index()];
            for child in node.children() {
                if let Some(&child_idx) = gltf_to_node.get(&child.index()) {
                    skeleton_nodes[child_idx].parent = Some(parent_idx);
                }
            }
        }

        let mut skins: Vec<SkinData> = document
            .skins()
            .map(|skin| {
                let joints: Vec<usize> = skin
                    .joints()
                    .filter_map(|j| gltf_to_node.get(&j.index()).copied())
                    .collect();
                let reader = skin.reader(|buffer| Some(&buffers[buffer.index()]));
                let mut inverse_bind_matrices: Vec<Mat4> = reader
                    .read_inverse_bind_matrices()
                    .map(|iter| iter.map(|m| Mat4::from_cols_array_2d(&m)).collect())
                    .unwrap_or_default();
                inverse_bind_matrices.resize(joints.len(), Mat4::IDENTITY);
                SkinData {
                    joints,
                    inverse_bind_matrices,
                    mesh_node: None,
                }
            })
            .collect();

        let animations: Vec<SkeletalAnimationClip> = document
            .animations()
            .map(|anim| SkeletalAnimationClip::from_gltf(&anim, &buffers))
            .collect();

        let mut raw_meshes = Vec::new();
        let mut model_aabb = Aabb::default();
        let mut first = true;

        for scene in document.scenes() {
            for node in scene.nodes() {
                Self::process_node(
                    &node,
                    &buffers,
                    &images,
                    &mut raw_meshes,
                    &mut model_aabb,
                    &mut first,
                    Mat4::IDENTITY,
                    default_material_index,
                    &mut skins,
                    &gltf_to_node,
                );
            }
        }

        let skeleton = if !skins.is_empty() {
            Some(Skeleton::new(skeleton_nodes, skins, gltf_to_node))
        } else {
            None
        };

        Ok(RawModelData {
            meshes: raw_meshes,
            materials: raw_materials,
            aabb: model_aabb,
            skeleton,
            animations,
        })
    }

    fn process_node(
        node: &gltf::Node,
        buffers: &[gltf::buffer::Data],
        images: &[gltf::image::Data],
        raw_meshes: &mut Vec<RawMeshData>,
        model_aabb: &mut Aabb,
        first: &mut bool,
        parent_transform: Mat4,
        default_material_index: usize,
        skins: &mut [SkinData],
        gltf_to_node: &std::collections::HashMap<usize, usize>,
    ) {
        let (translation, rotation, scale) = node.transform().decomposed();
        let local_mat = Mat4::from_scale_rotation_translation(
            Vec3::from_array(scale),
            Quat::from_array(rotation),
            Vec3::from_array(translation),
        );
        let world_mat = parent_transform * local_mat;

        let skin_index = node.skin().map(|s| s.index());
        if let Some(s_idx) = skin_index {
            if let Some(skin) = skins.get_mut(s_idx) {
                skin.mesh_node = gltf_to_node.get(&node.index()).copied();
            }
        }

        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));

                let mut vertices = Vec::new();
                if let Some(positions) = reader.read_positions() {
                    let mut normals = reader.read_normals();
                    let mut tex_coords = reader.read_tex_coords(0).map(|v| v.into_f32());
                    let mut tangents = reader.read_tangents();
                    let mut joints = reader.read_joints(0).map(|j| j.into_u16());
                    let mut weights = reader.read_weights(0).map(|w| w.into_f32());

                    for pos in positions {
                        let normal = normals
                            .as_mut()
                            .and_then(|n| n.next())
                            .unwrap_or([0.0, 1.0, 0.0]);
                        let uv = tex_coords
                            .as_mut()
                            .and_then(|tc| tc.next())
                            .unwrap_or([0.0, 0.0]);
                        let tangent = tangents
                            .as_mut()
                            .and_then(|t| t.next())
                            .unwrap_or([1.0, 0.0, 0.0, 1.0]);

                        let joint_indices = joints
                            .as_mut()
                            .and_then(|j| j.next())
                            .map(|j| [j[0] as u32, j[1] as u32, j[2] as u32, j[3] as u32])
                            .unwrap_or([0; 4]);
                        let mut joint_weights = weights
                            .as_mut()
                            .and_then(|w| w.next())
                            .unwrap_or([0.0; 4]);
                        let w_sum: f32 = joint_weights.iter().sum();
                        if w_sum > 1e-6 {
                            for w in &mut joint_weights {
                                *w /= w_sum;
                            }
                        }

                        let tangent_vec3 = [tangent[0], tangent[1], tangent[2]];
                        let bitangent = Vec3::from_array(normal)
                            .cross(Vec3::from_array(tangent_vec3))
                            * tangent[3];

                        vertices.push(Vertex3d {
                            position: pos,
                            normal,
                            uv,
                            tangent: tangent_vec3,
                            bi_tangent: bitangent.to_array(),
                            joint_indices,
                            joint_weights,
                        });
                    }
                }

                let indices = reader
                    .read_indices()
                    .map(|indices| match indices {
                        gltf::mesh::util::ReadIndices::U8(it) => it.map(|x| x as u32).collect(),
                        gltf::mesh::util::ReadIndices::U16(it) => it.map(|x| x as u32).collect(),
                        gltf::mesh::util::ReadIndices::U32(it) => it.collect(),
                    })
                    .unwrap_or_else(|| (0..vertices.len() as u32).collect());

                let aabb = Aabb::from_vertices(&vertices);

                let (s, r, t) = world_mat.to_scale_rotation_translation();
                let transform = Transform3d {
                    position: t,
                    rotation: r,
                    scale: s,
                };

                let world_aabb = aabb.transform(&transform);
                if *first {
                    *model_aabb = world_aabb;
                    *first = false;
                } else {
                    *model_aabb = model_aabb.union(&world_aabb);
                }

                raw_meshes.push(RawMeshData {
                    name: mesh.name().unwrap_or("").to_string(),
                    vertices,
                    indices,
                    material_index: Some(
                        primitive
                            .material()
                            .index()
                            .unwrap_or(default_material_index),
                    ),
                    aabb,
                    local_transform: transform,
                    skin_index,
                });
            }
        }

        for child in node.children() {
            Self::process_node(
                &child,
                buffers,
                images,
                raw_meshes,
                model_aabb,
                first,
                world_mat,
                default_material_index,
                skins,
                gltf_to_node,
            );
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
            let color_texture = m.color_texture.map(|raw_tex| {
                Texture::from_raw(
                    &render_server.device,
                    &render_server.queue,
                    global_texture_cache,
                    raw_tex,
                )
            });
            let normal_texture = m.normal_texture.map(|raw_tex| {
                Texture::from_raw(
                    &render_server.device,
                    &render_server.queue,
                    global_texture_cache,
                    raw_tex,
                )
            });
            let metallic_roughness_texture = m.metallic_roughness_texture.map(|raw_tex| {
                Texture::from_raw(
                    &render_server.device,
                    &render_server.queue,
                    global_texture_cache,
                    raw_tex,
                )
            });
            let occlusion_texture = m.occlusion_texture.map(|raw_tex| {
                Texture::from_raw(
                    &render_server.device,
                    &render_server.queue,
                    global_texture_cache,
                    raw_tex,
                )
            });
            let emissive_texture = m.emissive_texture.map(|raw_tex| {
                Texture::from_raw(
                    &render_server.device,
                    &render_server.queue,
                    global_texture_cache,
                    raw_tex,
                )
            });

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
