//! The editor's layout: viewports, facial control board, emotion blend space, presets,
//! performance HUD and the wardrobe.

use crate::viewports::render_all;
use crate::{Kind, State, View, WIN};
use ratcam_avatar::emotion::{self, PRESETS};
use ratcam_avatar::rig::Ctl;
use ratcam_avatar::fits;
use rune::{Color, Cx, Drag, El, TextStyle, Tx, col, el, row, text};
use rune::Phase;

/// Rune colours are linear; these are sRGB hex values, so square them (gamma ~2).
const fn lin(c: f32) -> f32 {
    c * c * (0.75 + 0.25 * c)
}
const fn hex(v: u32) -> Color {
    Color { r: lin(((v >> 16) & 0xff) as f32 / 255.0), g: lin(((v >> 8) & 0xff) as f32 / 255.0), b: lin((v & 0xff) as f32 / 255.0), a: 1.0 }
}
const BG: Color = hex(0x15171a);
const PANEL: Color = hex(0x1f2226);
const HEAD: Color = hex(0x2a2e33);
const EDGE: Color = hex(0x363b42);
const FG: Color = hex(0xe4e7eb);
const MUTED: Color = hex(0x8d96a0);
const ACCENT: Color = hex(0x4fa3ff);
const GOLD: Color = hex(0xe0b04a);
const GREEN: Color = hex(0x48c774);
const RED: Color = hex(0xe5534b);
const TRACK: Color = hex(0x101215);

fn t(s: impl Into<String>, size: f32, weight: f32, c: Color) -> El {
    text(s.into()).font(TextStyle::new(size, weight)).color(c)
}
fn rgbc(c: [f32; 3]) -> Color {
    Color { r: lin(c[0]), g: lin(c[1]), b: lin(c[2]), a: 1.0 }
}

const GAP: f32 = 6.0;
const PAD: f32 = 6.0;
const TOP_H: f32 = 32.0;
const VIEW_H: f32 = 548.0;
const BOARD_H: f32 = WIN.1 - TOP_H - VIEW_H - PAD * 2.0 - GAP * 2.0;
const PERSP_W: f32 = 500.0;
const RIGHT_W: f32 = 364.0;
const LEFT_W: f32 = WIN.0 - RIGHT_W - PAD * 2.0 - GAP;
const ORTHO_W: f32 = LEFT_W - PERSP_W - GAP;
const TITLE_H: f32 = 22.0;

pub fn view_layout() -> [View; 4] {
    let small_h = (VIEW_H - GAP) / 2.0 - TITLE_H;
    let half_w = (ORTHO_W - GAP) / 2.0;
    [
        View::new(Kind::Persp, (PERSP_W, VIEW_H - TITLE_H)),
        View::new(Kind::Front, (ORTHO_W, small_h)),
        View::new(Kind::Side, (half_w, small_h)),
        View::new(Kind::Top, (half_w, small_h)),
    ]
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
    let v = &s.views[i];
    let img = el()
        .key(format!("vp-{i}"))
        .size(v.size.0, v.size.1)
        .pixels(&s.px[i])
        .on_drag(move |s: &mut State, d: &mut Drag, _tx: &mut Tx| {
            let v = &mut s.views[i];
            if d.phase == Phase::Down {
                if d.clicks >= 2 {
                    *v = View::new(v.kind, v.size);
                }
                s.drag0 = match v.kind {
                    Kind::Persp => (v.yaw, v.pitch, 0.0, 0.0),
                    _ => (v.pan.0, v.pan.1, 0.0, 0.0),
                };
            } else {
                match v.kind {
                    Kind::Persp => {
                        v.yaw = s.drag0.0 - d.dx * 0.45;
                        v.pitch = (s.drag0.1 + d.dy * 0.35).clamp(-80.0, 80.0);
                    }
                    _ => {
                        let k = 2.0 * v.half_h / v.size.1;
                        v.pan.0 = s.drag0.0 - d.dx * k;
                        v.pan.1 = s.drag0.1 + d.dy * k;
                    }
                }
            }
            render_all(s);
        });
    let hint = match v.kind {
        Kind::Persp => "drag: orbit · double-click: reset",
        _ => "drag: pan · double-click: reset",
    };
    let title = row()
        .w(v.size.0)
        .h(TITLE_H)
        .fill(HEAD)
        .px(8.0).py(0.0)
        .items_center()
        .justify_between()
        .child(t(v.title(), 11.0, 700.0, FG))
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
        .on_press(move |s: &mut State| {
            f(s);
            render_all(s);
        })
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
        .on_press(move |s: &mut State| {
            f(s);
            render_all(s);
        })
}

