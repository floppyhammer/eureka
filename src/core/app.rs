use std::sync::Arc;

use crate::core::time::Time;
use winit::dpi::{LogicalSize, PhysicalSize, Size};
use winit::{
    application::ApplicationHandler,
    event::*,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowAttributes, WindowId},
};

// Import local crates.
use crate::asset::AssetServer;
use crate::core::singleton::Singletons;
use crate::render::render_world::{RenderCommand, RenderWorld};
use crate::render::RenderContext;
use crate::scene::World;
use crate::text::FontServer;
use crate::window::InputServer;

const INITIAL_WINDOW_WIDTH: u32 = 1280;
const INITIAL_WINDOW_HEIGHT: u32 = 720;

pub struct App {
    window: Option<Arc<Window>>,
    window_size: LogicalSize<u32>,
    scale_factor: f64,
    pub world: World,
    pub render_world: Option<RenderWorld>,
    pub singletons: Option<Singletons>,
    pub(crate) egui_main: Option<crate::render::egui_debug::EguiMain>,
    initialized: bool,
    /// We keep the event loop in an option to take it when running.
    event_loop: Option<EventLoop<()>>,
    /// Callback for user setup logic after initialization.
    setup_callback: Option<Box<dyn FnOnce(&mut App)>>,
    /// Callback for user-defined update logic, called every frame after the world update.
    update_callbacks: Vec<Box<dyn FnMut(&mut App, f32)>>,
    /// 逻辑更新累加器，用于固定步长更新
    accumulator: f64,
    last_tick_time: std::time::Instant,
    cursor_position: (u32, u32),
    pending_pick: Option<(u32, u32)>,
}

impl App {
    pub fn new() -> Self {
        // Config logger
        let env = env_logger::Env::default()
            .filter_or("EUREKA_LOG_LEVEL", "info")
            .write_style_or("EUREKA_LOG_STYLE", "always");
        let _ = env_logger::try_init_from_env(env);

        // New winit event loop
        let event_loop = EventLoop::new().unwrap();

        let window_size = LogicalSize::new(INITIAL_WINDOW_WIDTH, INITIAL_WINDOW_HEIGHT);

        let world = World::new();

        Self {
            window: None,
            window_size,
            scale_factor: 1.0,
            world,
            render_world: None,
            singletons: None,
            egui_main: None,
            initialized: false,
            event_loop: Some(event_loop),
            setup_callback: None,
            update_callbacks: Vec::new(),
            accumulator: 0.0,
            last_tick_time: std::time::Instant::now(),
            cursor_position: (0, 0),
            pending_pick: None,
        }
    }

    pub fn setup<F>(&mut self, f: F)
    where
        F: FnOnce(&mut App) + 'static,
    {
        self.setup_callback = Some(Box::new(f));
    }

    /// Register a callback that will be invoked every frame after the world update.
    /// The callback receives a mutable reference to the app and the delta time in seconds.
    pub fn add_update<F>(&mut self, f: F)
    where
        F: FnMut(&mut App, f32) + 'static,
    {
        self.update_callbacks.push(Box::new(f));
    }

