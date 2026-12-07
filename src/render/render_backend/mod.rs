mod prepare;

use crate::render::egui_debug::EguiBackendRenderer;
use crate::render::material::{MaterialCache, MaterialUniform};
use crate::render::mesh_allocator::MeshAllocator;
use crate::render::render_graph::{AntiAliasingMode, RenderGraph, RenderGraphConfig};
use crate::render::render_world::Extracted;
use crate::render::sky::SkyImportedResources;
use crate::render::{
    InstanceRaw, MeshCache, MeshId, MeshMetadata,
    RenderContext, TextureCache, TextureId,
};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Default)]
pub struct PreparedFrame {
    pub(crate) extracted: Extracted,
    // Prepare materials ---------
    pub(crate) texture_index_map: HashMap<TextureId, u32>,
    pub(crate) material_uniforms: Vec<MaterialUniform>,
    pub(crate) bindless_texture_ids: Vec<TextureId>,
    // ---------------------------
    // Opaque Mesh instances (GPU Culling Path) -------------------
    pub(crate) all_instances: Vec<InstanceRaw>,
    pub(crate) prev_models: Vec<[[f32; 4]; 4]>,
    pub(crate) draw_counts: Vec<u32>,
    pub(crate) mesh_metadatas: Vec<MeshMetadata>,
    pub(crate) indirect_commands: Vec<wgpu::util::DrawIndexedIndirectArgs>,
    pub(crate) instance_buffer_size: usize,
    pub(crate) indirect_buffer_size: usize,
    // ---------------------------
    // Transparent Mesh instances (CPU Sorted Path) --------------
    pub(crate) sorted_transparent_instances: Vec<InstanceRaw>,
    pub(crate) transparent_draw_batches: Vec<TransparentBatch>,
    // ---------------------------
}

pub struct TransparentBatch {
    pub mesh_id: MeshId,
    pub instance_range: std::ops::Range<u32>,
}

pub(crate) enum RenderCommand {
    Render(
        Extracted,
        Vec<egui::ClippedPrimitive>,
        egui::TexturesDelta,
        f32,
    ),
    Resize(u32, u32),
    UpdateConfig(RenderGraphConfig),
    #[allow(dead_code)]
    Pick(u32, u32),
}

/// RenderGraph 与各 Node 在录制命令期间共享的持久化渲染资源与状态。
/// 从 `RenderBackend` 中拆出后，`RenderBackend::run` 可以同时可变借用
/// `self.render_graph` 和 `self.shared`，无需再用 `std::mem::take` 绕行。
pub struct RenderSharedResources {
    pub(crate) dummy_2d_view: wgpu::TextureView,
    pub(crate) dummy_cube_view: wgpu::TextureView,
    pub(crate) dummy_3d_view: wgpu::TextureView,
    pub(crate) imported_texture_cache: Arc<RwLock<TextureCache>>,
    pub(crate) imported_material_cache: Arc<RwLock<MaterialCache>>,
    pub(crate) sky_imported_resources: SkyImportedResources,
    pub(crate) imported_mesh_cache: Arc<RwLock<MeshCache>>,
    pub(crate) imported_mesh_allocator: Arc<RwLock<MeshAllocator>>,
    bind_group_layouts: HashMap<String, wgpu::BindGroupLayout>,

    // GPU Picking (1x1 async readback)
    pub(crate) pick_request: Option<(u32, u32)>,
    pub(crate) pick_staging_buffer: wgpu::Buffer,
    pub(crate) pick_mapped_flag: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) pick_in_flight: bool,
    pub(crate) pick_ready_to_map: bool,
    pub(crate) pick_pending_entities: Vec<u64>,
    pub(crate) pick_result_tx: std::sync::mpsc::Sender<Option<u64>>,
}

/// 运行在独立线程的渲染后端
pub struct RenderBackend {
    pub(crate) surface: wgpu::Surface<'static>,
    pub(crate) egui_backend_renderer: Option<EguiBackendRenderer>,
    /// 当前启用的渲染图配置
    pub(crate) active_config: RenderGraphConfig,
    /// 当前启用的 3D 摄像机状态
    pub(crate) active_has_3d: bool,
    /// 渲染图，各帧共享
    pub(crate) render_graph: RenderGraph,
    /// 供 RenderGraph 节点访问的共享渲染资源与状态
    pub(crate) shared: RenderSharedResources,

    // GPU Profiling (Multi-buffered)
    timestamp_query_set: Option<wgpu::QuerySet>,
    timestamp_resolve_buffer: Option<wgpu::Buffer>,
    timestamp_destination_buffers: Vec<wgpu::Buffer>,
    timestamp_mapped_flags: Vec<Arc<std::sync::atomic::AtomicBool>>,
    timestamp_active: Vec<bool>, // 新增：追踪缓冲区是否正在被 GPU 或 CPU 使用
    current_timestamp_index: usize,
}

