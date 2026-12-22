//! One engine shared across concurrent camera jobs. Resolve each view to packed RGBA
//! for both Rune Pixels and the PNG exporter.
use super::{Camera, Canvas, Projection, Scene, Style, Vec3, Vec4};
use crate::mesh::{TAG_RAT, Tri};
use futures_lite::future::block_on;
use glam::Vec2;
use std::{collections::HashMap, sync::OnceLock};
use wgpu::{self as w, util::DeviceExt};

#[path = "camera.rs"]
mod camera;

const COLOR: w::TextureFormat = w::TextureFormat::Rgba8Unorm;
const DEPTH: w::TextureFormat = w::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
static ENGINE: OnceLock<Option<Engine>> = OnceLock::new();

pub(super) fn active() -> bool {
    matches!(ENGINE.get(), Some(Some(_)))
}

pub(super) fn draw(scene: &Scene, cam: &Camera, style: &Style, cv: &mut Canvas) -> bool {
    let Some(gpu) = ENGINE.get_or_init(|| {
        if std::env::var_os("RATCAM_CPU").is_some() {
            return None;
        }
        Engine::new().map_err(|e| eprintln!("Metal unavailable, using software: {e}")).ok()
    }) else {
        return false;
    };
    if cv.w.min(cv.h) == 0 || cv.w.max(cv.h) > gpu.device.limits().max_texture_dimension_2d as usize {
        return false;
    }
    if let Err(e) = gpu.render(scene, cam, style, cv) {
        eprintln!("Metal readback failed, using software: {e}");
        return false;
    }
    true
}

