use crate::render::render_backend::{PreparedFrame, RenderSharedResources};
use crate::render::render_graph::frame_context::FrameContext;
use crate::render::render_graph::resource_pool::ResourcePool;
use crate::render::render_graph::{
    standard_resources, EdgeResourceInfo, Node, NodeResources, ResourceDecl, ResourceId, ResourceKey,
    ResourceLifetime, ResourceSpec, VirtualResource,
};
use crate::render::RenderContext;
use std::collections::HashMap;

/// A Bevy-like Render Graph that manages rendering nodes and their execution order.
pub struct RenderGraph {
    nodes: HashMap<String, NodeState>,
    dependencies: HashMap<String, Vec<String>>,
    cached_execution_order: Option<Vec<String>>,
    pub pool: ResourcePool,
    frame_count: u64,
}

struct NodeState {
    node: Box<dyn Node>,
}

impl Default for RenderGraph {
    /// 默认实现保持轻量，不包含任何节点或资源。
    /// 这样在 std::mem::take 时非常快，且不会误重置状态。
    fn default() -> Self {
        Self {
            nodes: HashMap::new(),
            dependencies: HashMap::new(),
            cached_execution_order: None,
            pool: ResourcePool::default(),
            frame_count: 0,
        }
    }
}

impl RenderGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// 根据给定的 RenderGraphConfig 和 3D 摄像机存在状态构建渲染图
    pub fn build_from_config_and_camera(config: crate::render::render_graph::config::RenderGraphConfig, has_3d: bool) -> Self {
        crate::render::render_graph::builder::RenderGraphBuilder::new(config)
            .with_3d(has_3d)
            .build()
    }

    /// Adds a new node to the graph.
    pub fn add_node<T: Node>(&mut self, name: impl Into<String>, node: T) {
        let name = name.into();
        self.nodes.insert(
            name.clone(),
            NodeState {
                node: Box::new(node),
            },
        );
        self.dependencies.entry(name).or_default();
        // Reset cache.
        self.cached_execution_order = None;
    }

    pub fn node_names(&self) -> Vec<&str> {
        self.nodes.keys().map(|s| s.as_str()).collect()
    }

    pub fn dependencies(&self) -> &HashMap<String, Vec<String>> {
        &self.dependencies
    }

    /// Adds a dependency edge between two nodes. Node `to` will run after node `from`.
    pub fn add_node_edge(&mut self, from: impl Into<String>, to: impl Into<String>) {
        let from = from.into();
        let to = to.into();
        debug_assert!(
            self.nodes.contains_key(&from),
            "RenderGraph::add_node_edge: source node '{}' does not exist",
            from
        );
        debug_assert!(
            self.nodes.contains_key(&to),
            "RenderGraph::add_node_edge: target node '{}' does not exist",
            to
        );
        let deps = self.dependencies.entry(to).or_default();
        if !deps.contains(&from) {
            deps.push(from);
            // Reset cache.
            self.cached_execution_order = None;
        }
    }

    pub fn run(
        &mut self,
        render_context: &RenderContext,
        shared: &mut RenderSharedResources,
        prepared: &PreparedFrame,
        final_output_view: &wgpu::TextureView,
    ) -> wgpu::CommandBuffer {
        // 1. 每帧开始时，尝试从冷却队列中回收旧资源
        self.pool
            .update(self.frame_count, render_context.frames_in_flight as u64);

        // 2. 关键防御：每帧清理 BindGroup 缓存。
        self.pool.clear_bind_group_cache();

        // Simple topological sort for execution order
        if self.cached_execution_order.is_none() {
            let order = self.topological_sort();
            self.log_structure(prepared, &order);
            self.cached_execution_order = Some(order);
        }
        let execution_order = self.cached_execution_order.as_ref().unwrap().clone();

        // 2. 预分析资源声明，进行合并和预分配
        // 注意：optional_input 仅在已有节点产出/强依赖该资源时才合并规格，
        // 避免为未启用的可选输入（如单独开启 SSGI 时的 ssr_output）分配未初始化的池化纹理。
        let mut merged_decls: HashMap<ResourceId<()>, ResourceDecl> = HashMap::new();
        let mut optional_decls: Vec<ResourceDecl> = Vec::new();
        for node_name in &execution_order {
            if let Some(node_state) = self.nodes.get(node_name) {
                if !node_state.node.is_enabled(prepared) {
                    continue;
                }
                let resources = node_state.node.node_resources(prepared);
                for decl in resources
                    .inputs
                    .into_iter()
                    .chain(resources.outputs.into_iter())
                    .chain(resources.internals.into_iter())
                {
                    if decl.optional {
                        optional_decls.push(decl);
                        continue;
                    }
                    merged_decls
                        .entry(decl.id.clone())
                        .and_modify(|existing| {
                            existing.spec.merge(&decl.spec);
                            // 如果有一个节点要求持久，则整体持久
                            if decl.lifetime == ResourceLifetime::Persistent {
                                existing.lifetime = ResourceLifetime::Persistent;
                            }
                        })
                        .or_insert(decl);
                }
            }
        }
        for decl in optional_decls {
            if let Some(existing) = merged_decls.get_mut(&decl.id) {
                existing.spec.merge(&decl.spec);
                if decl.lifetime == ResourceLifetime::Persistent {
                    existing.lifetime = ResourceLifetime::Persistent;
                }
            }
        }

        let mut active_resources: HashMap<ResourceId<()>, (ResourceKey, VirtualResource)> =
            HashMap::new();

        for (id, decl) in &merged_decls {
            // 跳过内置的 final_output（一般为 Surface），它不由池管理
            if *id == standard_resources::final_output().erase() {
                continue;
            }

            let lifetime = decl.lifetime;
            match &decl.spec {
                ResourceSpec::Texture(key) => {
                    let mut key = *key;
                    if key.width == 0 {
                        key.width = render_context.surface_config.width;
                    }
                    if key.height == 0 {
                        key.height = render_context.surface_config.height;
                    }
                    if key.format.is_none() {
                        key.format = Some(render_context.surface_config.format);
                    }

                    let tex = match lifetime {
                        ResourceLifetime::Transient => {
                            self.pool.acquire_texture(&render_context.device, key)
                        }
                        ResourceLifetime::Persistent => self.pool.acquire_persistent_texture(
                            &render_context.device,
                            id.name(),
                            key,
                        ),
                    };
                    active_resources.insert(
                        id.clone(),
                        (ResourceKey::Texture(key), VirtualResource::Texture(tex)),
                    );
                }
                ResourceSpec::Buffer(key) => {
                    let key = *key;
                    if key.size == 0 {
                        continue;
                    }

                    let (buf, actual_key) = match lifetime {
                        ResourceLifetime::Transient => {
                            self.pool.acquire_buffer(&render_context.device, key)
                        }
                        ResourceLifetime::Persistent => {
                            let b = self.pool.acquire_persistent_buffer(
                                &render_context.device,
                                id.name(),
                                key,
                            );
                            (b, key)
                        }
                    };
                    active_resources.insert(
                        id.clone(),
                        (
                            ResourceKey::Buffer(actual_key),
                            VirtualResource::Buffer(buf),
                        ),
                    );
                }
                _ => {}
            }
        }

        // 验证资源依赖
        if let Err(err) = self.validate_resource_dependencies(prepared, &execution_order) {
            log::error!("Resource dependency validation failed: {}", err);
            // 降级：返回一个空的完成编码器，而不是 panic
            return render_context
                .device
                .create_command_encoder(&Default::default())
                .finish();
        }

        // --- 核心重构：独立录制逻辑 ---
        let mut encoder =
            render_context
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Render Graph Encoder"),
                });

        {
            let mut context = FrameContext {
                render_context,
                shared,
                pool: &mut self.pool,
                prepared,
                extracted: &prepared.extracted,
                encoder: &mut encoder,
                final_output_view,
                frame_count: self.frame_count, // 传递 frame_count
                active_resources: &mut active_resources,
            };

            // 执行所有可用的节点
            for node_name in execution_order {
                if let Some(node_state) = self.nodes.get_mut(&node_name) {
                    if node_state.node.is_enabled(prepared) {
                        node_state.node.run(&mut context);
                    }
                }
            }
        }

        // 帧结束，回收所有资源
        for (id, (key, resource)) in active_resources {
            // 获取该资源的原始声明以判断生命周期
            // 如果是持久资源，我们跳过 release_deferred，让它留在 persistent_resources 中
            let is_persistent = merged_decls
                .get(&id)
                .map_or(false, |d| d.lifetime == ResourceLifetime::Persistent);
            if is_persistent {
                continue;
            }

            match (key, resource) {
                (ResourceKey::Texture(k), VirtualResource::Texture(t)) => {
                    self.pool.release_texture_deferred(k, t, self.frame_count);
                }
                (ResourceKey::Buffer(k), VirtualResource::Buffer(b)) => {
                    self.pool.release_buffer_deferred(k, b, self.frame_count);
                }
                _ => panic!("Resource key and type mismatch during release"),
            }
        }

        self.frame_count += 1;

        encoder.finish()
    }

    fn validate_resource_dependencies(
        &self,
        render_prepared: &PreparedFrame,
        execution_order: &Vec<String>,
    ) -> Result<(), String> {
        let mut available_resources: HashMap<ResourceId<()>, ()> = HashMap::new();

        // 添加一些内置的初始资源（如最终输出视图）
        available_resources.insert(standard_resources::final_output().erase(), ());

        for node_name in execution_order {
            if let Some(node_state) = self.nodes.get(node_name.as_str()) {
                if !node_state.node.is_enabled(render_prepared) {
                    continue;
                }
                let resources = node_state.node.node_resources(render_prepared);

                // 检查输入资源是否可用
                for input in resources.inputs {
                    if !input.optional && !available_resources.contains_key(&input.id) {
                        return Err(format!(
                            "Node '{}' requires input resource '{}' which is not available",
                            node_name, input.id
                        ));
                    }
                }

                // 将输出和内部资源标记为可用
                for output in resources
                    .outputs
                    .into_iter()
                    .chain(resources.internals.into_iter())
                {
                    available_resources.insert(output.id, ());
                }
            }
        }

        Ok(())
    }

    fn log_structure(&self, render_prepared: &PreparedFrame, _order: &Vec<String>) {
        log::info!("RenderGraph Topology Updated (Mermaid):");

        let mut mermaid = String::from("\n```mermaid\ngraph TD\n");

        // 定义子图，每个节点作为一个子图，显示其 input/output
        for node_name in _order {
            if let Some(node_state) = self.nodes.get(node_name.as_str()) {
                let resources = node_state.node.node_resources(render_prepared);

                // 创建 mermaid 子图节点表示
                mermaid.push_str(&format!("    subgraph {}[\"{}\"]\n", node_name, node_name));

                // 收集 input 和 output 的名称
                if !resources.inputs.is_empty() {
                    let inputs: Vec<String> = resources
                        .inputs
                        .iter()
                        .map(|i| i.id.name().to_string())
                        .collect();
                    mermaid.push_str(&format!(
                        "        {}_inputs[\"Inputs:\\n{}\"]\n",
                        node_name,
                        inputs.join("\\n")
                    ));
                }

                if !resources.internals.is_empty() {
                    let internals: Vec<String> = resources
                        .internals
                        .iter()
                        .map(|i| i.id.name().to_string())
                        .collect();
                    mermaid.push_str(&format!(
                        "        {}_internals[\"Internals:\\n{}\"]\n",
                        node_name,
                        internals.join("\\n")
                    ));
                }

                if !resources.outputs.is_empty() {
                    let outputs: Vec<String> = resources
                        .outputs
                        .iter()
                        .map(|o| o.id.name().to_string())
                        .collect();
                    mermaid.push_str(&format!(
                        "        {}_outputs[\"Outputs:\\n{}\"]\n",
                        node_name,
                        outputs.join("\\n")
                    ));
                }

                mermaid.push_str("    end\n");
            }
        }

        // 添加依赖边
        for (to, froms) in &self.dependencies {
            for from in froms {
                // 直接连线节点（子图），表示节点间的逻辑依赖
                mermaid.push_str(&format!("    {} --> {}\n", from, to));
            }
        }
        mermaid.push_str("```\n");

        log::info!("{}", mermaid);
    }

    pub fn node_resources(&self, node_name: &str) -> Option<NodeResources> {
        let node_state = self.nodes.get(node_name)?;
        let prepared = PreparedFrame::default();
        Some(node_state.node.node_resources(&prepared))
    }

    /// Returns the shared resources between two connected nodes.
    /// For an edge `from_node -> to_node`, finds resources that `from_node` outputs
    /// and `to_node` inputs, along with their texture/buffer specs.
    pub fn edge_resources(&self, from_node: &str, to_node: &str) -> Vec<EdgeResourceInfo> {
        let from_state = match self.nodes.get(from_node) {
            Some(s) => s,
            None => return Vec::new(),
        };
        let to_state = match self.nodes.get(to_node) {
            Some(s) => s,
            None => return Vec::new(),
        };

        let prepared = PreparedFrame::default();

        let from_resources = from_state.node.node_resources(&prepared);
        let to_resources = to_state.node.node_resources(&prepared);

        // Collect output resource names from `from_node`
        let from_output_names: std::collections::HashSet<&str> = from_resources
            .outputs
            .iter()
            .map(|d| d.id.name())
            .collect();

        // Find matching inputs in `to_node` that share the same resource name
        let mut results = Vec::new();
        for decl in &to_resources.inputs {
            if from_output_names.contains(decl.id.name()) {
                // Find the corresponding output from from_node to get the spec
                if let Some(from_decl) = from_resources.outputs.iter().find(|d| d.id.name() == decl.id.name()) {
                    results.push(EdgeResourceInfo {
                        name: decl.id.name().to_string(),
                        spec: from_decl.spec.clone(),
                    });
                } else {
                    results.push(EdgeResourceInfo {
                        name: decl.id.name().to_string(),
                        spec: decl.spec.clone(),
                    });
                }
            }
        }

        results
    }

    /// Sort node running order deterministically.
    pub fn topological_sort(&self) -> Vec<String> {
        let mut in_degree: HashMap<String, usize> = HashMap::new();
        for (node, deps) in &self.dependencies {
            in_degree.entry(node.clone()).or_insert(0);
            for _dep in deps {
                *in_degree.entry(node.clone()).or_insert(0) += 1;
            }
        }

        let mut enables: HashMap<String, Vec<String>> = HashMap::new();
        for (node, deps) in &self.dependencies {
            for dep in deps {
                enables
                    .entry(dep.clone())
                    .or_insert_with(Vec::new)
                    .push(node.clone());
            }
        }

        for next_nodes in enables.values_mut() {
            next_nodes.sort();
        }

        // 使用 BTreeSet 作为就绪队列，消除 HashMap 迭代的不确定性，确保每次拓扑排序的序号恒定不变
        let mut available: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for (node, &degree) in &in_degree {
            if degree == 0 {
                available.insert(node.clone());
            }
        }

        let mut result = Vec::new();
        while let Some(node) = available.pop_first() {
            result.push(node.clone());
            if let Some(next_nodes) = enables.get(&node) {
                for next in next_nodes {
                    let count = in_degree.get_mut(next).unwrap();
                    *count -= 1;
                    if *count == 0 {
                        available.insert(next.clone());
                    }
                }
            }
        }

        if result.len() != self.nodes.len() {
            log::error!(
                "RenderGraph cycle detected: sorted {} of {} nodes",
                result.len(),
                self.nodes.len()
            );
            debug_assert_eq!(
                result.len(),
                self.nodes.len(),
                "RenderGraph contains a dependency cycle"
            );
        }

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render_graph::{FrameContext, ResourceSpec, TextureId, TextureKey};

    struct DummyNode {
        inputs: Vec<TextureId>,
        outputs: Vec<TextureId>,
        enabled: bool,
    }

    impl Node for DummyNode {
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }

        fn is_enabled(&self, _prepared: &PreparedFrame) -> bool {
            self.enabled
        }

        fn node_resources(&self, _prepared: &PreparedFrame) -> NodeResources {
            let mut res = NodeResources::new();
            for id in &self.inputs {
                res = res.input(id.clone(), ResourceSpec::Texture(TextureKey::default()));
            }
            for id in &self.outputs {
                res = res.output(id.clone(), ResourceSpec::Texture(TextureKey::default()));
            }
            res
        }

        fn run(&mut self, _context: &mut FrameContext) {}
    }

    #[test]
    fn test_validate_resource_dependencies_and_disabled_nodes() {
        let mut graph = RenderGraph::new();
        let tex_a = TextureId::new("tex_a");
        let tex_b = TextureId::new("tex_b");

        graph.add_node(
            "producer",
            DummyNode {
                inputs: vec![],
                outputs: vec![tex_a.clone()],
                enabled: true,
            },
        );
        graph.add_node(
            "consumer",
            DummyNode {
                inputs: vec![tex_a.clone()],
                outputs: vec![tex_b.clone()],
                enabled: true,
            },
        );
        graph.add_node(
            "disabled_missing_input",
            DummyNode {
                inputs: vec![TextureId::new("missing")],
                outputs: vec![],
                enabled: false,
            },
        );
        graph.add_node_edge("producer", "consumer");

        let order = graph.topological_sort();
        assert_eq!(order.len(), 3);
        assert!(graph
            .validate_resource_dependencies(&PreparedFrame::default(), &order)
            .is_ok());
    }

    #[test]
    fn test_validate_resource_dependencies_detects_missing_input() {
        let mut graph = RenderGraph::new();
        graph.add_node(
            "broken",
            DummyNode {
                inputs: vec![TextureId::new("nonexistent")],
                outputs: vec![],
                enabled: true,
            },
        );

        let order = graph.topological_sort();
        let err = graph
            .validate_resource_dependencies(&PreparedFrame::default(), &order)
            .unwrap_err();
        assert!(err.contains("nonexistent"));
    }
}
