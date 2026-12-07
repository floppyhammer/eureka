use super::EguiMain;
use crate::core::time::Time;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::time::Instant;

const HISTORY_LEN: usize = 120;
const EMA_ALPHA: f32 = 0.08;
const TEXT_REFRESH_SECS: f32 = 0.2;

pub struct ProfilerState {
    pub paused: bool,
    pub frame_ms_history: VecDeque<f32>,
    pub logic_ms_history: VecDeque<f32>,
    pub render_cpu_ms_history: VecDeque<f32>,
    pub gpu_ms_history: VecDeque<f32>,

    // EMA-smoothed values for stable UI readout
    pub smooth_frame_ms: f32,
    pub smooth_logic_ms: f32,
    pub smooth_render_cpu_ms: f32,
    pub smooth_gpu_ms: f32,
    has_samples: bool,

    // Throttled display snapshot so numbers don't flicker every frame
    last_text_update: Instant,
    display_frame_ms: f32,
    display_logic_ms: f32,
    display_render_cpu_ms: f32,
    display_gpu_ms: f32,

    // Smoothed chart Y-axis maxima to prevent vertical scale jitter
    frame_y_max: f32,
    breakdown_y_max: f32,
}

impl Default for ProfilerState {
    fn default() -> Self {
        Self {
            paused: false,
            frame_ms_history: VecDeque::with_capacity(HISTORY_LEN),
            logic_ms_history: VecDeque::with_capacity(HISTORY_LEN),
            render_cpu_ms_history: VecDeque::with_capacity(HISTORY_LEN),
            gpu_ms_history: VecDeque::with_capacity(HISTORY_LEN),
            smooth_frame_ms: 0.0,
            smooth_logic_ms: 0.0,
            smooth_render_cpu_ms: 0.0,
            smooth_gpu_ms: 0.0,
            has_samples: false,
            last_text_update: Instant::now(),
            display_frame_ms: 0.0,
            display_logic_ms: 0.0,
            display_render_cpu_ms: 0.0,
            display_gpu_ms: 0.0,
            frame_y_max: 20.0,
            breakdown_y_max: 20.0,
        }
    }
}

impl ProfilerState {
    pub fn record(&mut self, time: &Time) {
        if self.paused {
            return;
        }
        let frame_ms = (time.get_delta() * 1000.0) as f32;
        let logic_ms = time.logic_time.load(Ordering::Relaxed) as f32 / 1_000_000.0;
        let render_cpu_ms = time.render_cpu_time.load(Ordering::Relaxed) as f32 / 1_000_000.0;
        let gpu_ms = time.gpu_time.load(Ordering::Relaxed) as f32 / 1_000_000.0;

        push_sample(&mut self.frame_ms_history, frame_ms);
        push_sample(&mut self.logic_ms_history, logic_ms);
        push_sample(&mut self.render_cpu_ms_history, render_cpu_ms);
        push_sample(&mut self.gpu_ms_history, gpu_ms);

        if !self.has_samples {
            self.smooth_frame_ms = frame_ms;
            self.smooth_logic_ms = logic_ms;
            self.smooth_render_cpu_ms = render_cpu_ms;
            self.smooth_gpu_ms = gpu_ms;
            self.display_frame_ms = frame_ms;
            self.display_logic_ms = logic_ms;
            self.display_render_cpu_ms = render_cpu_ms;
            self.display_gpu_ms = gpu_ms;
            self.has_samples = true;
        } else {
            self.smooth_frame_ms += (frame_ms - self.smooth_frame_ms) * EMA_ALPHA;
            self.smooth_logic_ms += (logic_ms - self.smooth_logic_ms) * EMA_ALPHA;
            self.smooth_render_cpu_ms += (render_cpu_ms - self.smooth_render_cpu_ms) * EMA_ALPHA;
            self.smooth_gpu_ms += (gpu_ms - self.smooth_gpu_ms) * EMA_ALPHA;
        }

        if self.last_text_update.elapsed().as_secs_f32() >= TEXT_REFRESH_SECS {
            self.display_frame_ms = self.smooth_frame_ms;
            self.display_logic_ms = self.smooth_logic_ms;
            self.display_render_cpu_ms = self.smooth_render_cpu_ms;
            self.display_gpu_ms = self.smooth_gpu_ms;
            self.last_text_update = Instant::now();
        }
    }

    pub fn clear(&mut self) {
        self.frame_ms_history.clear();
        self.logic_ms_history.clear();
        self.render_cpu_ms_history.clear();
        self.gpu_ms_history.clear();
        self.has_samples = false;
        self.frame_y_max = 20.0;
        self.breakdown_y_max = 20.0;
    }
}

fn push_sample(buf: &mut VecDeque<f32>, val: f32) {
    if buf.len() >= HISTORY_LEN {
        buf.pop_front();
    }
    buf.push_back(val);
}

fn summarize(buf: &VecDeque<f32>) -> (f32, f32, f32) {
    if buf.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    let mut sum = 0.0_f32;
    for &v in buf {
        min = min.min(v);
        max = max.max(v);
        sum += v;
    }
    (min, sum / buf.len() as f32, max)
}

