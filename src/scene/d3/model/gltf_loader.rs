use super::{AlphaMode, Model, RawMaterialData, RawMeshData, RawModelData};
use crate::animation::{
    SkeletalAnimationClip, Skeleton, SkeletonNode, SkinData,
};
use crate::math::aabb::Aabb;
use crate::math::transform::Transform3d;
use crate::render::vertex::Vertex3d;
use crate::render::RawTextureData;
use anyhow::Result;
use glam::{Mat4, Quat, Vec3};
use std::path::Path;

impl Model {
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

    pub(super) fn parse_gltf<P: AsRef<Path>>(path: P) -> Result<RawModelData> {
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
}
