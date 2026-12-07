use super::EguiMain;
use crate::render::render_graph::config::{AntiAliasingMode, DebugViewmode, RenderGraphConfig};

impl EguiMain {
    pub(super) fn show_config_inspector_window(
        &mut self,
        ctx: &egui::Context,
        config: &mut RenderGraphConfig,
        config_changed: &mut bool,
    ) {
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
                                        DebugViewmode::Roughness,
                                        "Roughness",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut config.debug_viewmode,
                                        DebugViewmode::EntityId,
                                        "Entity ID",
                                    )
                                    .changed()
                                {
                                    *config_changed = true;
                                }
                            });
                    });
                });
        }
    }
}
