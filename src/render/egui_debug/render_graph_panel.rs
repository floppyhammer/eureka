use super::EguiMain;
use crate::render::render_graph::RenderGraph;
use std::collections::{BTreeMap, HashMap};

const NODE_WIDTH: f32 = 160.0;
const NODE_HEIGHT: f32 = 50.0;
const COL_WIDTH: f32 = 270.0;
const ROW_HEIGHT: f32 = 80.0;
const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 2.5;

impl EguiMain {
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

        // Order nodes within each column by the average row of their dependencies
        // (barycenter heuristic) to reduce edge crossings and align connected nodes.
        let mut node_row_order: HashMap<String, f32> = HashMap::new();
        for nodes in columns.values_mut() {
            if nodes.len() > 1 {
                nodes.sort_by(|a, b| {
                    let avg_row = |n: &str| -> f32 {
                        let Some(dep_nodes) = deps.get(n) else {
                            return f32::MAX;
                        };
                        let (sum, count) = dep_nodes
                            .iter()
                            .filter_map(|d| node_row_order.get(d))
                            .fold((0.0_f32, 0usize), |(s, c), &r| (s + r, c + 1));
                        if count > 0 {
                            sum / count as f32
                        } else {
                            f32::MAX
                        }
                    };
                    avg_row(a)
                        .partial_cmp(&avg_row(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.cmp(b))
                });
            }
            for (row, node) in nodes.iter().enumerate() {
                node_row_order.insert(node.clone(), row as f32);
            }
        }

        let max_rows = columns.values().map(|v| v.len()).max().unwrap_or(1).max(1);
        let max_span = (max_rows - 1) as f32 * ROW_HEIGHT;
        let start_x = 40.0;
        let start_y = 40.0;

        self.node_positions.clear();
        for (&col, nodes) in &columns {
            let x = start_x + col as f32 * COL_WIDTH;
            let col_span = (nodes.len().saturating_sub(1)) as f32 * ROW_HEIGHT;
            let col_start_y = start_y + (max_span - col_span) * 0.5;
            for (row, node) in nodes.iter().enumerate() {
                let y = col_start_y + row as f32 * ROW_HEIGHT;
                self.node_positions.insert(node.clone(), egui::pos2(x, y));
            }
        }
        self.canvas_pan = egui::vec2(20.0, 20.0);
        self.canvas_zoom = 1.0;
        self.auto_layout_done = true;
    }

    pub fn fit_to_view(&mut self, canvas_size: egui::Vec2) {
        if self.node_positions.is_empty() || canvas_size.x <= 1.0 || canvas_size.y <= 1.0 {
            return;
        }

        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        for pos in self.node_positions.values() {
            min_x = min_x.min(pos.x);
            min_y = min_y.min(pos.y);
            max_x = max_x.max(pos.x + NODE_WIDTH);
            max_y = max_y.max(pos.y + NODE_HEIGHT);
        }

        let content_w = (max_x - min_x).max(1.0);
        let content_h = (max_y - min_y).max(1.0);
        let padding = 24.0;
        let avail_w = (canvas_size.x - padding * 2.0).max(1.0);
        let avail_h = (canvas_size.y - padding * 2.0).max(1.0);

        let zoom = (avail_w / content_w)
            .min(avail_h / content_h)
            .clamp(MIN_ZOOM, MAX_ZOOM);
        self.canvas_zoom = zoom;
        self.canvas_pan = egui::vec2(
            (canvas_size.x - content_w * zoom) * 0.5 - min_x * zoom,
            (canvas_size.y - content_h * zoom) * 0.5 - min_y * zoom,
        );
    }


pub(super) fn show_render_graph_window(
    &mut self,
    ctx: &egui::Context,
    render_graph: &RenderGraph,
) {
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
                    let mut fit_requested = false;
                    ui.horizontal(|ui| {
                        if ui.button("Auto Layout").on_hover_text("Rearrange nodes by topological execution depth").clicked() {
                            self.auto_layout(render_graph);
                        }
                        if ui.button("Fit to View").on_hover_text("Zoom and center to fit all nodes").clicked() {
                            fit_requested = true;
                        }
                        if ui.button("Reset View").clicked() {
                            self.canvas_pan = egui::vec2(20.0, 20.0);
                            self.canvas_zoom = 1.0;
                        }
                        if ui.button("+").on_hover_text("Zoom in").clicked() {
                            self.canvas_zoom = (self.canvas_zoom * 1.15).min(MAX_ZOOM);
                        }
                        if ui.button("-").on_hover_text("Zoom out").clicked() {
                            self.canvas_zoom = (self.canvas_zoom / 1.15).max(MIN_ZOOM);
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

                    if fit_requested {
                        self.fit_to_view(canvas_rect.size());
                    }

                    // Mouse wheel zoom - smooth & proportional, centered on cursor
                    if response.hovered() {
                        let (scroll, hover_pos) =
                            ctx.input(|i| (i.smooth_scroll_delta.y, i.pointer.hover_pos()));
                        if scroll.abs() > 0.5 {
                            let old_zoom = self.canvas_zoom;
                            // ~100 px scroll -> ~26% zoom change (e^0.003*100 ≈ 1.35)
                            let factor = (scroll * 0.003_f32).exp();
                            let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                            if (new_zoom - old_zoom).abs() > f32::EPSILON {
                                if let Some(mouse_pos) = hover_pos {
                                    let cursor_rel = mouse_pos - canvas_rect.min;
                                    self.canvas_pan = cursor_rel
                                        - (cursor_rel - self.canvas_pan) * (new_zoom / old_zoom);
                                }
                                self.canvas_zoom = new_zoom;
                            }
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

                    let node_w = NODE_WIDTH * zoom;
                    let node_h = NODE_HEIGHT * zoom;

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
