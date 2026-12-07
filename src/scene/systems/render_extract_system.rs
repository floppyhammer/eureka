use crate::render::render_world::Extracted;
use crate::scene::components::*;
use crate::scene::{ActiveCamera, Camera3dComponent, PointLightComponent};
use glam::Vec3;
use hecs::World;

pub(crate) fn extract_render_objects(ecs: &mut World) -> Extracted {
    let mut extracted = Extracted::default();

    // 提取渲染设置 (从活跃 3D 摄像机组件获取 render_config)
    for (camera, _) in ecs.query::<(&Camera3dComponent, &ActiveCamera)>().iter() {
        extracted.render_config = camera.render_config.clone();
        // 暂时只取第一个摄像机的设置
        break;
    }

    // 1. 提取摄像机
    extract_cameras(ecs, &mut extracted);

    // 提取天空盒
    for sky in ecs.query::<&crate::scene::d3::SkyComponent>().iter() {
        if let Some(texture) = sky.texture {
            extracted.sky = Some(crate::render::sky::ExtractedSky { texture });
        }
    }

    // 2. 提取点光源
    for (light, global) in ecs
        .query::<(&PointLightComponent, &GlobalTransform)>()
        .iter()
    {
        let position = global.0.transform_point3(Vec3::ZERO);
        extracted
            .lights
            .point_lights
            .push(crate::render::light::PointLightUniform {
                position: position.into(),
                strength: light.strength,
                color: light.color.to_vec3().into(),
                radius: light.radius,
                shadow_near: light.shadow_near,
                shadow_far: light.shadow_far,
                _pad: [0.0; 2],
            });
    }

    // 提取方向光
    for (light, global) in ecs
        .query::<(
            &crate::scene::d3::DirectionalLightComponent,
            &GlobalTransform,
        )>()
        .iter()
    {
        let (_, rotation, _) = global.0.to_scale_rotation_translation();
        let direction = rotation * Vec3::NEG_Z;

        extracted.lights.directional_light = Some(crate::render::light::DirectionalLightUniform {
            direction: direction.to_array(),
            strength: light.strength,
            color: light.color.to_vec3().into(),
            shadow_distance: light.shadow_distance,
        });
    }

    // 提取 2D Sprite
    for (sprite, global, size) in ecs
        .query::<(
            &crate::scene::d2::sprite2d::SpriteComponent,
            &GlobalTransform,
            &Size,
        )>()
        .iter()
    {
        if let Some(texture_id) = sprite.texture {
            use crate::math::transform::Transform2d;
            use crate::render::sprite::ExtractedSprite2d;

            let (scale, rotation, translation) = global.0.to_scale_rotation_translation();
            let rotation_z = rotation.to_euler(glam::EulerRot::XYZ).2;

            extracted.sprites.push(ExtractedSprite2d {
                transform: Transform2d {
                    position: translation.truncate(),
                    rotation: rotation_z,
                    scale: scale.truncate(),
                },
                color: sprite.color,
                rect: sprite.region,
                size: size.0,
                texture_id,
                centered: sprite.centered,
                flip_x: sprite.flip_x,
                flip_y: sprite.flip_y,
                mode: 0,
            });
        }
    }

    // 提取 Label
    for (label, global_transform_component) in ecs
        .query::<(&crate::scene::d2::label::LabelComponent, &GlobalTransform)>()
        .iter()
    {
        if let Some(atlas) = &label.atlas {
            if let Some(texture_id) = atlas.texture {
                use crate::math::transform::Transform2d;
                use crate::render::sprite::ExtractedSprite2d;
                use crate::scene::d2::label::TextMode;
                use glam::Vec2;

                let mode = match label.mode {
                    TextMode::Raster => 1,
                    TextMode::Msdf => 2,
                };

                let (scale, rotation, translation) =
                    global_transform_component.0.to_scale_rotation_translation();
                let rotation_z = rotation.to_euler(glam::EulerRot::XYZ).2;
                let label_transform = Transform2d {
                    position: translation.truncate(),
                    rotation: rotation_z,
                    scale: scale.truncate(),
                };

                for instance in &atlas.instances {
                    // instance.position 是相对于 label 左上角的偏移
                    // 我们需要将这个偏移应用 label 的全局变换
                    // 注意：这里简化处理，假设 instance.size 已经考虑了字体基础大小
                    let local_pos = Vec2::new(instance.position.x, instance.position.y - instance.size.y);

                    // 将本地坐标转换到全局坐标
                    // 1. 缩放本地位置 2. 旋转本地位置 (暂略) 3. 加上 label 的全局位置
                    let scaled_local_pos = local_pos * label_transform.scale;

                    // TODO: 完整的 Transform2d::transform_point 逻辑，目前先处理缩放和位移
                    let final_pos = label_transform.position + scaled_local_pos;

                    extracted.sprites.push(ExtractedSprite2d {
                        transform: Transform2d {
                            position: final_pos,
                            rotation: label_transform.rotation,
                            scale: label_transform.scale,
                        },
                        color: instance.color.into(),
                        rect: instance.region,
                        size: instance.size,
                        texture_id,
                        centered: false,
                        flip_x: false,
                        flip_y: false,
                        mode,
                    });
                }
            }
        }
    }

    // 3. 提取 3D 模型
    for (entity, model, global) in ecs
        .query_mut::<(hecs::Entity, &mut crate::scene::d3::Model, &GlobalTransform)>()
    {
        use crate::math::transform::Transform3d;
        use crate::render::ExtractedMesh;

        extracted.pick_entity_bits.push(entity.to_bits().get());
        let pick_id = extracted.pick_entity_bits.len() as u32;

        let (scale, rotation, translation) = global.0.to_scale_rotation_translation();
        let global_transform = Transform3d {
            position: translation,
            rotation,
            scale,
        };

        let mut skin_offsets: Vec<u32> = Vec::new();
        let mut prev_skin_offsets: Vec<u32> = Vec::new();
        if let Some(ref mut skeleton) = model.skeleton {
            let has_prev = skeleton.prev_skin_matrices.len() == skeleton.skin_matrices.len();
            for (s_idx, skin_mats) in skeleton.skin_matrices.iter().enumerate() {
                let offset = extracted.skin_matrices.len() as u32;
                skin_offsets.push(offset);
                for m in skin_mats {
                    extracted.skin_matrices.push(m.to_cols_array_2d());
                }

            if has_prev && skeleton.prev_skin_matrices[s_idx] != *skin_mats {
                let prev_offset = extracted.skin_matrices.len() as u32;
                prev_skin_offsets.push(prev_offset);
                for m in &skeleton.prev_skin_matrices[s_idx] {
                    extracted.skin_matrices.push(m.to_cols_array_2d());
                }
            } else {
                prev_skin_offsets.push(offset);
            }
        }
    }

    let has_prev_models = model.prev_mesh_models.len() == model.meshes.len();

    for i in 0..model.meshes.len() {
        let local_mesh_transform = model.mesh_transforms[i];
        let combined = global_transform.combine(&local_mesh_transform);
        let cur_model = combined.matrix().to_cols_array_2d();
        let prev_model = if has_prev_models {
            model.prev_mesh_models[i]
        } else {
            cur_model
        };

        let skin_idx = model.mesh_skins.get(i).and_then(|s| *s);
        let skin_offset = skin_idx
            .and_then(|s_idx| skin_offsets.get(s_idx).copied())
            .unwrap_or(u32::MAX);
        let prev_skin_offset = skin_idx
            .and_then(|s_idx| prev_skin_offsets.get(s_idx).copied())
            .unwrap_or(u32::MAX);

        extracted.meshes.push(ExtractedMesh {
            transform: combined,
            prev_model,
            mesh_id: model.meshes[i],
            material_id: model.materials[i],
            skin_offset,
            prev_skin_offset,
            pick_id,
        });
    }
}

    extracted
}

