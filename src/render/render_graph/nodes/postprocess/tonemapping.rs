use crate::render::render_graph::nodes::common::{create_fullscreen_pipeline, run_fullscreen_pass, sampler_entry, tex2d_entry};
use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::{standard_resources, FrameContext, Node, SamplerKey, TextureId};
use std::any::Any;

pub struct ToneMappingNode {
    pipeline: Option<wgpu::RenderPipeline>,
    input_slot: TextureId,
    bloom_slot: Option<TextureId>,
    output_slot: TextureId,
    apply_tonemapping: bool,
}

impl Default for ToneMappingNode {
    fn default() -> Self {
        Self {
            pipeline: None,
            input_slot: standard_resources::ssr_combined(),
            bloom_slot: Some(standard_resources::bloom_texture()),
            output_slot: standard_resources::hdr_resolved(),
            apply_tonemapping: true,
        }
    }
}

impl ToneMappingNode {
    #[allow(dead_code)]
    pub fn with_slots(
        input: TextureId,
        bloom: Option<TextureId>,
        output: TextureId,
    ) -> Self {
        Self::with_options(input, bloom, output, true)
    }

    pub fn with_options(
        input: TextureId,
        bloom: Option<TextureId>,
        output: TextureId,
        apply_tonemapping: bool,
    ) -> Self {
        Self {
            pipeline: None,
            input_slot: input,
            bloom_slot: bloom,
            output_slot: output,
            apply_tonemapping,
        }
    }
}

impl Node for ToneMappingNode {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn node_resources(
        &self,
        _prepared: &PreparedFrame,
    ) -> crate::render::render_graph::resource::NodeResources {
        use crate::render::render_graph::resource::ResourceSpec;

        let mut resources = crate::render::render_graph::resource::NodeResources::new()
            .input(
                self.input_slot.clone(),
                ResourceSpec::texture(
                    0,
                    0,
                    Some(wgpu::TextureFormat::Rgba16Float),
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    1,
                ),
            );

        if let Some(ref bloom) = self.bloom_slot {
            resources = resources.input(
                bloom.clone(),
                ResourceSpec::texture(
                    0,
                    0,
                    Some(wgpu::TextureFormat::Rgba16Float),
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    1,
                ),
            );
        }

        if self.output_slot != standard_resources::final_output() {
            resources = resources.output(
                self.output_slot.clone(),
                ResourceSpec::texture(
                    0,
                    0,
                    None,
                    wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    1,
                ),
            );
        }

        resources
    }

    fn run(&mut self, context: &mut FrameContext) {
        if self.pipeline.is_none() {
            let device = &context.render_context.device;

            let bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("ToneMapping Bind Group Layout"),
                    entries: &[
                        tex2d_entry(0, true),
                        sampler_entry(1, true),
                        tex2d_entry(2, true),
                    ],
                });

            let wgsl_source = if self.apply_tonemapping {
                include_str!("../../../../shaders/tonemapping.wgsl").to_string()
            } else {
                include_str!("../../../../shaders/tonemapping.wgsl").replace(
                    "var mapped = aces_approx(hdr_color);",
                    "var mapped = clamp(hdr_color, vec3<f32>(0.0), vec3<f32>(1.0));",
                )
            };

            self.pipeline = Some(create_fullscreen_pipeline(
                device,
                "ToneMapping Pipeline",
                &wgsl_source,
                context.render_context.surface_config.format, // 必须匹配 Surface
                &[&bind_group_layout],
            ));

            context
                .shared
                .add_bind_group_layout("tonemapping_bind_group_layout", bind_group_layout);
        }

        let input_texture = context.texture(&self.input_slot);
        let (bloom_texture_view, bloom_id) = if let Some(ref bloom_id) = self.bloom_slot {
            if context.has_resource(bloom_id) {
                let tex = context.texture(bloom_id);
                (tex.view.clone(), tex.id)
            } else {
                (context.shared.dummy_2d_view.clone(), 0)
            }
        } else {
            (context.shared.dummy_2d_view.clone(), 0)
        };

        let sampler = context.get_sampler(SamplerKey {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bind_group_layout = context
            .shared
            .get_bind_group_layout("tonemapping_bind_group_layout")
            .unwrap()
            .clone();

        let bind_group = context.create_bind_group(
            "tonemapping_bind_group_layout",
            vec![input_texture.id, bloom_id],
            |ctx| {
                ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ToneMapping Bind Group"),
                    layout: &bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&input_texture.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&bloom_texture_view),
                        },
                    ],
                })
            },
        );

        let output_view = if self.output_slot == standard_resources::final_output() {
            context.final_output_view
        } else {
            &context.texture(&self.output_slot).view
        };

        run_fullscreen_pass(
            context.encoder,
            "Tone Mapping Pass",
            output_view,
            self.pipeline.as_ref().unwrap(),
            &bind_group,
        );
    }
}
