use crate::render::camera::CameraUniform;
use crate::render::mesh_allocator::MeshAllocator;
use crate::render::render_graph::nodes::culling::{
    create_cull_pipeline, get_or_create_cull_bind_group_layout,
};
use crate::render::render_graph::{FrameContext, PooledBuffer, SamplerKey};
use crate::render::vertex::{Vertex3d, VertexBuffer};
use crate::render::{create_render_pipeline, InstanceRaw, Texture};
use wgpu::BufferAddress;

pub(super) fn ensure_shadow_camera_layout(context: &mut FrameContext) -> wgpu::BindGroupLayout {
    if context
        .shared
        .get_bind_group_layout("shadow_camera_bind_group_layout")
        .is_none()
    {
        let layout = context
            .render_context
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                }],
                label: Some("Shadow Camera Bind Group Layout"),
            });

        context
            .shared
            .add_bind_group_layout("shadow_camera_bind_group_layout", layout);
    }

    context
        .shared
        .get_bind_group_layout("shadow_camera_bind_group_layout")
        .unwrap()
        .clone()
}

pub(super) fn ensure_shadow_pipelines(
    context: &mut FrameContext,
    pipeline: &mut Option<wgpu::RenderPipeline>,
    cull_pipeline: &mut Option<wgpu::ComputePipeline>,
    shadow_camera_bind_group_layout: &wgpu::BindGroupLayout,
) -> wgpu::BindGroupLayout {
    let device = &context.render_context.device;

    if pipeline.is_none() {
        let skin_layout = context
            .shared
            .get_bind_group_layout("skin_bind_group_layout")
            .unwrap()
            .clone();

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Shadow Pipeline Layout"),
            bind_group_layouts: &[
                Some(shadow_camera_bind_group_layout),
                Some(&skin_layout),
            ],
            immediate_size: 0,
        });

        let source = include_str!("../../../../../shaders/shadow.wgsl")
            .replace("#import eureka::camera::Camera", crate::render::camera::CAMERA_STRUCT_WGSL);

        let shader = wgpu::ShaderModuleDescriptor {
            label: Some("shadow shader"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        };

        *pipeline = Some(create_render_pipeline(
            device,
            &pipeline_layout,
            None,
            Some(Texture::DEPTH_FORMAT),
            &[Some(Vertex3d::desc()), Some(InstanceRaw::desc())],
            shader,
            "Shadow Pipeline",
            false,
            Some(wgpu::Face::Front),
        ));
    }

    let cull_bind_group_layout = get_or_create_cull_bind_group_layout(context);
    if cull_pipeline.is_none() {
        *cull_pipeline = Some(create_cull_pipeline(
            &context.render_context.device,
            &cull_bind_group_layout,
        ));
    }

    cull_bind_group_layout
}

pub(super) fn create_shadow_camera_bind_group(
    context: &mut FrameContext,
    layout: &wgpu::BindGroupLayout,
    camera_buf: &PooledBuffer,
    label: &'static str,
) -> wgpu::BindGroup {
    context.create_bind_group(
        "shadow_camera_bind_group_layout",
        vec![camera_buf.id],
        |ctx| {
            ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &camera_buf.buffer,
                        offset: 0,
                        size: Some(
                            wgpu::BufferSize::new(size_of::<CameraUniform>() as u64).unwrap(),
                        ),
                    }),
                }],
                label: Some(label),
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_shadow_cull_bind_group(
    context: &mut FrameContext,
    cull_bind_group_layout: &wgpu::BindGroupLayout,
    camera_buf: &PooledBuffer,
    mesh_metadata_buffer: &PooledBuffer,
    global_instance_buffer: &PooledBuffer,
    visible_instance_buffer: &PooledBuffer,
    indirect_buffer: &PooledBuffer,
    params_buffer: &PooledBuffer,
    label: &'static str,
) -> wgpu::BindGroup {
    let hiz_view = context.shared.dummy_2d_view.clone();
    let hiz_sampler = context.get_sampler(SamplerKey::nearest_clamp());

    context.create_bind_group(
        "cull_bind_group_layout",
        vec![
            camera_buf.id,
            mesh_metadata_buffer.id,
            global_instance_buffer.id,
            visible_instance_buffer.id,
            indirect_buffer.id,
            params_buffer.id,
            0u64,
        ],
        |ctx| {
            ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: cull_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &camera_buf.buffer,
                            offset: 0,
                            size: Some(
                                wgpu::BufferSize::new(size_of::<CameraUniform>() as u64).unwrap(),
                            ),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: mesh_metadata_buffer.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: global_instance_buffer.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: visible_instance_buffer.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: indirect_buffer.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: params_buffer.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&hiz_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::Sampler(&hiz_sampler),
                    },
                ],
                label: Some(label),
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn cull_shadow_view(
    encoder: &mut wgpu::CommandEncoder,
    cull_pipeline: &wgpu::ComputePipeline,
    cull_bind_group: &wgpu::BindGroup,
    template_buffer: &wgpu::Buffer,
    indirect_buffer: &wgpu::Buffer,
    indirect_buffer_size: BufferAddress,
    dynamic_offset: u32,
    total_instances: u32,
) {
    encoder.copy_buffer_to_buffer(
        template_buffer,
        0,
        indirect_buffer,
        0,
        indirect_buffer_size,
    );

    let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("Shadow Cull Compute Pass"),
        timestamp_writes: None,
    });
    compute_pass.set_pipeline(cull_pipeline);
    compute_pass.set_bind_group(0, cull_bind_group, &[dynamic_offset]);
    compute_pass.dispatch_workgroups((total_instances + 63) / 64, 1, 1);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_shadow_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    depth_view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    camera_bind_group: &wgpu::BindGroup,
    skin_bind_group: &wgpu::BindGroup,
    dynamic_offset: u32,
    mesh_allocator: &MeshAllocator,
    visible_instance_buffer: &wgpu::Buffer,
    indirect_buffer: &wgpu::Buffer,
    draw_count: u32,
    should_draw: bool,
) {
    let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });

    if !should_draw {
        return;
    }

    render_pass.set_pipeline(pipeline);
    render_pass.set_bind_group(0, camera_bind_group, &[dynamic_offset]);
    render_pass.set_bind_group(1, skin_bind_group, &[]);
    render_pass.set_vertex_buffer(0, mesh_allocator.vertex_buffer.slice(..));
    render_pass.set_vertex_buffer(1, visible_instance_buffer.slice(..));
    render_pass.set_index_buffer(
        mesh_allocator.index_buffer.slice(..),
        wgpu::IndexFormat::Uint32,
    );
    render_pass.multi_draw_indexed_indirect(indirect_buffer, 0, draw_count);
}
