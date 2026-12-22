use super::*;
use futures_lite::future::block_on;
use std::time::Instant;
use wgpu::{self as w, util::DeviceExt};

pub(super) fn run(path: &Path, mode: &str, coat: &Coat) -> Result<()> {
    std::fs::create_dir(path)?;
    let instance = w::Instance::new(w::InstanceDescriptor {
        backends: w::Backends::METAL,
        ..w::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&Default::default()))?;
    eprintln!("Metal: {}", adapter.get_info().name);
    // A whole body's coat is bigger than the default 256 MB buffer.
    let (device, queue) = block_on(adapter.request_device(&w::DeviceDescriptor {
        required_limits: w::Limits {
            max_buffer_size: adapter.limits().max_buffer_size,
            ..Default::default()
        },
        ..Default::default()
    }))?;
    let module = device.create_shader_module(w::include_wgsl!("agouti.wgsl"));
    let format = w::TextureFormat::Rgba8Unorm;
    let z = w::TextureFormat::Depth32Float;
    let Camera { high, mid, deep } = coat.camera;
    let ball = f64::from(u8::from(coat.body.is_none()));
    let constants = [
        ("ball", ball),
        ("high", high.into()),
        ("mid", mid.into()),
        ("deep", deep.into()),
    ];
    let options = || w::PipelineCompilationOptions {
        constants: &constants,
        ..Default::default()
    };
    let make = |vertex: &str, fragment: &str, layout: &[Option<w::VertexBufferLayout>]| {
        let topology = match vertex {
            "body" => w::PrimitiveTopology::TriangleList,
            _ => w::PrimitiveTopology::TriangleStrip,
        };
        device.create_render_pipeline(&w::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: w::VertexState {
                module: &module,
                entry_point: Some(vertex),
                compilation_options: options(),
                buffers: layout,
            },
            primitive: w::PrimitiveState {
                topology,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: z,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: 4,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: &module,
                entry_point: Some(fragment),
                compilation_options: options(),
                targets: &[Some(w::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let plate = make("plate", "room", &[]);
    let hair = make(
        "ribbon",
        "fibre",
        &[Some(w::VertexBufferLayout {
            array_stride: size_of::<Segment>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &w::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4],
        })],
    );
    let upload = |contents: &[u8], usage| {
        device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let buffer = upload(
        bytemuck::cast_slice(&coat.segments),
        w::BufferUsages::VERTEX,
    );
    let uniform = device.create_buffer(&w::BufferDescriptor {
        label: None,
        size: 16,
        mapped_at_creation: false,
        usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
    });
    let mut ramps = coat.ramps.clone();
    ramps.resize(MAX_RAMPS, [[0.; 4]; 3]);
    let ramps = device.create_buffer_init(&w::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&ramps),
        usage: w::BufferUsages::UNIFORM,
    });
    let entries = [(0, &uniform), (2, &ramps)].map(|(binding, buffer)| w::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    });
    let bind = |pipeline: &w::RenderPipeline, entries: &[w::BindGroupEntry]| {
        device.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries,
        })
    };
    let room_view = bind(&plate, &entries[..1]);
    let hair_view = bind(&hair, &entries);
    let body = coat.body.as_ref().map(|b| {
        let pipeline = make(
            "body",
            "skin",
            &[Some(w::VertexBufferLayout {
                array_stride: size_of::<[f32; 6]>() as u64,
                step_mode: w::VertexStepMode::Vertex,
                attributes: &w::vertex_attr_array![0=>Float32x3,1=>Float32x3],
            })],
        );
        let view = bind(&pipeline, &entries[..1]);
        let points = upload(bytemuck::cast_slice(&b.points), w::BufferUsages::VERTEX);
        let tris = upload(bytemuck::cast_slice(&b.tris), w::BufferUsages::INDEX);
        (pipeline, view, points, tris, b.tris.len() as u32 * 3)
    });
    let (width, height) = if mode == "bench" {
        (1280, 720)
    } else {
        (670, 756)
    };
    let size = w::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = |format, sample_count, usage| {
        device.create_texture(&w::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count,
            dimension: w::TextureDimension::D2,
            format,
            usage: w::TextureUsages::RENDER_ATTACHMENT | usage,
            view_formats: &[],
        })
    };
    let color = texture(format, 4, w::TextureUsages::empty()).create_view(&Default::default());
    let depth = texture(z, 4, w::TextureUsages::empty()).create_view(&Default::default());
    let result = texture(format, 1, w::TextureUsages::COPY_SRC);
    let view = result.create_view(&Default::default());
    let resolved =
        texture(format, 1, w::TextureUsages::TEXTURE_BINDING).create_view(&Default::default());
    let lens = device.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some("Fibre resolve"),
        layout: None,
        vertex: w::VertexState {
            module: &module,
            entry_point: Some("plate"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: w::PrimitiveState {
            topology: w::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module: &module,
            entry_point: Some("lens"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let lens_source = device.create_bind_group(&w::BindGroupDescriptor {
        label: None,
        layout: &lens.get_bind_group_layout(0),
        entries: &[w::BindGroupEntry {
            binding: 1,
            resource: w::BindingResource::TextureView(&resolved),
        }],
    });
    let stride = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
    let staging = device.create_buffer(&w::BufferDescriptor {
        label: None,
        size: stride as u64 * height as u64,
        mapped_at_creation: false,
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
    });
    let mut pixels = vec![0; (width * height * 4) as usize];
    let frames = match mode {
        "turn" => 180,
        "bench" => 330,
        _ => 1,
    };
    // Exercise the entire draw, resolve and blocking readback twice before
    // publishing. Neither draw advances the turn or consumes a frame number.
    const WARMUP: usize = 2;
    for draw in 0..WARMUP + frames {
        let start = Instant::now();
        let (s, c) = yaw(draw.saturating_sub(WARMUP)).sin_cos();
        queue.write_buffer(
            &uniform,
            0,
            bytemuck::cast_slice(&[width as f32, height as f32, s, c]),
        );
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &color,
                    depth_slice: None,
                    resolve_target: Some(&resolved),
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::BLACK),
                        store: w::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(w::Operations {
                        load: w::LoadOp::Clear(1.),
                        store: w::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&plate);
            pass.set_bind_group(0, &room_view, &[]);
            pass.draw(0..4, 0..1);
            if let Some((pipeline, view, points, tris, count)) = &body {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, view, &[]);
                pass.set_vertex_buffer(0, points.slice(..));
                pass.set_index_buffer(tris.slice(..), w::IndexFormat::Uint32);
                pass.draw_indexed(0..*count, 0, 0..1);
            }
            pass.set_pipeline(&hair);
            pass.set_bind_group(0, &hair_view, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..4, 0..coat.segments.len() as u32);
        }
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::BLACK),
                        store: w::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&lens);
            pass.set_bind_group(0, &lens_source, &[]);
            pass.draw(0..4, 0..1);
        }
        enc.copy_texture_to_buffer(
            result.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &staging,
                layout: w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            size,
        );
        queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        staging.slice(..).map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device.poll(w::PollType::wait_indefinitely())?;
        rx.recv()??;
        {
            let mapped = staging.slice(..).get_mapped_range()?;
            for (dst, src) in pixels
                .chunks_exact_mut(width as usize * 4)
                .zip(mapped.chunks_exact(stride as usize))
            {
                dst.copy_from_slice(&src[..dst.len()]);
            }
        }
        staging.unmap();
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let Some(frame) = draw.checked_sub(WARMUP) else {
            eprintln!("warmup {draw} {ms:.6} ms");
            continue;
        };
        println!("{frame} {ms:.6}");
        if mode != "bench" {
            image::save_buffer(
                path.join(format!("{frame:03}.png")),
                &pixels,
                width,
                height,
                image::ColorType::Rgba8,
            )?;
        }
    }
    Ok(())
}
