//! The rig sheet: every panel of the concept contact sheet in one fixed layout, rendered from
//! the live session. It is the eval suite's view (`ratcam-td --snap sheet.png --scene rig-sheet
//! --size 2000x1125 --scale 1.2`), so every hill-climb round renders the same shots at the same
//! framing. Set `RATCAM_PANELS_DIR` to also write each panel as its own PNG.

use crate::State;
use crate::ui::{BG, EDGE, FG, GOLD, HEAD, MUTED, PANEL, blend_space, hex, slider, t};
use ratcam_avatar::rig::Ctl;
use ratcam_commands::render::{self, SUITE, Shot};
use rune::{El, Pixels, col, el, row};

pub const SHEET: (f32, f32) = (2000.0, 1125.0);
/// Device pixels per point for the panel images (the suite snaps at `--scale 1.2`).
pub const SHEET_SCALE: f32 = 1.2;
const TITLE_H: f32 = 26.0;

/// A panel's frame on the sheet, in points: (x, y, w, h), including its title bar.
fn frame(id: &str) -> Option<(f32, f32, f32, f32)> {
    let thumbs = |i: usize| (15.0 + i as f32 * 188.0, 935.0, 178.0, 175.0);
    Some(match id {
        "beauty" => (15.0, 68.0, 650.0, 462.0),
        "front" => (677.0, 68.0, 643.0, 462.0),
        "side" => (15.0, 540.0, 650.0, 382.0),
        "top" => (677.0, 540.0, 643.0, 382.0),
        "topology" => (1336.0, 68.0, 300.0, 226.0),
        "groom" => (1336.0, 303.0, 300.0, 220.0),
        "whisker" => (1336.0, 533.0, 300.0, 194.0),
        "eye" => (1336.0, 738.0, 300.0, 184.0),
        "ear_jaw" => (1336.0, 935.0, 300.0, 175.0),
        "webcam" => (1650.0, 68.0, 334.0, 234.0),
        "expr_neutral" => thumbs(0),
        "expr_eye_contact" => thumbs(1),
        "expr_thinking" => thumbs(2),
        "expr_happy_bruxing" => thumbs(3),
        "expr_curious_whisking" => thumbs(4),
        "expr_ears_back_annoyed" => thumbs(5),
        "expr_smug_crown_adjust" => thumbs(6),
        _ => return None,
    })
}

/// Render every suite shot into `Pixels` (and PNGs when `RATCAM_PANELS_DIR` is set).
pub fn render_sheet(s: &mut State) {
    let dir = std::env::var_os("RATCAM_PANELS_DIR").map(std::path::PathBuf::from);
    if let Some(d) = &dir {
        let _ = std::fs::create_dir_all(d);
    }
    let session = &s.session;
    let shots: Vec<(Shot, usize, usize)> = SUITE
        .iter()
        .filter_map(|sh| {
            let (_, _, w, h) = frame(sh.id)?;
            Some((*sh, ((w - 2.0) * SHEET_SCALE) as usize, ((h - TITLE_H - 2.0) * SHEET_SCALE) as usize))
        })
        .collect();
    let imgs: Vec<_> = std::thread::scope(|sc| {
        let hs: Vec<_> = shots.iter().map(|(sh, w, h)| sc.spawn(move || render::render_shot(session, *sh, *w, *h, SHEET_SCALE))).collect();
        hs.into_iter().map(|h| h.join().expect("sheet shot")).collect()
    });
    s.sheet.clear();
    for ((sh, _, _), (w, h, rgba)) in shots.into_iter().zip(imgs) {
        if let Some(d) = &dir {
            let _ = ratcam_avatar::raster::write_png(&d.join(format!("{}.png", sh.id)), w, h, &rgba);
        }
        let px = Pixels::new();
        px.set(w as u32, h as u32, rgba);
        s.sheet.push((sh, px));
    }
}

fn boxed(title: &str, x: f32, y: f32, w: f32, h: f32, body: El) -> El {
    col()
        .absolute(x, y)
        .size(w, h)
        .fill(PANEL)
        .radius(5.0)
        .border(1.0, EDGE)
        .clip_rounded(5.0)
        .child(row().w(w).h(TITLE_H).fill(HEAD).px(9.0).items_center().child(t(title, 12.5, 700.0, FG)))
        .child(body)
}

fn missing(w: f32, h: f32, what: &str) -> El {
    col().size(w, h).items_center().justify_center().child(t(what, 11.0, 500.0, MUTED))
}

pub fn view(s: &State) -> El {
    let mut root = el().size(SHEET.0, SHEET.1).fill(BG);
    let tris = s.hud.tris;
    root = root.child(
        row()
            .absolute(0.0, 0.0)
            .size(SHEET.0, 52.0)
            .fill(hex(0x0f1113))
            .px(20.0)
            .items_center()
            .justify_between()
            .child(t("SHITRAT_FACIAL_RIG // RATCAM TD · REALTIME 3D AVATAR", 20.0, 700.0, FG))
            .child(t(format!("rig + raster {:.1} ms · {} tris · {}", s.hud.render_ms, tris, ratcam_avatar::raster::backend()), 14.0, 500.0, GOLD)),
    );
    for (sh, px) in &s.sheet {
        let Some((x, y, w, h)) = frame(sh.id) else { continue };
        let img = el().size(w - 2.0, h - TITLE_H - 2.0).pixels(px);
        root = root.child(boxed(sh.label, x, y, w, h, img));
    }
    // Facial control board: the real sliders.
    let (bx, by, bw, bh) = (1650.0, 318.0, 334.0, 402.0);
    let mut board = col().padding(8.0).gap(1.0);
    for c in Ctl::BOARD.iter() {
        board = board.child(slider(*c, s, bw - 16.0));
    }
    root = root.child(boxed("FACIAL CONTROL BOARD", bx, by, bw, bh, board));
    // Emotion blend space: the real pad.
    root = root.child(
        col()
            .absolute(1650.0, 733.0)
            .size(334.0, 210.0)
            .clip_rounded(5.0)
            .child(blend_space(s, 334.0, 210.0)),
    );
    root = root.child(boxed("AUDIO VISEME & WAV TRACK", 1650.0, 957.0, 334.0, 153.0, missing(330.0, 120.0, "no audio input · viseme track not built")));
    root
}
