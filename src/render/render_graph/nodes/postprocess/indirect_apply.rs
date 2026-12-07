use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::{standard_resources, FrameContext, Node, SamplerKey, TextureId, TextureKey};
use std::any::Any;

/// IndirectApplyNode 负责将所有的间接光贡献（镜面反射 SSR 和 漫反射 SSGI）合成到主颜色缓冲中。
///
/// 这是一个全屏合成 Pass，通过在一个 Shader 中同时采样多个间接光纹理，
/// 可以显著减少显存带宽消耗，并保持光照计算逻辑的统一。
pub struct IndirectApplyNode {
    pipeline: Option<wgpu::RenderPipeline>,
    input_slot: TextureId,
    output_slot: TextureId,
}

impl Default for IndirectApplyNode {
    fn default() -> Self {
        Self {
            pipeline: None,
            input_slot: standard_resources::taa_output(),
            output_slot: standard_resources::ssr_combined(),
        }
    }
}

impl IndirectApplyNode {
    pub fn with_slots(input: TextureId, output: TextureId) -> Self {
        Self {
            pipeline: None,
            input_slot: input,
            output_slot: output,
        }
    }
}

impl Node for IndirectApplyNode {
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

        NodeResources::new()
            .input(self.input_slot.clone(), hdr_spec.clone())
            .optional_input(standard_resources::ssr_output(), hdr_spec.clone())
            .optional_input(standard_resources::ssgi_output(), hdr_spec.clone())
            .output(self.output_slot.clone(), hdr_spec)
    }

    fn run(&mut self, context: &mut FrameContext) {
        if self.pipeline.is_none() {
            let device = &context.render_context.device;

            use crate::render::render_graph::nodes::common::{create_fullscreen_pipeline, sampler_entry, tex2d_entry};

            let bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("Indirect Apply Bind Group Layout"),
                    entries: &[
                        tex2d_entry(0, true),
                        tex2d_entry(1, true),
                        tex2d_entry(2, true),
                        sampler_entry(3, true),
                    ],
                });

            self.pipeline = Some(create_fullscreen_pipeline(
                device,
                "Indirect Apply Pipeline",
                include_str!("../../../../shaders/indirect_apply.wgsl"),
                wgpu::TextureFormat::Rgba16Float,
                &[&bind_group_layout],
            ));

            context
                .shared
                .add_bind_group_layout("indirect_apply_bind_group_layout", bind_group_layout);
        }

        let color_texture = context.texture(&self.input_slot);
        let output_texture = context.texture(&self.output_slot);

        let ssr_texture_view = if context.has_resource(&standard_resources::ssr_output()) {
            context.texture(&standard_resources::ssr_output()).view
        } else {
            context.shared.dummy_2d_view.clone()
        };

        let ssgi_texture_view = if context.has_resource(&standard_resources::ssgi_output()) {
            context.texture(&standard_resources::ssgi_output()).view
        } else {
            context.shared.dummy_2d_view.clone()
        };

        let sampler = context.get_sampler(SamplerKey {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bind_group_layout = context
            .shared
            .get_bind_group_layout("indirect_apply_bind_group_layout")
            .unwrap()
            .clone();

        let mut resource_ids = vec![color_texture.id];
        if context.has_resource(&standard_resources::ssr_output()) {
            resource_ids.push(context.texture(&standard_resources::ssr_output()).id);
        } else {
            resource_ids.push(0); // Dummy ID
        }
        if context.has_resource(&standard_resources::ssgi_output()) {
            resource_ids.push(context.texture(&standard_resources::ssgi_output()).id);
        } else {
            resource_ids.push(1); // Dummy ID
        }

        let bind_group = context.create_bind_group(
            "indirect_apply_bind_group_layout",
            resource_ids,
            |ctx| {
                ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Indirect Apply Bind Group"),
                    layout: &bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&color_texture.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&ssr_texture_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&ssgi_texture_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                })
            },
        );

        let pipeline = self.pipeline.as_ref().unwrap();
        crate::render::render_graph::nodes::common::run_fullscreen_pass(
            context.encoder,
            "Indirect Apply Pass",
            &output_texture.view,
            pipeline,
            &bind_group,
        );
    }
}
