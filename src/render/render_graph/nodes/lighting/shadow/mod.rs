mod passes;
mod uniforms;

use crate::render::camera::{CameraType, CameraUniform};
use crate::render::light::{CascadeUniform, MAX_SHADOWED_POINT_LIGHTS, NUM_CASCADES};
use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::nodes::culling::CullParams;
use crate::render::render_graph::resource::{NodeResources, ResourceSpec, TextureKey};
use crate::render::render_graph::{standard_resources, FrameContext, Node};
use crate::render::Texture;
use std::any::Any;
use wgpu::BufferAddress;

#[derive(Default)]
pub struct ShadowNode {
    pipeline: Option<wgpu::RenderPipeline>,
    cull_pipeline: Option<wgpu::ComputePipeline>,
}

impl Node for ShadowNode {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn node_resources(&self, prepared: &PreparedFrame) -> NodeResources {
        let offset_unit = CameraUniform::get_uniform_offset_unit();
        let directional_shadow_camera_buffer_size = offset_unit * NUM_CASCADES as u32;
        let point_shadow_camera_buffer_size = offset_unit * (MAX_SHADOWED_POINT_LIGHTS * 6) as u32;
        let metadata_buffer_size = (prepared.mesh_metadatas.len()
            * size_of::<crate::render::mesh::MeshMetadata>())
            as BufferAddress;

