use crate::render::render_graph::config::{AntiAliasingMode, DebugViewmode, RenderGraphConfig};
use crate::render::render_graph::RenderGraph;
use hecs::World as EcsWorld;
use std::collections::{BTreeMap, HashMap};
use winit::event::WindowEvent;
use winit::window::Window;

pub struct EguiMain {
    pub egui_ctx: egui::Context,
    pub egui_state: egui_winit::State,
    pub show_config_inspector: bool,
    pub show_node_graph: bool,
    pub show_scene_tree: bool,
    pub node_positions: HashMap<String, egui::Pos2>,
    pub selected_node: Option<String>,
    pub config: RenderGraphConfig,
    pub pending_textures_delta: egui::TexturesDelta,
    pub canvas_pan: egui::Vec2,
    pub canvas_zoom: f32,
    pub auto_layout_done: bool,
    pub has_3d: bool,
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
            show_config_inspector: true,
            show_node_graph: false,
            show_scene_tree: true,
            node_positions: HashMap::new(),
            selected_node: None,
            config,
            pending_textures_delta: egui::TexturesDelta::default(),
            canvas_pan: egui::vec2(30.0, 30.0),
            canvas_zoom: 1.0,
            auto_layout_done: false,
            has_3d: true,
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
        ecs: &EcsWorld,
    ) -> (Vec<egui::ClippedPrimitive>, egui::TexturesDelta, f32) {
        let raw_input = self.egui_state.take_egui_input(window);
        let mut config_changed = false;
        let temp_graph = RenderGraph::build_from_config_and_camera(config.clone(), self.has_3d);
        let ctx = self.egui_ctx.clone();

        self.egui_ctx.begin_pass(raw_input);
        self.ui(&ctx, config, &temp_graph, &mut config_changed, ecs);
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
    fn show_scene_tree_ui(&mut self, ui: &mut egui::Ui, ecs: &EcsWorld) {
        // 获取所有实体及其名称和父子关系
        let mut entities: Vec<(hecs::Entity, Option<String>, Option<hecs::Entity>)> = Vec::new();

        // 查询所有有Name组件的实体
        {
            let mut query = ecs.query::<(hecs::Entity, &crate::scene::Name)>();
            for (entity, name) in query.iter() {
                entities.push((entity, Some(name.0.clone()), None));
            }
        }

        // 查询所有有Parent组件的实体
        {
            let mut query = ecs.query::<(hecs::Entity, &crate::scene::Parent)>();
            for (entity, parent) in query.iter() {
                if let Some(entry) = entities.iter_mut().find(|e| e.0 == entity) {
                    entry.2 = Some(parent.0);
                }
            }
        }

        // 构建父子关系映射
        let mut children_map: HashMap<hecs::Entity, Vec<hecs::Entity>> = HashMap::new();
        let mut roots: Vec<hecs::Entity> = Vec::new();

        for (entity, _name, parent) in &entities {
            match parent {
                Some(parent_entity) => {
                    children_map
                        .entry(*parent_entity)
                        .or_default()
                        .push(*entity);
                }
                None => {
                    // No parent component → this entity is a root
                    roots.push(*entity);
                }
            }
        }

        // 如果没有根节点，将所有实体作为根节点
        if roots.is_empty() && !entities.is_empty() {
            roots.push(entities[0].0);
        }

        // 显示根节点
        for root in &roots {
            self.show_entity_node(ui, ecs, *root, &children_map, 0);
        }

        // 显示选中实体的详细信息
        if let Some(selected) = self.selected_entity {
            ui.separator();
            ui.heading("Entity Details");

            // 获取名称
            if let Ok(name) = ecs.get::<&crate::scene::Name>(selected) {
                ui.label(format!("Name: {}", name.0));
            }
            ui.label(format!("Entity ID: {:?}", selected));
        }
    }

    /// 递归显示实体节点
    fn show_entity_node(
        &mut self,
        ui: &mut egui::Ui,
        ecs: &EcsWorld,
        entity: hecs::Entity,
        children_map: &HashMap<hecs::Entity, Vec<hecs::Entity>>,
        depth: usize,
    ) {
        // 获取实体名称
        let name = ecs
            .get::<&crate::scene::Name>(entity)
            .map(|n| n.0.clone())
            .unwrap_or_else(|_| format!("Entity {:?}", entity));

        // 获取子节点
        let children = children_map.get(&entity).cloned().unwrap_or_default();
        let has_children = !children.is_empty();

        // 使用 entity 的 index 和 generation 作为唯一标识
        let entity_id = entity.id();

        // 确定图标（使用普通 ASCII 字符，避免 emoji 字体问题）
        let icon = if has_children {
            if self.expanded_nodes.contains(&entity_id) {
                "[-]"
            } else {
                "[+]"
            }
        } else {
            "[ ]"
        };

        // 检查是否选中
        let is_selected = self.selected_entity == Some(entity);

        // 创建可点击的节点
        let response = ui.horizontal(|ui| {
            ui.add_space((depth * 15) as f32);
            let icon_response = ui.button(icon);
            if icon_response.clicked() && has_children {
                if self.expanded_nodes.contains(&entity_id) {
                    self.expanded_nodes.remove(&entity_id);
                } else {
                    self.expanded_nodes.insert(entity_id);
                }
            }
            let name_response = ui.selectable_label(is_selected, &name);
            if name_response.clicked() {
                self.selected_entity = Some(entity);
            }
            name_response
        });

        // 高亮选中项 - 添加tooltip
        response.inner.on_hover_text(&name);

        // 递归显示子节点
        if has_children && self.expanded_nodes.contains(&entity_id) {
            for child in &children {
                self.show_entity_node(ui, ecs, *child, children_map, depth + 1);
            }
        }
    }

    pub fn auto_layout(&mut self, render_graph: &RenderGraph) {
        let topo = render_graph.topological_sort();
        let deps = render_graph.dependencies();

        let mut depths: HashMap<String, usize> = HashMap::new();
        for node in &topo {
            let depth = if let Some(dep_nodes) = deps.get(node) {
                dep_nodes
                    .iter()
                    .filter_map(|d| depths.get(d))
                    .max()
                    .map(|&max_d| max_d + 1)
                    .unwrap_or(0)
            } else {
                0
            };
            depths.insert(node.clone(), depth);
        }

        for name in render_graph.node_names() {
            depths.entry(name.to_string()).or_insert(0);
        }

        let mut columns: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for node in &topo {
            let d = depths.get(node).copied().unwrap_or(0);
            columns.entry(d).or_default().push(node.clone());
        }
        for name in render_graph.node_names() {
            if !topo.contains(&name.to_string()) {
                columns.entry(0).or_default().push(name.to_string());
            }
        }

        let col_width = 240.0;
        let row_height = 80.0;
        let start_x = 40.0;
        let start_y = 40.0;

        self.node_positions.clear();
        for (&col, nodes) in &columns {
            let x = start_x + col as f32 * col_width;
            for (row, node) in nodes.iter().enumerate() {
                let y = start_y + row as f32 * row_height;
                self.node_positions.insert(node.clone(), egui::pos2(x, y));
            }
        }
        self.canvas_pan = egui::vec2(20.0, 20.0);
        self.canvas_zoom = 1.0;
        self.auto_layout_done = true;
    }

    fn ui(
        &mut self,
        ctx: &egui::Context,
        config: &mut RenderGraphConfig,
        render_graph: &RenderGraph,
        config_changed: &mut bool,
        ecs: &EcsWorld,
    ) {
        egui::Window::new("Eureka Inspector").show(ctx, |ui| {
            ui.checkbox(&mut self.show_scene_tree, "Scene Entities");
            ui.checkbox(&mut self.show_config_inspector, "Render Config");
            ui.checkbox(&mut self.show_node_graph, "Render Graph Topology");
        });

        // 1. Config Inspector Window
        if self.show_config_inspector {
            egui::Window::new("Render Config")
                .open(&mut self.show_config_inspector)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.heading("Presets");
                        ui.horizontal(|ui| {
                            if ui.button("Low").clicked() {
                                *config = RenderGraphConfig::low();
                                *config_changed = true;
                            }
                            if ui.button("Medium").clicked() {
                                *config = RenderGraphConfig::medium();
                                *config_changed = true;
                            }
                            if ui.button("High").clicked() {
                                *config = RenderGraphConfig::high();
                                *config_changed = true;
                            }
                            if ui.button("Ultra").clicked() {
                                *config = RenderGraphConfig::ultra();
                                *config_changed = true;
                            }
                        });
                        ui.separator();

                        ui.heading("Shadows");
                        if ui.checkbox(&mut config.shadow.enabled, "Enabled").changed() {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.shadow.map_resolution, 512..=4096)
                                    .text("Resolution"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.shadow.cascade_count, 1..=8)
                                    .text("Cascades"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("SSAO");
                        if ui.checkbox(&mut config.ssao.enabled, "Enabled").changed() {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.ssao.sample_count, 8..=128)
                                    .text("Samples"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.ssao.radius, 0.1..=5.0)
                                    .text("Radius"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("SSGI");
                        if ui.checkbox(&mut config.ssgi.enabled, "Enabled").changed() {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.ssgi.ray_steps, 8..=128)
                                    .text("Ray Steps"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("SSR");
                        if ui.checkbox(&mut config.ssr.enabled, "Enabled").changed() {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.ssr.max_steps, 16..=256)
                                    .text("Max Steps"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("Debug / Gizmos");
                        if ui
                            .checkbox(&mut config.show_grid, "Show Infinite Grid")
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("Volumetric Lighting");
                        if ui
                            .checkbox(&mut config.volumetric.enabled, "Enabled")
                            .changed()
                        {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.volumetric.sample_count, 8..=128)
                                    .text("Samples"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("Bloom");
                        if ui.checkbox(&mut config.bloom.enabled, "Enabled").changed() {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.bloom.intensity, 0.0..=5.0)
                                    .text("Intensity"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut config.bloom.threshold, 0.0..=5.0)
                                    .text("Threshold"),
                            )
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("Anti-Aliasing");
                        egui::ComboBox::from_label("AA Mode")
                            .selected_text(format!("{:?}", config.aa_mode))
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut config.aa_mode,
                                        AntiAliasingMode::None,
                                        "None",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.aa_mode,
                                        AntiAliasingMode::Fxaa,
                                        "FXAA",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.aa_mode,
                                        AntiAliasingMode::Taa,
                                        "TAA",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.aa_mode,
                                        AntiAliasingMode::TaaAndFxaa,
                                        "TAA + FXAA",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                            });
                        ui.separator();

                        ui.heading("Tonemapping");
                        if ui
                            .checkbox(&mut config.tonemapping.enabled, "Enabled")
                            .changed()
                        {
                            *config_changed = true;
                        }
                        ui.separator();

                        ui.heading("Debug Viewmode");
                        egui::ComboBox::from_label("Viewmode")
                            .selected_text(format!("{:?}", config.debug_viewmode))
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut config.debug_viewmode,
                                        DebugViewmode::Default,
                                        "Default (Normal)",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.debug_viewmode,
                                        DebugViewmode::Normals,
                                        "Normals",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.debug_viewmode,
                                        DebugViewmode::Depth,
                                        "Depth",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.debug_viewmode,
                                        DebugViewmode::Velocity,
                                        "Velocity",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.debug_viewmode,
                                        DebugViewmode::Prepass,
                                        "Prepass (Normal + Roughness)",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                            });
                    });
                });
        }

        // 2. Interactive Node Graph Window
        if self.show_node_graph {
            let mut show_node_graph = self.show_node_graph;
            egui::Window::new("Render Graph Topology")
                .open(&mut show_node_graph)
                .default_size(egui::vec2(850.0, 500.0))
                .show(ctx, |ui| {
                    if !self.auto_layout_done {
                        self.auto_layout(render_graph);
                    }

                    let mut node_names = render_graph.node_names();
                    let dependencies = render_graph.dependencies();
                    let topo_order = render_graph.topological_sort();
                    let execution_steps: HashMap<String, usize> = topo_order
                        .iter()
                        .enumerate()
                        .map(|(i, name)| (name.clone(), i + 1))
                        .collect();

                    // Toolbar
                    ui.horizontal(|ui| {
                        if ui.button("Auto Layout").on_hover_text("Rearrange nodes by topological execution depth").clicked() {
                            self.auto_layout(render_graph);
                        }
                        if ui.button("Reset View").clicked() {
                            self.canvas_pan = egui::vec2(20.0, 20.0);
                            self.canvas_zoom = 1.0;
                        }
                        if ui.button("+").on_hover_text("Zoom in").clicked() {
                            self.canvas_zoom = (self.canvas_zoom * 1.15).min(2.5);
                        }
                        if ui.button("-").on_hover_text("Zoom out").clicked() {
                            self.canvas_zoom = (self.canvas_zoom / 1.15).max(0.4);
                        }
                        ui.separator();
                        let total_edges: usize = dependencies.values().map(|v| v.len()).sum();
                        ui.label(format!("Nodes: {} | Edges: {} | Zoom: {:.0}%", node_names.len(), total_edges, self.canvas_zoom * 100.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.weak("Pan: Drag background | Zoom: Mouse wheel");
                        });
                    });
                    ui.separator();

                    // Canvas Area
                    let available_size = ui.available_size();
                    let (response, painter) = ui.allocate_painter(available_size, egui::Sense::click_and_drag());
                    let canvas_rect = response.rect;

                    // Mouse wheel zoom - smooth & proportional (smooth_scroll_delta is in pixels)
                    if response.hovered() {
                        let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
                        if scroll.abs() > 0.5 {
                            // ~100 px scroll -> ~26% zoom change (e^0.003*100 ≈ 1.35)
                            let factor = (scroll * 0.003_f32).exp();
                            self.canvas_zoom = (self.canvas_zoom * factor).clamp(0.4, 2.5);
                        }
                    }

                    let mut any_node_dragged = false;
                    let mut hovered_node: Option<String> = None;

                    // Helper coordinate transforms
                    let zoom = self.canvas_zoom;
                    let pan = self.canvas_pan;
                    let to_screen = |pos: egui::Pos2| -> egui::Pos2 {
                        canvas_rect.min + pan + pos.to_vec2() * zoom
                    };

                    let node_w = 160.0 * zoom;
                    let node_h = 50.0 * zoom;

                    // Ensure all nodes have positions
                    for name in &node_names {
                        self.node_positions.entry((*name).to_string()).or_insert_with(|| {
                            egui::pos2(50.0, 50.0)
                        });
                    }

                    // Calculate screen rects for all nodes
                    let mut node_rects: HashMap<String, egui::Rect> = HashMap::new();
                    for name in &node_names {
                        if let Some(&pos) = self.node_positions.get(*name) {
                            let screen_pos = to_screen(pos);
                            let rect = egui::Rect::from_min_size(screen_pos, egui::vec2(node_w, node_h));
                            node_rects.insert((*name).to_string(), rect);
                        }
                    }

                    // Pre-check hovering
                    if let Some(ptr_pos) = ctx.input(|i| i.pointer.hover_pos()) {
                        for name in &node_names {
                            if let Some(&rect) = node_rects.get(*name) {
                                if rect.contains(ptr_pos) {
                                    hovered_node = Some((*name).to_string());
                                }
                            }
                        }
                    }

                    // Deterministic sort with active (selected/hovered) nodes last (top of z-stack)
                    node_names.sort_by(|a, b| {
                        let a_active = Some(*a) == self.selected_node.as_deref() || hovered_node.as_deref() == Some(*a);
                        let b_active = Some(*b) == self.selected_node.as_deref() || hovered_node.as_deref() == Some(*b);
                        if a_active != b_active {
                            a_active.cmp(&b_active)
                        } else {
                            a.cmp(b)
                        }
                    });

                    // 1. Draw Edges (Smooth Cubic Bézier Curves with directional indicators)
                    // Collect and sort edges deterministically, with related (highlighted) edges last (on top)
                    let mut sorted_edges: Vec<(&String, &String)> = Vec::new();
                    for (to_node, from_nodes) in dependencies {
                        for from_node in from_nodes {
                            sorted_edges.push((from_node, to_node));
                        }
                    }
                    sorted_edges.sort_by(|(from_a, to_a), (from_b, to_b)| {
                        let a_related = self.selected_node.as_deref() == Some(from_a.as_str())
                            || self.selected_node.as_deref() == Some(to_a.as_str())
                            || hovered_node.as_deref() == Some(from_a.as_str())
                            || hovered_node.as_deref() == Some(to_a.as_str());
                        let b_related = self.selected_node.as_deref() == Some(from_b.as_str())
                            || self.selected_node.as_deref() == Some(to_b.as_str())
                            || hovered_node.as_deref() == Some(from_b.as_str())
                            || hovered_node.as_deref() == Some(to_b.as_str());

                        if a_related != b_related {
                            a_related.cmp(&b_related)
                        } else {
                            (from_a, to_a).cmp(&(from_b, to_b))
                        }
                    });

                    for (from_node, to_node) in sorted_edges {
                        let to_rect = match node_rects.get(to_node) {
                            Some(r) => *r,
                            None => continue,
                        };
                        let from_rect = match node_rects.get(from_node) {
                            Some(r) => *r,
                            None => continue,
                        };

                        let p1 = from_rect.right_center();
                        let p2 = to_rect.left_center();

                        let is_related = self.selected_node.as_deref() == Some(from_node.as_str())
                            || self.selected_node.as_deref() == Some(to_node.as_str())
                            || hovered_node.as_deref() == Some(from_node.as_str())
                            || hovered_node.as_deref() == Some(to_node.as_str());

                        let stroke = if is_related {
                            egui::Stroke::new(2.5 * zoom.max(0.7), egui::Color32::from_rgb(255, 205, 70))
                        } else if self.selected_node.is_some() || hovered_node.is_some() {
                            egui::Stroke::new(1.0 * zoom.max(0.5), egui::Color32::from_rgba_unmultiplied(70, 95, 125, 60))
                        } else {
                            egui::Stroke::new(1.5 * zoom.max(0.6), egui::Color32::from_rgb(90, 135, 185))
                        };

                        // Cubic Bézier calculation
                        let dx = (p2.x - p1.x).abs().max(40.0 * zoom) * 0.5;
                        let c1 = p1 + egui::vec2(dx, 0.0);
                        let c2 = p2 - egui::vec2(dx, 0.0);

                        let bezier = egui::epaint::CubicBezierShape::from_points_stroke(
                            [p1, c1, c2, p2],
                            false,
                            egui::Color32::TRANSPARENT,
                            stroke,
                        );
                        painter.add(bezier);

                        // Connector circles
                        painter.circle_filled(p1, 3.5 * zoom.max(0.6), stroke.color);
                        painter.circle_filled(p2, 3.5 * zoom.max(0.6), stroke.color);

                        // Directional arrow at destination port
                        let arrow_len = 8.0 * zoom.max(0.6);
                        let arrow_w = 4.0 * zoom.max(0.6);
                        let a1 = p2 - egui::vec2(arrow_len, -arrow_w);
                        let a2 = p2 - egui::vec2(arrow_len, arrow_w);
                        painter.line_segment([a1, p2], stroke);
                        painter.line_segment([a2, p2], stroke);

                        // Draw resource info labels only on highlighted edges (related to selected/hovered node)
                        if is_related {
                            let edge_resources = render_graph.edge_resources(from_node, to_node);
                            if !edge_resources.is_empty() {
                                // Compute midpoint of the bezier curve (t=0.5)
                                let t = 0.5_f32;
                                let mt = 1.0_f32 - t;
                                let mt3 = mt * mt * mt;
                                let t3 = t * t * t;
                                let mid = egui::pos2(
                                    mt3 * p1.x + 3.0 * mt * mt * t * c1.x + 3.0 * mt * t * t * c2.x + t3 * p2.x,
                                    mt3 * p1.y + 3.0 * mt * mt * t * c1.y + 3.0 * mt * t * t * c2.y + t3 * p2.y,
                                );

                                let label_color = egui::Color32::from_rgb(255, 220, 100);
                                let font_id = egui::FontId::monospace((8.5 * zoom.max(0.5)).max(7.0));

                                for (idx, res_info) in edge_resources.iter().enumerate() {
                                    let label = match &res_info.spec {
                                        crate::render::render_graph::resource::ResourceSpec::Texture(tk) => {
                                            let fmt_str = match tk.format {
                                                Some(f) => format!("{:?}", f),
                                                None => "?".to_string(),
                                            };
                                            let w = if tk.width == 0 { "?".to_string() } else { tk.width.to_string() };
                                            let h = if tk.height == 0 { "?".to_string() } else { tk.height.to_string() };
                                            format!("{}: {}×{}", fmt_str, w, h)
                                        }
                                        crate::render::render_graph::resource::ResourceSpec::Buffer(bk) => {
                                            let size_str = if bk.size < 1024 {
                                                format!("{}B", bk.size)
                                            } else if bk.size < 1024 * 1024 {
                                                format!("{:.1}KB", bk.size as f64 / 1024.0)
                                            } else if bk.size < 1024 * 1024 * 1024 {
                                                format!("{:.1}MB", bk.size as f64 / (1024.0 * 1024.0))
                                            } else {
                                                format!("{:.1}GB", bk.size as f64 / (1024.0 * 1024.0 * 1024.0))
                                            };
                                            format!("Buf: {}", size_str)
                                        }
                                        crate::render::render_graph::resource::ResourceSpec::Sampler(_) => {
                                            "Sampler".to_string()
                                        }
                                    };

                                    // Offset each label vertically if there are multiple resources
                                    let y_offset = idx as f32 * 11.0 * zoom.max(0.5);
                                    let text_pos = mid + egui::vec2(0.0, -8.0 * zoom.max(0.5) - y_offset);

                                    // Background pill for readability
                                    let galley = painter.layout(
                                        label.clone(),
                                        font_id.clone(),
                                        label_color,
                                        f32::MAX,
                                    );
                                    let bg_rect = galley.rect.translate(text_pos.to_vec2());
                                    let padding = egui::vec2(3.0 * zoom.max(0.4), 1.5 * zoom.max(0.4));
                                    let bg_rect = bg_rect.expand2(padding);
                                    painter.rect_filled(
                                        bg_rect,
                                        2.0 * zoom.max(0.3),
                                        egui::Color32::from_rgba_unmultiplied(18, 22, 30, 200),
                                    );

                                    painter.galley(text_pos, galley, label_color);
                                }
                            }
                        }
                    }

                    // 2. Draw Nodes
                    for name in &node_names {
                        let pos = self.node_positions.get_mut(*name).unwrap();
                        let screen_pos = to_screen(*pos);
                        let node_rect = egui::Rect::from_min_size(screen_pos, egui::vec2(node_w, node_h));

                        let id = ui.make_persistent_id(name);
                        let drag_response = ui.interact(node_rect, id, egui::Sense::click_and_drag());
                        if drag_response.dragged() {
                            *pos += drag_response.drag_delta() / zoom;
                            any_node_dragged = true;
                        }

                        if drag_response.clicked() {
                            if self.selected_node.as_deref() == Some(*name) {
                                self.selected_node = None;
                            } else {
                                self.selected_node = Some((*name).to_string());
                            }
                        }

                        let is_selected = self.selected_node.as_deref() == Some(*name);
                        let is_hovered = drag_response.hovered();

                        let (cat_name, badge_bg, badge_fg) = node_visual_info(name);

                        let border_stroke = if is_selected {
                            egui::Stroke::new(2.5, egui::Color32::from_rgb(255, 205, 70))
                        } else if is_hovered {
                            egui::Stroke::new(1.8, egui::Color32::from_rgb(130, 190, 255))
                        } else {
                            egui::Stroke::new(1.0, egui::Color32::from_rgb(60, 75, 95))
                        };

                        let bg_color = if is_selected {
                            egui::Color32::from_rgb(45, 52, 65)
                        } else if is_hovered {
                            egui::Color32::from_rgb(38, 44, 56)
                        } else {
                            egui::Color32::from_rgb(26, 30, 38)
                        };

                        let corner_radius = 6.0 * zoom.max(0.6);
                        let header_h = 17.0 * zoom;
                        let header_rect = egui::Rect::from_min_size(node_rect.min, egui::vec2(node_w, header_h));

                        // Card background
                        painter.rect(
                            node_rect,
                            corner_radius,
                            bg_color,
                            border_stroke,
                            egui::StrokeKind::Inside,
                        );

                        // Header strip
                        painter.rect_filled(
                            header_rect,
                            egui::CornerRadius {
                                nw: corner_radius as u8,
                                ne: corner_radius as u8,
                                sw: 0,
                                se: 0,
                            },
                            badge_bg,
                        );

                        // Category badge
                        painter.text(
                            header_rect.left_center() + egui::vec2(8.0 * zoom, 0.0),
                            egui::Align2::LEFT_CENTER,
                            cat_name,
                            egui::FontId::proportional((9.5 * zoom).max(8.0)),
                            badge_fg,
                        );

                        // Step number
                        if let Some(step) = execution_steps.get(*name) {
                            painter.text(
                                header_rect.right_center() - egui::vec2(8.0 * zoom, 0.0),
                                egui::Align2::RIGHT_CENTER,
                                format!("#{}", step),
                                egui::FontId::monospace((9.5 * zoom).max(8.0)),
                                egui::Color32::from_rgb(175, 185, 200),
                            );
                        }

                        // Node Title
                        let body_center = egui::pos2(
                            node_rect.center().x,
                            node_rect.min.y + header_h + (node_h - header_h) * 0.5,
                        );
                        painter.text(
                            body_center,
                            egui::Align2::CENTER_CENTER,
                            *name,
                            egui::FontId::proportional((12.0 * zoom).max(9.0)),
                            egui::Color32::WHITE,
                        );
                    }

                    // If empty background was dragged, pan the canvas
                    if response.dragged() && !any_node_dragged {
                        self.canvas_pan += response.drag_delta();
                    }

                    // 3. Bottom Detail Panel for Selected Node
                    if let Some(selected) = self.selected_node.clone() {
                        let node_res = render_graph.node_resources(&selected);

                        let step_str = execution_steps
                            .get(&selected)
                            .map(|s| format!("Step #{}", s))
                            .unwrap_or_else(|| "Unknown Step".to_string());

                        let mut deselect = false;
                        egui::Area::new(egui::Id::unique("node_detail_popup"))
                            .fixed_pos(canvas_rect.left_bottom() + egui::vec2(10.0, -120.0))
                            .show(ctx, |ui| {
                                egui::Frame::popup(ui.style()).fill(egui::Color32::from_rgba_unmultiplied(20, 24, 30, 240)).show(ui, |ui| {
                                    ui.set_max_width(450.0);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(&selected).strong().color(egui::Color32::GOLD));
                                        ui.weak(format!("({})", step_str));
                                        if ui.small_button("X").clicked() {
                                            deselect = true;
                                        }
                                    });
                                    if let Some(res) = node_res {
                                        let inputs: Vec<String> = res.inputs.iter().map(format_resource_decl).collect();
                                        let outputs: Vec<String> = res.outputs.iter().map(format_resource_decl).collect();
                                        let internals: Vec<String> = res.internals.iter().map(format_resource_decl).collect();

                                        ui.small(format!("Inputs ({}): {}", inputs.len(), if inputs.is_empty() { "None".to_string() } else { inputs.join(", ") }));
                                        ui.small(format!("Outputs ({}): {}", outputs.len(), if outputs.is_empty() { "None".to_string() } else { outputs.join(", ") }));
                                        ui.small(format!("Internals ({}): {}", internals.len(), if internals.is_empty() { "None".to_string() } else { internals.join(", ") }));
                                    } else {
                                        ui.small("No resource info available");
                                    }
                                });
                            });
                        if deselect {
                            self.selected_node = None;
                        }
                    }
                });
            self.show_node_graph = show_node_graph;
        }

        // 3. Scene Tree Window
        if self.show_scene_tree {
            let mut show_scene_tree = self.show_scene_tree;
            egui::Window::new("Scene Entities")
                .open(&mut show_scene_tree)
                .default_size(egui::vec2(300.0, 400.0))
                .show(ctx, |ui| {
                    self.show_scene_tree_ui(ui, ecs);
                });
            self.show_scene_tree = show_scene_tree;
        }
    }
}

