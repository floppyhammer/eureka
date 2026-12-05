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
