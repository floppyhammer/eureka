use crate::render::camera::{CameraType, CameraUniform};
use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::{
    standard_resources, FrameContext, Node,
};
use crate::render::vertex::{Vertex3d, VertexBuffer};
use crate::render::{InstanceRaw, Texture};
use std::any::Any;
use wgpu::BufferAddress;

/// PrePass 节点是现代前向渲染管线的核心基础设施，它的主要职责包括：
///
/// 1. **Early-Z Culling (提前深度剔除)**:
///    先于 Main Pass 渲染深度，后续光照节点将深度测试设为 LessEqual 且关闭写入。
///    这使得昂贵的 PBR 计算（采样阴影、查集群光源、IBL）仅在最终可见像素上运行。
///
/// 2. **Geometry Data (几何属性收集)**:
///    通过 MRT (多渲染目标) 预提取 View-space 法线和 Roughness 到 `prepass_normal`。
///    这为 SSAO、SSR 等后续屏幕空间后处理提供基础数据，无需重复绘制几何体。
///
/// 3. **Motion Vectors (运动矢量计算)**:
///    对比“当前帧不带抖动的投影矩阵”与“上一帧投影矩阵”，计算 UV 空间的位移差异并存入 `prepass_velocity`。
///    这是 TAA 能够实现精准重投影、消除动态重影（Ghosting）的关键数据支撑。
pub struct PrePassNode {
    pipeline: Option<wgpu::RenderPipeline>,
}

impl Default for PrePassNode {
    fn default() -> Self {
        Self { pipeline: None }
    }
}

impl Node for PrePassNode {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn is_enabled(&self, prepared: &PreparedFrame) -> bool {
        crate::render::render_graph::has_3d_camera(prepared)
    }

