use crate::render::camera::{CameraUniform, CAMERA_STRUCT_WGSL};
use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::resource::{NodeResources, ResourceSpec, TextureKey};
use crate::render::render_graph::{has_3d_camera, standard_resources, FrameContext, Node};
use crate::render::Texture;
use std::any::Any;

/// Renders an infinite ground grid and X/Z world axes into the HDR color target.
pub struct GizmoNode {
    pipeline: Option<wgpu::RenderPipeline>,
}

impl Default for GizmoNode {
    fn default() -> Self {
        Self { pipeline: None }
    }
}

impl Node for GizmoNode {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn is_enabled(&self, prepared: &PreparedFrame) -> bool {
        has_3d_camera(prepared)
    }

    fn node_resources(&self, _prepared: &PreparedFrame) -> NodeResources {
        let color_spec = ResourceSpec::Texture(TextureKey {
            width: 0,
            height: 0,
            format: Some(wgpu::TextureFormat::Rgba16Float),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            layers: 1,
            mip_levels: 1,
            dimension: wgpu::TextureDimension::D2,
        });
        let depth_spec = ResourceSpec::Texture(TextureKey {
            width: 0,
            height: 0,
            format: Some(Texture::DEPTH_FORMAT),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            layers: 1,
            mip_levels: 1,
            dimension: wgpu::TextureDimension::D2,
        });

        let buffer_size = CameraUniform::get_max_uniform_buffer_size();

        NodeResources::new()
            .input(
                standard_resources::camera_buffer(),
                ResourceSpec::buffer(buffer_size as u64, wgpu::BufferUsages::UNIFORM),
            )
            .output(standard_resources::main_color(), color_spec)
            .output(standard_resources::main_depth(), depth_spec)
    }

    fn run(&mut self, context: &mut FrameContext) {
        if self.pipeline.is_none() {
            let device = &context.render_context.device;

            let camera_bind_group_layout = context
                .shared
                .get_bind_group_layout("camera_bind_group_layout")
                .unwrap();

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Gizmo Grid Pipeline Layout"),
                bind_group_layouts: &[Some(camera_bind_group_layout)],
                immediate_size: 0,
            });

            let source = include_str!("../../../../shaders/gizmo.wgsl")
                .replace("#import eureka::camera::Camera", CAMERA_STRUCT_WGSL);

            let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Gizmo Grid Shader"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });

            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Gizmo Grid Pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader_module,
                    entry_point: Some("vs_main_grid"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader_module,
                    entry_point: Some("fs_main_grid"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba16Float,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: Texture::DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                cache: None,
                multiview_mask: None,
            });

            self.pipeline = Some(pipeline);
        }

        let main_color = context.texture(&standard_resources::main_color());
        let main_depth = context.texture(&standard_resources::main_depth());

        let camera_bind_group_layout = context
            .shared
            .get_bind_group_layout("camera_bind_group_layout")
            .unwrap()
            .clone();
        let camera_buffer = context.buffer(&standard_resources::camera_buffer());

        let camera_bind_group =
            context.create_bind_group("camera_bind_group_layout", vec![camera_buffer.id], |ctx| {
                ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    layout: &camera_bind_group_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &camera_buffer.buffer,
                            offset: 0,
                            size: Some(
                                wgpu::BufferSize::new(size_of::<CameraUniform>() as u64).unwrap(),
                            ),
                        }),
                    }],
                    label: Some("Gizmo Camera Bind Group"),
                })
            });

        let mut render_pass = context
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Gizmo Grid Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &main_color.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &main_depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

        render_pass.set_pipeline(self.pipeline.as_ref().unwrap());
        render_pass.set_bind_group(0, &camera_bind_group, &[0]);
        render_pass.draw(0..4, 0..1);
    }
}
