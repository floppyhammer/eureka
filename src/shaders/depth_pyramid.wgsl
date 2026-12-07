struct DownsampleParams {
    src_width: u32,
    src_height: u32,
    depth_mode: u32, // 0: Standard Depth (0=Near, 1=Far), 1: Reverse-Z (1=Near, 0=Far)
    _pad: u32,
}

// Pass 0: 拷贝/读取 Depth Prepass (Depth32Float) 并写入 Hi-Z Mip 0 (R32Float)
@group(0) @binding(0) var u_main_depth: texture_depth_2d;
@group(0) @binding(1) var u_hiz_mip0: texture_storage_2d<r32float, write>;

@compute @workgroup_size(16, 16, 1)
fn init_mip0(@builtin(global_invocation_id) global_id: vec3<u32>) {
    let coords = vec2<i32>(global_id.xy);
    let dims = vec2<i32>(textureDimensions(u_main_depth));

    if (coords.x >= dims.x || coords.y >= dims.y) {
        return;
    }

    let depth = textureLoad(u_main_depth, coords, 0);
    textureStore(u_hiz_mip0, coords, vec4<f32>(depth, 0.0, 0.0, 0.0));
}

// Pass 1..N: 从上一级 Mip 下采样 2x2 到当前 Mip
@group(0) @binding(0) var u_src_depth: texture_2d<f32>;
@group(0) @binding(1) var u_dst_depth: texture_storage_2d<r32float, write>;
@group(0) @binding(2) var<uniform> params: DownsampleParams;

fn merge_depth(d0: f32, d1: f32, d2: f32, d3: f32, depth_mode: u32) -> f32 {
    if (depth_mode == 0u) {
        // Standard Depth: 保留最远深度 (Max Depth)
        return max(max(d0, d1), max(d2, d3));
    } else {
        // Reverse-Z: 保留最远深度 (Min Depth)
        return min(min(d0, d1), min(d2, d3));
    }
}

@compute @workgroup_size(16, 16, 1)
fn downsample(@builtin(global_invocation_id) global_id: vec3<u32>) {
    let dst_coords = vec2<i32>(global_id.xy);
    let dst_dims = vec2<i32>(textureDimensions(u_dst_depth));
    if (dst_coords.x >= dst_dims.x || dst_coords.y >= dst_dims.y) {
        return;
    }

    // 直接从当前绑定的 src mip view 获取真实尺寸，避免多 mip 共用同一个 uniform buffer 被循环覆盖
    let src_dims = vec2<i32>(textureDimensions(u_src_depth));
    let max_src = src_dims - vec2<i32>(1);
    let src_base = dst_coords * 2;

    // 当源分辨率为奇数时，最后一个输出像素需要额外覆盖边缘多出来的 1 列/行，防止右侧/底部深度丢失
    let extra_x = select(1, 2, (src_dims.x & 1) == 1 && src_dims.x > 1 && dst_coords.x == dst_dims.x - 1);
    let extra_y = select(1, 2, (src_dims.y & 1) == 1 && src_dims.y > 1 && dst_coords.y == dst_dims.y - 1);

    var conservative_depth = textureLoad(u_src_depth, min(src_base, max_src), 0).r;
    for (var dy = 0; dy <= extra_y; dy = dy + 1) {
        for (var dx = 0; dx <= extra_x; dx = dx + 1) {
            let c = min(src_base + vec2<i32>(dx, dy), max_src);
            let d = textureLoad(u_src_depth, c, 0).r;
            if (params.depth_mode == 0u) {
                conservative_depth = max(conservative_depth, d);
            } else {
                conservative_depth = min(conservative_depth, d);
            }
        }
    }

    textureStore(u_dst_depth, dst_coords, vec4<f32>(conservative_depth, 0.0, 0.0, 0.0));
}