// Position, normal + kind (0 mesh, 1 backdrop, 2 stroke), albedo + roughness.
type Vertex = [[f32; 4]; 3];
fn face(t: &Tri) -> Vec3 {
    (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalize_or_zero()
}
fn xy(p: Vec4) -> Vec2 {
    p.truncate().truncate()
}
fn vertices(scene: &Scene, cam: &Camera, size: Vec2, scale: f32) -> Vec<Vertex> {
    let vp = cam.view_proj(size.x / size.y);
    let mut out = Vec::with_capacity(3 + 3 * scene.tris.len() + 6 * scene.segs.len());
    for p in [[-1., -1., 1., 1.], [3., -1., 1., 1.], [-1., 3., 1., 1.]] {
        out.push([p, [0., 0., 0., 1.], [0.; 4]]);
    }
    // Weld the procedural soup across lathe seams, not across hard creases or fit edges.
    let key = |p: Vec3| (p * 10000.).round().as_ivec3();
    let mut normals = HashMap::<_, Vec3>::new();
    for t in scene.tris.iter().filter(|t| t.tag == TAG_RAT) {
        let n = face(t);
        for p in t.p {
            *normals.entry(key(p)).or_default() += n;
        }
    }
    for t in &scene.tris {
        let color = Vec3::from(t.c);
        let roughness = if color.max_element() < 0.12 {
            0.23
        } else if t.tag == TAG_RAT {
            0.72
        } else {
            0.4
        };
        for (p, mut normal) in t.p.into_iter().zip(t.shading_normals()) {
            if t.tag == TAG_RAT {
                let smooth = normals[&key(p)].normalize_or_zero();
                if smooth.dot(normal) > 0.65 {
                    normal = smooth;
                }
            }
            out.push([
                p.extend(1.).to_array(),
                normal.extend(0.).to_array(),
                color.extend(roughness).to_array(),
            ]);
        }
    }
    // Expand strokes in screen pixels, preserving the original overlay/depth convention.
    for s in &scene.segs {
        let clip = |p: Vec3| vp * p.extend(1.);
        let (a, b) = (clip(s.a), clip(s.b));
        if a.w.min(b.w) <= 1e-4 {
            continue;
        }
        let (a, b) = (a / a.w, b / b.w);
        let dir = ((xy(b) - xy(a)) * size).normalize_or_zero();
        let d = (dir.perp() * s.w * scale / size).extend(0.).extend(0.);
        for mut p in [a - d, b - d, a + d, a + d, b - d, b + d] {
            p.z = if s.overlay { 0. } else { (p.z - 0.002).max(0.) };
            out.push([p.to_array(), [0., 0., 0., 2.], Vec3::from(s.c).extend(1.).to_array()]);
        }
    }
    out
}

// Project a soft elliptical contact patch from geometry near the lowest point of the avatar.
fn contact(scene: &Scene, cam: &Camera, size: Vec2) -> Vec4 {
    let points = scene.tris.iter().filter(|t| t.tag == TAG_RAT).flat_map(|t| t.p);
    let floor = points.clone().map(|p| p.y).fold(f32::INFINITY, f32::min);
    if !floor.is_finite() {
        return Vec4::ZERO;
    }
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = -lo;
    for p in points.filter(|p| p.y < floor + 0.12) {
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let center = ((lo + hi) * 0.5).with_y(floor);
    let vp = cam.view_proj(size.x / size.y);
    let p = vp * center.extend(1.);
    if p.w <= 0. {
        return Vec4::ZERO;
    }
    let uv = xy(p) / p.w * Vec2::new(0.5, -0.5) + 0.5;
    let radius = (hi - lo).max_element().max(0.1) * xy(vp.x_axis).length() * size.x / p.w;
    (uv * size)
        .extend(radius)
        .extend((cam.eye - cam.target).normalize().y.abs().max(0.12))
}

// Expand each connected strip once per camera. Adjacent segments share
// both endpoints of the join; coverage is a continuous pixel distance.
fn whiskers(out: &mut Vec<Vertex>, scene: &Scene, cam: &Camera, size: Vec2) {
    let Some(body) = &scene.body else { return };
    let vp = cam.view_proj(size.x / size.y);
    let scale = (size.y / 288.).max(0.7);
    let extent = 0.55 * scale + 1.05;
    for (line, dark) in &body.whiskers {
        let projected: Vec<_> = line.iter().map(|p| vp * p.extend(1.)).collect();
        if projected.iter().any(|p| p.w <= 1e-4) { continue; }
        let last = projected.len() - 1;
        let screen = |p: Vec4| xy(p) / p.w * size;
        let pair = |i: usize| {
            let p = projected[i];
            let dir = screen(projected[(i+1).min(last)]) - screen(projected[i.saturating_sub(1)]);
            let normal = dir.normalize_or_zero().perp();
            let along = i as f32 / last as f32;
            [-extent, extent].map(|offset| {
                let delta = normal * offset * 2. * p.w / size;
                let clip = p + Vec4::new(delta.x, delta.y, 0., 0.);
                [clip.to_array(), [offset, along, scale, *dark as u8 as f32], [0.;4]]
            })
        };
        let mut prev = pair(0);
        for i in 1..=last {
            let next = pair(i);
            out.extend([prev[0],prev[1],next[0],next[0],prev[1],next[1]]);
            prev = next;
        }
    }
}

struct Engine {
    device: w::Device,
    queue: w::Queue,
    pipeline: w::RenderPipeline,
    whisker_pipeline: w::RenderPipeline,
    camera: OnceLock<w::RenderPipeline>,
}
impl Engine {
    fn new() -> anyhow::Result<Self> {
        let instance = w::Instance::new(w::InstanceDescriptor {
            backends: w::Backends::METAL,
            ..w::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.request_adapter(&Default::default()))?;
        let (device, queue) = block_on(adapter.request_device(&Default::default()))?;
        let module = device.create_shader_module(w::include_wgsl!("studio.wgsl"));
        let make_pipeline = |hair: bool| device.create_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some(if hair { "Whisker coverage" } else { "Studio" }),
            layout: None,
            vertex: w::VertexState {
                module: &module,
                entry_point: Some(if hair { "strand_vertex" } else { "vertex" }),
                compilation_options: Default::default(),
                buffers: &[Some(w::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: w::VertexStepMode::Vertex,
                    attributes: &w::vertex_attr_array![0=>Float32x4, 1=>Float32x4, 2=>Float32x4],
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(!hair),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: SAMPLES,
                alpha_to_coverage_enabled: !hair,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: &module,
                entry_point: Some(if hair { "strand_pixel" } else { "pixel" }),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: COLOR,
                    blend: hair.then_some(w::BlendState::ALPHA_BLENDING),
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let pipeline = make_pipeline(false);
        let whisker_pipeline = make_pipeline(true);
        eprintln!("ratcam viewport: wgpu Metal, {}", adapter.get_info().name);
        Ok(Self { device, queue, pipeline, whisker_pipeline, camera: OnceLock::new() })
    }
    fn render(&self, scene: &Scene, cam: &Camera, s: &Style, cv: &mut Canvas) -> anyhow::Result<()> {
        let size = Vec2::new(cv.w as f32, cv.h as f32);
        let vp = cam.view_proj(size.x / size.y);
        let ortho = matches!(cam.proj, Projection::Ortho { .. });
        let photo = s.photo_frame.filter(|_| s.daylight && !ortho);
        let room = photo.is_some() && scene.body.as_ref().is_some_and(|b| b.room_light);
        let face = room && scene.body.as_ref().is_some_and(|b| b.face_fill);
        let ledge = scene.body.as_ref().and_then(|b| b.ledge.as_ref()).filter(|_| room);
        let globals = [
            vp.x_axis,
            vp.y_axis,
            vp.z_axis,
            vp.w_axis,
            cam.eye.extend(ortho as u8 as f32),
            (cam.eye - cam.target).normalize().extend(s.px_scale),
            size.extend(s.grid as u8 as f32).extend(s.shade as u8 as f32),
            Vec3::from(s.bg_top).extend(if face { 4. } else if room { 3. } else if photo.is_some() { 2. } else { s.daylight as u8 as f32 }),
            Vec3::from(s.bg_bottom).extend(s.soft_window as u8 as f32),
            Vec3::from(s.wire_color).extend(s.wire),
            contact(scene, cam, size),
        ];
        let globals = globals.map(|v| v.to_array());
        let mut uniforms = [[0.; 4]; 29];
        uniforms[..11].copy_from_slice(&globals);
        if let Some(body) = &scene.body {
            uniforms[11..27].copy_from_slice(&body.groom);
        }
        if let Some(desk) = ledge {
            uniforms[27..].copy_from_slice(&desk.pads.map(|p| p.extend(0.).to_array()));
        }
        let ub = self.device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&uniforms),
            usage: w::BufferUsages::UNIFORM,
        });
        let group = self.device.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: ub.as_entire_binding(),
            }],
        });
        let load = |label, contents: &[u8], usage| self.device.create_buffer_init(&w::util::BufferInitDescriptor { label: Some(label), contents, usage });
        let posed = scene.body.as_ref().filter(|b| !b.indices.list.is_empty());
        let body = posed.map(|body| (
            body.upload.get_or_init(|| load("Posed character", bytemuck::cast_slice(&body.vertices), w::BufferUsages::VERTEX)),
            body.indices.upload.get_or_init(|| load("Character triangles", bytemuck::cast_slice(&body.indices.list), w::BufferUsages::INDEX)),
            body.indices.list.len() as u32,
        ));
        // Wire edges count corners by vertex number, so that view alone unshares them.
        let loose = posed.filter(|_| s.wire > 0.).map(|body| {
            let corners: Vec<_> = body.indices.list.iter().map(|&i| body.vertices[i as usize]).collect();
            load("Loose character", bytemuck::cast_slice(&corners), w::BufferUsages::VERTEX)
        });
        let mut verts = vertices(scene, cam, size, s.px_scale);
        // Receiver is outside the scene/framing pass. Its rear edge intersects
        // the sleeves, so use the same depth test as the opaque geometry.
        if let Some(desk) = ledge {
            for (x, z) in [(-180., 50.), (180., 50.), (180., 75.), (-180., 50.), (180., 75.), (-180., 75.)] {
                let p = Vec3::new(x, 96.8, z) / desk.mm_per_unit - desk.origin;
                verts.push([p.extend(1.).to_array(), [0., 1., 0., -19.], [x, z, 0., 1.]]);
            }
        }
        let opaque = verts.len() as u32;
        if s.daylight { whiskers(&mut verts, scene, cam, size); }
        let vb = self.device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&verts),
            usage: w::BufferUsages::VERTEX,
        });
        let extent = w::Extent3d {
            width: cv.w as u32,
            height: cv.h as u32,
            depth_or_array_layers: 1,
        };
        let tex = |format, sample_count, usage| {
            self.device.create_texture(&w::TextureDescriptor {
                label: None,
                size: extent,
                mip_level_count: 1,
                sample_count,
                dimension: w::TextureDimension::D2,
                format,
                usage: w::TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats: &[],
            })
        };
        let color = tex(COLOR, SAMPLES, w::TextureUsages::empty()).create_view(&Default::default());
        let sampled = if photo.is_some() { w::TextureUsages::TEXTURE_BINDING } else { w::TextureUsages::empty() };
        let depth = if photo.is_some() {
            if cv.photo_depth.as_ref().is_none_or(|t| t.size() != extent) {
                cv.photo_depth = Some(tex(DEPTH, SAMPLES, sampled));
            }
            cv.photo_depth.as_ref().unwrap().create_view(&Default::default())
        } else {
            tex(DEPTH, SAMPLES, sampled).create_view(&Default::default())
        };
        let result = tex(COLOR, 1, w::TextureUsages::COPY_SRC | sampled);
        let stride = (extent.width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = self.device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: stride as u64 * extent.height as u64,
            mapped_at_creation: false,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &color,
                    depth_slice: None,
                    resolve_target: Some(&result.create_view(&Default::default())),
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::BLACK),
                        store: w::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(w::Operations {
                        load: w::LoadOp::Clear(1.),
                        store: if photo.is_some() { w::StoreOp::Store } else { w::StoreOp::Discard },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..opaque, 0..1);
            if let Some((buffer, index, count)) = body {
                if let Some(loose) = &loose {
                    pass.set_vertex_buffer(0, loose.slice(..));
                    pass.draw(0..count, 0..1);
                } else {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.set_index_buffer(index.slice(..), w::IndexFormat::Uint32);
                    pass.draw_indexed(0..count, 0, 0..1);
                }
            }
            if opaque < verts.len() as u32 {
                pass.set_pipeline(&self.whisker_pipeline);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(opaque..verts.len() as u32, 0..1);
            }
        }
        let result = if let Some(frame) = photo {
            let output = tex(COLOR, 1, w::TextureUsages::COPY_SRC);
            self.expose(&mut enc, &result, &depth, &output, frame);
            output
        } else { result };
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
            extent,
        );
        self.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        let slice = staging.slice(..);
        slice.map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(w::PollType::wait_indefinitely())?;
        rx.recv()??;
        let mapped = slice.get_mapped_range()?;
        for (row, src) in cv.rgba.chunks_exact_mut(cv.w * 4).zip(mapped.chunks_exact(stride as usize)) {
            row.copy_from_slice(&src[..row.len()]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Seg;

    #[test]
    fn camera_texture_repeats_by_frame_not_render_order() {
        let gpu = Engine::new().expect("Metal adapter");
        let cam = Camera::orbit(Vec3::ZERO, 0., 2., 5.6, 16.);
        let mut cv = Canvas::new(257, 145);
        let mut cached = None;
        let mut render = |photo_frame, daylight| {
            let style = Style { daylight, photo_frame, ..Default::default() };
            gpu.render(&Scene::default(), &cam, &style, &mut cv).unwrap();
            if let Some(texture) = &cached {
                assert_eq!(cv.photo_depth.as_ref(), Some(texture));
            } else if photo_frame.is_some() && daylight {
                cached = Some(cv.photo_depth.clone().unwrap());
            }
            cv.rgba.clone()
        };
        let base = render(None, true);
        let a = render(Some(300), true);
        assert_ne!(a, base);
        assert_ne!(a, render(Some(301), true));
        assert_eq!(a, render(Some(300), true));
        assert_eq!(base, render(None, true));
        assert_eq!(render(None, false), render(Some(300), false));
    }

    #[test]
    fn subpixel_whisker_crosses_every_column_and_fades_at_the_tip() {
        let gpu = Engine::new().expect("Metal adapter");
        let mut cv = Canvas::new(129, 129);
        let mut scene = Scene::default();
        let cam = Camera::ortho(Vec3::Z, Vec3::Y, Vec3::ZERO, 1.);
        let style = Style { daylight: true, ..Default::default() };
        gpu.render(&scene, &cam, &style, &mut cv).unwrap();
        let before = cv.rgba.clone();
        let mut body = crate::mesh::Surface::default();
        body.vertices = vec![[[0.; 4]; 3]; 3];
        // Cross blank plaster above the dark plant, centred in row 24.
        let p = Vec3::Y * (80. / 129.);
        body.whiskers.push((vec![p - Vec3::X, p, p + Vec3::X], true));
        scene.body = Some(body.into());
        gpu.render(&scene, &cam, &style, &mut cv).unwrap();
        let contrast = |x: usize| {
            let i = (24 * 129 + x) * 4;
            before[i].saturating_sub(cv.rgba[i])
        };
        for x in 8..110 {
            assert!(contrast(x) > 5, "gap at {x}: {}", contrast(x));
        }
        assert!(contrast(120) < contrast(64));
    }

    #[test]
    fn shared_corners_draw_every_triangle_in_solid_and_wire_views() {
        let gpu = Engine::new().expect("Metal adapter");
        let cam = Camera::ortho(Vec3::Z, Vec3::Y, Vec3::ZERO, 1.);
        let shot = |list: &[u32], wire| {
            let mut cv = Canvas::new(64, 64);
            let mut body = crate::mesh::Surface::default();
            body.vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| [[x, y, 0., 1.], [0., 0., 1., 0.], [1., 0., 0., 0.6]]).to_vec();
            body.indices = crate::mesh::Indices { list: list.to_vec(), ..Default::default() }.into();
            let scene = Scene { body: Some(body.into()), ..Default::default() };
            gpu.render(&scene, &cam, &Style { wire, ..Default::default() }, &mut cv).unwrap();
            [(48, 48), (16, 16)].map(|(x, y): (usize, usize)| cv.rgba[(y * 64 + x) * 4])
        };
        for wire in [0., 0.3] {
            let ([low, high], [_, half], [a, b]) = (shot(&[], wire), shot(&[0, 1, 2], wire), shot(&[0, 1, 2, 0, 2, 3], wire));
            assert!(a > low + 40 && b > high + 40, "{a} {b} over {low} {high}");
            assert_eq!(half, high);
        }
    }

    #[test]
    fn window_lights_only_the_daylight_view() {
        let gpu = Engine::new().expect("Metal adapter");
        let mut cv = Canvas::new(128, 72);
        let scene = Scene::default();
        let cam = Camera::ortho(Vec3::Z, Vec3::Y, Vec3::ZERO, 1.);
        let studio = Style::default();
        gpu.render(&scene, &cam, &studio, &mut cv).unwrap();
        let before = cv.rgba.clone();
        let program = Style { daylight: true, ..studio };
        gpu.render(&scene, &cam, &program, &mut cv).unwrap();
        let row = &cv.rgba[24 * 128 * 4..];
        assert!(row[122 * 4] > row[8 * 4].saturating_add(40));
        gpu.render(&scene, &cam, &studio, &mut cv).unwrap();
        assert_eq!(before, cv.rgba);
    }

    #[test]
    fn metal_reads_unaligned_rows_and_respects_depth_and_overlays() {
        let cam = Camera::ortho(Vec3::Z, Vec3::Y, Vec3::ZERO, 1.);
        let mut scene = Scene::default();
        for (z, c) in [(0.5, [1., 0., 0.]), (0., [0., 1., 0.])] {
            scene.tris.push(Tri {
                p: [Vec3::new(-1., -1., z), Vec3::new(1., -1., z), Vec3::new(0., 1., z)],
                c,
                normals: [Vec3::ZERO; 3],
                tag: TAG_RAT,
            });
        }
        let mut cv = Canvas::new(67, 61);
        let center = (30 * 67 + 33) * 4;
        let gpu = Engine::new().expect("Metal adapter");
        gpu.render(&scene, &cam, &Style::default(), &mut cv).unwrap();
        assert!(cv.rgba[center] > cv.rgba[center + 1]);
        assert!(cv.rgba.chunks_exact(4).all(|p| p[3] == 255));
        scene.segs.push(Seg {
            a: -Vec3::X,
            b: Vec3::X,
            c: [0., 0., 1.],
            w: 3.,
            overlay: true,
        });
        gpu.render(&scene, &cam, &Style::default(), &mut cv).unwrap();
        assert_eq!(&cv.rgba[center..center + 4], &[0, 0, 255, 255]);
    }
}
