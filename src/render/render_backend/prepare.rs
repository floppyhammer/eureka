use super::{PreparedFrame, RenderBackend, TransparentBatch};
use crate::render::material::{MaterialId, MaterialStandard, MaterialUniform};
use crate::render::sky::prepare_sky;
use crate::render::sprite::ExtractedSprite2d;
use crate::render::{
    ExtractedMesh, Instance, InstanceRaw, MeshCache, MeshId, MeshMetadata, RenderContext,
    TextureId,
};
use crate::render::render_world::Extracted;
use std::collections::HashMap;

impl RenderBackend {
    pub(super) fn prepare(
        &mut self,
        render_server: &RenderContext,
        extracted: &mut Extracted,
    ) -> PreparedFrame {
        self.shared.setup_layouts(render_server);

        // 3. Prepare Bindless Materials (Includes all 2D textures)
        let (texture_index_map, material_index_map, material_uniforms, bindless_texture_ids) =
            self.prepare_materials(&extracted.sprites);

        // Separate opaque and transparent meshes
        let mut opaque_meshes = Vec::new();
        let mut transparent_meshes = Vec::new();

        {
            let material_cache = self.shared.imported_material_cache.read().unwrap();
            for mesh in &extracted.meshes {
                let is_transparent = if let Some(material_id) = mesh.material_id {
                    material_cache
                        .get(&material_id)
                        .map_or(false, |m| m.transparent)
                } else {
                    false
                };

                if is_transparent {
                    transparent_meshes.push(*mesh);
                } else {
                    opaque_meshes.push(*mesh);
                }
            }
        }

        let mesh_cache = self.shared.imported_mesh_cache.read().unwrap();

        // 1. Prepare Opaque Instances (GPU Culling Path)
        let (
            all_instances,
            prev_models,
            draw_counts,
            mesh_metadatas,
            indirect_commands,
            instance_buffer_size,
            indirect_buffer_size,
        ) = if !opaque_meshes.is_empty() {
            self.prepare_instances(&opaque_meshes, &mesh_cache, &material_index_map)
        } else {
            (
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                0,
                0,
            )
        };

        // 2. Prepare Transparent Instances (CPU Sorted Path + Simple Frustum Culling)
        let mut sorted_transparent_instances = Vec::new();
        let mut transparent_draw_batches: Vec<TransparentBatch> = Vec::new();

        if !transparent_meshes.is_empty() {
            // A. 获取主相机视角和视锥体
            let (view_pos, frustum) = extracted
                .cameras
                .uniforms
                .iter()
                .enumerate()
                .find(|(i, _)| extracted.cameras.types[*i] == crate::render::camera::CameraType::D3)
                .map(|(_, u)| {
                    let pos = glam::Vec3::from_slice(&u.view_position[0..3]);
                    let vp = glam::Mat4::from_cols_array_2d(&u.view_proj);
                    (pos, crate::math::frustum::Frustum::from_view_proj(vp))
                })
                .unwrap_or((
                    glam::Vec3::ZERO,
                    crate::math::frustum::Frustum::from_view_proj(glam::Mat4::IDENTITY),
                ));

            // B. 直接线性过滤可见物体 (不需要 BVH)
            let mut visible_transparent: Vec<_> = transparent_meshes
                .iter()
                .filter(|mesh| {
                    if let Some(m) = mesh_cache.get(mesh.mesh_id) {
                        frustum.intersects_aabb(&m.aabb.transform(&mesh.transform))
                    } else {
                        false
                    }
                })
                .cloned()
                .collect();

            // C. 按从远到近排序
            visible_transparent.sort_by(|a, b| {
                let dist_a = a.transform.position.distance_squared(view_pos);
                let dist_b = b.transform.position.distance_squared(view_pos);
                dist_b
                    .partial_cmp(&dist_a)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });

            // D. 生成实例数据
            for mesh in visible_transparent {
                let material_idx = mesh
                    .material_id
                    .and_then(|id| material_index_map.get(&id))
                    .cloned()
                    .unwrap_or(0);
                let instance = crate::render::mesh::Instance {
                    position: mesh.transform.position,
                    scale: mesh.transform.scale,
                    rotation: mesh.transform.rotation,
                    material_idx,
                    skin_offset: mesh.skin_offset,
                    prev_skin_offset: mesh.prev_skin_offset,
                    prev_model_idx: 0,
                    pick_id: mesh.pick_id,
                }
                .to_raw();

                let current_idx = sorted_transparent_instances.len() as u32;
                sorted_transparent_instances.push(instance);

                if let Some(last) = transparent_draw_batches.last_mut() {
                    if last.mesh_id == mesh.mesh_id {
                        last.instance_range.end += 1;
                        continue;
                    }
                }

                transparent_draw_batches.push(TransparentBatch {
                    mesh_id: mesh.mesh_id,
                    instance_range: current_idx..current_idx + 1,
                });
            }
        }

        drop(mesh_cache);

        // 准备天空盒的永驻资源
        if let Some(sky) = &extracted.sky {
            prepare_sky(
                &mut self.shared.sky_imported_resources,
                render_server,
                &sky.texture,
            );
        }

        PreparedFrame {
            extracted: extracted.clone(),
            texture_index_map,
            material_uniforms,
            bindless_texture_ids,
            all_instances,
            prev_models,
            draw_counts,
            mesh_metadatas,
            indirect_commands,
            instance_buffer_size,
            indirect_buffer_size,
            sorted_transparent_instances,
            transparent_draw_batches,
        }
    }

