use super::EguiMain;
use hecs::World as EcsWorld;
use std::collections::HashMap;

impl EguiMain {
    pub(super) fn show_scene_tree_window(&mut self, ctx: &egui::Context, ecs: &EcsWorld) {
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

}
