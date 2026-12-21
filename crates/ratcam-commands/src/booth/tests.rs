use super::*;
use serde_json::json;

const MED: f32 = 0.78;

fn beat(frame: u32, cue: serde_json::Value) -> Beat {
    serde_json::from_value(json!({"frame": frame, "cue": cue})).unwrap()
}

fn cut(frame: u32, name: &str) -> Beat {
    beat(frame, json!({"tool": "camera_cut", "name": name}))
}

#[test]
fn tools_are_strict_enums_with_no_passthrough() {
    let ok = [
        json!({"tool": "camera_cut", "name": "wide"}),
        json!({"tool": "camera_cut", "name": "close"}),
        json!({"tool": "camera_push_in"}),
        json!({"tool": "graphic_show", "id": "bargain_bin"}),
        json!({"tool": "graphic_hide"}),
    ];
    for c in ok {
        serde_json::from_value::<Cue>(c.clone()).unwrap_or_else(|e| panic!("{c}: {e}"));
    }
    let bad = [
        json!({"tool": "camera_cut", "name": "extreme"}),
        json!({"tool": "camera_cut", "name": "wide", "fov": 3}),
        json!({"tool": "camera_push_in", "amount": 2}),
        json!({"tool": "camera_dramatic_zoom"}),
        json!({"tool": "graphic_show", "id": "https://example.com/a.png"}),
        json!({"tool": "graphic_show", "id": "../../etc/passwd"}),
        json!({"tool": "graphic_show_text", "text": "hi"}),
        json!({"tool": "accessory_wear", "id": "crown"}),
        json!({"tool": "graphic_hide", "id": "bargain_bin"}),
        json!({"name": "wide"}),
    ];
    for c in bad {
        assert!(serde_json::from_value::<Cue>(c.clone()).is_err(), "accepted {c}");
    }
    assert!(serde_json::from_value::<Beat>(json!({"frame": 1, "cue": {"tool": "graphic_hide"}, "t": 0.1})).is_err());
    assert!(serde_json::from_value::<Beat>(json!({"frame": -1, "cue": {"tool": "graphic_hide"}})).is_err());
}

#[test]
fn schema_advertises_only_the_v1_tools() {
    let s = line_schema().to_string();
    for t in ["camera_cut", "camera_push_in", "graphic_show", "graphic_hide", "bargain_bin"] {
        assert!(s.contains(t), "{t}");
    }
    for t in ["dramatic", "pull_out", "gaze", "accessory", "show_text", "gesture"] {
        assert!(!s.contains(t), "{t}");
    }
}

#[test]
fn adapter_enforces_gap_order_bounds_beats_and_one_push() {
    let mut r = Recorder::new(739).unwrap();
    assert!(r.offer(cut(10, "medium")).is_ok());
    assert!(r.offer(cut(69, "close")).unwrap_err().contains("gap"));
    assert!(r.offer(cut(5, "close")).unwrap_err().contains("gap"));
    assert!(r.offer(cut(70, "close")).is_ok());
    assert!(r.offer(beat(130, json!({"tool": "camera_push_in"}))).unwrap_err().contains("no push from close"));
    assert!(r.offer(cut(130, "medium")).is_ok());
    assert!(r.offer(beat(190, json!({"tool": "camera_push_in"}))).is_ok());
    assert!(r.offer(cut(250, "wide")).is_ok());
    assert!(r.offer(beat(310, json!({"tool": "camera_push_in"}))).unwrap_err().contains("push"));
    assert!(r.offer(cut(800, "wide")).unwrap_err().contains("past the take"));
    let mut r = Recorder::new(10_000).unwrap();
    let mut f = 0;
    for i in 0..MAX_BEATS {
        let b = if i % 2 == 0 { cut(f, "close") } else { cut(f, "medium") };
        r.offer(b).unwrap();
        f += GAP;
    }
    assert!(r.offer(cut(f, "wide")).unwrap_err().contains("beats"));
    assert_eq!(r.journal().events.len(), MAX_BEATS);
}