    pub fn prepare_materials(
        &mut self,
        extracted_sprites_2d: &Vec<ExtractedSprite2d>,
    ) -> (
        HashMap<TextureId, u32>,
        HashMap<MaterialId, u32>,
        Vec<MaterialUniform>,
        Vec<TextureId>,
    ) {
        let imported_texture_cache = self.shared.imported_texture_cache.read().unwrap();
        let imported_material_cache = self.shared.imported_material_cache.read().unwrap();

        // 关键：我们不再每一帧都重建 Map。
        // 我们只在必要时清空并重建，或者采用增量方式。
        // 为了目前最稳妥的修复闪烁，我们先清空但确保 3D 材质的顺序是绝对固定的。
        let mut texture_index_map: HashMap<TextureId, u32> = HashMap::new();

        let mut bindless_texture_ids = Vec::new();

        // 1. 搜集材质纹理 (这部分顺序通过 sorted_materials 保证绝对固定)
        let mut sorted_materials: Vec<_> = imported_material_cache.storage.iter().collect();

        sorted_materials.sort_by(|(id1, _), (id2, _)| id1.0.cmp(&id2.0));

        for (_, material) in &sorted_materials {
            for id in [
                material.color_texture,
                material.normal_texture,
                material.metallic_roughness_texture,
                material.occlusion_texture,
                material.emissive_texture,
            ]
            .into_iter()
            .flatten()
            {
                if !texture_index_map.contains_key(&id) {
                    if let Some(_texture) = imported_texture_cache.get(id) {
                        texture_index_map.insert(id, bindless_texture_ids.len() as u32);
                        bindless_texture_ids.push(id);
                    }
                }
            }
        }

        // 2. 搜集 2D UI 纹理 (放在 3D 材质之后)
        // 这里的顺序也需要通过 ID 排序来保证固定
        let mut sprite_texture_ids: Vec<_> =
            extracted_sprites_2d.iter().map(|s| s.texture_id).collect();
        sprite_texture_ids.sort();
        sprite_texture_ids.dedup();

        for id in sprite_texture_ids {
            if !texture_index_map.contains_key(&id) {
                if let Some(_texture) = imported_texture_cache.get(id) {
                    texture_index_map.insert(id, bindless_texture_ids.len() as u32);
                    bindless_texture_ids.push(id);
                }
            }
        }

        let mut material_index_map: HashMap<MaterialId, u32> = HashMap::new();

        // 准备材质 uniforms
        let mut material_uniforms = Vec::new();

        for (id, material) in &sorted_materials {
            material_index_map.insert(**id, material_uniforms.len() as u32);
            material_uniforms.push(material.to_uniform(&texture_index_map));
        }

        // 没有材质，推入一个 dummy 材质
        if material_uniforms.is_empty() {
            material_uniforms.push(MaterialStandard::new("dummy").to_uniform(&HashMap::new()));
        }

        (
            texture_index_map,
            material_index_map,
            material_uniforms,
            bindless_texture_ids,
        )
    }