fn node_visual_info(name: &str) -> (&'static str, egui::Color32, egui::Color32) {
    if name.starts_with("prepare") {
        (
            "PREP",
            egui::Color32::from_rgb(24, 52, 64),
            egui::Color32::from_rgb(90, 190, 225),
        )
    } else if name.contains("cull") {
        (
            "CULL",
            egui::Color32::from_rgb(52, 34, 68),
            egui::Color32::from_rgb(180, 130, 230),
        )
    } else if name == "shadow" {
        (
            "SHADOW",
            egui::Color32::from_rgb(68, 42, 20),
            egui::Color32::from_rgb(240, 150, 70),
        )
    } else if name == "prepass" || name == "depth_pyramid" {
        (
            "DEPTH",
            egui::Color32::from_rgb(20, 58, 62),
            egui::Color32::from_rgb(70, 210, 210),
        )
    } else if name.contains("ssao")
        || name.contains("ssgi")
        || name.contains("ssr")
        || name.contains("volumetric")
    {
        (
            "LIGHT/FX",
            egui::Color32::from_rgb(64, 30, 64),
            egui::Color32::from_rgb(220, 110, 220),
        )
    } else if name == "taa" || name == "fxaa" || name == "bloom" || name.contains("tone") {
        (
            "POST",
            egui::Color32::from_rgb(24, 60, 36),
            egui::Color32::from_rgb(90, 210, 130),
        )
    } else {
        (
            "DRAW",
            egui::Color32::from_rgb(28, 45, 72),
            egui::Color32::from_rgb(110, 160, 240),
        )
    }
}