        NodeResources::new()
            .input(
                standard_resources::skin_matrices_buffer(),
                ResourceSpec::buffer(
                    (prepared.extracted.skin_matrices.len().max(1) * size_of::<[[f32; 4]; 4]>())
                        as BufferAddress,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .input(
                standard_resources::global_instance_buffer(),
                ResourceSpec::buffer(
                    prepared.instance_buffer_size as BufferAddress,
                    wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .input(
                standard_resources::mesh_metadata_buffer(),
                ResourceSpec::buffer(
                    metadata_buffer_size,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .output(
                standard_resources::directional_shadow_map(),
                ResourceSpec::Texture(TextureKey {
                    width: 2048,
                    height: 2048,
                    format: Some(Texture::DEPTH_FORMAT),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    layers: NUM_CASCADES as u32,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
            .output(
                standard_resources::point_shadow_map(),
                ResourceSpec::Texture(TextureKey {
                    width: 512,
                    height: 512,
                    format: Some(Texture::DEPTH_FORMAT),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    layers: (MAX_SHADOWED_POINT_LIGHTS * 6) as u32,
                    mip_levels: 1,
                    dimension: wgpu::TextureDimension::D2,
                }),
            )
            .output(
                standard_resources::shadow_cascade_buffer(),
                ResourceSpec::buffer(
                    size_of::<CascadeUniform>() as BufferAddress,
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .internal(
                standard_resources::directional_shadow_camera_buffer(),
                ResourceSpec::buffer(
                    directional_shadow_camera_buffer_size as BufferAddress,
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .internal(
                standard_resources::point_shadow_camera_buffer(),
                ResourceSpec::buffer(
                    point_shadow_camera_buffer_size as BufferAddress,
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .internal(
                standard_resources::shadow_cull_visible_instance_buffer(),
                ResourceSpec::buffer(
                    prepared.instance_buffer_size as BufferAddress,
                    wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .internal(
                standard_resources::shadow_cull_indirect_buffer(),
                ResourceSpec::buffer(
                    prepared.indirect_buffer_size as BufferAddress,
                    wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::INDIRECT
                        | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .internal(
                standard_resources::shadow_indirect_template_buffer(),
                ResourceSpec::buffer(
                    prepared.indirect_buffer_size as BufferAddress,
                    wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .internal(
                standard_resources::shadow_cull_params_uniform(),
                ResourceSpec::buffer(
                    size_of::<CullParams>() as BufferAddress,
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                ),
            )
    }

    fn run(&mut self, context: &mut FrameContext) {
        if context.prepared.instance_buffer_size == 0 {
            return;
        }

        let Some(first_3d_cam) = context
            .extracted
            .cameras
            .types
            .iter()
            .position(|t| *t == CameraType::D3)
        else {
            return;
        };

        let shadow_camera_layout = passes::ensure_shadow_camera_layout(context);
        let cull_layout = passes::ensure_shadow_pipelines(
            context,
            &mut self.pipeline,
            &mut self.cull_pipeline,
            &shadow_camera_layout,
        );
        let skin_bg = crate::render::render_graph::nodes::geometry::shared_mesh::get_skin_bind_group(context);

        let directional_shadow_camera_buffer =
            context.buffer(&standard_resources::directional_shadow_camera_buffer());
        let cascade_uniform_buffer = context.buffer(&standard_resources::shadow_cascade_buffer());
        uniforms::upload_directional_shadow_uniforms(
            context,
            first_3d_cam,
            &directional_shadow_camera_buffer.buffer,
            &cascade_uniform_buffer.buffer,
        );

        let point_shadow_camera_buffer =
            context.buffer(&standard_resources::point_shadow_camera_buffer());
        uniforms::upload_point_shadow_uniforms(context, &point_shadow_camera_buffer.buffer);

        let directional_shadow_map = context.texture(&standard_resources::directional_shadow_map());
        let point_shadow_map = context.texture(&standard_resources::point_shadow_map());

        let directional_shadow_camera_bind_group = passes::create_shadow_camera_bind_group(
            context,
            &shadow_camera_layout,
            &directional_shadow_camera_buffer,
            "directional shadow camera bind group",
        );
        let point_shadow_camera_bind_group = passes::create_shadow_camera_bind_group(
            context,
            &shadow_camera_layout,
            &point_shadow_camera_buffer,
            "point shadow camera bind group",
        );

        let total_instances = context.prepared.all_instances.len() as u32;
        let (shadow_indirect_template_buffer, shadow_cull_params_buffer) =
            uniforms::upload_shadow_cull_params(context, total_instances);

        let global_instance_buffer = context.buffer(&standard_resources::global_instance_buffer());
        let mesh_metadata_buffer = context.buffer(&standard_resources::mesh_metadata_buffer());
        let shadow_cull_visible_instance_buffer =
            context.buffer(&standard_resources::shadow_cull_visible_instance_buffer());
        let shadow_cull_indirect_buffer =
            context.buffer(&standard_resources::shadow_cull_indirect_buffer());

        let dir_shadow_cull_bg = passes::create_shadow_cull_bind_group(
            context,
            &cull_layout,
            &directional_shadow_camera_buffer,
            &mesh_metadata_buffer,
            &global_instance_buffer,
            &shadow_cull_visible_instance_buffer,
            &shadow_cull_indirect_buffer,
            &shadow_cull_params_buffer,
            "Directional Shadow Cull Bind Group",
        );
        let point_shadow_cull_bg = passes::create_shadow_cull_bind_group(
            context,
            &cull_layout,
            &point_shadow_camera_buffer,
            &mesh_metadata_buffer,
            &global_instance_buffer,
            &shadow_cull_visible_instance_buffer,
            &shadow_cull_indirect_buffer,
            &shadow_cull_params_buffer,
            "Point Shadow Cull Bind Group",
        );

        let indirect_buffer_size = context.prepared.indirect_buffer_size as BufferAddress;
        let draw_count = context.prepared.draw_counts.first().copied().unwrap_or(0);
        let has_directional_light = context.extracted.lights.directional_light.is_some();

        let shared = &*context.shared;
        let mesh_allocator = shared.imported_mesh_allocator.read().unwrap();
        let shadow_pipeline = self.pipeline.as_ref().unwrap();
        let cull_pipeline = self.cull_pipeline.as_ref().unwrap();
        let offset_unit = CameraUniform::get_uniform_offset_unit();

        // Draw directional shadow (multiple passes with GPU Frustum Culling + Indirect Draw)
        for cascade_idx in 0..NUM_CASCADES {
            let dynamic_offset = (cascade_idx as u32) * offset_unit;
            let should_draw = has_directional_light && total_instances > 0 && draw_count > 0;

            if should_draw {
                passes::cull_shadow_view(
                    context.encoder,
                    cull_pipeline,
                    &dir_shadow_cull_bg,
                    &shadow_indirect_template_buffer.buffer,
                    &shadow_cull_indirect_buffer.buffer,
                    indirect_buffer_size,
                    dynamic_offset,
                    total_instances,
                );
            }

            let cascade_view = directional_shadow_map.get_view(&wgpu::TextureViewDescriptor {
                label: Some("shadow cascade view"),
                format: Some(Texture::DEPTH_FORMAT),
                dimension: Some(wgpu::TextureViewDimension::D2),
                usage: Some(wgpu::TextureUsages::RENDER_ATTACHMENT),
                aspect: wgpu::TextureAspect::DepthOnly,
                base_mip_level: 0,
                mip_level_count: None,
                base_array_layer: cascade_idx as u32,
                array_layer_count: Some(1),
            });

            passes::render_shadow_pass(
                context.encoder,
                &format!("Directional Shadow Render Pass - Cascade {}", cascade_idx),
                &cascade_view.0,
                shadow_pipeline,
                &directional_shadow_camera_bind_group,
                &skin_bg,
                dynamic_offset,
                &mesh_allocator,
                &shadow_cull_visible_instance_buffer.buffer,
                &shadow_cull_indirect_buffer.buffer,
                draw_count,
                should_draw,
            );
        }

        // Draw point shadow (GPU Frustum Culling + Indirect Draw)
        let num_point_layers =
            (context.extracted.lights.point_lights.len() * 6).min(MAX_SHADOWED_POINT_LIGHTS * 6);
        for light_layer_idx in 0..num_point_layers {
            let dynamic_offset = (light_layer_idx as u32) * offset_unit;
            let should_draw = total_instances > 0 && draw_count > 0;

            if should_draw {
                passes::cull_shadow_view(
                    context.encoder,
                    cull_pipeline,
                    &point_shadow_cull_bg,
                    &shadow_indirect_template_buffer.buffer,
                    &shadow_cull_indirect_buffer.buffer,
                    indirect_buffer_size,
                    dynamic_offset,
                    total_instances,
                );
            }

            let psm_face_view = point_shadow_map.get_view(&wgpu::TextureViewDescriptor {
                label: Some("Point Shadow Face View"),
                format: Some(Texture::DEPTH_FORMAT),
                dimension: Some(wgpu::TextureViewDimension::D2),
                usage: Some(wgpu::TextureUsages::RENDER_ATTACHMENT),
                aspect: wgpu::TextureAspect::DepthOnly,
                base_mip_level: 0,
                mip_level_count: None,
                base_array_layer: light_layer_idx as u32,
                array_layer_count: Some(1),
            });

            passes::render_shadow_pass(
                context.encoder,
                "Point Shadow Render Pass",
                &psm_face_view.0,
                shadow_pipeline,
                &point_shadow_camera_bind_group,
                &skin_bg,
                dynamic_offset,
                &mesh_allocator,
                &shadow_cull_visible_instance_buffer.buffer,
                &shadow_cull_indirect_buffer.buffer,
                draw_count,
                should_draw,
            );
        }
    }
}