    fn node_resources(
        &self,
        prepared: &PreparedFrame,
    ) -> crate::render::render_graph::resource::NodeResources {
        use crate::render::render_graph::resource::{NodeResources, ResourceSpec, TextureKey};
        use crate::render::render_graph::standard_resources;

        let camera_buffer_size = CameraUniform::get_max_uniform_buffer_size();

        NodeResources::new()
            .input(
                standard_resources::camera_buffer(),
                ResourceSpec::buffer(camera_buffer_size as u64, wgpu::BufferUsages::UNIFORM),
            )
            .input(
                standard_resources::cull_visible_instance_buffer(),
                ResourceSpec::buffer(
                    prepared.instance_buffer_size as BufferAddress,
                    wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .input(
                standard_resources::cull_indirect_buffer(),
                ResourceSpec::buffer(
                    prepared.indirect_buffer_size as BufferAddress,
                    wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::INDIRECT
                        | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .input(
                standard_resources::material_storage_buffer(),
                ResourceSpec::buffer(0, wgpu::BufferUsages::STORAGE),
            )
            .input(
                standard_resources::skin_matrices_buffer(),
                ResourceSpec::buffer(
                    (prepared.extracted.skin_matrices.len().max(1) * size_of::<[[f32; 4]; 4]>())
                        as BufferAddress,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .input(
                standard_resources::prev_models_buffer(),
                ResourceSpec::buffer(
                    (prepared.prev_models.len().max(1) * size_of::<[[f32; 4]; 4]>())
                        as BufferAddress,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .output(
                standard_resources::main_depth(),
                ResourceSpec::Texture(TextureKey {
                    width: 0,
                    height: 0,
                    format: Some(Texture::DEPTH_FORMAT),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    layers: 1,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
            .output(
                standard_resources::prepass_normal(),
                ResourceSpec::Texture(TextureKey {
                    width: 0,
                    height: 0,
                    format: Some(wgpu::TextureFormat::Rgba16Float),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    layers: 1,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
            .output(
                standard_resources::prepass_velocity(),
                ResourceSpec::Texture(TextureKey {
                    width: 0,
                    height: 0,
                    format: Some(wgpu::TextureFormat::Rg16Float),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    layers: 1,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
            .output(
                standard_resources::prepass_entity_id(),
                ResourceSpec::Texture(TextureKey {
                    width: 0,
                    height: 0,
                    format: Some(wgpu::TextureFormat::R32Uint),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    layers: 1,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
    }

    fn run(&mut self, context: &mut FrameContext) {
        if context.prepared.instance_buffer_size == 0 {
            return;
        }

        let device = &context.render_context.device;

        if self.pipeline.is_none() {
            let camera_layout = context.shared.get_bind_group_layout("camera_bind_group_layout").unwrap().clone();
            let bindless_layout = context.shared.get_bind_group_layout("bindless_bind_group_layout").unwrap().clone();
            let skin_layout = context.shared.get_bind_group_layout("skin_bind_group_layout").unwrap().clone();
            let prev_models_layout = context.shared.get_bind_group_layout("prev_models_bind_group_layout").unwrap().clone();

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("PrePass Pipeline Layout"),
                bind_group_layouts: &[Some(&camera_layout), Some(&bindless_layout), Some(&skin_layout), Some(&prev_models_layout)],
                immediate_size: 0,
            });

            let source = include_str!("../../../../shaders/prepass.wgsl")
                .replace("#import eureka::camera::Camera", crate::render::camera::CAMERA_STRUCT_WGSL);

            let shader = wgpu::ShaderModuleDescriptor {
                label: Some("PrePass Shader"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            };

            // MRT Pipeline: Location 0 is Normal, Location 1 is Velocity
            self.pipeline = Some(device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("PrePass Pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &device.create_shader_module(shader),
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(Vertex3d::desc()), Some(InstanceRaw::desc())],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: None,
                        source: wgpu::ShaderSource::Wgsl(include_str!("../../../../shaders/prepass.wgsl").replace("#import eureka::camera::Camera", crate::render::camera::CAMERA_STRUCT_WGSL).into()),
                    }),
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[
                        Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rgba16Float,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rg16Float,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::R32Uint,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                    ],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    polygon_mode: wgpu::PolygonMode::Fill,
                    unclipped_depth: false,
                    conservative: false,
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: Texture::DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                cache: None,
                multiview_mask: None,
            }));
        }

        let main_depth = context.texture(&standard_resources::main_depth());
        let normal_tex = context.texture(&standard_resources::prepass_normal());
        let velocity_tex = context.texture(&standard_resources::prepass_velocity());
        let entity_id_tex = context.texture(&standard_resources::prepass_entity_id());

        let camera_buffer = context.buffer(&standard_resources::camera_buffer());
        let camera_layout = context.shared.get_bind_group_layout("camera_bind_group_layout").unwrap().clone();
        let camera_bg = context.create_bind_group("camera_bind_group_layout", vec![camera_buffer.id], |ctx| {
            ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &camera_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.buffer.as_entire_binding(),
                }],
                label: None,
            })
        });

        let materials_storage_buffer = context.buffer(&standard_resources::material_storage_buffer());
        let bindless_bg = context.get_bind_group("bindless_bind_group_layout", vec![materials_storage_buffer.id]).clone();
        let skin_bg = crate::render::render_graph::nodes::geometry::shared_mesh::get_skin_bind_group(context);
        let prev_models_buffer = context.buffer(&standard_resources::prev_models_buffer());
        let prev_models_layout = context.shared.get_bind_group_layout("prev_models_bind_group_layout").unwrap().clone();
        let prev_models_bg = context.create_bind_group("prev_models_bind_group_layout", vec![prev_models_buffer.id], |ctx| {
            ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &prev_models_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: prev_models_buffer.buffer.as_entire_binding(),
                }],
                label: Some("Prev Models Bind Group"),
            })
        });

        let mesh_allocator = context.shared.imported_mesh_allocator.read().unwrap();
        let visible_instances = context.buffer(&standard_resources::cull_visible_instance_buffer());
        let indirect_buffer = context.buffer(&standard_resources::cull_indirect_buffer());

        {
            let mut render_pass = context.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("PrePass Render Pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &normal_tex.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &velocity_tex.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &entity_id_tex.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &main_depth.view,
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

            // 目前只针对 3D 相机
            for (camera_idx, cam_type) in context.extracted.cameras.types.iter().enumerate() {
                if *cam_type == CameraType::D3 {
                    let offset = camera_idx as u32 * CameraUniform::get_uniform_offset_unit();
                    render_pass.set_pipeline(self.pipeline.as_ref().unwrap());
                    render_pass.set_bind_group(0, &camera_bg, &[offset]);
                    render_pass.set_bind_group(1, &bindless_bg, &[]);
                    render_pass.set_bind_group(2, &skin_bg, &[]);
                    render_pass.set_bind_group(3, &prev_models_bg, &[]);
                    render_pass.set_vertex_buffer(0, mesh_allocator.vertex_buffer.slice(..));
                    render_pass.set_vertex_buffer(1, visible_instances.buffer.slice(..));
                    render_pass.set_index_buffer(mesh_allocator.index_buffer.slice(..), wgpu::IndexFormat::Uint32);

                    if !context.prepared.draw_counts.is_empty() {
                        render_pass.multi_draw_indexed_indirect(&indirect_buffer.buffer, 0, context.prepared.draw_counts[0]);
                    }
                }
            }
        }

        if !context.shared.pick_in_flight {
            if let Some((px, py)) = context.shared.pick_request.take() {
                let width = entity_id_tex.texture.width();
                let height = entity_id_tex.texture.height();
                if width > 0 && height > 0 {
                    let x = px.min(width - 1);
                    let y = py.min(height - 1);
                    context.encoder.copy_texture_to_buffer(
                        wgpu::TexelCopyTextureInfo {
                            texture: &entity_id_tex.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d { x, y, z: 0 },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyBufferInfo {
                            buffer: &context.shared.pick_staging_buffer,
                            layout: wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                                rows_per_image: Some(1),
                            },
                        },
                        wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                    );
                    context.shared.pick_pending_entities =
                        context.extracted.pick_entity_bits.clone();
                    context.shared.pick_ready_to_map = true;
                }
            }
        }
    }
}
