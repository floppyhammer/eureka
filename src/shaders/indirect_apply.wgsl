@group(0) @binding(0) var t_color: texture_2d<f32>;
@group(0) @binding(1) var t_ssr: texture_2d<f32>;
@group(0) @binding(2) var t_ssgi: texture_2d<f32>;
@group(0) @binding(3) var s_linear: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(in_vertex_index & 1u) * 4 - 1);
    let y = f32(i32(in_vertex_index & 2u) * 2 - 1);
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(t_color, s_linear, in.uv);
    let ssr = textureSample(t_ssr, s_linear, in.uv);
    let ssgi = textureSample(t_ssgi, s_linear, in.uv);

    // 能量守恒混合：
    // 1. k_s 为镜面反射比例（来自 SSR 的 Fresnel * 粗糙度衰减 * 边缘衰减）
    // 2. k_d = 1.0 - k_s 为剩余漫反射比例，保证镜面与漫反射能量分配守恒
    let k_s = clamp(ssr.a, 0.0, 1.0);
    let k_d = 1.0 - k_s;

    // 镜面反射按 k_s 混合替换底层光照，避免与原有直接光/IBL 双倍叠加导致过曝
    let base_with_ssr = mix(color.rgb, ssr.rgb, k_s);

    // 漫反射间接光按 k_d 衰减并做 HDR 能量保护后叠加（乘以 0.35 近似表面漫反射反照率衰减，避免过曝发白）
    let ssgi_lum = dot(ssgi.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let ssgi_energy_safe = (ssgi.rgb * 0.35) / (1.0 + max(ssgi_lum, 0.0) * 0.25);
    let result = base_with_ssr + ssgi_energy_safe * k_d;

    // --- DEBUG: 显示SSR强度 ---
    // 取消下面的注释可以看到SSR在哪些像素上产生了反射
    //return vec4<f32>(vec3<f32>(ssr.a), 1.0);
    // 只输出 SSGI 的结果，此时你应该能看到彩色的漫反射光
    //return vec4<f32>(ssgi.rgb, 1.0);

    return vec4<f32>(result, color.a);
}