impl RenderBackend {
    pub fn new(
        render_server: &RenderContext,
        surface: wgpu::Surface<'static>,
        imported_texture_cache: Arc<RwLock<TextureCache>>,
        imported_mesh_cache: Arc<RwLock<MeshCache>>,
        imported_material_cache: Arc<RwLock<MaterialCache>>,
        imported_mesh_allocator: Arc<RwLock<MeshAllocator>>,
        pick_result_tx: std::sync::mpsc::Sender<Option<u64>>,
    ) -> Self {
        let surface_format = render_server.surface_config.format;
        let egui_backend_renderer = Some(EguiBackendRenderer::new(
            &render_server.device,
            surface_format,
        ));
        let sky_imported_resources = SkyImportedResources::new();

        let dummy_2d_texture = render_server
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("dummy 2d texture"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });

        let dummy_cube_texture = render_server
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("dummy cube texture"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });

        let dummy_3d_texture = render_server
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("dummy 3d texture"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });

        let dummy_2d_view = dummy_2d_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let dummy_cube_view = dummy_cube_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let dummy_3d_view = dummy_3d_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D3),
            ..Default::default()
        });

        let active_config = RenderGraphConfig::default();
        let active_has_3d = true;
        let render_graph =
            RenderGraph::build_from_config_and_camera(active_config.clone(), active_has_3d);

        // --- GPU Profiling Setup ---
        let mut timestamp_query_set = None;
        let mut timestamp_resolve_buffer = None;
        let mut timestamp_destination_buffers = Vec::new();
        let mut timestamp_mapped_flags = Vec::new();
        let mut timestamp_active = Vec::new();

        let has_basic_query = render_server
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY);
        let has_encoder_query = render_server
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

        if has_basic_query && has_encoder_query {
            log::info!("GPU Profiling: Enabled (using hardware timestamps)");
            timestamp_query_set = Some(render_server.device.create_query_set(
                &wgpu::QuerySetDescriptor {
                    label: Some("timestamp query set"),
                    count: 2,
                    ty: wgpu::QueryType::Timestamp,
                },
            ));

            timestamp_resolve_buffer =
                Some(render_server.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("timestamp resolve buffer"),
                    size: 16,
                    usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }));

            for i in 0..render_server.frames_in_flight {
                timestamp_destination_buffers.push(render_server.device.create_buffer(
                    &wgpu::BufferDescriptor {
                        label: Some(&format!("timestamp destination buffer {}", i)),
                        size: 16,
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    },
                ));
                timestamp_mapped_flags.push(Arc::new(std::sync::atomic::AtomicBool::new(false)));
                timestamp_active.push(false);
            }
        } else {
            log::warn!("GPU Profiling: Disabled (hardware doesn't support TIMESTAMP_QUERY_INSIDE_ENCODERS)");
        }

        let pick_staging_buffer = render_server.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GPU Pick Staging Buffer"),
            size: wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Self {
            surface,
            egui_backend_renderer,
            active_config,
            active_has_3d,
            render_graph,
            shared: RenderSharedResources {
                dummy_2d_view,
                dummy_cube_view,
                dummy_3d_view,
                imported_texture_cache,
                imported_material_cache,
                sky_imported_resources,
                imported_mesh_cache,
                imported_mesh_allocator,
                bind_group_layouts: Default::default(),
                pick_request: None,
                pick_staging_buffer,
                pick_mapped_flag: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                pick_in_flight: false,
                pick_ready_to_map: false,
                pick_pending_entities: Vec::new(),
                pick_result_tx,
            },
            timestamp_query_set,
            timestamp_resolve_buffer,
            timestamp_destination_buffers,
            timestamp_mapped_flags,
            timestamp_active,
            current_timestamp_index: 0,
        }
    }

    /// 动态更新渲染图配置。若配置发生变更，则按新配置重新组装拓扑结构。
    pub fn set_render_config(&mut self, config: RenderGraphConfig) {
        self.set_render_config_and_camera(config, self.active_has_3d);
    }

    /// 动态更新渲染图配置与 3D 摄像机状态。若配置或 3D 状态发生变更，则重新组装拓扑结构。
    pub fn set_render_config_and_camera(&mut self, config: RenderGraphConfig, has_3d: bool) {
        if self.active_config != config || self.active_has_3d != has_3d {
            log::info!(
                "Rebuilding RenderGraph with config: {:?}, has_3d: {}",
                config,
                has_3d
            );
            self.render_graph = RenderGraph::build_from_config_and_camera(config.clone(), has_3d);
            self.active_config = config;
            self.active_has_3d = has_3d;
        }
    }

    pub fn run(
        &mut self,
        render_context: &RenderContext,
        mut extracted: Extracted,
        tris: Vec<egui::ClippedPrimitive>,
        textures_delta: egui::TexturesDelta,
        scale_factor: f32,
    ) {
        if let Some(renderer) = &mut self.egui_backend_renderer {
            renderer.receive_textures_delta(textures_delta);
        }

        let has_3d = extracted
            .cameras
            .types
            .iter()
            .any(|t| *t == crate::render::camera::CameraType::D3);

        let target_config = if has_3d {
            extracted.render_config.clone()
        } else {
            let mut cfg = extracted.render_config.clone();
            cfg.aa_mode = match cfg.aa_mode {
                AntiAliasingMode::Taa => AntiAliasingMode::None,
                AntiAliasingMode::TaaAndFxaa => AntiAliasingMode::Fxaa,
                other => other,
            };
            cfg
        };

        self.set_render_config_and_camera(target_config, has_3d);

        // 处理旧数据并释放缓冲区
        self.process_timestamps(render_context);
        self.shared.process_pick_readback();

        if self.shared.pick_request.is_none() {
            self.shared.pick_request = extracted.pick_request;
        }
        if !has_3d {
            self.shared.pick_request = None;
        }

        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) => texture,
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                // 不要在这里调用 configure，因为 texture 还没有被释放。
                // 次优状态下依然可以渲染，配置留给专门的 Resize 指令即可。
                texture
            }
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface
                    .configure(&render_context.device, &render_context.surface_config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                log::error!("WGPU Surface Validation Error");
                return;
            }
        };

        let final_output_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        // 正确记录 CPU Render 实际耗时（排除在 get_current_texture 中等待垂直同步的阻塞时间）
        let cpu_render_start = std::time::Instant::now();

        // 1. Prepare frame data
        let prepared_frame = self.prepare(render_context, &mut extracted);

        // 2. Run graph and record render commands
        let cmd_buf = self.render_graph.run(
            render_context,
            &mut self.shared,
            &prepared_frame,
            &final_output_view,
        );

        // 3. Render Egui Debug UI
        let egui_cmd_bufs = if let Some(renderer) = &mut self.egui_backend_renderer {
            Some(renderer.render(
                &render_context.device,
                &render_context.queue,
                &final_output_view,
                (
                    surface_texture.texture.width(),
                    surface_texture.texture.height(),
                ),
                scale_factor,
                &tris,
            ))
        } else {
            None
        };

        // 记录 CPU Render Time (仅包含命令录制和数据准备，不包含 GPU 等待)
        render_context.render_cpu_time.store(
            cpu_render_start.elapsed().as_nanos() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );

        // --- 提交渲染工作和时间戳解析 ---
        let mut submission = Vec::new();
        let mut timestamp_recorded = false;

        if let (Some(query_set), Some(resolve_buf)) =
            (&self.timestamp_query_set, &self.timestamp_resolve_buffer)
        {
            // 关键修复：只有当缓冲区不处于 Active (映射中) 时才使用它
            if !self.timestamp_active[self.current_timestamp_index] {
                // 1. 创建起始时间戳
                let mut start_encoder =
                    render_context
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("GPU Start Timer"),
                        });
                start_encoder.write_timestamp(query_set, 0);
                submission.push(start_encoder.finish());

                // 2. 加入主渲染任务
                submission.push(cmd_buf);
                if let Some(mut egui_bufs) = egui_cmd_bufs {
                    submission.append(&mut egui_bufs);
                }

                // 3. 创建结束时间戳并解析
                let mut end_encoder =
                    render_context
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("GPU End Timer"),
                        });
                end_encoder.write_timestamp(query_set, 1);

                let dest_buf = &self.timestamp_destination_buffers[self.current_timestamp_index];
                end_encoder.resolve_query_set(query_set, 0..2, resolve_buf, 0);
                end_encoder.copy_buffer_to_buffer(resolve_buf, 0, dest_buf, 0, 16);
                submission.push(end_encoder.finish());

                self.timestamp_active[self.current_timestamp_index] = true;
                timestamp_recorded = true;
            } else {
                submission.push(cmd_buf);
                if let Some(mut egui_bufs) = egui_cmd_bufs {
                    submission.append(&mut egui_bufs);
                }
            }
        } else {
            submission.push(cmd_buf);
            if let Some(mut egui_bufs) = egui_cmd_bufs {
                submission.append(&mut egui_bufs);
            }
        }

        for cmd_buf in submission {
            render_context.queue.submit(std::iter::once(cmd_buf));
        }
        render_context.queue.present(surface_texture);

        if timestamp_recorded {
            let dest_buf = &self.timestamp_destination_buffers[self.current_timestamp_index];
            let flag = self.timestamp_mapped_flags[self.current_timestamp_index].clone();

            dest_buf
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    if result.is_ok() {
                        flag.store(true, std::sync::atomic::Ordering::Release);
                    }
                });

            self.current_timestamp_index =
                (self.current_timestamp_index + 1) % self.timestamp_destination_buffers.len();
        }

        if self.shared.pick_ready_to_map {
            self.shared.pick_ready_to_map = false;
            self.shared.pick_in_flight = true;
            let flag = self.shared.pick_mapped_flag.clone();
            self.shared
                .pick_staging_buffer
                .slice(0..4)
                .map_async(wgpu::MapMode::Read, move |result| {
                    if result.is_ok() {
                        flag.store(true, std::sync::atomic::Ordering::Release);
                    }
                });
        }

        // 必须调用 poll(Poll) 来推进异步映射的进度，但这不会阻塞线程
        let _ = render_context.device.poll(wgpu::PollType::Poll);

        render_context
            .render_frame_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl RenderSharedResources {
    pub(crate) fn process_pick_readback(&mut self) {
        if self
            .pick_mapped_flag
            .load(std::sync::atomic::Ordering::Acquire)
        {
            let pick_id = {
                let slice = self.pick_staging_buffer.slice(0..4);
                let data = slice
                    .get_mapped_range()
                    .expect("Failed to get mapped range");
                u32::from_le_bytes([data[0], data[1], data[2], data[3]])
            };
            self.pick_staging_buffer.unmap();
            self.pick_mapped_flag
                .store(false, std::sync::atomic::Ordering::Release);
            self.pick_in_flight = false;

            let entity_bits = if pick_id == 0 {
                None
            } else {
                self.pick_pending_entities
                    .get((pick_id - 1) as usize)
                    .copied()
            };
            log::info!("[Pick] Readback pick_id={} -> entity_bits={:?}", pick_id, entity_bits);
            let _ = self.pick_result_tx.send(entity_bits);
        }
    }
}

