#import eureka::camera::Camera

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var current_color: texture_2d<f32>;
@group(0) @binding(2) var history_color: texture_2d<f32>;
@group(0) @binding(3) var velocity_tex: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;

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
    out.uv = vec2<f32>((x + 1.0) * 0.5, 1.0 - (y + 1.0) * 0.5);
    return out;
}

fn RGBToYCbCr(rgb: vec3<f32>) -> vec3<f32> {
    let y = 0.299 * rgb.r + 0.587 * rgb.g + 0.114 * rgb.b;
    let cb = (rgb.b - y) * 0.565;
    let cr = (rgb.r - y) * 0.713;
    return vec3<f32>(y, cb, cr);
}

fn YCbCrToRGB(ycbcr: vec3<f32>) -> vec3<f32> {
    let r = ycbcr.x + 1.403 * ycbcr.z;
    let g = ycbcr.x - 0.344 * ycbcr.y - 0.714 * ycbcr.z;
    let b = ycbcr.x + 1.770 * ycbcr.y;
    return vec3<f32>(r, g, b);
}

// 5-tap optimized Catmull-Rom bicubic history sampling
fn sample_history_catmull_rom(
    tex: texture_2d<f32>,
    samp: sampler,
    uv: vec2<f32>,
    tex_size: vec2<f32>,
) -> vec3<f32> {
    let sample_pos = uv * tex_size;
    let tex_pos1 = floor(sample_pos - 0.5) + 0.5;
    let f = sample_pos - tex_pos1;

    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);

    let w12 = w1 + w2;
    let offset12 = w2 / max(w12, vec2<f32>(1e-5));

    let tex_pos0 = tex_pos1 - 1.0;
    let tex_pos3 = tex_pos1 + 2.0;
    let tex_pos12 = tex_pos1 + offset12;

    let inv_size = 1.0 / tex_size;
    let uv0 = tex_pos0 * inv_size;
    let uv3 = tex_pos3 * inv_size;
    let uv12 = tex_pos12 * inv_size;

    let w_top = w12.x * w0.y;
    let w_left = w0.x * w12.y;
    let w_center = w12.x * w12.y;
    let w_right = w3.x * w12.y;
    let w_bottom = w12.x * w3.y;

    var result = vec3<f32>(0.0);
    result += textureSampleLevel(tex, samp, vec2<f32>(uv12.x, uv0.y), 0.0).rgb * w_top;
    result += textureSampleLevel(tex, samp, vec2<f32>(uv0.x, uv12.y), 0.0).rgb * w_left;
    result += textureSampleLevel(tex, samp, vec2<f32>(uv12.x, uv12.y), 0.0).rgb * w_center;
    result += textureSampleLevel(tex, samp, vec2<f32>(uv3.x, uv12.y), 0.0).rgb * w_right;
    result += textureSampleLevel(tex, samp, vec2<f32>(uv12.x, uv3.y), 0.0).rgb * w_bottom;

    let total_weight = w_top + w_left + w_center + w_right + w_bottom;
    return max(result / max(total_weight, 1e-5), vec3<f32>(0.0));
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let tex_size = vec2<f32>(textureDimensions(current_color));
    let inv_tex_size = 1.0 / tex_size;

    // 核心修正：补偿当前帧的亚像素抖动
    let unjittered_uv = in.uv - camera.jitter.xy * 0.5;
    let color_rgb = textureSample(current_color, linear_sampler, unjittered_uv).rgb;

    if (camera.taa_enabled == 0u) {
        return vec4<f32>(color_rgb, 1.0);
    }

    // --- Reprojection using Velocity Texture ---
    let velocity = textureSample(velocity_tex, linear_sampler, in.uv).xy;
    let prev_uv = in.uv - velocity;

    // --- Neighborhood Clamping in YCbCr Space + 4-neighbor high-pass for mild sharpening ---
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var min_rgb = color_rgb;
    var max_rgb = color_rgb;
    var cross_sum = vec3<f32>(0.0);

    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            let neighbor_rgb = textureSample(current_color, linear_sampler, unjittered_uv + vec2<f32>(f32(x), f32(y)) * inv_tex_size).rgb;
            min_rgb = min(min_rgb, neighbor_rgb);
            max_rgb = max(max_rgb, neighbor_rgb);
            if (abs(x) + abs(y) == 1) {
                cross_sum += neighbor_rgb;
            }
            let neighbor_ycbcr = RGBToYCbCr(neighbor_rgb);
            m1 += neighbor_ycbcr;
            m2 += neighbor_ycbcr * neighbor_ycbcr;
        }
    }

    let mean = m1 / 9.0;
    let std_dev = sqrt(max(vec3<f32>(0.0), (m2 / 9.0) - (mean * mean)));

    let gamma = 2.0;
    let min_ycbcr = mean - gamma * std_dev;
    let max_ycbcr = mean + gamma * std_dev;

    // Sample history with Catmull-Rom bicubic filter and convert to YCbCr
    let history_rgb = sample_history_catmull_rom(history_color, linear_sampler, prev_uv, tex_size);
    var history_ycbcr = RGBToYCbCr(history_rgb);

    // Clamp history
    history_ycbcr = clamp(history_ycbcr, min_ycbcr, max_ycbcr);

    // --- Final Blend ---
    var alpha = 0.1;

    // Discard history if out of bounds
    if (prev_uv.x < 0.0 || prev_uv.x > 1.0 || prev_uv.y < 0.0 || prev_uv.y > 1.0) {
        alpha = 1.0;
    }

    let current_ycbcr = RGBToYCbCr(color_rgb);
    let final_ycbcr = mix(history_ycbcr, current_ycbcr, alpha);
    let final_rgb = YCbCrToRGB(final_ycbcr);

    // 轻度锐化：基于当前帧四邻域高通细节进行局部受限锐化，防止过冲与历史反馈放大
    let cross_avg = cross_sum * 0.25;
    let high_pass = color_rgb - cross_avg;
    let sharpen_amount = 0.25;
    let sharpened_rgb = clamp(final_rgb + high_pass * sharpen_amount, min_rgb, max_rgb);

    return vec4<f32>(max(sharpened_rgb, vec3<f32>(0.0)), 1.0);
}
