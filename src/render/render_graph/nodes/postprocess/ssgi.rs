use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::{standard_resources, FrameContext, Node, SamplerKey, TextureId, TextureKey};
use std::any::Any;

pub struct SsgiNode {
    pipeline: Option<wgpu::RenderPipeline>,
    denoise_pipeline: Option<wgpu::RenderPipeline>,
    input_slot: TextureId,
    output_slot: TextureId,
}

impl Default for SsgiNode {
    fn default() -> Self {
        Self {
            pipeline: None,
            denoise_pipeline: None,
            input_slot: standard_resources::taa_output(),
            output_slot: standard_resources::ssgi_output(),
        }
    }
}

impl SsgiNode {
    pub fn with_slots(input: TextureId, output: TextureId) -> Self {
        Self {
            pipeline: None,
            denoise_pipeline: None,
            input_slot: input,
            output_slot: output,
        }
    }
}

impl Node for SsgiNode {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn is_enabled(&self, prepared: &PreparedFrame) -> bool {
        crate::render::render_graph::has_3d_camera(prepared)
    }

    fn node_resources(
        &self,
        _prepared: &PreparedFrame,
    ) -> crate::render::render_graph::resource::NodeResources {
        use crate::render::render_graph::resource::{NodeResources, ResourceSpec};

        let hdr_spec = ResourceSpec::Texture(TextureKey {
            width: 0,
            height: 0,
            format: Some(wgpu::TextureFormat::Rgba16Float),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            layers: 1,
            mip_levels: 1,
            dimension: wgpu::TextureDimension::D2,
        });

        let output_spec = ResourceSpec::Texture(TextureKey {
            width: 0,
            height: 0,
            format: Some(wgpu::TextureFormat::Rgba16Float),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            layers: 1,
            mip_levels: 1,
            dimension: wgpu::TextureDimension::D2,
        });

        NodeResources::new()
            .input(self.input_slot.clone(), hdr_spec.clone())
            .input(standard_resources::prepass_normal(), ResourceSpec::Texture(TextureKey::default()))
            .input(
                standard_resources::prepass_velocity(),
                ResourceSpec::Texture(TextureKey {
                    width: 0,
                    height: 0,
                    format: Some(wgpu::TextureFormat::Rg16Float),
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    layers: 1,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
            .input(standard_resources::main_depth(), ResourceSpec::Texture(TextureKey::default()))
            .input(
                standard_resources::camera_buffer(),
                ResourceSpec::buffer(
                    size_of::<crate::render::camera::CameraUniform>() as u64 * 16,
                    wgpu::BufferUsages::UNIFORM,
                ),
            )
            .internal(TextureId::new("ssgi_raw"), hdr_spec)
            .output(self.output_slot.clone(), output_spec)
    }

    fn run(&mut self, context: &mut FrameContext) {
        if self.pipeline.is_none() {
            let device = &context.render_context.device;
            let _camera_layout = context.shared.get_bind_group_layout("camera_bind_group_layout").unwrap();

            let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("SSGI Bind Group Layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("SSGI Pipeline Layout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                immediate_size: 0,
            });

            let source = include_str!("../../../../shaders/ssgi.wgsl")
                .replace("#import eureka::camera::Camera", crate::render::camera::CAMERA_STRUCT_WGSL);

            self.pipeline = Some(crate::render::create_render_pipeline(
                device, &pipeline_layout, Some(wgpu::TextureFormat::Rgba16Float), None,
                &[], wgpu::ShaderModuleDescriptor { label: Some("SSGI Shader"), source: wgpu::ShaderSource::Wgsl(source.into()) },
                "SSGI Pipeline", false, None,
            ));

            context.shared.add_bind_group_layout("ssgi_bind_group_layout", bind_group_layout);
        }

        if self.denoise_pipeline.is_none() {
            let device = &context.render_context.device;

            let denoise_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("SSGI Denoise Bind Group Layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 7, visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

            let denoise_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("SSGI Denoise Pipeline Layout"),
                bind_group_layouts: &[Some(&denoise_layout)],
                immediate_size: 0,
            });

            let denoise_source = include_str!("../../../../shaders/ssgi_denoise.wgsl")
                .replace("#import eureka::camera::Camera", crate::render::camera::CAMERA_STRUCT_WGSL);

            self.denoise_pipeline = Some(crate::render::create_render_pipeline(
                device, &denoise_pipeline_layout, Some(wgpu::TextureFormat::Rgba16Float), None,
                &[], wgpu::ShaderModuleDescriptor { label: Some("SSGI Denoise Shader"), source: wgpu::ShaderSource::Wgsl(denoise_source.into()) },
                "SSGI Denoise Pipeline", false, None,
            ));

            context.shared.add_bind_group_layout("ssgi_denoise_bind_group_layout", denoise_layout);
        }

        let color = context.texture(&self.input_slot);
        let normal = context.texture(&standard_resources::prepass_normal());
        let velocity = context.texture(&standard_resources::prepass_velocity());
        let depth = context.texture(&standard_resources::main_depth());
        let raw_ssgi = context.texture(&TextureId::new("ssgi_raw"));
        let output = context.texture(&self.output_slot);
        let camera_buffer = context.buffer(&standard_resources::camera_buffer());
        let sampler = context.get_sampler(SamplerKey { mag_filter: wgpu::FilterMode::Nearest, min_filter: wgpu::FilterMode::Nearest, ..Default::default() });
        let default_sampler = context.get_sampler(SamplerKey::default());

        // 如果 SSGI 未开启，直接清空并跳过后续绘制
        let ssgi_enabled = context.extracted.cameras.uniforms.iter().any(|u| u.ssgi_enabled != 0);
        if !ssgi_enabled {
            context.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("SSGI Pass (Disabled)"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            return;
        }

        // 1. Pass 1: 原始 SSGI 光线步进 -> ssgi_raw
        let bind_group = context.render_context.device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &context.shared.get_bind_group_layout("ssgi_bind_group_layout").unwrap(),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &camera_buffer.buffer, offset: 0, size: Some(wgpu::BufferSize::new(size_of::<crate::render::camera::CameraUniform>() as u64).unwrap()) }) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&color.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&normal.view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&depth.view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&default_sampler) },
            ],
            label: Some("SSGI Bind Group"),
        });

        {
            let mut rpass = context.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("SSGI Ray March Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &raw_ssgi.view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
            });

            rpass.set_pipeline(self.pipeline.as_ref().unwrap());
            rpass.set_bind_group(0, &bind_group, &[0]);
            rpass.draw(0..3, 0..1);
        }

        // 2. Pass 2: 基于 Motion Vector 的时空复用滤波 -> output
        let history_key = TextureKey {
            width: context.render_context.surface_config.width,
            height: context.render_context.surface_config.height,
            format: Some(wgpu::TextureFormat::Rgba16Float),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            layers: 1,
            mip_levels: 1,
            dimension: wgpu::TextureDimension::D2,
        };

        let history_texture = context.pool.acquire_history_texture(
            &context.render_context.device,
            "ssgi_history",
            history_key,
            1,
            context.frame_count(),
            context.render_context.frames_in_flight as u64,
        );

        let current_history_texture = context.pool.acquire_history_texture(
            &context.render_context.device,
            "ssgi_history",
            history_key,
            0,
            context.frame_count(),
            context.render_context.frames_in_flight as u64,
        );

        let denoise_bind_group = context.render_context.device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &context.shared.get_bind_group_layout("ssgi_denoise_bind_group_layout").unwrap(),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &camera_buffer.buffer, offset: 0, size: Some(wgpu::BufferSize::new(size_of::<crate::render::camera::CameraUniform>() as u64).unwrap()) }) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&raw_ssgi.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&history_texture.view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&velocity.view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&normal.view) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&depth.view) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&default_sampler) },
            ],
            label: Some("SSGI Denoise Bind Group"),
        });

        {
            let mut rpass = context.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("SSGI Spatio-Temporal Denoise Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &output.view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
            });

            rpass.set_pipeline(self.denoise_pipeline.as_ref().unwrap());
            rpass.set_bind_group(0, &denoise_bind_group, &[0]);
            rpass.draw(0..3, 0..1);
        }

        // 保存当前帧降噪结果到历史纹理供下一帧重投影
        context.encoder.copy_texture_to_texture(
            output.texture.as_image_copy(),
            current_history_texture.texture.as_image_copy(),
            wgpu::Extent3d {
                width: context.render_context.surface_config.width,
                height: context.render_context.surface_config.height,
                depth_or_array_layers: 1,
            },
        );
    }
}