impl RenderBackend {
    fn process_timestamps(&mut self, render_context: &RenderContext) {
        // 检查所有缓冲区，看看哪个已经准备好读取了
        for (i, buffer) in self.timestamp_destination_buffers.iter().enumerate() {
            let flag = &self.timestamp_mapped_flags[i];

            if flag.load(std::sync::atomic::Ordering::Acquire) {
                let slice = buffer.slice(..);
                {
                    let data = slice
                        .get_mapped_range()
                        .expect("Failed to get mapped range");
                    let timestamps: &[u64] = bytemuck::cast_slice(&data[..]);
                    if timestamps.len() >= 2 {
                        let diff = timestamps[1].wrapping_sub(timestamps[0]);
                        let period = render_context.queue.get_timestamp_period();
                        let gpu_nanos = diff as f64 * period as f64;
                        render_context
                            .gpu_time
                            .store(gpu_nanos as u64, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                buffer.unmap();
                flag.store(false, std::sync::atomic::Ordering::Release);
                self.timestamp_active[i] = false; // 释放标志，该缓冲区现在可以再次被 GPU 使用
            }
        }
    }
}

impl RenderSharedResources {
    pub(crate) fn setup_layouts(&mut self, render_context: &RenderContext) {
        if self
            .get_bind_group_layout("bindless_bind_group_layout")
            .is_some()
        {
            return;
        }

        let bindless_bind_group_layout =
            render_context
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                multisampled: false,
                                view_dimension: wgpu::TextureViewDimension::D2,
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            },
                            count: std::num::NonZeroU32::new(1024),
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                    label: Some("bindless bind group layout"),
                });

        self.add_bind_group_layout("bindless_bind_group_layout", bindless_bind_group_layout);

        let skin_bind_group_layout =
            render_context
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                    label: Some("skin bind group layout"),
                });

        self.add_bind_group_layout("skin_bind_group_layout", skin_bind_group_layout);

        let prev_models_bind_group_layout =
            render_context
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                    label: Some("prev models bind group layout"),
                });

        self.add_bind_group_layout("prev_models_bind_group_layout", prev_models_bind_group_layout);
    }

    // 固定资源存取

    pub fn add_bind_group_layout(
        &mut self,
        name: impl Into<String>,
        layout: wgpu::BindGroupLayout,
    ) {
        self.bind_group_layouts.insert(name.into(), layout);
    }

    pub fn get_bind_group_layout(&self, name: &str) -> Option<&wgpu::BindGroupLayout> {
        self.bind_group_layouts.get(name)
    }
}
