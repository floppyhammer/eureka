use crate::render::camera::CameraUniform;
use crate::render::light::{CascadeUniform, MAX_SHADOWED_POINT_LIGHTS, NUM_CASCADES, POINT_SHADOW_FACES};
use crate::render::render_graph::{standard_resources, FrameContext};
use glam::{Mat4, Vec3};

fn shadow_camera_uniform(
    position: Vec3,
    view: Mat4,
    proj: Mat4,
    view_proj: Mat4,
) -> CameraUniform {
    CameraUniform {
        view_position: [position.x, position.y, position.z, 1.0],
        view: view.to_cols_array_2d(),
        proj: proj.to_cols_array_2d(),
        view_proj: view_proj.to_cols_array_2d(),
        unjittered_proj: Mat4::IDENTITY.to_cols_array_2d(),
        unjittered_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        inv_proj: Mat4::IDENTITY.to_cols_array_2d(),
        inv_view: Mat4::IDENTITY.to_cols_array_2d(),
        inv_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        inv_unjittered_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        prev_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        jitter: [0.0; 4],
        ssao_enabled: 0,
        volumetric_enabled: 0,
        taa_enabled: 0,
        ssr_enabled: 0,
        ssgi_enabled: 0,
        frame_count: 0,
        _pad: [0; 2],
    }
}