fn slider(c: Ctl, s: &State, w: f32) -> El {
    let (lo, hi) = c.range();
    let v = c.get(&s.rig);
    let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let tw = w - 96.0 - 36.0;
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
            c.set(&mut s.rig, lo + u * (hi - lo));
            s.preset = None;
            render_all(s);
        });
    row()
        .w(w)
        .h(24.0)
        .items_center()
        .child(t(c.label(), 10.0, 600.0, MUTED).w(96.0))
        .child(track)
        .child(t(format!("{v:+.2}"), 10.0, 500.0, FG).w(36.0).px(4.0).py(0.0))
}

/// A 2D pad. `get` reads (x, y) in -1..1, `set` writes it.
fn pad(key: &str, size: f32, xy: (f32, f32), set: fn(&mut State, f32, f32), dot: Color) -> El {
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
            set(s, nx, ny);
            s.preset = None;
            render_all(s);
        })
}

fn board(s: &State, w: f32) -> El {
    let joy = col()
        .w(132.0)
        .gap(4.0)
        .items_center()
        .child(t("GAZE YAW / PITCH", 10.0, 700.0, MUTED))
        .child(pad("joy-gaze", 100.0, (s.rig.gaze_yaw / 40.0, s.rig.gaze_pitch / 35.0), |s, x, y| {
            s.rig.gaze_yaw = x * 40.0;
            s.rig.gaze_pitch = y * 35.0;
        }, GREEN))
        .child(t("HEAD YAW / PITCH", 10.0, 700.0, MUTED))
        .child(pad("joy-head", 100.0, (s.rig.head_yaw / 35.0, s.rig.head_pitch / 25.0), |s, x, y| {
            s.rig.head_yaw = x * 35.0;
            s.rig.head_pitch = y * 25.0;
        }, GOLD));
    let cw = (w - 132.0 - 24.0) / 2.0;
    let mut c1 = col().w(cw).gap(2.0);
    let mut c2 = col().w(cw).gap(2.0);
    for (i, c) in Ctl::BOARD.iter().enumerate() {
        if i < 7 { c1 = c1.child(slider(*c, s, cw)) } else { c2 = c2.child(slider(*c, s, cw)) }
    }
    c2 = c2.child(
        row().gap(6.0).px(0.0).py(6.0)
            .child(toggle("AUTO BLINK", s.rig.auto_blink, |s| s.rig.auto_blink = !s.rig.auto_blink))
            .child(button("reset-rig".into(), "RESET RIG", false, 84.0, |s| {
                s.rig = Default::default();
                s.va = (0.0, 0.0);
                s.preset = Some(0);
            })),
    );
    panel("FACIAL CONTROL BOARD", w, BOARD_H, row().padding(8.0).gap(8.0).child(joy).child(c1).child(c2))
}

fn blend_space(s: &State, w: f32) -> El {
    let size = (w - 34.0).min(BOARD_H - TITLE_H - 40.0);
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
    let (v, a) = s.va;
    let (px, py) = ((v * 0.5 + 0.5) * size, (0.5 - a * 0.5) * size);
    field = field
        .child(el().absolute(px - 9.0, py - 9.0).size(18.0, 18.0).radius(9.0).fill(Color { a: 0.25, ..ACCENT }).border(2.0, ACCENT))
        .on_drag(|s: &mut State, d: &mut Drag, _tx: &mut Tx| {
            let v = (d.x / d.w * 2.0 - 1.0).clamp(-1.0, 1.0);
            let a = (1.0 - d.y / d.h * 2.0).clamp(-1.0, 1.0);
            s.va = (v, a);
            emotion::blend(v, a).apply(&mut s.rig);
            s.preset = None;
            render_all(s);
        });
    let body = col()
        .padding(8.0)
        .gap(4.0)
        .items_center()
        .child(field)
        .child(t(format!("valence {v:+.2}  ·  arousal {a:+.2}"), 10.0, 500.0, MUTED));
    panel("EMOTION BLEND SPACE", w, BOARD_H, body)
}

pub fn apply_preset(s: &mut State, i: usize) {
    let p = &PRESETS[i];
    s.rig = (p.make)();
    s.va = p.va;
    s.preset = Some(i);
    if p.id == "smug-crown-adjust" && !s.wardrobe.worn.iter().any(|w| w.item == "crown.circuit") {
        let _ = s.wardrobe.equip(&s.lib, "crown.circuit", 0);
    }
}

