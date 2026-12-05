use crate::render::camera::{CameraType, CameraUniform};
use crate::render::light::{CascadeUniform, NUM_CASCADES};
use crate::render::render_backend::PreparedFrame;
use crate::render::render_graph::nodes::culling::{
    create_cull_pipeline, get_or_create_cull_bind_group_layout, CullParams,
};
use crate::render::render_graph::{standard_resources, FrameContext, Node, SamplerKey};
use crate::render::vertex::{Vertex3d, VertexBuffer};
use crate::render::{create_render_pipeline, InstanceRaw};
use glam::{Mat4, Vec3};
use std::any::Any;
use wgpu::BufferAddress;

pub struct ShadowNode {
    pipeline: Option<wgpu::RenderPipeline>,
    cull_pipeline: Option<wgpu::ComputePipeline>,
}

impl Default for ShadowNode {
    fn default() -> Self {
        Self {
            pipeline: None,
            cull_pipeline: None,
        }
    }
}

impl Node for ShadowNode {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn node_resources(
        &self,
        prepared: &PreparedFrame,
    ) -> crate::render::render_graph::resource::NodeResources {
        use crate::render::light::{MAX_SHADOWED_POINT_LIGHTS, NUM_CASCADES};
        use crate::render::render_graph::resource::{ResourceSpec, TextureKey};
        use crate::render::render_graph::standard_resources;
        use crate::render::Texture;

        let offset_unit = CameraUniform::get_uniform_offset_unit();
        let directional_shadow_camera_buffer_size = offset_unit * NUM_CASCADES as u32;
        let point_shadow_camera_buffer_size = offset_unit * (MAX_SHADOWED_POINT_LIGHTS * 6) as u32;
        let metadata_buffer_size = (prepared.mesh_metadatas.len()
            * size_of::<crate::render::mesh::MeshMetadata>())
            as BufferAddress;

        crate::render::render_graph::resource::NodeResources::new()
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
        use crate::render::light::MAX_SHADOWED_POINT_LIGHTS;
        use crate::render::Texture;

        if context.prepared.instance_buffer_size == 0 {
            return;
        }

        let device = &context.render_context.device;

        // This is the same as the main camera bind group layout,
        // but prepare_view node is not guaranteed to run before this node.
        // So we make a dedicated layout for the shadow camera.
        if context
            .backend
            .get_bind_group_layout("shadow_camera_bind_group_layout")
            .is_none()
        {
            let shadow_camera_bind_group_layout = device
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

            context.backend.add_bind_group_layout(
                "shadow_camera_bind_group_layout",
                shadow_camera_bind_group_layout,
            );
        }

        let shadow_camera_bind_group_layout = context
            .backend
            .get_bind_group_layout("shadow_camera_bind_group_layout")
            .unwrap()
            .clone();

        if self.pipeline.is_none() {
            let skin_layout = context
                .backend
                .get_bind_group_layout("skin_bind_group_layout")
                .unwrap()
                .clone();

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Shadow Pipeline Layout"),
                bind_group_layouts: &[
                    Some(&shadow_camera_bind_group_layout),
                    Some(&skin_layout),
                ],
                immediate_size: 0,
            });

            let source = include_str!("../../../shaders/shadow.wgsl")
                .replace("#import eureka::camera::Camera", crate::render::camera::CAMERA_STRUCT_WGSL);

            let shader = wgpu::ShaderModuleDescriptor {
                label: Some("shadow shader"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            };

            let pipeline = create_render_pipeline(
                device,
                &pipeline_layout,
                None,
                Some(Texture::DEPTH_FORMAT),
                &[Some(Vertex3d::desc()), Some(InstanceRaw::desc())],
                shader,
                "Shadow Pipeline",
                false,
                Some(wgpu::Face::Front),
            );

            self.pipeline = Some(pipeline);
        }

        let skin_bg = super::shared_mesh::get_skin_bind_group(context);

        let first_3d_cam = context
            .extracted
            .cameras
            .types
            .iter()
            .position(|t| *t == CameraType::D3);

        if first_3d_cam == None {
            return;
        }

        let offset_unit = CameraUniform::get_uniform_offset_unit();

        let directional_shadow_camera_buffer =
            context.buffer(&standard_resources::directional_shadow_camera_buffer());

        let cascade_uniform_buffer = context.buffer(&standard_resources::shadow_cascade_buffer());