/// Commit the current frame's camera, model, and skeleton transforms as the
/// previous-frame history for velocity buffer computation.
/// Should only be called once the extracted frame is actually accepted by the render thread.
pub(crate) fn commit_render_history(ecs: &mut World) {
    for (camera, global, _) in
        ecs.query_mut::<(&mut Camera3dComponent, &GlobalTransform, &ActiveCamera)>()
    {
        camera.update_after_extract(&global.0);
    }

    for (model, global) in ecs.query_mut::<(&mut crate::scene::d3::Model, &GlobalTransform)>() {
        use crate::math::transform::Transform3d;

        if let Some(ref mut skeleton) = model.skeleton {
            skeleton.prev_skin_matrices = skeleton.skin_matrices.clone();
        }

        let (scale, rotation, translation) = global.0.to_scale_rotation_translation();
        let global_transform = Transform3d {
            position: translation,
            rotation,
            scale,
        };

        let mut cur_mesh_models = Vec::with_capacity(model.meshes.len());
        for i in 0..model.meshes.len() {
            let combined = global_transform.combine(&model.mesh_transforms[i]);
            cur_mesh_models.push(combined.matrix().to_cols_array_2d());
        }
        model.prev_mesh_models = cur_mesh_models;
    }
}

fn extract_cameras(ecs: &mut World, extracted: &mut Extracted) {
    use crate::render::camera::CameraType;

    // 提取 3D 摄像机
    for (camera, global, _) in
        ecs.query_mut::<(&Camera3dComponent, &GlobalTransform, &ActiveCamera)>()
    {
        let uniform = camera.build_uniform(&global.0);
        extracted.cameras.add(CameraType::D3, uniform);
    }

    // 提取 2D 摄像机
    for (camera, global, _) in ecs.query_mut::<(
        &mut crate::scene::d2::Camera2dComponent,
        &GlobalTransform,
        &ActiveCamera,
    )>() {
        let uniform = camera.build_uniform(&global.0);
        extracted.cameras.add(CameraType::D2, uniform);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Skeleton, SkeletonNode, SkinData};
    use crate::math::transform::Transform3d;
    use crate::render::MeshId;
    use crate::scene::d3::Model;
    use glam::{Mat4, Quat, Vec3};
    use std::collections::HashMap;

    #[test]
    fn test_extract_prev_model_and_skin_matrices() {
        let mut ecs = World::new();

        let mut gltf_to_node = HashMap::new();
        gltf_to_node.insert(0, 0);
        let skeleton = Skeleton::new(
            vec![SkeletonNode {
                name: "Root".to_string(),
                gltf_node_index: 0,
                parent: None,
                default_translation: Vec3::ZERO,
                default_rotation: Quat::IDENTITY,
                default_scale: Vec3::ONE,
            }],
            vec![SkinData {
                joints: vec![0],
                inverse_bind_matrices: vec![Mat4::IDENTITY],
                mesh_node: None,
            }],
            gltf_to_node,
        );

        let mut model = Model::empty();
        model.meshes.push(MeshId(uuid::Uuid::new_v4()));
        model.materials.push(None);
        model.mesh_transforms.push(Transform3d::default());
        model.mesh_skins.push(Some(0));
        model.skeleton = Some(skeleton);

        let entity = ecs.spawn((
            model,
            GlobalTransform(Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0))),
        ));

        // Frame 0: prev_model == cur_model, prev_skin_offset == skin_offset
        let frame0 = extract_render_objects(&mut ecs);
        commit_render_history(&mut ecs);
        assert_eq!(frame0.meshes.len(), 1);
        let m0 = frame0.meshes[0];
        assert_eq!(m0.prev_model, m0.transform.matrix().to_cols_array_2d());
        assert_eq!(m0.skin_offset, 0);
        assert_eq!(m0.prev_skin_offset, 0);
        assert_eq!(frame0.skin_matrices.len(), 1);

        // Mutate transform and skeleton skin_matrices for Frame 1
        let frame0_model_mat = m0.transform.matrix().to_cols_array_2d();
        let moved_skin = Mat4::from_translation(Vec3::new(0.5, 0.0, 0.0));
        {
            let mut global = ecs.get::<&mut GlobalTransform>(entity).unwrap();
            global.0 = Mat4::from_translation(Vec3::new(4.0, 5.0, 6.0));
            let mut model = ecs.get::<&mut Model>(entity).unwrap();
            model.skeleton.as_mut().unwrap().skin_matrices[0][0] = moved_skin;
        }

        // Frame 1: prev_model == frame0's model, cur transform == frame1's model,
        // and skin_matrices contains both current and previous pose.
        let frame1 = extract_render_objects(&mut ecs);
        assert_eq!(frame1.meshes.len(), 1);
        let m1 = frame1.meshes[0];
        assert_eq!(m1.prev_model, frame0_model_mat);
        assert_eq!(
            m1.transform.matrix().to_cols_array_2d(),
            Mat4::from_translation(Vec3::new(4.0, 5.0, 6.0)).to_cols_array_2d()
        );
        assert_ne!(m1.skin_offset, m1.prev_skin_offset);
        assert_eq!(frame1.skin_matrices.len(), 2);
        assert_eq!(
            frame1.skin_matrices[m1.skin_offset as usize],
            moved_skin.to_cols_array_2d()
        );
        assert_eq!(
            frame1.skin_matrices[m1.prev_skin_offset as usize],
            Mat4::IDENTITY.to_cols_array_2d()
        );
    }
}