fn presets_hud(s: &State, w: f32) -> El {
    let mut list = col().gap(3.0).px(8.0).py(6.0);
    for (i, p) in PRESETS.iter().enumerate() {
        list = list.child(button(format!("preset-{}", p.id), p.label, s.preset == Some(i), w - 16.0, move |s| apply_preset(s, i)));
    }
    let h = &s.hud;
    let line = |k: &str, v: String| row().w(w - 16.0).justify_between().child(t(k, 10.0, 600.0, MUTED)).child(t(v, 10.0, 600.0, FG));
    let hud = col()
        .px(8.0).py(2.0)
        .gap(2.0)
        .child(t("PERFORMANCE HUD", 10.0, 700.0, GOLD))
        .child(line("FPS", format!("{:.1}", h.fps)))
        .child(line("FRAME", format!("{:.2} ms", h.frame_ms)))
        .child(line("RIG + RASTER (4 views)", format!("{:.2} ms", h.render_ms)))
        .child(line("TRIS / PIXELS", format!("{} / {:.2} MP", h.tris, h.megapixels)));
    panel("EXPRESSION PRESETS", w, BOARD_H, col().child(list).child(hud))
}

fn wardrobe(s: &State) -> El {
    let w = RIGHT_W;
    let iw = w - 16.0;
    let mut body = col().padding(8.0).gap(4.0);
    body = body.child(t("OUTFITS", 10.0, 700.0, GOLD));
    let mut orow = row().gap(4.0).flex_wrap();
    for o in &s.lib.outfits {
        let name = o.name.clone();
        let label = name.clone();
        orow = orow.child(button(format!("outfit-{label}"), &label, false, 0.0, move |s| {
            if let Some(o) = s.lib.outfit(&name).cloned() {
                let errs = s.wardrobe.wear_outfit(&s.lib, &o);
                s.status = if errs.is_empty() { format!("wearing {name}") } else { errs.join("; ") };
            }
        }).w_fit());
    }
    body = body.child(orow);
    body = body.child(
        row().gap(4.0)
            .child(button("fit-random".into(), "RANDOMISE", false, 0.0, |s| {
                s.seed = s.seed.wrapping_add(1);
                s.wardrobe.randomize(&s.lib, s.seed);
                s.status = format!("random fit #{} (locks kept)", s.seed);
            }).w_fit())
            .child(button("fit-save".into(), "SAVE OUTFIT", false, 0.0, save_outfit).w_fit())
            .child(button("fit-clear".into(), "CLEAR", false, 0.0, |s| {
                s.wardrobe.worn.retain(|w| s.wardrobe.locked.contains(&w.item));
                s.status = "cleared (locks kept)".into();
            }).w_fit()),
    );
    for (group, ids) in fits::slot_groups(&s.lib) {
        body = body.child(t(group.to_uppercase(), 10.0, 700.0, GOLD).px(0.0).py(2.0));
        for id in ids {
            let item = &s.lib.items[&id];
            let worn = s.wardrobe.variant_of(&id);
            let locked = s.wardrobe.locked.contains(&id);
            let var = worn.and_then(|v| item.variants.get(v)).or(item.variants.first());
            let swatch = var.map(|v| rgbc(v.base)).unwrap_or(MUTED);
            let id_t = id.clone();
            let id_v = id.clone();
            let id_l = id.clone();
            let name_el = row()
                .key(format!("item-{id}"))
                .w(iw - 120.0)
                .h(22.0)
                .gap(6.0)
                .items_center()
                .child(el().size(12.0, 12.0).radius(2.0).fill(swatch).border(1.0, if worn.is_some() { FG } else { EDGE }))
                .child(t(&item.name, 11.0, if worn.is_some() { 700.0 } else { 500.0 }, if worn.is_some() { FG } else { hex(0xaab2bb) }))
                .on_press(move |s: &mut State| {
                    match s.wardrobe.toggle(&s.lib, &id_t) {
                        Ok(removed) if removed.iter().any(|r| r != &id_t) => s.status = format!("swapped out {}", removed.join(", ")),
                        Ok(_) => s.status = String::new(),
                        Err(e) => s.status = e,
                    }
                    render_all(s);
                });
            let vlabel = var.map(|v| v.id.clone()).unwrap_or_default();
            let vbtn = el()
                .key(format!("var-{id}"))
                .w(78.0)
                .h(18.0)
                .radius(3.0)
                .px(4.0).py(0.0)
                .items_center()
                .fill(if worn.is_some() { HEAD } else { PANEL })
                .child(t(vlabel, 9.5, 500.0, if worn.is_some() { FG } else { MUTED }).truncate())
                .on_press(move |s: &mut State| {
                    if !s.wardrobe.is_worn(&id_v) {
                        let _ = s.wardrobe.equip(&s.lib, &id_v, 0);
                    } else {
                        s.wardrobe.cycle_variant(&s.lib, &id_v);
                    }
                    render_all(s);
                });
            let lbtn = el()
                .key(format!("lock-{id}"))
                .w(34.0)
                .h(18.0)
                .radius(3.0)
                .items_center()
                .px(4.0).py(0.0)
                .fill(if locked { hex(0x5a4316) } else { PANEL })
                .child(t(if locked { "LOCK" } else { "lock" }, 9.0, 600.0, if locked { GOLD } else { MUTED }))
                .on_press(move |s: &mut State| {
                    if !s.wardrobe.locked.remove(&id_l) && s.wardrobe.is_worn(&id_l) {
                        s.wardrobe.locked.insert(id_l.clone());
                    }
                });
            body = body.child(row().w(iw).gap(4.0).items_center().child(name_el).child(vbtn).child(lbtn));
        }
    }
    let status_c = if s.status.contains("claim") || s.status.contains("needs") || s.status.contains("conflict") || s.status.contains("locked") { RED } else { MUTED };
    body = body.child(t(s.status.clone(), 10.0, 500.0, status_c).w(iw).wrap().max_lines(3).px(0.0).py(6.0));
    let worn: Vec<String> = s.wardrobe.worn.iter().map(|w| w.item.clone()).collect();
    body = body.child(t(format!("worn: {}", if worn.is_empty() { "nothing".into() } else { worn.join(", ") }), 9.5, 500.0, MUTED).w(iw).wrap().max_lines(3));
    panel("WARDROBE · FITS LIBRARY", w, WIN.1 - TOP_H - PAD * 2.0 - GAP, body)
}

