//! The editor's layout: viewports, facial control board, emotion blend space, presets,
//! performance HUD, the wardrobe and the agent-activity strip. Handlers only call commands
//! (`State::act`); they never mutate the session directly.

mod desk;
pub(crate) use desk::last_round;
use crate::{State, WIN};
use ratcam_avatar::emotion::{self, PRESETS};
use ratcam_avatar::fits;
use ratcam_avatar::rig::Ctl;
use ratcam_commands::session::{Source, ViewKind};
use rune::{Color, Cx, Drag, El, Phase, TextStyle, Tx, col, el, row, text};
use serde_json::json;

/// Rune colours are linear; these are sRGB hex values, so roughly square them.
const fn lin(c: f32) -> f32 {
    c * c * (0.75 + 0.25 * c)
}
pub(crate) const fn hex(v: u32) -> Color {
    Color { r: lin(((v >> 16) & 0xff) as f32 / 255.0), g: lin(((v >> 8) & 0xff) as f32 / 255.0), b: lin((v & 0xff) as f32 / 255.0), a: 1.0 }
}
pub(crate) const BG: Color = hex(0x15171a);
pub(crate) const PANEL: Color = hex(0x1f2226);
pub(crate) const HEAD: Color = hex(0x2a2e33);
pub(crate) const EDGE: Color = hex(0x363b42);
pub(crate) const FG: Color = hex(0xe4e7eb);
pub(crate) const MUTED: Color = hex(0x8d96a0);
pub(crate) const ACCENT: Color = hex(0x4fa3ff);
pub(crate) const GOLD: Color = hex(0xe0b04a);
pub(crate) const GREEN: Color = hex(0x48c774);
const RED: Color = hex(0xe5534b);
pub(crate) const TRACK: Color = hex(0x101215);
const AGENT: Color = hex(0xc678dd);

pub(crate) fn t(s: impl Into<String>, size: f32, weight: f32, c: Color) -> El {
    text(s.into()).font(TextStyle::new(size, weight)).color(c)
}
fn rgbc(c: [f32; 3]) -> Color {
    Color { r: lin(c[0]), g: lin(c[1]), b: lin(c[2]), a: 1.0 }
}

const GAP: f32 = 6.0;
const PAD: f32 = 6.0;
const TOP_H: f32 = 32.0;
const BODY_H: f32 = WIN.1 - TOP_H - PAD * 2.0;
const BOARD_H: f32 = 308.0;
const LEFT_W: f32 = 364.0;
const RIGHT_W: f32 = 524.0;
const PERSP_W: f32 = WIN.0 - LEFT_W - RIGHT_W - PAD * 2.0 - 2.0 * GAP;
const ORTHO_H: f32 = 180.0;
const PROGRAM_H: f32 = 186.0;
const VIEW_H: f32 = BODY_H - ORTHO_H - PROGRAM_H - 2.0 * GAP;
const TITLE_H: f32 = 22.0;

/// Viewport image sizes (points), in session view order: persp, front, side, top.
pub fn view_sizes() -> [[f32; 2]; 4] {
    let small = [(PERSP_W - 2.0 * GAP) / 3.0, ORTHO_H - TITLE_H];
    [[PERSP_W, VIEW_H - TITLE_H], small, small, small]
}

fn kind_name(k: ViewKind) -> &'static str {
    match k {
        ViewKind::Persp => "persp",
        ViewKind::Front => "front",
        ViewKind::Side => "side",
        ViewKind::Top => "top",
    }
}
fn title_of(k: ViewKind) -> &'static str {
    match k {
        ViewKind::Persp => "PERSPECTIVE (LIT)",
        ViewKind::Front => "FRONT ORTHO (WIRE)",
        ViewKind::Side => "SIDE ORTHO (RIG)",
        ViewKind::Top => "TOP ORTHO",
    }
}

fn panel(title: &str, w: f32, h: f32, body: El) -> El {
    col()
        .size(w, h)
        .fill(PANEL)
        .radius(4.0)
        .border(1.0, EDGE)
        .clip_rounded(4.0)
        .child(row().w(w).h(TITLE_H).fill(HEAD).px(8.0).py(0.0).items_center().child(t(title, 11.0, 700.0, FG)))
        .child(body)
}

