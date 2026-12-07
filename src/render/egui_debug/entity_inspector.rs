use super::EguiMain;
use crate::math::color::ColorU;
use crate::math::transform::Transform3d;
use crate::scene::{
    ActiveCamera, CTransform2d, CTransform3d, Camera2dComponent, Camera3dComponent,
    DirectionalLightComponent, GlobalTransform, LabelComponent, Model, Name, Parent,
    PointLightComponent, Size, SkyComponent, SpriteComponent, TextMode,
};
use hecs::World as EcsWorld;

impl EguiMain {
    pub(super) fn show_entity_inspector_window(
        &mut self,
        ctx: &egui::Context,
        ecs: &mut EcsWorld,
    ) {
        if !self.show_entity_inspector {
            return;
        }

        let mut show = self.show_entity_inspector;
        egui::Window::new("Entity Inspector")
            .open(&mut show)
            .default_size(egui::vec2(320.0, 460.0))
            .show(ctx, |ui| {
                let Some(entity) = self.selected_entity else {
                    ui.weak("Select an entity in Scene Entities or click in the viewport.");
                    return;
                };

                if !ecs.contains(entity) {
                    self.selected_entity = None;
                    ui.weak("Selected entity no longer exists.");
                    return;
                }

                egui::ScrollArea::vertical().show(ui, |ui| {
                    // Header: Name + Entity ID + ActiveCamera badge
                    ui.horizontal(|ui| {
                        if let Ok(mut name) = ecs.get::<&mut Name>(entity) {
                            ui.add(egui::TextEdit::singleline(&mut name.0).desired_width(160.0));
                        } else {
                            ui.strong(format!("Entity {:?}", entity));
                        }
                        if ecs.get::<&ActiveCamera>(entity).is_ok() {
                            ui.colored_label(egui::Color32::GOLD, "[ActiveCamera]");
                        }
                    });
                    ui.weak(format!("Entity ID: {:?}", entity));

                    if let Ok(parent) = ecs.get::<&Parent>(entity) {
                        let parent_entity = parent.0;
                        let parent_label = ecs
                            .get::<&Name>(parent_entity)
                            .map(|n| n.0.clone())
                            .unwrap_or_else(|_| format!("Entity {:?}", parent_entity));
                        ui.horizontal(|ui| {
                            ui.weak("Parent:");
                            if ui.small_button(parent_label).clicked() {
                                self.selected_entity = Some(parent_entity);
                            }
                        });
                    }

                    ui.separator();

                    // CTransform3d
                    if let Ok(mut t) = ecs.get::<&mut CTransform3d>(entity) {
                        egui::CollapsingHeader::new("Transform 3D")
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("Reset").clicked() {
                                                t.0 = Transform3d::default();
                                            }
                                        },
                                    );
                                });
                                draw_vec3_row(ui, "Position", &mut t.0.position, 0.05);

                                let (yaw, pitch, roll) = t.0.rotation.to_euler(glam::EulerRot::YXZ);
                                let mut euler_deg = glam::Vec3::new(
                                    pitch.to_degrees(),
                                    yaw.to_degrees(),
                                    roll.to_degrees(),
                                );
                                if draw_vec3_row(ui, "Rotation", &mut euler_deg, 0.5) {
                                    t.0.rotation = glam::Quat::from_euler(
                                        glam::EulerRot::YXZ,
                                        euler_deg.y.to_radians(),
                                        euler_deg.x.to_radians(),
                                        euler_deg.z.to_radians(),
                                    );
                                }

                                draw_vec3_row(ui, "Scale", &mut t.0.scale, 0.02);
                            });
                    }

                    // CTransform2d
                    if let Ok(mut t) = ecs.get::<&mut CTransform2d>(entity) {
                        egui::CollapsingHeader::new("Transform 2D")
                            .default_open(true)
                            .show(ui, |ui| {
                                draw_vec2_row(ui, "Position", &mut t.0.position, 0.5);
                                let mut deg = t.0.rotation.to_degrees();
                                ui.horizontal(|ui| {
                                    ui.label("Rotation");
                                    if ui.add(egui::DragValue::new(&mut deg).speed(0.5).suffix("°"))
                                        .changed()
                                    {
                                        t.0.rotation = deg.to_radians();
                                    }
                                });
                                draw_vec2_row(ui, "Scale", &mut t.0.scale, 0.02);
                            });
                    }

                    // GlobalTransform (read-only)
                    if let Ok(gt) = ecs.get::<&GlobalTransform>(entity) {
                        egui::CollapsingHeader::new("Global Transform")
                            .default_open(false)
                            .show(ui, |ui| {
                                let (scale, _, translation) =
                                    gt.0.to_scale_rotation_translation();
                                ui.weak(format!(
                                    "World Pos: ({:.2}, {:.2}, {:.2})",
                                    translation.x, translation.y, translation.z
                                ));
                                ui.weak(format!(
                                    "World Scale: ({:.2}, {:.2}, {:.2})",
                                    scale.x, scale.y, scale.z
                                ));
                            });
                    }

                    // Size (2D)
                    if let Ok(mut size) = ecs.get::<&mut Size>(entity) {
                        egui::CollapsingHeader::new("Size")
                            .default_open(true)
                            .show(ui, |ui| {
                                draw_vec2_row(ui, "Size", &mut size.0, 0.5);
                            });
                    }

                    // DirectionalLightComponent
                    if let Ok(mut light) = ecs.get::<&mut DirectionalLightComponent>(entity) {
                        egui::CollapsingHeader::new("Directional Light")
                            .default_open(true)
                            .show(ui, |ui| {
                                egui::Grid::new("dir_light_grid")
                                    .num_columns(2)
                                    .spacing([12.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label("Color");
                                        edit_color_u(ui, &mut light.color);
                                        ui.end_row();

                                        ui.label("Strength");
                                        ui.add(
                                            egui::DragValue::new(&mut light.strength)
                                                .speed(0.05)
                                                .range(0.0..=100.0),
                                        );
                                        ui.end_row();

                                        ui.label("Shadow Distance");
                                        ui.add(
                                            egui::DragValue::new(&mut light.shadow_distance)
                                                .speed(0.5)
                                                .range(1.0..=500.0),
                                        );
                                        ui.end_row();
                                    });
                            });
                    }

                    // PointLightComponent
                    if let Ok(mut light) = ecs.get::<&mut PointLightComponent>(entity) {
                        egui::CollapsingHeader::new("Point Light")
                            .default_open(true)
                            .show(ui, |ui| {
                                egui::Grid::new("point_light_grid")
                                    .num_columns(2)
                                    .spacing([12.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label("Color");
                                        edit_color_u(ui, &mut light.color);
                                        ui.end_row();

                                        ui.label("Strength");
                                        ui.add(
                                            egui::DragValue::new(&mut light.strength)
                                                .speed(0.05)
                                                .range(0.0..=200.0),
                                        );
                                        ui.end_row();

                                        ui.label("Radius");
                                        ui.add(
                                            egui::DragValue::new(&mut light.radius)
                                                .speed(0.1)
                                                .range(0.1..=200.0),
                                        );
                                        ui.end_row();

                                        ui.label("Shadow Near");
                                        ui.add(
                                            egui::DragValue::new(&mut light.shadow_near)
                                                .speed(0.01)
                                                .range(0.01..=10.0),
                                        );
                                        ui.end_row();

                                        ui.label("Shadow Far");
                                        ui.add(
                                            egui::DragValue::new(&mut light.shadow_far)
                                                .speed(0.5)
                                                .range(1.0..=500.0),
                                        );
                                        ui.end_row();
                                    });
                            });
                    }

                    // Camera3dComponent
                    if let Ok(mut cam) = ecs.get::<&mut Camera3dComponent>(entity) {
                        egui::CollapsingHeader::new("Camera 3D")
                            .default_open(true)
                            .show(ui, |ui| {
                                egui::Grid::new("cam3d_grid")
                                    .num_columns(2)
                                    .spacing([12.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label("FOV");
                                        let mut fov_deg = cam.fov.to_degrees();
                                        if ui
                                            .add(
                                                egui::DragValue::new(&mut fov_deg)
                                                    .speed(0.2)
                                                    .range(15.0..=120.0)
                                                    .suffix("°"),
                                            )
                                            .changed()
                                        {
                                            cam.fov = fov_deg.to_radians();
                                        }
                                        ui.end_row();

                                        ui.label("Near");
                                        ui.add(
                                            egui::DragValue::new(&mut cam.near)
                                                .speed(0.01)
                                                .range(0.001..=10.0),
                                        );
                                        ui.end_row();

                                        ui.label("Far");
                                        ui.add(
                                            egui::DragValue::new(&mut cam.far)
                                                .speed(1.0)
                                                .range(1.0..=10000.0),
                                        );
                                        ui.end_row();

                                        ui.label("Viewport");
                                        ui.weak(format!(
                                            "{}×{}",
                                            cam.viewport_size.x, cam.viewport_size.y
                                        ));
                                        ui.end_row();
                                    });
                            });
                    }

                    // Camera2dComponent
                    if let Ok(cam) = ecs.get::<&Camera2dComponent>(entity) {
                        egui::CollapsingHeader::new("Camera 2D")
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.weak(format!(
                                    "Viewport: {}×{}",
                                    cam.viewport_size.x, cam.viewport_size.y
                                ));
                                ui.weak(format!("View: {:?}", cam.view));
                            });
                    }

                    // Model
                    if let Ok(model) = ecs.get::<&Model>(entity) {
                        egui::CollapsingHeader::new("Model")
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.label(format!("Meshes: {}", model.meshes.len()));
                                ui.label(format!("Materials: {}", model.materials.len()));
                                ui.label(format!("Animations: {}", model.animations.len()));
                                ui.weak(format!(
                                    "AABB min: ({:.2}, {:.2}, {:.2})",
                                    model.aabb.min.x, model.aabb.min.y, model.aabb.min.z
                                ));
                                ui.weak(format!(
                                    "AABB max: ({:.2}, {:.2}, {:.2})",
                                    model.aabb.max.x, model.aabb.max.y, model.aabb.max.z
                                ));
                            });
                    }

                    // SpriteComponent
                    if let Ok(mut sprite) = ecs.get::<&mut SpriteComponent>(entity) {
                        egui::CollapsingHeader::new("Sprite 2D")
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Color");
                                    ui.color_edit_button_rgba_unmultiplied(&mut sprite.color);
                                });
                                ui.checkbox(&mut sprite.use_original_size, "Use Original Size");
                                ui.checkbox(&mut sprite.centered, "Centered");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut sprite.flip_x, "Flip X");
                                    ui.checkbox(&mut sprite.flip_y, "Flip Y");
                                });
                            });
                    }

                    // LabelComponent
                    if let Ok(mut label) = ecs.get::<&mut LabelComponent>(entity) {
                        egui::CollapsingHeader::new("Label")
                            .default_open(true)
                            .show(ui, |ui| {
                                let mut text = label.text.clone();
                                if ui.text_edit_singleline(&mut text).changed() {
                                    label.set_text(text);
                                }
                                ui.checkbox(&mut label.single_line, "Single Line");
                                ui.horizontal(|ui| {
                                    ui.label("Leading");
                                    if ui
                                        .add(egui::DragValue::new(&mut label.leading).speed(0.2))
                                        .changed()
                                    {
                                        label.layout_is_dirty = true;
                                    }
                                    ui.label("Tracking");
                                    if ui
                                        .add(egui::DragValue::new(&mut label.tracking).speed(0.1))
                                        .changed()
                                    {
                                        label.layout_is_dirty = true;
                                    }
                                });
                                ui.weak(format!(
                                    "Mode: {}",
                                    match label.mode {
                                        TextMode::Raster => "Raster",
                                        TextMode::Msdf => "MSDF",
                                    }
                                ));
                            });
                    }

                    // SkyComponent
                    if ecs.get::<&SkyComponent>(entity).is_ok() {
                        egui::CollapsingHeader::new("Sky")
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.weak("Environment Sky Component");
                            });
                    }
                });
            });
        self.show_entity_inspector = show;
    }
}