impl EguiMain {
    pub(super) fn show_profiler_window(&mut self, ctx: &egui::Context, time: &Time) {
        if !self.show_profiler {
            return;
        }

        let mut show_profiler = self.show_profiler;
        egui::Window::new("Performance / GPU Profiler")
            .open(&mut show_profiler)
            .default_size(egui::vec2(420.0, 440.0))
            .show(ctx, |ui| {
                let logic_fps = time.get_logic_fps();
                let render_fps = time.get_render_fps();
                let frame_ms = self.profiler.display_frame_ms;
                let logic_ms = self.profiler.display_logic_ms;
                let render_cpu_ms = self.profiler.display_render_cpu_ms;
                let gpu_ms = self.profiler.display_gpu_ms;

                // Controls
                ui.horizontal(|ui| {
                    let pause_label = if self.profiler.paused {
                        "Resume"
                    } else {
                        "Pause"
                    };
                    if ui.button(pause_label).clicked() {
                        self.profiler.paused = !self.profiler.paused;
                    }
                    if ui.button("Clear").clicked() {
                        self.profiler.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(format!("{} samples", self.profiler.frame_ms_history.len()));
                    });
                });
                ui.separator();

                // Summary metrics grid
                egui::Grid::new("profiler_metrics_grid")
                    .num_columns(3)
                    .spacing([18.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!("Logic FPS: {:.1}", logic_fps)).strong(),
                        );
                        ui.label(
                            egui::RichText::new(format!("Render FPS: {:.1}", render_fps)).strong(),
                        );
                        ui.label(
                            egui::RichText::new(format!("Frame: {:.2} ms", frame_ms)).strong(),
                        );
                        ui.end_row();

                        ui.colored_label(
                            egui::Color32::from_rgb(100, 190, 255),
                            format!("CPU Logic: {:.2} ms", logic_ms),
                        );
                        ui.colored_label(
                            egui::Color32::from_rgb(130, 225, 145),
                            format!("CPU Render: {:.2} ms", render_cpu_ms),
                        );
                        let gpu_text = if gpu_ms > 0.0 {
                            format!("GPU Total: {:.2} ms", gpu_ms)
                        } else {
                            "GPU Total: N/A".to_string()
                        };
                        ui.colored_label(egui::Color32::from_rgb(255, 195, 85), gpu_text);
                        ui.end_row();
                    });

                ui.add_space(6.0);

                // Frame budget bar (16.67 ms = 60 FPS target, smoothed)
                draw_budget_bar(
                    ui,
                    self.profiler.smooth_logic_ms,
                    self.profiler.smooth_render_cpu_ms,
                    self.profiler.smooth_gpu_ms,
                );

                ui.add_space(8.0);

                // Frame time history chart
                let (_, avg_frame, max_frame) = summarize(&self.profiler.frame_ms_history);
                ui.horizontal(|ui| {
                    ui.strong("Frame Time (ms)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(format!("avg {:.2} | max {:.2}", avg_frame, max_frame));
                    });
                });
                let frame_target_y = (max_frame.max(16.67) * 1.15).max(1.0);
                self.profiler.frame_y_max =
                    smooth_y_max(self.profiler.frame_y_max, frame_target_y);
                draw_history_plot(
                    ui,
                    &[PlotSeries {
                        label: "Frame",
                        data: &self.profiler.frame_ms_history,
                        color: egui::Color32::from_rgb(180, 200, 230),
                    }],
                    85.0,
                    Some(16.67),
                    self.profiler.frame_y_max,
                );

                ui.add_space(8.0);

                // CPU vs GPU history chart
                let (_, avg_logic, max_logic) = summarize(&self.profiler.logic_ms_history);
                let (_, avg_render_cpu, max_render_cpu) =
                    summarize(&self.profiler.render_cpu_ms_history);
                let (_, avg_gpu, max_gpu) = summarize(&self.profiler.gpu_ms_history);
                ui.horizontal(|ui| {
                    ui.strong("CPU / GPU Breakdown (ms)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(format!(
                            "avg L {:.2} | R {:.2} | G {:.2}",
                            avg_logic, avg_render_cpu, avg_gpu
                        ));
                    });
                });
                let breakdown_target_y =
                    (max_logic.max(max_render_cpu).max(max_gpu).max(16.67) * 1.15).max(1.0);
                self.profiler.breakdown_y_max =
                    smooth_y_max(self.profiler.breakdown_y_max, breakdown_target_y);
                draw_history_plot(
                    ui,
                    &[
                        PlotSeries {
                            label: "CPU Logic",
                            data: &self.profiler.logic_ms_history,
                            color: egui::Color32::from_rgb(100, 190, 255),
                        },
                        PlotSeries {
                            label: "CPU Render",
                            data: &self.profiler.render_cpu_ms_history,
                            color: egui::Color32::from_rgb(130, 225, 145),
                        },
                        PlotSeries {
                            label: "GPU",
                            data: &self.profiler.gpu_ms_history,
                            color: egui::Color32::from_rgb(255, 195, 85),
                        },
                    ],
                    95.0,
                    Some(16.67),
                    self.profiler.breakdown_y_max,
                );
            });
        self.show_profiler = show_profiler;
    }
}

