@group(0) @binding(0)
var t_skybox: texture_cube<f32>;
@group(0) @binding(1)
var s_skybox: sampler;
@group(0) @binding(2)
var t_prefilter: texture_storage_2d_array<rgba16float, write>;

struct PrefilterParams {
    roughness: f32,
    env_resolution: f32,
    _pad0: f32,
    _pad1: f32,
}

@group(0) @binding(3)
var<uniform> params: PrefilterParams;

const PI: f32 = 3.14159265359;
const SAMPLE_COUNT: u32 = 1024u;

fn get_sampling_vector(uv: vec2<f32>, face: u32) -> vec3<f32> {
    let st = uv * 2.0 - 1.0;
    var ret: vec3<f32>;
    switch (face) {
        case 0u: { ret = vec3<f32>(1.0, -st.y, -st.x); }   // +X
        case 1u: { ret = vec3<f32>(-1.0, -st.y, st.x); }   // -X
        case 2u: { ret = vec3<f32>(st.x, 1.0, st.y); }     // +Y
        case 3u: { ret = vec3<f32>(st.x, -1.0, -st.y); }   // -Y
        case 4u: { ret = vec3<f32>(st.x, -st.y, 1.0); }    // +Z
        case 5u: { ret = vec3<f32>(-st.x, -st.y, -1.0); }  // -Z
        default: { ret = vec3<f32>(0.0); }
    }
    return normalize(ret);
}

fn radical_inverse_vdc(bits_in: u32) -> f32 {
    var bits = bits_in;
    bits = (bits << 16u) | (bits >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(i: u32, n: u32) -> vec2<f32> {
    return vec2<f32>(f32(i) / f32(n), radical_inverse_vdc(i));
}

fn distribution_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let n_dot_h2 = n_dot_h * n_dot_h;
    let denom = n_dot_h2 * (a2 - 1.0) + 1.0;
    return a2 / (PI * denom * denom);
}

fn importance_sample_ggx(xi: vec2<f32>, n: vec3<f32>, roughness: f32) -> vec3<f32> {
    let a = roughness * roughness;
    let phi = 2.0 * PI * xi.x;
    let cos_theta = sqrt((1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y));
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));

    let h = vec3<f32>(cos(phi) * sin_theta, sin(phi) * sin_theta, cos_theta);

    var up = vec3<f32>(1.0, 0.0, 0.0);
    if (abs(n.z) < 0.999) {
        up = vec3<f32>(0.0, 0.0, 1.0);
    }
    let tangent = normalize(cross(up, n));
    let bitangent = cross(n, tangent);

    return normalize(tangent * h.x + bitangent * h.y + n * h.z);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let output_size = textureDimensions(t_prefilter);
    if (id.x >= output_size.x || id.y >= output_size.y) {
        return;
    }

    let n = get_sampling_vector((vec2<f32>(id.xy) + 0.5) / vec2<f32>(output_size), id.z);

    // Mip 0 (roughness == 0) is a pure mirror reflection; sample directly at level 0.
    if (params.roughness <= 0.0001) {
        let color = textureSampleLevel(t_skybox, s_skybox, n, 0.0).rgb;
        textureStore(t_prefilter, id.xy, i32(id.z), vec4<f32>(color, 1.0));
        return;
    }

    let v = n;
    let sa_texel = 4.0 * PI / (6.0 * params.env_resolution * params.env_resolution);

    var prefiltered_color = vec3<f32>(0.0);
    var total_weight = 0.0;

    for (var i = 0u; i < SAMPLE_COUNT; i++) {
        let xi = hammersley(i, SAMPLE_COUNT);
        let h = importance_sample_ggx(xi, n, params.roughness);
        let l = normalize(2.0 * dot(v, h) * h - v);

        let n_dot_l = max(dot(n, l), 0.0);
        if (n_dot_l > 0.0) {
            let n_dot_h = max(dot(n, h), 0.0);
            let h_dot_v = max(dot(h, v), 0.0);
            let d = distribution_ggx(n_dot_h, params.roughness);
            let pdf = (d * n_dot_h / (4.0 * h_dot_v)) + 0.0001;
            let sa_sample = 1.0 / (f32(SAMPLE_COUNT) * pdf + 0.0001);
            let mip_level = max(0.5 * log2(sa_sample / sa_texel), 0.0);

            prefiltered_color += textureSampleLevel(t_skybox, s_skybox, l, mip_level).rgb * n_dot_l;
            total_weight += n_dot_l;
        }
    }

    if (total_weight > 0.0) {
        prefiltered_color = prefiltered_color / total_weight;
    }

    textureStore(t_prefilter, id.xy, i32(id.z), vec4<f32>(prefiltered_color, 1.0));
}