fn viewport(s: &State, i: usize) -> El {
    let v = &s.session.views[i];
    let kind = v.kind;
    let size = v.size;
    let img = el()
        .key(format!("vp-{i}"))
        .size(size[0], size[1])
        .pixels(&s.px[i])
        .on_drag(move |s: &mut State, d: &mut Drag, _tx: &mut Tx| {
            let view = kind_name(kind);
            let v = s.session.views[i];
            if d.phase == Phase::Down {
                if d.clicks >= 2 {
                    s.act("camera.view", json!({"view": view, "reset": true}), None);
                }
                let v = s.session.views[i];
                s.drag0 = if kind == ViewKind::Persp { [v.yaw, v.pitch] } else { v.pan };
                return;
            }
            let p = if kind == ViewKind::Persp {
                json!({"view": view, "yaw": s.drag0[0] - d.dx * 0.45, "pitch": s.drag0[1] + d.dy * 0.35})
            } else {
                let k = 2.0 * v.half_h / v.size[1];
                json!({"view": view, "pan": [s.drag0[0] - d.dx * k, s.drag0[1] + d.dy * k]})
            };
            s.act("camera.view", p, None);
        });
    let hint = match kind {
        ViewKind::Persp => "drag: orbit · double-click: reset",
        _ => "",
    };
    let title = row()
        .w(size[0])
        .h(TITLE_H)
        .fill(HEAD)
        .px(8.0)
        .items_center()
        .justify_between()
        .child(t(title_of(kind), 11.0, 700.0, FG))
        .child(t(hint, 10.0, 400.0, MUTED));
    col().fill(PANEL).border(1.0, if i == 0 { ACCENT } else { EDGE }).child(title).child(img)
}

fn toggle(label: &str, on: bool, f: fn(&mut State)) -> El {
    el().key(format!("tg-{label}"))
        .px(10.0).py(4.0)
        .radius(3.0)
        .fill(if on { hex(0x2d4a6b) } else { HEAD })
        .border(1.0, if on { ACCENT } else { EDGE })
        .child(t(label, 11.0, 600.0, if on { FG } else { MUTED }))
        .on_press(move |s: &mut State| f(s))
}

fn button(key: String, label: &str, active: bool, w: f32, f: impl Fn(&mut State) + 'static) -> El {
    el().key(key)
        .w(w)
        .h(23.0)
        .radius(3.0)
        .items_center()
        .px(8.0).py(0.0)
        .fill(if active { hex(0x2d4a6b) } else { HEAD })
        .border(1.0, if active { ACCENT } else { EDGE })
        .child(t(label, 10.5, 600.0, if active { FG } else { hex(0xc4cad1) }))
        .on_press(move |s: &mut State| f(s))
}

pub(crate) fn slider(c: Ctl, s: &State, w: f32) -> El {
    let (lo, hi) = c.range();
    let v = c.get(&s.session.model.rig);
    let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let label_w = if w < 195. { 86. } else { 96. };
    let tw = w - label_w - 36.0;
    let zero = ((0.0 - lo) / (hi - lo)).clamp(0.0, 1.0);
    let (a, b) = if f < zero { (f, zero) } else { (zero, f) };
    let track = el()
        .key(format!("sl-{}", c.label()))
        .size(tw, 14.0)
        .radius(3.0)
        .fill(TRACK)
        .border(1.0, EDGE)
        .child(el().absolute(a * tw, 2.0).size(((b - a) * tw).max(1.0), 10.0).radius(2.0).fill(hex(0x3d6f9e)))
        .child(el().absolute((f * tw - 4.0).clamp(0.0, tw - 8.0), -3.0).size(8.0, 20.0).radius(2.0).fill(hex(0xdfe5ec)))
        .on_drag(move |s: &mut State, d: &mut Drag, _tx: &mut Tx| {
            let u = (d.x / d.w).clamp(0.0, 1.0);
            let mut p = serde_json::Map::new();
            p.insert(c.field().into(), json!(lo + u * (hi - lo)));
            s.act("rig.set", serde_json::Value::Object(p), Some(format!("slider-{}", c.field())));
        });
    row()
        .w(w)
        .h(24.0)
        .items_center()
        .child(t(c.label(), 9.5, 600.0, MUTED).w(label_w).truncate())
        .child(track)
        .child(t(format!("{v:+.2}"), 10.0, 500.0, FG).w(36.0).px(4.0).py(0.0))
}

