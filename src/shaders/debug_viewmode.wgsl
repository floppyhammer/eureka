// Debug Viewmode shader: visualizes intermediate render buffers
// Viewmode enum: 0=Default(pass-through), 1=Normals, 2=Depth, 3=Velocity, 4=Roughness, 5=EntityId

#import eureka::camera::Camera

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) tex_coords: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(in_vertex_index & 1u) * 4 - 1);
    let y = f32(i32(in_vertex_index & 2u) * 2 - 1);
    out.clip_position = vec4<f32>(x, y, 0.0, 1.0);
    out.tex_coords = vec2<f32>((x + 1.0) * 0.5, 1.0 - (y + 1.0) * 0.5);
    return out;
}

// Uniform buffer: viewmode type (u32) + padding to 16 bytes
struct DebugUniforms {
    viewmode: u32,
    _padding: vec3<u32>,
};

@group(0) @binding(0)
var<uniform> debug_uniforms: DebugUniforms;
@group(0) @binding(1)
var<uniform> camera: Camera;

// Input textures
@group(0) @binding(2)
var t_main_color: texture_2d<f32>;
@group(0) @binding(3)
var t_main_depth: texture_depth_2d;
@group(0) @binding(4)
var t_prepass_normal: texture_2d<f32>;
@group(0) @binding(5)
var t_prepass_velocity: texture_2d<f32>;

@group(0) @binding(6)
var s_linear: sampler;
@group(0) @binding(7)
var t_prepass_entity_id: texture_2d<u32>;

fn uv_to_texel_coord(uv: vec2<f32>, dims: vec2<u32>) -> vec2<i32> {
    let coord = vec2<i32>(i32(uv.x * f32(dims.x)), i32(uv.y * f32(dims.y)));
    return vec2<i32>(
        clamp(coord.x, 0, i32(dims.x) - 1),
        clamp(coord.y, 0, i32(dims.y) - 1),
    );
}

fn sample_depth(uv: vec2<f32>) -> f32 {
    let dims = textureDimensions(t_main_depth);
    return textureLoad(t_main_depth, uv_to_texel_coord(uv, dims), 0);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let mode = debug_uniforms.viewmode;
    let uv = in.tex_coords;

    // Mode 0: Default - pass through main_color
    if (mode == 0u) {
        return textureSample(t_main_color, s_linear, uv);
    }

    // Mode 1: Normals - visualize view-space normals as RGB
    if (mode == 1u) {
        // prepass_normal.rgb already stores view_normal * 0.5 + 0.5 in [0, 1]
        let normal_color = textureSample(t_prepass_normal, s_linear, uv).rgb;
        return vec4<f32>(normal_color, 1.0);
    }

    // Mode 2: Depth - visualize depth buffer
    if (mode == 2u) {
        let depth = sample_depth(uv);
        // Reverse-Z: already in [0, 1] range with 1=near (white), 0=far (black)
        return vec4<f32>(depth, depth, depth, 1.0);
    }

    // Mode 3: Velocity - visualize motion vectors
    if (mode == 3u) {
        let depth = sample_depth(uv);
        if (depth <= 0.0) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }

        let velocity = textureSample(t_prepass_velocity, s_linear, uv).rg;
        let velLength = length(velocity);
        // Smoothly map small motion vectors (e.g. 0.0001..0.01) into [0, 1]
        let intensity = 1.0 - exp(-velLength * 500.0);
        let dir = select(vec2<f32>(0.0), velocity / max(velLength, 0.00001), velLength > 0.00001);
        let color = dir * 0.5 + 0.5;
        // Neutral gray base for stationary geometry so it stays distinguishable from background
        let finalColor = mix(vec3<f32>(0.12), vec3<f32>(color, 0.0), intensity);
        return vec4<f32>(finalColor.x, finalColor.y, finalColor.z, 1.0);
    }

    // Mode 4: Roughness - visualize prepass roughness (A channel) as grayscale
    if (mode == 4u) {
        let roughness = textureSample(t_prepass_normal, s_linear, uv).a;
        return vec4<f32>(roughness, roughness, roughness, 1.0);
    }

    // Mode 5: EntityId - visualize prepass pick/entity ID with deterministic hash color
    if (mode == 5u) {
        let dims = textureDimensions(t_prepass_entity_id);
        let entity_id = textureLoad(t_prepass_entity_id, uv_to_texel_coord(uv, dims), 0).r;
        if (entity_id == 0u) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
        var h = entity_id * 747796405u + 2891336453u;
        h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
        h = (h >> 22u) ^ h;
        let r = f32((h >> 0u) & 0xFFu) / 255.0;
        let g = f32((h >> 8u) & 0xFFu) / 255.0;
        let b = f32((h >> 16u) & 0xFFu) / 255.0;
        return vec4<f32>(r, g, b, 1.0);
    }

    // Fallback
    return textureSample(t_main_color, s_linear, uv);
}
