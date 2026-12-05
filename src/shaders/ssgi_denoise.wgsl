#import eureka::camera::Camera

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var t_ssgi_raw: texture_2d<f32>;
@group(0) @binding(2) var t_ssgi_history: texture_2d<f32>;
@group(0) @binding(3) var t_velocity: texture_2d<f32>;
@group(0) @binding(4) var t_normal_roughness: texture_2d<f32>;
@group(0) @binding(5) var t_depth: texture_depth_2d;
@group(0) @binding(6) var s_nearest: sampler;
@group(0) @binding(7) var s_linear: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(in_vertex_index & 1u) * 4 - 1);
    let y = f32(i32(in_vertex_index & 2u) * 2 - 1);
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

fn ndc_depth_to_view_z(depth: f32) -> f32 {
    let view_pos = camera.inv_proj * vec4<f32>(0.0, 0.0, depth, 1.0);
    return view_pos.z / view_pos.w;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (camera.ssgi_enabled == 0u) {
        return vec4<f32>(0.0);
    }

    let center_depth = textureSampleLevel(t_depth, s_nearest, in.uv, 0);
    if (center_depth <= 0.0001) {
        return vec4<f32>(0.0);
    }

    let center_abs_z = abs(ndc_depth_to_view_z(center_depth));
    let center_nr = textureSampleLevel(t_normal_roughness, s_nearest, in.uv, 0);
    let center_normal = normalize(center_nr.xyz * 2.0 - 1.0);

    let tex_size = vec2<f32>(textureDimensions(t_ssgi_raw));
    let inv_tex_size = 1.0 / tex_size;

    // 1. 空间边缘保留滤波 (Edge-Aware Spatial Reuse) + 局部方差估计
    var spatial_sum = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var weight_sum = 0.0;

    for (var dy = -2; dy <= 2; dy++) {
        for (var dx = -2; dx <= 2; dx++) {
            let uv_n = clamp(
                in.uv + vec2<f32>(f32(dx), f32(dy)) * inv_tex_size,
                vec2<f32>(0.0),
                vec2<f32>(1.0),
            );

            let n_depth = textureSampleLevel(t_depth, s_nearest, uv_n, 0);
            if (n_depth <= 0.0001) {
                continue;
            }

            let n_abs_z = abs(ndc_depth_to_view_z(n_depth));
            let n_normal = normalize(
                textureSampleLevel(t_normal_roughness, s_nearest, uv_n, 0).xyz * 2.0 - 1.0
            );

            let dist_sq = f32(dx * dx + dy * dy);
            let w_spatial = exp(-dist_sq * 0.25);

            let rel_z_diff = abs(n_abs_z - center_abs_z) / max(center_abs_z, 0.1);
            let w_depth = exp(-rel_z_diff * 20.0);
            let w_normal = pow(max(dot(center_normal, n_normal), 0.0), 16.0);

            let w = w_spatial * w_depth * w_normal;
            let n_gi = textureSampleLevel(t_ssgi_raw, s_nearest, uv_n, 0.0).rgb;

            spatial_sum += n_gi * w;
            m2 += (n_gi * n_gi) * w;
            weight_sum += w;
        }
    }

    let center_raw = textureSampleLevel(t_ssgi_raw, s_nearest, in.uv, 0.0).rgb;
    let spatial_mean = select(center_raw, spatial_sum / weight_sum, weight_sum > 1e-5);
    let mean_sq = select(center_raw * center_raw, m2 / weight_sum, weight_sum > 1e-5);
    let std_dev = sqrt(max(vec3<f32>(0.0), mean_sq - spatial_mean * spatial_mean));

    var final_gi = spatial_mean;

    // 当开启 TAA 时，后续 TaaNode 会基于紧凑邻域夹紧完成时域稳定，此处仅做空间边缘保留降噪，
    // 彻底避免动态/旋转物体（无逐物体运动矢量）在 ssgi_history 中产生鬼影；
    // 仅在未开启 TAA 时保留极轻量的时域平滑。
    if (camera.taa_enabled == 0u) {
        let velocity = textureSampleLevel(t_velocity, s_nearest, in.uv, 0.0).xy;
        let prev_uv = in.uv - velocity;
        let in_bounds = prev_uv.x >= 0.0 && prev_uv.x <= 1.0 && prev_uv.y >= 0.0 && prev_uv.y <= 1.0;

        if (in_bounds) {
            let hist_pos = prev_uv * tex_size - 0.5;
            let base_coord = vec2<i32>(floor(hist_pos));
            let frac = fract(hist_pos);
            let max_coord = vec2<i32>(tex_size) - 1;

            var hist_sum = vec3<f32>(0.0);
            var hist_w_sum = 0.0;
            var min_z_diff = 1.0;

            for (var hy = 0; hy <= 1; hy++) {
                for (var hx = 0; hx <= 1; hx++) {
                    let coord = clamp(base_coord + vec2<i32>(hx, hy), vec2<i32>(0), max_coord);
                    let tap_uv = (vec2<f32>(coord) + 0.5) * inv_tex_size;
                    let tap = textureSampleLevel(t_ssgi_history, s_nearest, tap_uv, 0.0);
                    let tap_z = tap.a;

                    if (tap_z > 0.0001) {
                        let wx = select(1.0 - frac.x, frac.x, hx == 1);
                        let wy = select(1.0 - frac.y, frac.y, hy == 1);
                        let z_diff = abs(tap_z - center_abs_z) / max(center_abs_z, 0.1);
                        min_z_diff = min(min_z_diff, z_diff);

                        let w_z = exp(-z_diff * 35.0);
                        let w = wx * wy * w_z;
                        hist_sum += tap.rgb * w;
                        hist_w_sum += w;
                    }
                }
            }

            if (hist_w_sum > 1e-4) {
                let history_gi = hist_sum / hist_w_sum;
                let disocclusion = smoothstep(0.01, 0.04, min_z_diff);
                let hist_lum = dot(history_gi, vec3<f32>(0.2126, 0.7152, 0.0722));
                let mean_lum = dot(spatial_mean, vec3<f32>(0.2126, 0.7152, 0.0722));
                let lum_diff = abs(hist_lum - mean_lum) / max(max(hist_lum, mean_lum), 0.05);
                let color_reject = smoothstep(0.2, 0.5, lum_diff);
                let alpha = mix(0.8, 1.0, max(disocclusion, color_reject));

                let gamma = 0.35;
                let min_gi = max(spatial_mean - gamma * std_dev, vec3<f32>(0.0));
                let max_gi = spatial_mean + gamma * std_dev;
                let clamped_history = clamp(history_gi, min_gi, max_gi);

                final_gi = mix(clamped_history, spatial_mean, alpha);
            }
        }
    }

    // alpha 通道保存当前线性深度，供下一帧做 Disocclusion 校验
    return vec4<f32>(max(final_gi, vec3<f32>(0.0)), center_abs_z);
}