/// A 2D pad. `get` reads (x, y) in -1..1, `set` writes it.
pub(crate) fn pad(key: &'static str, size: f32, xy: (f32, f32), set: fn(f32, f32) -> serde_json::Value, dot: Color) -> El {
    let (x, y) = xy;
    let px = (x * 0.5 + 0.5) * size;
    let py = (0.5 - y * 0.5) * size;
    el().key(key.to_string())
        .size(size, size)
        .radius(size * 0.5)
        .fill(TRACK)
        .border(1.0, EDGE)
        .child(el().absolute(size * 0.5 - 0.5, 6.0).size(1.0, size - 12.0).fill(EDGE))
        .child(el().absolute(6.0, size * 0.5 - 0.5).size(size - 12.0, 1.0).fill(EDGE))
        .child(el().absolute(size * 0.2, size * 0.2).size(size * 0.6, size * 0.6).radius(size * 0.3).border(1.0, EDGE))
        .child(el().absolute(px - 9.0, py - 9.0).size(18.0, 18.0).radius(9.0).fill(dot).border(2.0, hex(0xffffff)))
        .on_drag(move |s: &mut State, d: &mut Drag, _tx: &mut Tx| {
            let nx = (d.x / d.w * 2.0 - 1.0).clamp(-1.0, 1.0);
            let ny = (1.0 - d.y / d.h * 2.0).clamp(-1.0, 1.0);
            s.act("rig.set", set(nx, ny), Some(key.to_string()));
        })
}

fn board(s: &State, w: f32) -> El {
    let rig = s.session.model.rig;
    let joy = row().w(w-16.).justify_between().items_center()
        .child(col().items_center().gap(2.).child(t("GAZE YAW / PITCH", 10., 600., MUTED))
            .child(pad("joy-gaze", 68., (rig.gaze_yaw / 40., rig.gaze_pitch / 35.), |x,y| json!({"gaze_yaw":x*40.,"gaze_pitch":y*35.}), GREEN)))
        .child(col().items_center().gap(2.).child(t("HEAD YAW / PITCH", 10., 600., MUTED))
            .child(pad("joy-head", 68., (rig.head_yaw / 35., rig.head_pitch / 25.), |x,y| json!({"head_yaw":x*35.,"head_pitch":y*25.}), GOLD)))
        .child(col().gap(6.)
            .child(toggle("AUTO BLINK", rig.auto_blink, |s| {
                s.act("rig.set", json!({"auto_blink": !s.session.model.rig.auto_blink}), None);
            }))
            .child(button("reset-rig".into(), "RESET RIG", false, 84., |s| { s.act("rig.reset", json!({}), None); })));
    let cw = (w - 24.) / 2.;
    let mut c1 = col().w(cw);
    let mut c2 = col().w(cw);
    for (i,c) in Ctl::BOARD.iter().enumerate() {
        if i < 7 { c1 = c1.child(slider(*c,s,cw)) } else { c2 = c2.child(slider(*c,s,cw)) }
    }
    panel("FACIAL CONTROL BOARD", w, BOARD_H, col().padding(8.).gap(8.).child(joy).child(row().gap(8.).child(c1).child(c2)))
}