fn save_outfit(s: &mut State) {
    s.saved += 1;
    let name = format!("Saved {}", s.saved);
    let o = s.wardrobe.to_outfit(&s.lib, &name);
    let src = ron::ser::to_string_pretty(&o, ron::ser::PrettyConfig::default()).unwrap_or_default();
    match &s.lib_dir {
        Some(dir) => {
            let path = dir.join("outfits").join(format!("saved-{}.ron", s.saved));
            match std::fs::write(&path, &src) {
                Ok(()) => s.status = format!("saved {}", path.display()),
                Err(e) => s.status = format!("save failed: {e}"),
            }
        }
        None => s.status = "saved in memory (no fits/ dir found)".into(),
    }
    s.lib.outfits.retain(|x| x.name != name);
    s.lib.outfits.push(o);
}

pub fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let top = row()
        .w(WIN.0)
        .h(TOP_H)
        .fill(hex(0x0f1113))
        .px(12.0).py(0.0)
        .gap(8.0)
        .items_center()
        .child(t("RATCAM TD", 13.0, 800.0, GOLD))
        .child(t("SHITRAT_RIG_V0.1 · low-poly procedural · Rune", 11.0, 500.0, MUTED).grow(1.0))
        .child(toggle("LIVE", s.live, |s| s.live = !s.live))
        .child(toggle("WIRE", s.wire, |s| s.wire = !s.wire))
        .child(toggle("GIZMOS", s.gizmos, |s| s.gizmos = !s.gizmos));
    let small = row().gap(GAP).child(viewport(s, 2)).child(viewport(s, 3));
    let views = row().gap(GAP).child(viewport(s, 0)).child(col().gap(GAP).child(viewport(s, 1)).child(small));
    let bw = LEFT_W - 2.0 * GAP;
    let board_w = (bw * 0.52).floor();
    let blend_w = (bw * 0.23).floor();
    let preset_w = bw - board_w - blend_w;
    let bottom = row().gap(GAP).child(board(s, board_w)).child(blend_space(s, blend_w)).child(presets_hud(s, preset_w));
    let left = col().w(LEFT_W).gap(GAP).child(views).child(bottom);
    let body = row().padding(PAD).gap(GAP).child(left).child(wardrobe(s));
    col().size(WIN.0, WIN.1).fill(BG).child(top).child(body)
}