#[test]
fn adapter_rejects_no_op_beats_and_honours_ttls() {
    let show = json!({"tool": "graphic_show", "id": "bargain_bin"});
    let mut r = Recorder::new(2000).unwrap();
    assert!(r.offer(cut(0, "wide")).unwrap_err().contains("already on wide"));
    assert!(r.offer(beat(0, json!({"tool": "graphic_hide"}))).unwrap_err().contains("no graphic"));
    r.offer(beat(0, show.clone())).unwrap();
    assert!(r.offer(beat(60, show.clone())).unwrap_err().contains("is up"));
    // The graphic expired on its own, so a hide after the TTL has nothing to hide.
    assert!(r.offer(beat(GRAPHIC_TTL, json!({"tool": "graphic_hide"}))).unwrap_err().contains("no graphic"));
    // Camera beats wait until the box has faded and the aim has come back.
    let clear = GRAPHIC_TTL + FADE_FRAMES + AIM_FRAMES;
    assert!(r.offer(cut(clear - 1, "close")).unwrap_err().contains("holds the framing"));
    r.offer(cut(clear, "close")).unwrap();
    assert!(r.offer(beat(clear + GAP, show)).unwrap_err().contains("wide or medium"));
    // After the shot TTL the camera is back on wide.
    assert!(r.offer(cut(clear + SHOT_TTL, "wide")).unwrap_err().contains("already on wide"));
}

#[test]
fn stdin_jsonl_replies_per_line_and_journals_accepted_beats() {
    let input = [
        r#"{"frame":30,"cue":{"tool":"camera_cut","name":"medium"}}"#,
        r#"{"frame":40,"cue":{"tool":"camera_cut","name":"close"}}"#,
        "not json",
        r#"{"frame":120,"cue":{"tool":"graphic_show","id":"bargain_bin"}}"#,
        "",
    ]
    .join("\n");
    let mut out = Vec::new();
    let mut saves = Vec::new();
    let j = record(739, input.as_bytes(), &mut out, |j| {
        saves.push(j.events.len());
        Ok(())
    })
    .unwrap();
    assert_eq!(saves, [1, 2, 2], "saved after each accepted beat and at EOF");
    let replies: Vec<serde_json::Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0], json!({"accepted": true}));
    assert_eq!(replies[1]["accepted"], false);
    assert!(replies[2]["reason"].is_string());
    assert_eq!(replies[3], json!({"accepted": true}));
    assert_eq!(j.version, 1);
    assert_eq!(j.fps, 30);
    assert_eq!(j.events.iter().map(|b| b.frame).collect::<Vec<_>>(), [30, 120]);
    let text = serde_json::to_string(&j).unwrap();
    assert_eq!(serde_json::from_str::<Journal>(&text).unwrap(), j);
}

#[test]
fn replay_refuses_journals_the_adapter_would_have_rejected() {
    let j = |events: Vec<Beat>| Journal { version: 1, fps: 30, events };
    assert!(Director::new(j(vec![cut(10, "medium"), cut(20, "close")]), 739).is_err());
    assert!(Director::new(j(vec![cut(10, "medium")]), 5).is_err());
    assert!(Director::new(Journal { version: 2, ..j(vec![]) }, 739).is_err());
    assert!(Director::new(Journal { fps: 60, ..j(vec![]) }, 739).is_err());
    assert!(Director::new(j(vec![cut(10, "medium")]), 739).is_ok());
}