        // Prepare directional shadow uniforms
        if let (Some(directional_light), Some(camera_idx)) =
            (&context.extracted.lights.directional_light, first_3d_cam)
        {
            let camera_uniform = context.extracted.cameras.uniforms[camera_idx];
            let light_dir = Vec3::from_array(directional_light.direction).normalize();

            // 视锥体分割距离
            let near = 0.1;
            let far = 100.0;
            let cascade_splits = [near, 10.0, 35.0, far];

            // 必须使用未抖动的主相机 view 和 proj
            let inv_view_proj_mat = Mat4::from_cols_array_2d(&camera_uniform.inv_unjittered_view_proj);
            let inv_unjittered_proj = Mat4::from_cols_array_2d(&camera_uniform.unjittered_proj).inverse();
            let actual_near = -inv_unjittered_proj.project_point3(Vec3::new(0.0, 0.0, 1.0)).z;
            let camera_pos = Vec3::new(
                camera_uniform.view_position[0],
                camera_uniform.view_position[1],
                camera_uniform.view_position[2],
            );

            // Reverse-Z + Infinite Far: z_ndc = 1.0 is the near plane; unprojecting z_ndc = 0.0 would divide by 0.
            let near_ndc_corners = [
                Vec3::new(-1.0, 1.0, 1.0),
                Vec3::new(1.0, 1.0, 1.0),
                Vec3::new(1.0, -1.0, 1.0),
                Vec3::new(-1.0, -1.0, 1.0),
            ];
            let mut near_world_corners = [Vec3::ZERO; 4];
            for j in 0..4 {
                near_world_corners[j] = inv_view_proj_mat.project_point3(near_ndc_corners[j]);
            }

            let mut shadow_camera_uniforms = Vec::new();
            let mut cascade_uniform = CascadeUniform::default();
            cascade_uniform.splits = [cascade_splits[1], cascade_splits[2], cascade_splits[3], 0.0];

            for i in 0..NUM_CASCADES {
                let split_near = cascade_splits[i];
                let split_far = cascade_splits[i + 1];

                let mut world_corners = [Vec3::ZERO; 8];
                for j in 0..4 {
                    let ray = near_world_corners[j] - camera_pos;
                    world_corners[j] = camera_pos + ray * (split_near / actual_near);
                    world_corners[j + 4] = camera_pos + ray * (split_far / actual_near);
                }

                // 稳定化级联：计算包围球中心
                let mut center = Vec3::ZERO;
                for j in 0..8 {
                    center += world_corners[j];
                }
                center /= 8.0;

                // 稳定化级联：计算包围球半径
                let mut radius = 0.0f32;
                for j in 0..8 {
                    let distance = (world_corners[j] - center).length();
                    radius = radius.max(distance);
                }
                radius = (radius * 1.1).ceil(); // 稍微扩大并取整以稳定像素

                // 灯光相机观察矩阵：将眼睛退后足够远，以防遮挡物被切
                // 增加对垂直灯光方向的处理，防止 look_at_rh 产生 NaN
                let mut light_up = Vec3::Y;
                if light_dir.dot(light_up).abs() > 0.99 {
                    light_up = Vec3::Z;
                }

                let light_view =
                    Mat4::look_at_rh(center - light_dir * radius * 2.0, center, light_up);

                // Reverse-Z: swap near and far so 0.0 -> 1.0 and radius * 4.0 -> 0.0
                let light_proj =
                    Mat4::orthographic_rh(-radius, radius, -radius, radius, radius * 4.0, 0.0);
                let view_proj = light_proj * light_view;

                shadow_camera_uniforms.push(CameraUniform {
                    view_position: [center.x, center.y, center.z, 1.0],
                    view: light_view.to_cols_array_2d(),
                    proj: light_proj.to_cols_array_2d(),
                    view_proj: view_proj.to_cols_array_2d(),
                    unjittered_proj: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    unjittered_view_proj: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    inv_proj: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    inv_view: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    inv_view_proj: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    inv_unjittered_view_proj: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    prev_view_proj: Mat4::IDENTITY.to_cols_array_2d(), // Unused
                    jitter: [0.0; 4],
                    ssao_enabled: 0,
                    volumetric_enabled: 0,
                    taa_enabled: 0,
                    ssr_enabled: 0,
                    ssgi_enabled: 0,
                    frame_count: 0,
                    _pad: [0; 2],
                });

                cascade_uniform.view_proj[i] = view_proj.to_cols_array_2d();
            }

            let directional_shadow_camera_buffer_size = offset_unit * NUM_CASCADES as u32;

            // 写入缓冲区逻辑保持不变
            let mut shadow_camera_data = vec![0u8; directional_shadow_camera_buffer_size as usize];
            for i in 0..NUM_CASCADES {
                let bytes = bytemuck::bytes_of(&shadow_camera_uniforms[i]);
                let offset = i * offset_unit as usize;
                shadow_camera_data[offset..offset + bytes.len()].copy_from_slice(bytes);
            }

            context.render_context.queue.write_buffer(
                &directional_shadow_camera_buffer.buffer,
                0,
                &shadow_camera_data,
            );

            context.render_context.queue.write_buffer(
                &cascade_uniform_buffer.buffer,
                0,
                bytemuck::bytes_of(&cascade_uniform),
            );
        }