fn format_resource_decl(decl: &crate::render::render_graph::resource::ResourceDecl) -> String {
    let name = decl.id.name();
    let detail = match &decl.spec {
        crate::render::render_graph::resource::ResourceSpec::Texture(tk) => {
            let fmt_str = match tk.format {
                Some(f) => format!("{:?}", f),
                None => "?".to_string(),
            };
            if tk.width > 0 && tk.height > 0 {
                format!(" [{} {}×{}]", fmt_str, tk.width, tk.height)
            } else {
                format!(" [{}]", fmt_str)
            }
        }
        crate::render::render_graph::resource::ResourceSpec::Buffer(bk) => {
            let size_str = if bk.size < 1024 {
                format!("{}B", bk.size)
            } else if bk.size < 1024 * 1024 {
                format!("{:.1}KB", bk.size as f64 / 1024.0)
            } else if bk.size < 1024 * 1024 * 1024 {
                format!("{:.1}MB", bk.size as f64 / (1024.0 * 1024.0))
            } else {
                format!("{:.1}GB", bk.size as f64 / (1024.0 * 1024.0 * 1024.0))
            };
            format!(" [Buf: {}]", size_str)
        }
        crate::render::render_graph::resource::ResourceSpec::Sampler(_) => {
            " [Sampler]".to_string()
        }
    };
    format!("{}{}", name, detail)
}