#[test]
fn executor_starts_wide_cuts_hard_pushes_eased_and_returns_on_ttl() {
    let d = Director::new(Journal { version: 1, fps: 30, events: vec![
        cut(60, "medium"),
        beat(150, json!({"tool": "camera_push_in"})),
    ] }, 1000).unwrap();
    let wide = Program { zoom: 1.0, at: ANCHOR, graphic: 0.0, id: None };
    assert_eq!(d.at(0), wide);
    assert_eq!(d.at(59), wide);
    assert_eq!(d.at(60).zoom, MED, "a cut is instant");
    let mid = d.at(150 + PUSH_FRAMES / 2).zoom;
    assert!(mid < MED && mid > MED * PUSH_FACTOR);
    assert!((d.at(150 + PUSH_FRAMES).zoom - MED * PUSH_FACTOR).abs() < 1e-6);
    // No camera beat for SHOT_TTL frames: ease back to wide, never a cut.
    let due = 150 + SHOT_TTL;
    assert!((d.at(due - 1).zoom - MED * PUSH_FACTOR).abs() < 1e-6);
    let back = d.at(due + RETURN_FRAMES / 2).zoom;
    assert!(back > MED * PUSH_FACTOR && back < 1.0);
    assert_eq!(d.at(due + RETURN_FRAMES), wide);
    // Pure function of the frame: any order of queries gives the same answer.
    assert_eq!(d.at(170), d.clone().at(170));
}

#[test]
fn graphic_reveals_after_the_aim_and_never_under_a_zoom() {
    let d = Director::new(Journal { version: 1, fps: 30, events: vec![
        cut(0, "medium"),
        beat(60, json!({"tool": "graphic_show", "id": "bargain_bin"})),
        beat(150, json!({"tool": "graphic_hide"})),
    ] }, 1000).unwrap();
    // Aim first, box second: the framing holds while the box is read.
    assert_eq!(d.at(60).at[0], 0.5);
    assert_eq!(d.at(60 + AIM_FRAMES).at[0], SHOULDER_X);
    assert_eq!(d.at(60 + AIM_FRAMES).graphic, 0.0);
    let mut last = 0.0;
    for f in 60 + AIM_FRAMES..=60 + AIM_FRAMES + FADE_FRAMES {
        let g = d.at(f).graphic;
        assert!(g >= last && g - last <= 0.2, "no flash: {last} -> {g} at {f}");
        last = g;
    }
    assert_eq!(last, 1.0);
    assert_eq!(d.at(100).id, Some(GraphicId::BargainBin));
    for f in 60..240 {
        assert_eq!(d.at(f).zoom, MED, "no zoom while a graphic is up at {f}");
        if d.at(f).graphic > 0.0 {
            assert_eq!(d.at(f).at[0], SHOULDER_X, "framing holds under the box at {f}");
        }
    }
    assert_eq!(d.at(150 + FADE_FRAMES).graphic, 0.0);
    assert_eq!(d.at(150 + FADE_FRAMES + AIM_FRAMES).at[0], 0.5);
    // TTL hide without a hide beat.
    let d = Director::new(Journal { version: 1, fps: 30, events: vec![
        beat(0, json!({"tool": "graphic_show", "id": "bargain_bin"})),
    ] }, 1000).unwrap();
    assert_eq!(d.at(GRAPHIC_TTL - 1).graphic, 1.0);
    assert_eq!(d.at(GRAPHIC_TTL + FADE_FRAMES).graphic, 0.0);
}

#[test]
fn shot_ttl_waits_for_the_graphic_to_clear() {
    let d = Director::new(Journal { version: 1, fps: 30, events: vec![
        cut(0, "medium"),
        beat(200, json!({"tool": "graphic_show", "id": "bargain_bin"})),
    ] }, 1000).unwrap();
    let clear = 200 + GRAPHIC_TTL + FADE_FRAMES + AIM_FRAMES;
    assert!(SHOT_TTL < clear);
    for f in SHOT_TTL..=clear {
        assert_eq!(d.at(f).zoom, MED, "{f}");
    }
    assert_eq!(d.at(clear + RETURN_FRAMES), Program { zoom: 1.0, at: ANCHOR, graphic: 0.0, id: None });
}

