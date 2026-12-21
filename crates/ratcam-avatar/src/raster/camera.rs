use super::{COLOR, Engine};
use wgpu::{self as w, util::DeviceExt};

impl Engine {
    pub(super) fn expose(
        &self,
        enc: &mut w::CommandEncoder,
        input: &w::Texture,
        depth: &w::TextureView,
        output: &w::Texture,
        frame: u32,
    ) {
        let pipeline = self.camera.get_or_init(|| {
            let module = self
                .device
                .create_shader_module(w::include_wgsl!("camera.wgsl"));
            self.device
                .create_render_pipeline(&w::RenderPipelineDescriptor {
                    label: Some("Daylight camera"),
                    layout: None,
                    vertex: w::VertexState {
                        module: &module,
                        entry_point: Some("fullscreen"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(w::FragmentState {
                        module: &module,
                        entry_point: Some("expose"),
                        compilation_options: Default::default(),
                        targets: &[Some(COLOR.into())],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        });
        let ordinal = self
            .device
            .create_buffer_init(&w::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::bytes_of(&frame),
                usage: w::BufferUsages::UNIFORM,
            });
        let sampler = self.device.create_sampler(&w::SamplerDescriptor {
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let group = self.device.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry { binding: 3, resource: w::BindingResource::Sampler(&sampler) },
                w::BindGroupEntry {
                    binding: 0,
                    resource: w::BindingResource::TextureView(
                        &input.create_view(&Default::default()),
                    ),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(depth),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: ordinal.as_entire_binding(),
                },
            ],
        });
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("Daylight camera"),
            color_attachments: &[Some(w::RenderPassColorAttachment {
                view: &output.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Clear(w::Color::BLACK),
                    store: w::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
