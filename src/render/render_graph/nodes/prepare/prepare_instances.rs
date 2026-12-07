use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::{standard_resources, FrameContext, Node, ResourceSpec};
use std::any::Any;
use wgpu::BufferAddress;

#[derive(Default)]
pub struct PrepareInstancesNode;

impl Node for PrepareInstancesNode {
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
        let metadata_buffer_size = (prepared.mesh_metadatas.len()
            * size_of::<crate::render::mesh::MeshMetadata>())
            as BufferAddress;
        let skin_buffer_size = (prepared.extracted.skin_matrices.len().max(1)
            * size_of::<[[f32; 4]; 4]>()) as BufferAddress;
        let prev_models_buffer_size =
            (prepared.prev_models.len().max(1) * size_of::<[[f32; 4]; 4]>()) as BufferAddress;

        crate::render::render_graph::resource::NodeResources::new()
            .output(
                standard_resources::global_instance_buffer(), // 未经过 culling 的 instance 数据
                ResourceSpec::buffer(
                    prepared.instance_buffer_size as u64,
                    wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .output(
                standard_resources::mesh_metadata_buffer(),
                ResourceSpec::buffer(
                    metadata_buffer_size as u64,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .output(
                standard_resources::skin_matrices_buffer(),
                ResourceSpec::buffer(
                    skin_buffer_size,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
            .output(
                standard_resources::prev_models_buffer(),
                ResourceSpec::buffer(
                    prev_models_buffer_size,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
            )
    }

    fn run(&mut self, context: &mut FrameContext) {
        let skin_matrices_buffer = context.buffer(&standard_resources::skin_matrices_buffer());
        if context.extracted.skin_matrices.is_empty() {
            let identity = glam::Mat4::IDENTITY.to_cols_array_2d();
            context.render_context.queue.write_buffer(
                &skin_matrices_buffer.buffer,
                0,
                bytemuck::bytes_of(&identity),
            );
        } else {
            context.render_context.queue.write_buffer(
                &skin_matrices_buffer.buffer,
                0,
                bytemuck::cast_slice(&context.extracted.skin_matrices),
            );
        }

        let prev_models_buffer = context.buffer(&standard_resources::prev_models_buffer());
        if context.prepared.prev_models.is_empty() {
            let identity = glam::Mat4::IDENTITY.to_cols_array_2d();
            context.render_context.queue.write_buffer(
                &prev_models_buffer.buffer,
                0,
                bytemuck::bytes_of(&identity),
            );
        } else {
            context.render_context.queue.write_buffer(
                &prev_models_buffer.buffer,
                0,
                bytemuck::cast_slice(&context.prepared.prev_models),
            );
        }

        if context.prepared.instance_buffer_size == 0 {
            return;
        }

        let global_instance_buffer = context.buffer(&standard_resources::global_instance_buffer());
        let mesh_metadata_buffer = context.buffer(&standard_resources::mesh_metadata_buffer());

        context.render_context.queue.write_buffer(
            &global_instance_buffer.buffer,
            0,
            bytemuck::cast_slice(&context.prepared.all_instances),
        );

        context.render_context.queue.write_buffer(
            &mesh_metadata_buffer.buffer,
            0,
            bytemuck::cast_slice(&context.prepared.mesh_metadatas),
        );
    }
}