    /// Creating some of the wgpu types requires async code.
    async fn init_render(
        window: Arc<Window>,
        render_cpu_time: Arc<std::sync::atomic::AtomicU64>,
        gpu_time: Arc<std::sync::atomic::AtomicU64>,
        render_frame_count: Arc<std::sync::atomic::AtomicU64>,
    ) -> (RenderContext, wgpu::Surface<'static>) {
        // Context for all other wgpu objects.
        let instance = wgpu::Instance::default();

        // Handle to a presentable surface.
        let surface = instance.create_surface(window.clone()).unwrap();

        // Handle to a physical graphics and/or compute device.
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance, // 强制请求高性能显卡
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: true,
            })
            .await
            .expect("Failed to find an appropriate adapter!");

        let mut features = wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | wgpu::Features::INDIRECT_FIRST_INSTANCE;

        if adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            features |= wgpu::Features::TIMESTAMP_QUERY;
        }

        if adapter
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
        {
            features |= wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        }

        // Use the adapter to create a device and a queue.
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_features: features,
                // 移除了 STORAGE_RESOURCE_BINDING_ARRAY，因为目前没用到
                required_limits: wgpu::Limits {
                    max_binding_array_elements_per_shader_stage: 1024,
                    max_buffer_size: adapter.limits().max_buffer_size,
                    ..Default::default()
                },
                memory_hints: Default::default(),
                experimental_features: Default::default(),
                trace: Default::default(),
            })
            .await
            .expect("Failed to create device!");

        // Get the window's inner size.
        let size = window.inner_size();

        let mut surface_config = surface
            .get_default_config(&adapter, size.width, size.height)
            .expect("Surface unsupported by adapter!");

        let surface_capabilities = surface.get_capabilities(&adapter);

        // 如果无法从 capabilities 获取，通常根据显示模式推断：
        // Fifo (V-Sync) 通常需要 2 张图，Mailbox (Triple Buffering) 通常需要 3 张。
        // 为了看到真实的 release 性能，我们优先尝试使用 Mailbox 或 Immediate (不锁帧)
        let present_mode = if surface_capabilities
            .present_modes
            .contains(&wgpu::PresentMode::Mailbox)
        {
            wgpu::PresentMode::Mailbox
        // } else if surface_capabilities
        //     .present_modes
        //     .contains(&wgpu::PresentMode::Immediate)
        // {
        //     wgpu::PresentMode::Immediate
        } else {
            wgpu::PresentMode::Fifo
        };

        let frames_in_flight = if present_mode == wgpu::PresentMode::Mailbox {
            3
        } else {
            2
        };

        surface_config.present_mode = present_mode;

        surface.configure(&device, &surface_config);

        // Create a render server.
        (
            RenderContext::new(
                surface_config,
                device,
                queue,
                frames_in_flight,
                render_cpu_time,
                gpu_time,
                render_frame_count,
            ),
            surface,
        )
    }

    pub fn run(&mut self) {
        let event_loop = self.event_loop.take().expect("Event loop already taken");
        event_loop.set_control_flow(ControlFlow::Poll);
        event_loop.run_app(self).expect("Failed to run event loop");
    }

    /// Resize window.
    fn resize(&mut self, new_size: PhysicalSize<u32>) {
        self.window_size = new_size.to_logical(self.scale_factor);

        if let Some(singletons) = &mut self.singletons {
            if new_size.width > 0 && new_size.height > 0 {
                // 1. 更新 wgpu surface 配置 (逻辑层记录)
                singletons.render_context.surface_config.width = new_size.width;
                singletons.render_context.surface_config.height = new_size.height;

                // 3. 通知渲染线程执行真正的配置和资源清理
                if let Some(render_world) = &self.render_world {
                    let _ = render_world
                        .sender
                        .send(RenderCommand::Resize(new_size.width, new_size.height));
                }
            }
        }
    }

    /// Handle input events.
    fn input(&mut self, event: &WindowEvent) -> bool {
        if let (Some(window), Some(singletons)) = (&self.window, &mut self.singletons) {
            // Convert to our own input events.
            singletons.input_server.prepare_input_event(window, event);

            return true;
        }
        false
    }

    fn update(&mut self, dt: f32) {
        if let (Some(singletons), Some(render_world)) =
            (&mut self.singletons, &mut self.render_world)
        {
            // Reconcile fonts.
            singletons.font_server.update(
                &singletons.render_context,
                &mut render_world.imported_texture_cache.write().unwrap(),
                &mut singletons.asset_server,
            );

            // Note: we don't call singletons.time.tick() here anymore,
            // as it's called once per main loop iteration in about_to_wait.

            self.world.update(dt, singletons, render_world);

            // Run user-defined update callbacks.
            let callbacks = std::mem::take(&mut self.update_callbacks);
            for mut callback in callbacks {
                callback(self, dt);
                self.update_callbacks.push(callback);
            }
        }
    }

    fn render(&mut self) {
        let (Some(singletons), Some(render_world)) = (&mut self.singletons, &mut self.render_world)
        else {
            return;
        };

        // 接收来自渲染线程的异步 GPU 拾取结果并同步到 egui 选中状态
        while let Ok(maybe_bits) = render_world.pick_result_rx.try_recv() {
            log::info!("[Pick] App received pick result: {:?}", maybe_bits);
            if let Some(egui) = &mut self.egui_main {
                egui.selected_entity = maybe_bits.and_then(hecs::Entity::from_bits);
            }
        }

        // Send to render thread using try_send to avoid blocking the logic thread.
        // If the render thread is too far behind, we just skip this frame's extraction.
        let (tris, textures_delta, scale_factor) = if let Some(egui) = &mut self.egui_main {
            let window = self.window.as_ref().unwrap();
            
            // First, get the camera config (mutable borrow)
            let mut has_3d = false;
            let mut config_to_use: Option<crate::render::render_graph::RenderGraphConfig> = None;
            {
                let mut camera_query = self.world.ecs.query::<(&crate::scene::Camera3dComponent, &crate::scene::ActiveCamera)>();
                for (camera, _) in camera_query.iter() {
                    has_3d = true;
                    config_to_use = Some(camera.render_config.clone());
                    break;
                }
            }
            
            // Then run egui with the config and ecs reference (separate borrow)
            if has_3d {
                egui.has_3d = true;
                let mut config = config_to_use.unwrap_or_default();
                let egui_output =
                    egui.run(window, &mut config, &mut self.world.ecs, &singletons.time);

                let mut camera_query = self
                    .world
                    .ecs
                    .query::<(&mut crate::scene::Camera3dComponent, &crate::scene::ActiveCamera)>();
                for (camera, _) in camera_query.iter() {
                    camera.render_config = config;
                    break;
                }

                egui_output
            } else {
                egui.has_3d = false;
                let mut fallback_config = egui.config.clone();
                let egui_output =
                    egui.run(window, &mut fallback_config, &mut self.world.ecs, &singletons.time);
                egui.config = fallback_config;
                egui_output
            }
        } else {
            (Vec::new(), egui::TexturesDelta::default(), 1.0)
        };

        // Extract render entities from the draw commands.
        let mut extracted = self.world.extract_render_objects();
        if self.pending_pick.is_some() {
            extracted.pick_request = self.pending_pick.take();
        }

        // Update server GPU resources (text).
        singletons.font_server.prepare(
            &singletons.render_context,
            &mut render_world.imported_texture_cache.write().unwrap(),
        );

        match render_world
            .sender
            .try_send(RenderCommand::Render(extracted, tris, textures_delta, scale_factor))
        {
            Ok(()) => {
                self.world.commit_render_history();
            }
            Err(e) => {
                let unsent_cmd = match e {
                    std::sync::mpsc::TrySendError::Full(c) => Some(c),
                    std::sync::mpsc::TrySendError::Disconnected(c) => Some(c),
                };
                if let Some(RenderCommand::Render(unsent_extracted, _, unsent_delta, _)) = unsent_cmd {
                    if unsent_extracted.pick_request.is_some() && self.pending_pick.is_none() {
                        self.pending_pick = unsent_extracted.pick_request;
                    }
                    if let Some(egui) = &mut self.egui_main {
                        egui.recover_textures_delta(unsent_delta);
                    }
                }
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        // Use cargo package name as the window title.
        let title = env!("CARGO_PKG_NAME");

        let mut attributes = WindowAttributes::default();
        attributes.title = title.to_string();
        attributes.inner_size = Some(Size::from(self.window_size));

        // 针对 macOS 缺少默认居中以及缩放差异的问题进行显式定位
        if let Some(primary_monitor) = event_loop.primary_monitor() {
            let screen_size = primary_monitor.size(); // 获取屏幕物理像素大小
            let scale_factor = primary_monitor.scale_factor(); // 获取 macOS Retina 缩放因子

            // 将逻辑尺寸转换为当前屏幕对应的物理像素大小
            let window_physical_size = self.window_size.to_physical::<u32>(scale_factor);

            // 计算完美的居中坐标 (x, y)
            let x = screen_size.width.saturating_sub(window_physical_size.width) / 2;
            let y = screen_size.height.saturating_sub(window_physical_size.height) / 2;

            attributes.position = Some(winit::dpi::Position::Physical(
                winit::dpi::PhysicalPosition::new(x as i32, y as i32)
            ));

            self.scale_factor = scale_factor;
        }

        let window = Arc::new(event_loop.create_window(attributes).unwrap());
        self.window = Some(window.clone());

        let time = Time::new();

        // App::init_render uses async code, so we're going to wait for it to finish.
        let (render_context, surface) = pollster::block_on(Self::init_render(
            window.clone(),
            time.render_cpu_time.clone(),
            time.gpu_time.clone(),
            time.render_frame_count.clone(),
        ));

        let mut asset_server = AssetServer::new();
        let render_world = RenderWorld::new(render_context.clone(), surface);
        let font_server = FontServer::new(&mut asset_server);

        self.egui_main = Some(crate::render::egui_debug::EguiMain::new(&window));

        self.singletons = Some(Singletons {
            time,
            render_context,
            input_server: InputServer::new(),
            font_server,
            asset_server,
        });

        self.render_world = Some(render_world);
        self.initialized = true;

        // Run user setup callback if provided.
        if let Some(setup) = self.setup_callback.take() {
            setup(self);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // Clone the Arc to release the borrow on self and satisfy the borrow checker.
        let window = match &self.window {
            Some(w) if w.id() == window_id => w.clone(),
            _ => return,
        };

        let (egui_consumed, egui_repaint) = if let Some(egui) = &mut self.egui_main {
            let response = egui.handle_window_event(&window, &event);
            (response.consumed, response.repaint)
        } else {
            (false, false)
        };

        if egui_repaint {
            window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(physical_size) => {
                self.resize(physical_size);
                log::info!("Window resized to {:?}", physical_size);
            }
            // Scale factor changed.
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor;

                let new_physical_size = self.window_size.to_physical(scale_factor);
                self.resize(new_physical_size);

                let _ = window.request_inner_size(new_physical_size);

                log::info!(
                    "Scale factor changed, change window size to {:?}",
                    new_physical_size
                );
            }
            // Redraw request.
            WindowEvent::RedrawRequested => {
                if self.singletons.is_some() {
                    self.render();
                }
            }
            _ => {
                if let WindowEvent::CursorMoved { position, .. } = &event {
                    self.cursor_position = (
                        position.x.max(0.0) as u32,
                        position.y.max(0.0) as u32,
                    );
                }
                let egui_over_ui = self.egui_main.as_ref().map_or(false, |e| {
                    e.egui_ctx.pointer_hover_pos().map_or(false, |pos| {
                        e.egui_ctx
                            .layer_id_at(pos)
                            .map_or(false, |layer| layer.order != egui::Order::Background)
                    })
                });
                if !egui_over_ui {
                    if let WindowEvent::MouseInput {
                        state: ElementState::Pressed,
                        button: winit::event::MouseButton::Left,
                        ..
                    } = &event
                    {
                        log::info!("[Pick] Left click queued at {:?}", self.cursor_position);
                        self.pending_pick = Some(self.cursor_position);
                    }
                }
                // Other input events should be handled by the input server if not consumed by egui.
                if !egui_consumed || !egui_over_ui {
                    self.input(&event);
                }
            }
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if let Some(singletons) = &mut self.singletons {
            singletons.input_server.handle_device_event(&event);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if self.singletons.is_none() || self.window.is_none() {
            return;
        }

        // 1. 累加 delta time 进行固定步长更新
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(self.last_tick_time).as_secs_f64();
        self.last_tick_time = now;

        // 防止“死亡螺旋”
        let elapsed = elapsed.min(0.1);
        self.accumulator += elapsed;

        let fixed_dt = 1.0 / 120.0;
        let mut updated = false;

        while self.accumulator >= fixed_dt {
            let logic_tick_start = std::time::Instant::now();

            // 2. 处理输入 (在逻辑更新前)
            {
                let window = self.window.as_ref().unwrap();
                let singletons = self.singletons.as_mut().unwrap();
                singletons.input_server.update(window);
                self.world.input(&mut singletons.input_server);
            }

            // 3. 执行固定步长逻辑更新
            self.update(fixed_dt as f32);

            // 4. 记录逻辑耗时 (仅包含真正的逻辑 Tick)
            if let Some(s) = &mut self.singletons {
                s.time.logic_time.store(
                    logic_tick_start.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }

            self.accumulator -= fixed_dt;
            updated = true;
        }

        if updated {
            if let Some(s) = &mut self.singletons {
                s.input_server.clear_events();
                // 在这里调用 tick，这样 Time 里的 FPS 统计的就是真正的“逻辑更新频率”
                s.time.tick();
            }

            // 只有当逻辑确实更新了，才请求重绘画面
            // 这能防止 TAA 在物体静止时进行重复渲染导致的拖影
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }
}