pub(crate) fn blend_space(s: &State, w: f32, h: f32) -> El {
    let size = (w - 34.0).min(h - TITLE_H - 40.0);
    let mut field = el()
        .key("blend")
        .size(size, size)
        .fill(TRACK)
        .border(1.0, EDGE)
        .child(el().absolute(size * 0.5, 0.0).size(1.0, size).fill(EDGE))
        .child(el().absolute(0.0, size * 0.5).size(size, 1.0).fill(EDGE));
    for (name, v, a, _) in emotion::ANCHORS.iter() {
        let x = (v * 0.5 + 0.5) * size;
        let y = (0.5 - a * 0.5) * size;
        field = field
            .child(el().absolute(x - 3.0, y - 3.0).size(6.0, 6.0).radius(3.0).fill(MUTED))
            .child(t(*name, 9.0, 500.0, MUTED).absolute((x - 20.0).clamp(2.0, size - 44.0), (y + 4.0).clamp(2.0, size - 14.0)));
    }
    let (v, a) = s.session.model.emotion;
    let (px, py) = ((v * 0.5 + 0.5) * size, (0.5 - a * 0.5) * size);
    field = field
        .child(el().absolute(px - 9.0, py - 9.0).size(18.0, 18.0).radius(9.0).fill(Color { a: 0.25, ..ACCENT }).border(2.0, ACCENT))
        .on_drag(|s: &mut State, d: &mut Drag, _tx: &mut Tx| {
            let v = (d.x / d.w * 2.0 - 1.0).clamp(-1.0, 1.0);
            let a = (1.0 - d.y / d.h * 2.0).clamp(-1.0, 1.0);
            s.act("emotion.set", json!({"valence": v, "arousal": a}), Some("blend".into()));
        });
    let body = col()
        .padding(8.0)
        .gap(4.0)
        .items_center()
        .child(field)
        .child(t(format!("V {v:+.2}  ·  A {a:+.2}"), 10.0, 500.0, MUTED));
    panel("EMOTION BLEND SPACE", w, h, body)
}

fn presets_hud(s: &State, h: f32) -> El {
    let w = RIGHT_W - 178. - GAP;
    let mut list = row().w(w - 16.).flex_wrap().gap(5.);
    for p in &PRESETS {
        let id = p.id;
        list = list.child(button(format!("preset-{id}"), p.label, s.session.model.preset.as_deref() == Some(id), 0., move |s| {
            s.act("expression.apply", json!({"preset": id}), None);
        }).w_fit());
    }
    let hud = &s.hud;
    let line = |k: &str, v: String| row().w(162.).justify_between().child(t(k, 10., 600., MUTED)).child(t(v, 11., 600., FG));
    let mut stats = col().padding(8.).gap(7.)
        .child(line("RASTER", ratcam_avatar::raster::backend().into()))
        .child(line("TRIANGLES", hud.tris.to_string()))
        .child(line("4 VIEWS", format!("{:.2} MP", hud.megapixels)));
    if s.session.display.playing && hud.fps > 0. {
        stats = stats.child(line("FPS", format!("{:.1}", hud.fps)))
            .child(line("FRAME",format!("{:.2} ms",hud.frame_ms)))
            .child(line("RIG + RASTER",format!("{:.2} ms",hud.render_ms)));
    } else {
        stats = stats.child(line("PLAYBACK", if s.session.display.playing {"Starting"} else {"Paused"}.into()));
    }
    row().gap(GAP)
        .child(panel("EXPRESSION PRESETS", w, h, col().padding(8.).child(list)))
        .child(panel("PERFORMANCE HUD", 178., h, stats))
}

fn program(s: &State) -> El {
    let w = PERSP_W - 288.;
    let time = s.session.time;
    let start = (time / 10.).floor() * 10.;
    let mut scrub = el().key("time-rail").size(w,24.).fill(TRACK).radius(3.);
    for i in 1..20 {
        scrub = scrub.child(el().absolute(w * i as f32 / 20., 0.).size(1., if i%2==0 {12.} else {6.}).fill(EDGE));
    }
    scrub = scrub.child(el().absolute((time-start) as f32 * w / 10.,0.).size(2.,24.).fill(GOLD))
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            s.act("time.set",json!({"t":start + 10. * (d.x / d.w).clamp(0.,0.9999) as f64}),None);
        });
    let playing = s.session.display.playing;
    let transport = col().w(w).gap(9.)
        .child(row().w(w).justify_between().child(t("WEBCAM",11.,700.,FG)).child(t("PREVIEW",10.,700.,ACCENT)))
        .child(t("512 × 288   /   clean feed",11.,500.,MUTED))
        .child(row().gap(6.).items_center()
            .child(button("seek-zero".into(), "RESET", false, 56., |s| { s.act("time.set",json!({"t":0}),None); }))
            .child(button("play".into(), if playing {"PAUSE"} else {"PLAY"}, playing, 56., |s| {
                s.act("display.set",json!({"playing":!s.session.display.playing}),None);
            }))
            .child(t(format!("{time:.2} s"),12.,600.,FG)))
        .child(scrub)
        .child(row().w(w).justify_between().child(t(format!("{start:.0}s"),10.,500.,MUTED)).child(t(format!("{:.0}s",start+10.),10.,500.,MUTED)));
    panel("PROGRAM OUTPUT   /   LOCAL PREVIEW", PERSP_W, PROGRAM_H,
          row().padding(9.).gap(12.).child(el().size(256.,144.).pixels(&s.program)).child(transport))
}