        // Update point shadow buffers

        let point_shadow_camera_buffer =
            context.buffer(&standard_resources::point_shadow_camera_buffer());

        let point_shadow_camera_bind_group = context.create_bind_group(
            "shadow_camera_bind_group_layout",
            vec![point_shadow_camera_buffer.id],
            |ctx| {
                ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    layout: &shadow_camera_bind_group_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &point_shadow_camera_buffer.buffer,
                            offset: 0,
                            size: Some(
                                wgpu::BufferSize::new(size_of::<CameraUniform>() as u64).unwrap(),
                            ),
                        }),
                    }],
                    label: Some("point shadow camera bind group"),
                })
            },
        );

        // Upload data
        {
            let mut point_camera_uniforms =
                vec![CameraUniform::default(); MAX_SHADOWED_POINT_LIGHTS * 6];
            // render_resources.point_shadow_view_projs.clear();

            for (i, light) in context.extracted.lights.point_lights.iter().enumerate() {
                if i >= MAX_SHADOWED_POINT_LIGHTS {
                    break;
                }
                let light_pos = Vec3::from_array(light.position);
                let point_light_proj = wgpu_perspective(light.shadow_near, light.shadow_far);

                for face in 0..6 {
                    let (target, up) = crate::render::light::POINT_SHADOW_FACES[face];
                    let light_view = Mat4::look_at_rh(light_pos, light_pos + target, up);
                    let view_proj = point_light_proj * light_view;

                    point_camera_uniforms[i * 6 + face] = CameraUniform {
                        view_position: [light_pos.x, light_pos.y, light_pos.z, 1.0],
                        view: light_view.to_cols_array_2d(),
                        proj: point_light_proj.to_cols_array_2d(),
                        view_proj: view_proj.to_cols_array_2d(),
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
                    };
                    // render_resources.point_shadow_view_projs.push(view_proj);
                }
            }

            let point_shadow_camera_buffer_size =
                offset_unit * (MAX_SHADOWED_POINT_LIGHTS * 6) as u32;

            let mut point_shadow_camera_data = vec![0u8; point_shadow_camera_buffer_size as usize];
            for i in 0..(MAX_SHADOWED_POINT_LIGHTS * 6) {
                let bytes = bytemuck::bytes_of(&point_camera_uniforms[i]);
                let offset = i * (offset_unit as usize);
                point_shadow_camera_data[offset..offset + bytes.len()].copy_from_slice(bytes);
            }
            context.render_context.queue.write_buffer(
                &point_shadow_camera_buffer.buffer,
                0,
                &point_shadow_camera_data,
            );
        }

        let directional_shadow_map = context.texture(&standard_resources::directional_shadow_map());
        let point_shadow_map = context.texture(&standard_resources::point_shadow_map());

        let directional_shadow_camera_bind_group = context.create_bind_group(
            "shadow_camera_bind_group_layout",
            vec![directional_shadow_camera_buffer.id],
            |ctx| {
                ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    layout: &shadow_camera_bind_group_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &directional_shadow_camera_buffer.buffer,
                            offset: 0,
                            size: Some(
                                wgpu::BufferSize::new(size_of::<CameraUniform>() as u64).unwrap(),
                            ),
                        }),
                    }],
                    label: Some("directional shadow camera bind group"),
                })
            },
        );

        if context.prepared.instance_buffer_size == 0 {
            return;
        }

        let cull_bind_group_layout = get_or_create_cull_bind_group_layout(context);
        if self.cull_pipeline.is_none() {
            self.cull_pipeline = Some(create_cull_pipeline(
                &context.render_context.device,
                &cull_bind_group_layout,
            ));
        }

        let total_instances = context.prepared.all_instances.len() as u32;
        let shadow_indirect_template_buffer =
            context.buffer(&standard_resources::shadow_indirect_template_buffer());
        context.render_context.queue.write_buffer(
            &shadow_indirect_template_buffer.buffer,
            0,
            bytemuck::cast_slice(&context.prepared.indirect_commands),
        );

        let shadow_cull_params_buffer =
            context.buffer(&standard_resources::shadow_cull_params_uniform());
        let cull_params = CullParams {
            total_instances,
            screen_width: 0,
            screen_height: 0,
            max_mip_level: 0,
            depth_mode: 1, // Reverse-Z
            use_hiz: 0,
            frustum_only: 1, // Shadow pass: only frustum culling
            _pad1: 0,
        };
        context.render_context.queue.write_buffer(
            &shadow_cull_params_buffer.buffer,
            0,
            bytemuck::cast_slice(&[cull_params]),
        );

        let global_instance_buffer = context.buffer(&standard_resources::global_instance_buffer());
        let mesh_metadata_buffer = context.buffer(&standard_resources::mesh_metadata_buffer());
        let shadow_cull_visible_instance_buffer =
            context.buffer(&standard_resources::shadow_cull_visible_instance_buffer());
        let shadow_cull_indirect_buffer =
            context.buffer(&standard_resources::shadow_cull_indirect_buffer());
        let hiz_view = context.backend.dummy_2d_view.clone();
        let hiz_sampler = context.get_sampler(SamplerKey::nearest_clamp());

        let create_shadow_cull_bg =
            |context: &mut FrameContext,
             camera_buf: &crate::render::render_graph::PooledBuffer,
             label: &'static str| {
                context.create_bind_group(
                    "cull_bind_group_layout",
                    vec![
                        camera_buf.id,
                        mesh_metadata_buffer.id,
                        global_instance_buffer.id,
                        shadow_cull_visible_instance_buffer.id,
                        shadow_cull_indirect_buffer.id,
                        shadow_cull_params_buffer.id,
                        0u64,
                    ],
                    |ctx| {
                        ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            layout: &cull_bind_group_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                        buffer: &camera_buf.buffer,
                                        offset: 0,
                                        size: Some(
                                            wgpu::BufferSize::new(size_of::<CameraUniform>() as u64)
                                                .unwrap(),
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
                                    resource: shadow_cull_visible_instance_buffer
                                        .buffer
                                        .as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 4,
                                    resource: shadow_cull_indirect_buffer
                                        .buffer
                                        .as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 5,
                                    resource: shadow_cull_params_buffer.buffer.as_entire_binding(),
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
            };

        let dir_shadow_cull_bg = create_shadow_cull_bg(
            context,
            &directional_shadow_camera_buffer,
            "Directional Shadow Cull Bind Group",
        );
        let point_shadow_cull_bg = create_shadow_cull_bg(
            context,
            &point_shadow_camera_buffer,
            "Point Shadow Cull Bind Group",
        );

        let indirect_buffer_size = context.prepared.indirect_buffer_size as BufferAddress;
        let draw_count = context.prepared.draw_counts.first().copied().unwrap_or(0);
        let has_directional_light = context.extracted.lights.directional_light.is_some();

        let backend = &*context.backend;
        let mesh_allocator = backend.imported_mesh_allocator.read().unwrap();
        let shadow_pipeline = self.pipeline.as_ref().unwrap();
        let cull_pipeline = self.cull_pipeline.as_ref().unwrap();

        let offset_unit = CameraUniform::get_uniform_offset_unit();

        // Draw directional shadow (multiple passes with GPU Frustum Culling + Indirect Draw)
        for cascade_idx in 0..NUM_CASCADES {
            let dynamic_offset = (cascade_idx as u32) * offset_unit;
            let should_draw = has_directional_light && total_instances > 0 && draw_count > 0;

            if should_draw {
                cull_shadow_view(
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
                base_array_layer: cascade_idx as u32, // Change layer
                array_layer_count: Some(1),
            });

            render_shadow_pass(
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
                cull_shadow_view(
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

            render_shadow_pass(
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

#[allow(clippy::too_many_arguments)]
fn cull_shadow_view(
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
fn render_shadow_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    depth_view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    camera_bind_group: &wgpu::BindGroup,
    skin_bind_group: &wgpu::BindGroup,
    dynamic_offset: u32,
    mesh_allocator: &crate::render::mesh_allocator::MeshAllocator,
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

fn wgpu_perspective(near: f32, _far: f32) -> Mat4 {
    // Reverse-Z + Infinite Far: maps near -> 1.0, inf -> 0.0
    Mat4::perspective_infinite_reverse_rh(90.0f32.to_radians(), 1.0f32, near)
}