struct PlotSeries<'a> {
    label: &'a str,
    data: &'a VecDeque<f32>,
    color: egui::Color32,
}

fn draw_budget_bar(ui: &mut egui::Ui, logic_ms: f32, render_cpu_ms: f32, gpu_ms: f32) {
    const BUDGET_MS: f32 = 16.67;
    let width = ui.available_width();
    let height = 14.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(24, 28, 36));
    painter.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.0, egui::Color32::from_rgb(55, 65, 80)),
        egui::StrokeKind::Inside,
    );

    let total_cpu = logic_ms + render_cpu_ms;
    let scale_max = BUDGET_MS.max(total_cpu).max(gpu_ms);
    let to_w = |ms: f32| -> f32 { (ms / scale_max).clamp(0.0, 1.0) * rect.width() };

    // Top half: CPU Logic + CPU Render
    let half_h = rect.height() * 0.5;
    let logic_w = to_w(logic_ms);
    let render_w = to_w(render_cpu_ms);
    if logic_w > 0.5 {
        let r = egui::Rect::from_min_size(rect.min, egui::vec2(logic_w, half_h));
        painter.rect_filled(r, 0.0, egui::Color32::from_rgb(100, 190, 255));
    }
    if render_w > 0.5 {
        let r = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + logic_w, rect.min.y),
            egui::vec2(render_w.min(rect.width() - logic_w), half_h),
        );
        painter.rect_filled(r, 0.0, egui::Color32::from_rgb(130, 225, 145));
    }

    // Bottom half: GPU Total
    let gpu_w = to_w(gpu_ms);
    if gpu_w > 0.5 {
        let r = egui::Rect::from_min_size(
            egui::pos2(rect.min.x, rect.min.y + half_h),
            egui::vec2(gpu_w, half_h),
        );
        painter.rect_filled(r, 0.0, egui::Color32::from_rgb(255, 195, 85));
    }

    // 16.67ms marker line
    let budget_x = rect.min.x + to_w(BUDGET_MS);
    painter.line_segment(
        [
            egui::pos2(budget_x, rect.min.y),
            egui::pos2(budget_x, rect.max.y),
        ],
        egui::Stroke::new(1.5, egui::Color32::from_rgb(230, 90, 90)),
    );

    response.on_hover_text(format!(
        "Top: CPU Logic ({:.2} ms) + CPU Render ({:.2} ms)\nBottom: GPU ({:.2} ms)\nRed line: 16.67 ms (60 FPS budget)",
        logic_ms, render_cpu_ms, gpu_ms
    ));
}

fn smooth_y_max(current: f32, target: f32) -> f32 {
    if target > current {
        current + (target - current) * 0.25
    } else {
        current + (target - current) * 0.04
    }
}

fn draw_history_plot(
    ui: &mut egui::Ui,
    series: &[PlotSeries<'_>],
    height: f32,
    budget_ms: Option<f32>,
    y_max: f32,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(20, 24, 30));
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, egui::Color32::from_rgb(55, 65, 80)),
        egui::StrokeKind::Inside,
    );

    let y_max = y_max.max(1.0);

    // Budget reference line (e.g. 16.67 ms)
    if let Some(budget) = budget_ms {
        let y = rect.max.y - (budget / y_max).clamp(0.0, 1.0) * rect.height();
        painter.line_segment(
            [egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)],
            egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(220, 90, 90, 120)),
        );
        painter.text(
            egui::pos2(rect.min.x + 4.0, y - 2.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{:.1} ms", budget),
            egui::FontId::monospace(9.0),
            egui::Color32::from_rgba_unmultiplied(220, 110, 110, 180),
        );
    }

    for s in series {
        let n = s.data.len();
        if n < 2 {
            continue;
        }
        let step_x = rect.width() / (HISTORY_LEN - 1) as f32;
        let offset_x = rect.max.x - (n - 1) as f32 * step_x;
        let points: Vec<egui::Pos2> = s
            .data
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = offset_x + i as f32 * step_x;
                let y = rect.max.y - (v / y_max).clamp(0.0, 1.0) * rect.height();
                egui::pos2(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(points, egui::Stroke::new(1.5, s.color)));
    }

    // Hover readout
    if response.hovered() {
        if let Some(pos) = response.hover_pos() {
            let step_x = rect.width() / (HISTORY_LEN - 1) as f32;
            let from_right = ((rect.max.x - pos.x) / step_x).round() as usize;
            let mut lines = Vec::new();
            for s in series {
                if let Some(idx) = s.data.len().checked_sub(1 + from_right) {
                    if let Some(&val) = s.data.get(idx) {
                        lines.push(format!("{}: {:.2} ms", s.label, val));
                    }
                }
            }
            if !lines.is_empty() {
                painter.line_segment(
                    [egui::pos2(pos.x, rect.min.y), egui::pos2(pos.x, rect.max.y)],
                    egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(200, 200, 200, 90)),
                );
                response.on_hover_text(lines.join("\n"));
            }
        }
    }
}