pub struct EguiBackendRenderer {
    pub renderer: egui_wgpu::Renderer,
    pub pending_set_textures: Vec<(egui::TextureId, Vec<egui::epaint::ImageDelta>)>,
    pub pending_free_textures: Vec<egui::TextureId>,
}

impl EguiBackendRenderer {
    pub fn new(device: &wgpu::Device, output_format: wgpu::TextureFormat) -> Self {
        let renderer = egui_wgpu::Renderer::new(device, output_format, Default::default());
        Self {
            renderer,
            pending_set_textures: Vec::new(),
            pending_free_textures: Vec::new(),
        }
    }

    pub fn receive_textures_delta(&mut self, mut textures_delta: egui::TexturesDelta) {
        // Fully consume textures_delta by draining its contents into pending queues.
        // This ensures `textures_delta` is empty when dropped, avoiding the debug_assert panic.
        for (id, deltas) in textures_delta.set.drain() {
            self.pending_set_textures
                .push((id, deltas.into_iter().collect()));
        }
        self.pending_free_textures
            .extend(textures_delta.free.drain());
    }

    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        screen_size: (u32, u32),
        scale_factor: f32,
        tris: &[egui::ClippedPrimitive],
    ) -> Vec<wgpu::CommandBuffer> {
        for id in self.pending_free_textures.drain(..) {
            self.renderer.free_texture(&id);
        }

        for (id, image_deltas) in self.pending_set_textures.drain(..) {
            for image_delta in image_deltas {
                self.renderer
                    .update_texture(device, queue, id, &image_delta);
            }
        }

        if tris.is_empty() {
            return Vec::new();
        }

        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [screen_size.0, screen_size.1],
            pixels_per_point: scale_factor,
        };

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Egui Command Encoder"),
        });

        let mut command_buffers =
            self.renderer
                .update_buffers(device, queue, &mut encoder, tris, &screen_descriptor);

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Egui Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let rpass_static: &mut wgpu::RenderPass<'static> =
                unsafe { std::mem::transmute(&mut rpass as &mut wgpu::RenderPass<'_>) };
            self.renderer.render(rpass_static, tris, &screen_descriptor);
        }

        command_buffers.push(encoder.finish());
        command_buffers
    }
}
