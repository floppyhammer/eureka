use super::{AlphaMode, Model, RawMaterialData, RawMeshData, RawModelData};
use crate::math::aabb::Aabb;
use crate::math::transform::Transform3d;
use crate::render::vertex::Vertex3d;
use crate::render::Texture;
use anyhow::{Context, Result};
use glam::{Vec2, Vec3};
use std::path::Path;
use tobj::LoadOptions;

impl Model {
    pub(super) fn parse_obj<P: AsRef<Path>>(path: P) -> Result<RawModelData> {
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
}
