use crate::core::singleton::Singletons;
use crate::scene::components::*;
use crate::scene::{Camera2dComponent, Camera3dComponent};
use glam::UVec2;
use hecs::World;

pub fn update_cameras(ecs: &mut World, singletons: &Singletons) {
    let width = singletons.render_context.surface_config.width as f32;
    let height = singletons.render_context.surface_config.height as f32;

    if width <= 0.0 || height <= 0.0 {
        return;
    }

    // 同步 2D 摄像机投影
    for (_id, camera) in ecs.query_mut::<(hecs::Entity, &mut Camera2dComponent)>() {
        camera.viewport_size = UVec2::new(width as u32, height as u32);
    }

    // 同步 3D 摄像机视口
    for (_id, camera, _global) in
        ecs.query_mut::<(hecs::Entity, &mut Camera3dComponent, &GlobalTransform)>()
    {
        camera.viewport_size = UVec2::new(width as u32, height as u32);
        camera.frame_count = camera.frame_count.wrapping_add(1);
    }
}

/// 根据 `Camera3dController` 状态更新 3D 摄像机的位置与朝向。
pub fn update_camera_controllers(ecs: &mut World, dt: f32) {
    for (transform, controller) in ecs.query_mut::<(
        &mut CTransform3d,
        &mut crate::scene::d3::camera3d::Camera3dController,
    )>() {
        transform.0.rotation =
            glam::Quat::from_euler(glam::EulerRot::ZYX, 0.0, controller.yaw, controller.pitch);

        let forward = transform.0.rotation * glam::Vec3::NEG_Z;
        let right = transform.0.rotation * glam::Vec3::X;

        transform.0.position += forward
            * (controller.amount_forward - controller.amount_backward)
            * controller.speed
            * dt;
        transform.0.position +=
            right * (controller.amount_right - controller.amount_left) * controller.speed * dt;
        transform.0.position.y +=
            (controller.amount_up - controller.amount_down) * controller.speed * dt;
    }
}