// Keep raw paths in command replies, not in status and activity screenshots.
fn display_paths(text: &str) -> String {
    if !text.contains('/') { return text.into(); }
    let mut shown = text.to_owned();
    let data = ratcam_commands::data::root().0;
    for (path, label) in [(Some(data), "data:"), (std::env::home_dir(), "~")] {
        if let Some(path) = path.filter(|p| p.is_absolute() && p.parent().is_some()) {
            shown = shown.replace(&format!("{}/", path.display()), &format!("{label}/"));
            if shown.ends_with(&*path.to_string_lossy()) {
                shown.truncate(shown.len() - path.to_string_lossy().len());
                shown.push_str(label);
            }
        }
    }
    shown
}

fn wardrobe(s: &State) -> El {
    let w = RIGHT_W;
    let iw = w - 16.0;
    let cell = (iw - 6.) / 2.;
    let wd = &s.session.model.wardrobe;
    let lib = &s.session.lib;
    let mut body = col().padding(8.0).gap(4.0);

    let mut orow = row().gap(4.0).flex_wrap();
    for o in &lib.outfits {
        let name = o.name.clone();
        let label = name.clone();
        orow = orow.child(button(format!("outfit-{label}"), &label, false, 0.0, move |s| {
            s.act("outfit.load", json!({"name": name}), None);
        }).w_fit());
    }
    body = body.child(row().w(iw).justify_between().child(orow).child(
        row().gap(4.0)
            .child(button("fit-random".into(), "RANDOMISE", false, 0.0, |s| {
                s.seed = s.seed.wrapping_add(1);
                let seed = s.seed;
                s.act("fit.randomize", json!({"seed": seed}), None);
            }).w_fit())
            .child(button("fit-save".into(), "SAVE OUTFIT", false, 0.0, |s| {
                s.saved += 1;
                let name = format!("Saved {}", s.saved);
                s.act("outfit.save", json!({"name": name}), None);
            }).w_fit())
            .child(button("fit-clear".into(), "CLEAR", false, 0.0, |s| {
                s.act("fit.clear", json!({}), None);
            }).w_fit()),
    ));
    let mut grid = row().w(iw).gap(5.).flex_wrap();
    for (_group, ids) in fits::slot_groups(lib) {

        for id in ids {
            let item = &lib.items[&id];
            let worn = wd.variant_of(&id);
            let locked = wd.locked.contains(&id);
            let var = worn.and_then(|v| item.variants.get(v)).or(item.variants.first());
            let swatch = var.map(|v| rgbc(v.base)).unwrap_or(MUTED);
            let next_var = worn.map(|v| item.variants[(v + 1) % item.variants.len().max(1)].id.clone()).or(item.variants.first().map(|v| v.id.clone()));
            let (id_t, id_v, id_l) = (id.clone(), id.clone(), id.clone());
            let is_worn = worn.is_some();
            let name_el = row()
                .key(format!("item-{id}"))
                .w(cell - 122.0)
                .h(30.0)
                .gap(6.0)
                .items_center()
                .child(el().size(12.0, 12.0).radius(2.0).fill(swatch).border(1.0, if is_worn { FG } else { EDGE }))
                .child(col()
                    .child(t(&item.name, 11., 600., if is_worn { FG } else { hex(0xaab2bb) }).w(cell-144.).truncate())
                    .child(t(item.socket.name(), 9.,500., if is_worn {ACCENT} else {MUTED})))
                .on_press(move |s: &mut State| {
                    let cmd = if is_worn { "fit.unequip" } else { "fit.equip" };
                    if s.act(cmd, json!({"id": id_t}), None).is_some() && !s.status.starts_with("swapped") {
                        s.status.clear();
                    }
                });
            let vlabel = var.map(|v| v.id.clone()).unwrap_or_default();
            let vbtn = el()
                .key(format!("var-{id}"))
                .w(66.0)
                .h(18.0)
                .radius(3.0)
                .px(4.0)
                .items_center()
                .fill(if is_worn { HEAD } else { PANEL })
                .child(t(vlabel, 9.5, 500.0, if is_worn { FG } else { MUTED }).truncate())
                .on_press(move |s: &mut State| {
                    let p = if is_worn { json!({"id": id_v, "variant": next_var}) } else { json!({"id": id_v}) };
                    s.act("fit.equip", p, None);
                });
            let lbtn = el()
                .key(format!("lock-{id}"))
                .w(34.0)
                .h(18.0)
                .radius(3.0)
                .items_center()
                .px(4.0)
                .fill(if locked { hex(0x5a4316) } else { PANEL })
                .child(t(if locked { "LOCK" } else { "lock" }, 9.0, 600.0, if locked { GOLD } else { MUTED }))
                .on_press(move |s: &mut State| {
                    s.act("fit.lock", json!({"id": id_l, "locked": !locked}), None);
                });
            grid = grid.child(row().size(cell,34.).px(5.).gap(4.).items_center()
                .radius(4.).fill(if is_worn {hex(0x24384c)} else {TRACK})
                .border(1.,if is_worn {ACCENT} else {EDGE}).child(name_el).child(vbtn).child(lbtn));
        }
    }
    body = body.child(col().key("items").size(iw,232.).scroll(rune::ScrollSpec {stick_bottom:false}).child(grid));
    let bad = ["conflict", "requires", "locked", "not_found", "invalid", "io:", "failed", "unknown"];
    let status_c = if bad.iter().any(|b| s.status.contains(b)) { RED } else { MUTED };
    body = body.child(t(display_paths(&s.status), 10.0, 500.0, status_c).w(iw).wrap().max_lines(2).py(4.0));
    panel("WARDROBE · FITS LIBRARY", w, 338., body)
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    if s.layout == crate::Layout::Sheet {
        return crate::sheet::view(s);
    }
    // macOS draws the traffic lights over a full-size content view: start the bar after them.
    let inset = cx.titlebar_inset();
    let d = s.session.display;
    let (u, r) = (s.session.undo.len(), s.session.redo.len());
    let top = row()
        .w(WIN.0)
        .h(TOP_H)
        .fill(hex(0x0f1113))
        .pr(12.0)
        .pl(12.0 + inset)
        .gap(8.0)
        .items_center()
        .child(t("RATCAM TD", 13.0, 800.0, GOLD))
        .child(t(format!("{}   /   {} commands", s.session.model.character.as_deref().unwrap_or("SHITRAT_RIG_V0.1"), ratcam_commands::catalogue::catalogue().len()), 11.0, 500.0, MUTED).grow(1.0))
        .child(button("undo".into(), &format!("UNDO {u}"), false, 0.0, |s| { s.act("history.undo", json!({}), None); }).w_fit())
        .child(button("redo".into(), &format!("REDO {r}"), false, 0.0, |s| { s.act("history.redo", json!({}), None); }).w_fit())
        .child(toggle("LIVE", d.playing, |s| { let v = !s.session.display.playing; s.act("display.set", json!({"playing": v}), None); }))
        .child(toggle("WIRE", d.wire, |s| { let v = !s.session.display.wire; s.act("display.set", json!({"wire": v}), None); }))
        .child(toggle("GIZMOS", d.gizmos, |s| { let v = !s.session.display.gizmos; s.act("display.set", json!({"gizmos": v}), None); }))
        .child(toggle("AGENT", d.activity, |s| { let v = !s.session.display.activity; s.act("display.set", json!({"activity": v}), None); }));
    let orthos = row().gap(GAP).child(viewport(s,1)).child(viewport(s,2)).child(viewport(s,3));
    let center = col().w(PERSP_W).gap(GAP).child(viewport(s,0)).child(orthos).child(program(s));
    let face = row().gap(GAP).child(board(s,RIGHT_W - 174. - GAP)).child(blend_space(s,174.,BOARD_H));
    let right = col().w(RIGHT_W).gap(GAP).child(wardrobe(s)).child(face)
        .child(presets_hud(s,BODY_H - BOARD_H - 338. - 2.*GAP));
    let body = row().padding(PAD).gap(GAP).child(desk::column(s)).child(center).child(right);
    col().size(WIN.0, WIN.1).fill(BG).child(top).child(body)
}