fn draw_vec3_row(ui: &mut egui::Ui, label: &str, v: &mut glam::Vec3, speed: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(64.0, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(label);
            },
        );
        ui.colored_label(egui::Color32::from_rgb(220, 95, 95), "X");
        changed |= ui.add(egui::DragValue::new(&mut v.x).speed(speed)).changed();
        ui.colored_label(egui::Color32::from_rgb(110, 205, 110), "Y");
        changed |= ui.add(egui::DragValue::new(&mut v.y).speed(speed)).changed();
        ui.colored_label(egui::Color32::from_rgb(100, 165, 240), "Z");
        changed |= ui.add(egui::DragValue::new(&mut v.z).speed(speed)).changed();
    });
    changed
}

fn draw_vec2_row(ui: &mut egui::Ui, label: &str, v: &mut glam::Vec2, speed: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(64.0, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(label);
            },
        );
        ui.colored_label(egui::Color32::from_rgb(220, 95, 95), "X");
        changed |= ui.add(egui::DragValue::new(&mut v.x).speed(speed)).changed();
        ui.colored_label(egui::Color32::from_rgb(110, 205, 110), "Y");
        changed |= ui.add(egui::DragValue::new(&mut v.y).speed(speed)).changed();
    });
    changed
}

fn edit_color_u(ui: &mut egui::Ui, color: &mut ColorU) {
    let mut srgba = [color.r, color.g, color.b, color.a];
    if ui.color_edit_button_srgba_unmultiplied(&mut srgba).changed() {
        color.r = srgba[0];
        color.g = srgba[1];
        color.b = srgba[2];
        color.a = srgba[3];
    }
}
