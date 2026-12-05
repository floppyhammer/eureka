#import eureka::camera::Camera

@group(0) @binding(0)
var<uniform> light_camera: Camera;

@group(1) @binding(0)
var<storage, read> skin_matrices: array<mat4x4<f32>>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) tex_coords: vec2<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) bitangent: vec3<f32>,
    @location(14) joint_indices: vec4<u32>,
    @location(15) joint_weights: vec4<f32>,
}

struct InstanceInput {
    // Model matrix.
    @location(5) model_matrix_0: vec4<f32>,
    @location(6) model_matrix_1: vec4<f32>,
    @location(7) model_matrix_2: vec4<f32>,
    @location(8) model_matrix_3: vec4<f32>,

    // Normal matrix (Aligned to 16 bytes per row)
    @location(9) normal_matrix_0: vec4<f32>,
    @location(10) normal_matrix_1: vec4<f32>,
    @location(11) normal_matrix_2: vec4<f32>,

    @location(12) material_idx: u32,
    @location(13) skin_data: vec3<u32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
}

@vertex
fn vs_main(model: VertexInput, instance: InstanceInput) -> VertexOutput {
    let model_matrix = mat4x4<f32>(
        instance.model_matrix_0,
        instance.model_matrix_1,
        instance.model_matrix_2,
        instance.model_matrix_3);

    var local_pos = vec4<f32>(model.position, 1.0);
    let skin_offset = instance.skin_data.x;
    let total_weight = model.joint_weights.x + model.joint_weights.y + model.joint_weights.z + model.joint_weights.w;
    if (skin_offset != 0xFFFFFFFFu && total_weight > 0.0001) {
        let skin_mat =
            skin_matrices[skin_offset + model.joint_indices.x] * model.joint_weights.x +
            skin_matrices[skin_offset + model.joint_indices.y] * model.joint_weights.y +
            skin_matrices[skin_offset + model.joint_indices.z] * model.joint_weights.z +
            skin_matrices[skin_offset + model.joint_indices.w] * model.joint_weights.w;
        local_pos = skin_mat * local_pos;
    }

    let world_position = model_matrix * local_pos;

    var out: VertexOutput;
    out.clip_position = light_camera.view_proj * world_position;

    return out;
}
