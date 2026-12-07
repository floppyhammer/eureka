use crate::render::render_graph::BufferKey;
use glam::Mat4;

/// This only manages CPU resources.

#[derive(Clone, PartialEq)]
pub(crate) enum CameraType {
    D2,
    D3,
}

#[derive(Clone)]
pub(crate) struct ExtractedCamera {
    pub(crate) camera_type: CameraType,
    pub(crate) uniform: CameraUniform,
}

#[derive(Default, Clone)]
pub(crate) struct ExtractedCameras {
    pub(crate) items: Vec<ExtractedCamera>,
}

impl std::ops::Deref for ExtractedCameras {
    type Target = [ExtractedCamera];

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl ExtractedCameras {
    pub(crate) fn add(&mut self, camera_type: CameraType, uniform: CameraUniform) {
        self.items.push(ExtractedCamera {
            camera_type,
            uniform,
        });
    }

    #[allow(dead_code)]
    pub fn get_buffer_key(&self) -> BufferKey {
        let camera_count = self.items.len();
        let offset_unit = CameraUniform::get_uniform_offset_unit();
        let buffer_size = offset_unit * camera_count as u32;

        BufferKey {
            size: buffer_size as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        }
    }
}

pub(crate) const CAMERA_STRUCT_WGSL: &str = include_str!("../shaders/camera.wgsl");
pub(crate) const MAX_CAMERAS: u32 = 16;

// We need this for Rust to store our data correctly for the shaders.
#[repr(C)]
// This is so we can store this in a buffer.
#[derive(Debug, Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CameraUniform {
    /// 相机世界空间位置 (xyz, w=1.0)
    pub(crate) view_position: [f32; 4],
    /// 视图矩阵 (World -> View)
    pub(crate) view: [[f32; 4]; 4],
    /// 投影矩阵 (View -> Clip)；开启 TAA 时包含当前帧亚像素 Jitter 偏移，关闭 TAA 时与 `unjittered_proj` 相等
    pub(crate) proj: [[f32; 4]; 4],
    /// 视图投影矩阵 (`proj * view`)；开启 TAA 时含 Jitter，关闭 TAA 时与 `unjittered_view_proj` 相等
    pub(crate) view_proj: [[f32; 4]; 4],
    /// 未加 Jitter 的投影矩阵；开启 TAA 时与 `proj` 不同，关闭 TAA 时两者相等
    pub(crate) unjittered_proj: [[f32; 4]; 4],
    /// 未加 Jitter 的视图投影矩阵 (`unjittered_proj * view`)，用于 Velocity 计算等；关闭 TAA 时与 `view_proj` 相等
    pub(crate) unjittered_view_proj: [[f32; 4]; 4],
    /// `proj` 的逆矩阵
    pub(crate) inv_proj: [[f32; 4]; 4],
    /// `view` 的逆矩阵 (View -> World)
    pub(crate) inv_view: [[f32; 4]; 4],
    /// `view_proj` 的逆矩阵（含 Jitter，关闭 TAA 时与 `inv_unjittered_view_proj` 相等）
    pub(crate) inv_view_proj: [[f32; 4]; 4],
    /// `unjittered_view_proj` 的逆矩阵（不含 Jitter，关闭 TAA 时与 `inv_view_proj` 相等）
    pub(crate) inv_unjittered_view_proj: [[f32; 4]; 4],
    /// 上一帧的未加 Jitter 视图投影矩阵，用于计算 Motion Vectors
    pub(crate) prev_view_proj: [[f32; 4]; 4],
    /// TAA 亚像素抖动偏移：(cur_x, cur_y, prev_x, prev_y)（NDC 空间）；关闭 TAA 时为全 0
    pub(crate) jitter: [f32; 4],
    pub(crate) ssao_enabled: u32,
    pub(crate) volumetric_enabled: u32,
    pub(crate) taa_enabled: u32,
    pub(crate) ssr_enabled: u32,
    pub(crate) ssgi_enabled: u32,
    pub(crate) frame_count: u32,
    pub(crate) _pad: [u32; 2],
}

impl Default for CameraUniform {
    fn default() -> Self {
        Self {
            view_position: [0.0; 4],
            view: Mat4::IDENTITY.to_cols_array_2d(),
            proj: Mat4::IDENTITY.to_cols_array_2d(),
            view_proj: Mat4::IDENTITY.to_cols_array_2d(),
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
}

impl CameraUniform {
    pub(crate) fn get_uniform_offset_unit() -> u32 {
        let offset_alignment =
            wgpu::Limits::downlevel_defaults().min_uniform_buffer_offset_alignment;
        let size = size_of::<CameraUniform>() as u32;

        (size + offset_alignment - 1) & !(offset_alignment - 1)
    }

    pub(crate) fn get_max_uniform_buffer_size() -> u32 {
        Self::get_uniform_offset_unit() * MAX_CAMERAS
    }
}
