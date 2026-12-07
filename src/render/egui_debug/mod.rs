mod backend_renderer;
mod config_panel;
mod entity_inspector;
mod profiler_panel;
mod render_graph_panel;
mod scene_tree;

pub use backend_renderer::EguiBackendRenderer;

use crate::core::time::Time;
use crate::render::render_graph::config::RenderGraphConfig;
use crate::render::render_graph::RenderGraph;
use hecs::World as EcsWorld;
use profiler_panel::ProfilerState;
use std::collections::HashMap;
use winit::event::WindowEvent;
use winit::window::Window;

pub struct EguiMain {
    pub egui_ctx: egui::Context,
    pub egui_state: egui_winit::State,
    pub show_config_inspector: bool,
    pub show_node_graph: bool,
    pub show_scene_tree: bool,
    pub show_entity_inspector: bool,
    pub show_profiler: bool,
    pub profiler: ProfilerState,
    pub node_positions: HashMap<String, egui::Pos2>,
    pub selected_node: Option<String>,
    pub config: RenderGraphConfig,
    pub pending_textures_delta: egui::TexturesDelta,
    pub canvas_pan: egui::Vec2,
    pub canvas_zoom: f32,
    pub auto_layout_done: bool,
    pub has_3d: bool,
    // Cached render graph topology for the Render Graph Topology panel
    cached_graph: Option<(RenderGraph, RenderGraphConfig, bool)>,
    // Scene tree state
    pub expanded_nodes: std::collections::HashSet<u32>,
    pub selected_entity: Option<hecs::Entity>,
}

impl Drop for EguiMain {
    fn drop(&mut self) {
        // Clear pending texture deltas to avoid epaint's TexturesDelta drop panic.
        // When the app shuts down, the render thread may have already stopped,
        // so any pending deltas can never be applied.
        self.pending_textures_delta.clear();
    }
}

impl EguiMain {
    pub fn new(window: &Window) -> Self {
        let egui_ctx = egui::Context::default();
        let viewport_id = egui_ctx.viewport_id();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            viewport_id,
            window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let config = RenderGraphConfig::default();

        Self {
            egui_ctx,
            egui_state,
            show_config_inspector: false,
            show_node_graph: false,
            show_scene_tree: false,
            show_entity_inspector: false,
            show_profiler: false,
            profiler: ProfilerState::default(),
            node_positions: HashMap::new(),
            selected_node: None,
            config,
            pending_textures_delta: egui::TexturesDelta::default(),
            canvas_pan: egui::vec2(30.0, 30.0),
            canvas_zoom: 1.0,
            auto_layout_done: false,
            has_3d: true,
            cached_graph: None,
            expanded_nodes: std::collections::HashSet::new(),
            selected_entity: None,
        }
    }

    pub fn handle_window_event(
        &mut self,
        window: &Window,
        event: &WindowEvent,
    ) -> egui_winit::EventResponse {
        self.egui_state.on_window_event(window, event)
    }

    pub fn run(
        &mut self,
        window: &Window,
        config: &mut RenderGraphConfig,
        ecs: &mut EcsWorld,
        time: &Time,
    ) -> (Vec<egui::ClippedPrimitive>, egui::TexturesDelta, f32) {
        self.profiler.record(time);
        let raw_input = self.egui_state.take_egui_input(window);
        let mut config_changed = false;
        let cached_graph = if self.show_node_graph {
            let needs_rebuild = match &self.cached_graph {
                Some((_, cached_cfg, cached_3d)) => {
                    cached_cfg != config || *cached_3d != self.has_3d
                }
                None => true,
            };
            if needs_rebuild {
                let graph = RenderGraph::build_from_config_and_camera(config.clone(), self.has_3d);
                self.auto_layout_done = false;
                Some((graph, config.clone(), self.has_3d))
            } else {
                self.cached_graph.take()
            }
        } else {
            self.cached_graph.take()
        };
        let ctx = self.egui_ctx.clone();

        self.egui_ctx.begin_pass(raw_input);
        self.ui(
            &ctx,
            config,
            cached_graph.as_ref().map(|(g, _, _)| g),
            &mut config_changed,
            ecs,
            time,
        );
        self.cached_graph = cached_graph;
        let mut full_output = self.egui_ctx.end_pass();

        self.egui_state
            .handle_platform_output(window, full_output.platform_output);

        let pixels_per_point = full_output.pixels_per_point;
        let tris = self
            .egui_ctx
            .tessellate(full_output.shapes, pixels_per_point);

        // Take ownership of textures_delta from full_output to avoid the Drop panic.
        // We must fully consume `td` (drain all fields) so that when `td` is dropped,
        // it is empty and doesn't trigger the debug_assert in TexturesDelta::drop.
        let mut td = std::mem::take(&mut full_output.textures_delta);
        for (id, deltas) in td.set.drain() {
            for delta in deltas {
                self.pending_textures_delta.push(id, delta);
            }
        }
        for id in td.free.drain() {
            self.pending_textures_delta.free(id);
        }

        let delta_to_send = std::mem::take(&mut self.pending_textures_delta);

        (tris, delta_to_send, pixels_per_point)
    }

    pub fn recover_textures_delta(&mut self, mut unsent: egui::TexturesDelta) {
        let mut combined_set = std::mem::take(&mut unsent.set);
        combined_set.extend(self.pending_textures_delta.set.drain());
        self.pending_textures_delta.set = combined_set;

        let mut combined_free = std::mem::take(&mut unsent.free);
        combined_free.extend(self.pending_textures_delta.free.drain());
        self.pending_textures_delta.free = combined_free;
    }

    /// 显示场景实体树

    fn ui(
        &mut self,
        ctx: &egui::Context,
        config: &mut RenderGraphConfig,
        render_graph: Option<&RenderGraph>,
        config_changed: &mut bool,
        ecs: &mut EcsWorld,
        time: &Time,
    ) {
        egui::Window::new("Eureka Inspector").show(ctx, |ui| {
            ui.checkbox(&mut self.show_scene_tree, "Scene Entities");
            ui.checkbox(&mut self.show_entity_inspector, "Entity Inspector");
            ui.checkbox(&mut self.show_config_inspector, "Render Config");
            ui.checkbox(&mut self.show_node_graph, "Render Graph Topology");
            ui.checkbox(&mut self.show_profiler, "Performance / GPU Profiler");
        });

        self.show_config_inspector_window(ctx, config, config_changed);
        if let Some(graph) = render_graph {
            self.show_render_graph_window(ctx, graph);
        }
        self.show_scene_tree_window(ctx, ecs);
        self.show_entity_inspector_window(ctx, ecs);
        self.show_profiler_window(ctx, time);
    }
}