fn write_aligned_camera_uniforms(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    uniforms: &[CameraUniform],
    offset_unit: u32,
) {
    let mut data = vec![0u8; offset_unit as usize * uniforms.len()];
    for (i, uniform) in uniforms.iter().enumerate() {
        let bytes = bytemuck::bytes_of(uniform);
        let offset = i * offset_unit as usize;
        data[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
    queue.write_buffer(buffer, 0, &data);
}

pub(super) fn upload_directional_shadow_uniforms(
    context: &mut FrameContext,
    camera_idx: usize,
    directional_shadow_camera_buffer: &wgpu::Buffer,
    cascade_uniform_buffer: &wgpu::Buffer,
) {
    let Some(directional_light) = &context.extracted.lights.directional_light else {
        return;
    };

    let camera_uniform = context.extracted.cameras.uniforms[camera_idx];
    let light_dir = Vec3::from_array(directional_light.direction).normalize();

    let near = 0.1;
    let far = 100.0;
    let cascade_splits = [near, 10.0, 35.0, far];

    // 必须使用未抖动的主相机 view 和 proj
    let inv_view_proj_mat = Mat4::from_cols_array_2d(&camera_uniform.inv_unjittered_view_proj);
    let inv_unjittered_proj = Mat4::from_cols_array_2d(&camera_uniform.unjittered_proj).inverse();
    let actual_near = -inv_unjittered_proj.project_point3(Vec3::new(0.0, 0.0, 1.0)).z;
    let camera_pos = Vec3::new(
        camera_uniform.view_position[0],
        camera_uniform.view_position[1],
        camera_uniform.view_position[2],
    );

    // Reverse-Z + Infinite Far: z_ndc = 1.0 is the near plane; unprojecting z_ndc = 0.0 would divide by 0.
    let near_ndc_corners = [
        Vec3::new(-1.0, 1.0, 1.0),
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(1.0, -1.0, 1.0),
        Vec3::new(-1.0, -1.0, 1.0),
    ];
    let mut near_world_corners = [Vec3::ZERO; 4];
    for j in 0..4 {
        near_world_corners[j] = inv_view_proj_mat.project_point3(near_ndc_corners[j]);
    }

    let mut shadow_camera_uniforms = Vec::with_capacity(NUM_CASCADES);
    let mut cascade_uniform = CascadeUniform::default();
    cascade_uniform.splits = [cascade_splits[1], cascade_splits[2], cascade_splits[3], 0.0];

    for i in 0..NUM_CASCADES {
        let split_near = cascade_splits[i];
        let split_far = cascade_splits[i + 1];

        let mut world_corners = [Vec3::ZERO; 8];
        for j in 0..4 {
            let ray = near_world_corners[j] - camera_pos;
            world_corners[j] = camera_pos + ray * (split_near / actual_near);
            world_corners[j + 4] = camera_pos + ray * (split_far / actual_near);
        }

        let center = world_corners.iter().copied().sum::<Vec3>() / 8.0;
        let radius = world_corners
            .iter()
            .map(|c| (*c - center).length())
            .fold(0.0f32, f32::max);
        let radius = (radius * 1.1).ceil();

        let mut light_up = Vec3::Y;
        if light_dir.dot(light_up).abs() > 0.99 {
            light_up = Vec3::Z;
        }

        let light_view = Mat4::look_at_rh(center - light_dir * radius * 2.0, center, light_up);
        // Reverse-Z: swap near and far so 0.0 -> 1.0 and radius * 4.0 -> 0.0
        let light_proj = Mat4::orthographic_rh(-radius, radius, -radius, radius, radius * 4.0, 0.0);
        let view_proj = light_proj * light_view;

        shadow_camera_uniforms.push(shadow_camera_uniform(center, light_view, light_proj, view_proj));
        cascade_uniform.view_proj[i] = view_proj.to_cols_array_2d();
    }

    let offset_unit = CameraUniform::get_uniform_offset_unit();
    write_aligned_camera_uniforms(
        &context.render_context.queue,
        directional_shadow_camera_buffer,
        &shadow_camera_uniforms,
        offset_unit,
    );

    context.render_context.queue.write_buffer(
        cascade_uniform_buffer,
        0,
        bytemuck::bytes_of(&cascade_uniform),
    );
}

pub(super) fn upload_point_shadow_uniforms(
    context: &FrameContext,
    point_shadow_camera_buffer: &wgpu::Buffer,
) {
    let mut point_camera_uniforms = vec![CameraUniform::default(); MAX_SHADOWED_POINT_LIGHTS * 6];

    for (i, light) in context.extracted.lights.point_lights.iter().enumerate() {
        if i >= MAX_SHADOWED_POINT_LIGHTS {
            break;
        }
        let light_pos = Vec3::from_array(light.position);
        let point_light_proj = wgpu_perspective(light.shadow_near, light.shadow_far);

        for (face, (target, up)) in POINT_SHADOW_FACES.iter().enumerate() {
            let light_view = Mat4::look_at_rh(light_pos, light_pos + *target, *up);
            let view_proj = point_light_proj * light_view;
            point_camera_uniforms[i * 6 + face] =
                shadow_camera_uniform(light_pos, light_view, point_light_proj, view_proj);
        }
    }

    let offset_unit = CameraUniform::get_uniform_offset_unit();
    write_aligned_camera_uniforms(
        &context.render_context.queue,
        point_shadow_camera_buffer,
        &point_camera_uniforms,
        offset_unit,
    );
}

pub(super) fn upload_shadow_cull_params(
    context: &FrameContext,
    total_instances: u32,
) -> (
    crate::render::render_graph::PooledBuffer,
    crate::render::render_graph::PooledBuffer,
) {
    let shadow_indirect_template_buffer =
        context.buffer(&standard_resources::shadow_indirect_template_buffer());
    context.render_context.queue.write_buffer(
        &shadow_indirect_template_buffer.buffer,
        0,
        bytemuck::cast_slice(&context.prepared.indirect_commands),
    );

    let shadow_cull_params_buffer = context.buffer(&standard_resources::shadow_cull_params_uniform());
    let cull_params = crate::render::render_graph::nodes::geometry::culling::CullParams {
        total_instances,
        screen_width: 0,
        screen_height: 0,
        max_mip_level: 0,
        depth_mode: 1, // Reverse-Z
        use_hiz: 0,
        frustum_only: 1, // Shadow pass: only frustum culling
        _pad1: 0,
    };
    context.render_context.queue.write_buffer(
        &shadow_cull_params_buffer.buffer,
        0,
        bytemuck::cast_slice(&[cull_params]),
    );

    (shadow_indirect_template_buffer, shadow_cull_params_buffer)
}

fn wgpu_perspective(near: f32, _far: f32) -> Mat4 {
    // Reverse-Z + Infinite Far: maps near -> 1.0, inf -> 0.0
    Mat4::perspective_infinite_reverse_rh(90.0f32.to_radians(), 1.0f32, near)
}