    /// 在 CPU 端把一帧中需要绘制的不透明网格整理成 GPU 绘制所需的数据：
    /// 将同一个网格的多个实例放在一起，生成实例缓冲数据、网格元数据和间接绘制命令。
    pub(crate) fn prepare_instances(
        &self,
        extracted_meshes: &Vec<ExtractedMesh>,
        mesh_cache: &MeshCache,
        material_index_map: &HashMap<MaterialId, u32>,
    ) -> (
        Vec<InstanceRaw>,
        Vec<[[f32; 4]; 4]>,
        Vec<u32>,
        Vec<MeshMetadata>,
        Vec<wgpu::util::DrawIndexedIndirectArgs>,
        usize,
        usize,
    ) {
        // 把同一网格的实例放到一起
        let mut grouped_instances: HashMap<MeshId, Vec<InstanceRaw>> = HashMap::new();
        let mut prev_models: Vec<[[f32; 4]; 4]> = Vec::with_capacity(extracted_meshes.len());

        for mesh in extracted_meshes {
            let material_idx = mesh
                .material_id
                .and_then(|id| material_index_map.get(&id))
                .cloned()
                .unwrap_or(0);

            let prev_model_idx = prev_models.len() as u32;
            prev_models.push(mesh.prev_model);

            grouped_instances.entry(mesh.mesh_id).or_default().push(
                Instance {
                    position: mesh.transform.position,
                    scale: mesh.transform.scale,
                    rotation: mesh.transform.rotation,
                    material_idx,
                    skin_offset: mesh.skin_offset,
                    prev_skin_offset: mesh.prev_skin_offset,
                    prev_model_idx,
                    pick_id: mesh.pick_id,
                }
                .to_raw(),
            );
        }

        let mut all_instances = Vec::new();
        let mut mesh_metadatas = Vec::new();
        let mut indirect_commands = Vec::new();

        // 给所有网格的实例安排在同一个连续的实例数组/缓冲区中时，记录每个网格实例段的起始位置。
        let mut current_base_instance = 0u32;

        let mut sorted_meshes: Vec<_> = grouped_instances.keys().cloned().collect();

        // 由于原始分组容器是 HashMap，这一步让后续数组的排列顺序不依赖哈希表的迭代顺序。
        sorted_meshes.sort_by_key(|id| id.0);

        for mesh_id in sorted_meshes {
            let Some(mesh) = mesh_cache.get(mesh_id) else {
                log::warn!("Skipping missing mesh: {:?}", mesh_id);
                continue;
            };

            // 同一网格的所有实例
            let instances = &grouped_instances[&mesh_id];

            mesh_metadatas.push(MeshMetadata {
                aabb_min: mesh.aabb.min.extend(0.0).to_array(),
                aabb_max: mesh.aabb.max.extend(0.0).to_array(),
                base_instance: current_base_instance,
                instance_count: instances.len() as u32,
                _pad0: 0,
                _pad1: 0,
                cone_axis_cutoff: [0.0, 0.0, 0.0, -1.0],
            });

            // 这里的 instance_count 表示经过 GPU 剔除后可见的实例数，而不是网格原本拥有的实例总数；
            // 在 CPU 准备阶段还不知道哪些实例最终可见，所以先设为 0。
            indirect_commands.push(wgpu::util::DrawIndexedIndirectArgs {
                index_count: mesh.index_count,
                instance_count: 0,
                first_index: mesh.index_offset,
                base_vertex: mesh.vertex_offset as i32,
                first_instance: current_base_instance,
            });

            all_instances.extend_from_slice(instances);
            current_base_instance += instances.len() as u32;
        }

        let instance_buffer_size = all_instances.len() * size_of::<InstanceRaw>();
        let indirect_buffer_size =
            indirect_commands.len() * size_of::<wgpu::util::DrawIndexedIndirectArgs>();
        let draw_counts = vec![indirect_commands.len() as u32];

        (
            all_instances,
            prev_models,
            draw_counts,
            mesh_metadatas,
            indirect_commands,
            instance_buffer_size,
            indirect_buffer_size,
        )
    }
}