#[test]
fn aim_keeps_the_lens_and_lands_the_anchor() {
    let base = raster::Camera::orbit(Vec3::new(-0.2, -0.15, 0.26), 0.0, 2.0, 5.6, 14.5);
    let aspect = 16.0 / 9.0;
    let same = aim(base, Program { zoom: 1.0, at: ANCHOR, graphic: 0.0, id: None }, aspect);
    assert!(matches!((same.proj, base.proj), (raster::Projection::Perspective { fov_y_deg: a }, raster::Projection::Perspective { fov_y_deg: b }) if (a - b).abs() < 1e-4));
    let dir = |c: &raster::Camera| (c.target - c.eye).normalize();
    assert!((dir(&same) - dir(&base)).length() < 1e-5);
    // Project the anchor ray of the base frame into a medium frame.
    let p = Program { zoom: MED, at: [0.5, 0.42], graphic: 0.0, id: None };
    let cam = aim(base, p, aspect);
    assert_eq!(cam.eye, base.eye);
    let to_screen = |c: &raster::Camera, world: Vec3| {
        let v = c.view_proj(aspect) * world.extend(1.0);
        [(v.x / v.w + 1.0) * 0.5, (1.0 - v.y / v.w) * 0.5]
    };
    let ndc = [ANCHOR[0] * 2.0 - 1.0, 1.0 - ANCHOR[1] * 2.0];
    let inv = base.view_proj(aspect).inverse();
    let far = inv * glam::Vec4::new(ndc[0], ndc[1], 0.5, 1.0);
    let world = far.truncate() / far.w;
    let s = to_screen(&cam, world);
    assert!((s[0] - 0.5).abs() < 0.01 && (s[1] - 0.42).abs() < 0.01, "{s:?}");
}

#[test]
fn composite_leaves_pixels_alone_at_zero_and_stays_in_its_box() {
    let (w, h) = (320, 180);
    let base: Vec<u8> = (0..w * h * 4).map(|i| (i % 251) as u8).collect();
    let mut px = base.clone();
    composite(&mut px, w, h, GraphicId::BargainBin, 0.0);
    assert_eq!(px, base);
    composite(&mut px, w, h, GraphicId::BargainBin, 1.0);
    assert_ne!(px, base);
    let [x0, y0, x1, y1] = graphic_rect(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let inside = (x as f32) >= x0 - 1.0 && (x as f32) <= x1 + 8.0 && (y as f32) >= y0 - 1.0 && (y as f32) <= y1 + 10.0;
            if !inside {
                assert_eq!(px[i..i + 4], base[i..i + 4], "{x},{y}");
            }
        }
    }
}

#[test]
fn no_graphic_reveal_while_the_ttl_return_is_still_zooming() {
    let show = json!({"tool": "graphic_show", "id": "bargain_bin"});
    // medium at 0 expires at SHOT_TTL and eases to wide over RETURN_FRAMES.
    let mut r = Recorder::new(1000).unwrap();
    r.offer(cut(0, "medium")).unwrap();
    for f in [SHOT_TTL, SHOT_TTL + 12, SHOT_TTL + RETURN_FRAMES - 1] {
        assert!(r.clone().offer(beat(f, show.clone())).unwrap_err().contains("still moving"), "{f}");
    }
    r.offer(beat(SHOT_TTL + RETURN_FRAMES, show.clone())).unwrap();
    let d = Director::new(r.journal(), 1000).unwrap();
    let shown = SHOT_TTL + RETURN_FRAMES;
    for f in shown..shown + 150 {
        assert_eq!(d.at(f).zoom, 1.0, "no zoom under the box at {f}");
    }
}

#[test]
fn take_length_is_capped_and_guard_math_never_overflows() {
    assert!(Recorder::new(0).is_err());
    assert!(Recorder::new(MAX_FRAMES + 1).is_err());
    let mut r = Recorder::new(MAX_FRAMES).unwrap();
    assert!(r.offer(cut(u32::MAX, "close")).unwrap_err().contains("past the take"));
    r.offer(cut(MAX_FRAMES - 1, "close")).unwrap();
    let d = Director::new(r.journal(), MAX_FRAMES).unwrap();
    assert_eq!(d.at(u32::MAX).zoom, 1.0);
    assert!(Director::new(Journal { version: 1, fps: 30, events: vec![] }, u32::MAX).is_err());
}
