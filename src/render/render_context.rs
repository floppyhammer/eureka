use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Instant;

/// Contains render context (but not GPU resources)
#[derive(Clone)]
pub struct RenderContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface_config: wgpu::SurfaceConfiguration,
    pub frames_in_flight: u32,

    pub render_cpu_time: Arc<AtomicU64>,
    pub gpu_time: Arc<AtomicU64>,
    pub render_frame_count: Arc<AtomicU64>,
}

impl RenderContext {
    pub(crate) fn new(
        surface_config: wgpu::SurfaceConfiguration,
        device: wgpu::Device,
        queue: wgpu::Queue,
        frames_in_flight: u32,
        render_cpu_time: Arc<AtomicU64>,
        gpu_time: Arc<AtomicU64>,
        render_frame_count: Arc<AtomicU64>,
    ) -> Self {
        let now = Instant::now();

        let context = Self {
            device,
            queue,
            surface_config,
            frames_in_flight,
            render_cpu_time,
            gpu_time,
            render_frame_count,
        };

        let elapsed_time = now.elapsed();
        log::info!(
            "Render context setup took {} milliseconds",
            elapsed_time.as_millis()
        );

        context
    }
}

/// Set up resource pipeline using the pipeline layout.
pub fn create_render_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    color_format: Option<wgpu::TextureFormat>,
    depth_format: Option<wgpu::TextureFormat>,
    vertex_layouts: &[Option<wgpu::VertexBufferLayout<'_>>],
    shader: wgpu::ShaderModuleDescriptor,
    label: &str,
    transparency: bool,
    cull_mode: Option<wgpu::Face>,
) -> wgpu::RenderPipeline {
    create_render_pipeline_with_entry(
        device,
        layout,
        color_format,
        depth_format,
        vertex_layouts,
        shader,
        label,
        transparency,
        cull_mode,
        "vs_main",
        "fs_main",
    )
}

pub fn create_render_pipeline_with_entry(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    color_format: Option<wgpu::TextureFormat>,
    depth_format: Option<wgpu::TextureFormat>,
    vertex_layouts: &[Option<wgpu::VertexBufferLayout<'_>>],
    shader: wgpu::ShaderModuleDescriptor,
    label: &str,
    transparency: bool,
    cull_mode: Option<wgpu::Face>,
    vs_entry: &str,
    fs_entry: &str,
) -> wgpu::RenderPipeline {
    create_render_pipeline_with_depth_compare(
        device,
        layout,
        color_format,
        depth_format,
        vertex_layouts,
        shader,
        label,
        transparency,
        cull_mode,
        vs_entry,
        fs_entry,
        wgpu::CompareFunction::GreaterEqual,
    )
}

pub fn create_render_pipeline_with_depth_compare(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    color_format: Option<wgpu::TextureFormat>,
    depth_format: Option<wgpu::TextureFormat>,
    vertex_layouts: &[Option<wgpu::VertexBufferLayout<'_>>],
    shader: wgpu::ShaderModuleDescriptor,
    label: &str,
    transparency: bool,
    cull_mode: Option<wgpu::Face>,
    vs_entry: &str,
    fs_entry: &str,
    depth_compare: wgpu::CompareFunction,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(shader);

    // 1. 先准备好混合状态
    let blend = Some(if !transparency {
        wgpu::BlendState {
            alpha: wgpu::BlendComponent::REPLACE,
            color: wgpu::BlendComponent::REPLACE,
        }
    } else {
        wgpu::BlendState {
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        }
    });

    // 2. 创建一个拥有所有权的目标状态数组（如果有颜色格式的话）
    let targets = color_format.map(|format| {
        [Some(wgpu::ColorTargetState {
            format,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        })]
    });

    // 3. 将数组引用映射到 FragmentState
    let fragment = targets.as_ref().map(|targets| wgpu::FragmentState {
        module: &shader,
        entry_point: Some(fs_entry),
        compilation_options: Default::default(),
        targets,
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(vs_entry),
            compilation_options: Default::default(),
            buffers: vertex_layouts,
        },
        fragment,
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode,
            polygon_mode: wgpu::PolygonMode::Fill,
            unclipped_depth: false,
            conservative: false,
        },
        depth_stencil: depth_format.map(|format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(!transparency),
            depth_compare: Some(depth_compare),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: 1,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        cache: None,
        multiview_mask: None,
    })
}
