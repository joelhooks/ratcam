use super::*;
use serde_json::json;
use std::fs;

#[test]
fn feed_only_accepts_loopback_names_with_an_optional_port() {
    for host in ["localhost", "LOCALHOST:1", "127.0.0.1", "127.0.0.1:8787", "[::1]", "[::1]:65535"] {
        assert!(local_host(host), "{host}");
    }
    for host in ["", "example.test", "localhost.example.test", "127.0.0.1:80:90", "[::1]:", "localhost:+1", "localhost:65536"] {
        assert!(!local_host(host), "{host}");
    }
}

#[test]
fn manual_arm_targets_ease_even_without_idle_motion() {
    let mut s = Session::new(None);
    s.live.idle = false;
    let mut idle = Idle::new(1);
    idle.apply(&mut s, 0., 0.);
    let mut target = s.model.rig;
    target.arm_l_out = -1.;
    target.paw_r_curl = 1.;
    let mut last = 0.;
    for frame in 1..=10 {
        s.model.rig = target;
        idle.apply(&mut s, frame as f64 / 30., 1. / 30.);
        let curl = s.model.rig.paw_r_curl;
        assert!(curl > last && curl < 1.);
        assert_eq!(-s.model.rig.arm_l_out, curl);
        last = curl;
    }
    assert!(last > 0.98);
}

#[test]
fn raised_paw_does_not_pump_with_each_syllable() {
    let mut s = Session::new(None);
    let view = webcam_view(1280, 720);
    let vp = render::camera(&view).view_proj(1280. / 720.);
    s.views = vec![view];
    let opts = CallOpts::default();
    s.call(Source::Cli, "rig.set", json!({"head_yaw":20, "arm_l_raise":0.75, "arm_r_raise":0.75}), &opts).unwrap();
    let mut idle = Idle::new(7);
    let mut previous: Option<Vec3> = None;
    let mut jumps = 0;
    let dt = 1. / 30.;
    for frame in 0..300 {
        let level = if frame % 60 < 48 { [0., 0.3, 0.65, 0.45, 0.1, 0.][frame % 6] } else { 0. };
        s.call(Source::Socket, "live.voice", json!({"level":level}), &opts).unwrap();
        s.tick(dt);
        let saved = s.model.rig;
        idle.apply(&mut s, frame as f64 * dt, dt);
        assert!(s.arm_jaw_deg >= s.model.rig.pose(s.time).jaw_deg);

        // Isolate the left paw's skin from the moving face without assuming a mesh resolution.
        let mut full = ratcam_avatar::mesh::Scene::default();
        let mut bare = ratcam_avatar::mesh::Scene::default();
        let mut pose = s.model.rig.pose(s.time);
        render::body(&s, &pose, Default::default(), &mut full);
        pose.arms = None;
        render::body(&s, &pose, Default::default(), &mut bare);
        let start = full.tris.iter().zip(&bare.tris).position(|(a, b)| a.p != b.p).unwrap();
        let arms = &full.tris[start..start + full.tris.len() - bare.tris.len()];
        let skin = arms.iter().filter(|t| t.c == s.model.coat.skin && t.p[0].x > 0.);
        let center = skin.clone().flat_map(|t| t.p).sum::<Vec3>() / (3 * skin.count()) as f32;
        let screen = vp.project_point3(center) * Vec3::new(640., 360., 0.);
        assert!(screen.is_finite());
        if previous.is_some_and(|last| last.distance(screen) > 3.) { jumps += 1; }
        previous = Some(screen);
        s.model.rig = saved;
    }
    assert!(jumps < 10, "{jumps} steps over 3 pixels in ten seconds");
}

#[test]
fn playback_is_opt_in_and_falls_back_to_the_current_meter() {
    let mut s = Session::new(None);
    s.live.stats.running = true;
    s.live.idle = false;
    let mut idle = Idle::new(1);
    let opts = Default::default();
    let play = json!({"src":"play","db":-12});
    s.call(Source::Socket, "live.voice", play.clone(), &opts).unwrap();
    idle.apply(&mut s, 0., 0.1);
    assert_eq!(s.live.stats.mouth, 0.);
    assert!(s.call(Source::Socket, "live.listen", play.clone(), &opts).is_err());
    assert!(s.call(Source::Socket, "live.set", json!({"voice_src":"typo"}), &opts).is_err());
    s.call(Source::Socket, "live.set", json!({"voice_src":"play"}), &opts).unwrap();
    s.call(Source::Socket, "live.voice", play, &opts).unwrap();
    idle.apply(&mut s, 0.1, 0.1);
    assert_eq!(s.live.stats.voice_src, VoiceSource::Play);
    assert!(s.mouth().weights[0] > 0.);
    s.call(Source::Socket, "live.voice", json!({"src":"play","db":-120}), &opts).unwrap();
    s.call(Source::Socket, "live.voice", json!({"db":-12}), &opts).unwrap();
    idle.apply(&mut s, 0.2, 0.1);
    assert!(s.live.stats.mouth < 0.3);
    s.live.playback = Some((Instant::now() - Duration::from_millis(150), 0.));
    idle.apply(&mut s, 0.3, 0.1);
    assert_eq!(s.live.stats.voice_src, VoiceSource::Meter);
    assert!(s.live.stats.mouth > 0.9);
    s.live.voice_at = Some(Instant::now() - Duration::from_millis(400));
    idle.apply(&mut s, 0.4, 1.);
    assert!(s.live.stats.mouth < 0.001);
}

#[test]
fn playback_bands_never_leak_into_unshaped_playback_or_meter_fallback() {
    let mut s = Session::new(None);
    let mut idle = Idle::new(1);
    s.live.stats.running = true;
    s.live.idle = false;
    let opts = Default::default();
    let play = json!({"src":"play","db":-12,"bands":[0,0,0,1,0,0]});
    s.call(Source::Socket, "live.set", json!({"voice_src":"play"}), &opts).unwrap();
    s.call(Source::Socket, "live.voice", play.clone(), &opts).unwrap();
    idle.apply(&mut s, 0., 0.1);
    assert_eq!(s.mouth().weights[1], 0.);
    s.call(Source::Socket, "live.set", json!({"sound_shapes":true}), &opts).unwrap();
    idle.apply(&mut s, 0.1, 0.1);
    assert!(s.mouth().weights[1] > 0.8);
    for bad in [json!({"db":-12,"bands":[0,0,0,1,0,0]}),
        json!({"src":"play","bands":[0,1,0,1,0,0]})] {
        assert!(s.call(Source::Socket, "live.voice", bad, &opts).is_err());
    }
    s.call(Source::Socket, "live.voice", json!({"src":"play","db":-12}), &opts).unwrap();
    idle.apply(&mut s, 0.2, 0.1);
    assert_eq!(s.mouth().weights[1], 0.);
    s.call(Source::Socket, "live.voice", play, &opts).unwrap();
    s.live.playback = Some((Instant::now() - Duration::from_millis(151), 1.));
    idle.apply(&mut s, 0.3, 0.1);
    assert_eq!(s.mouth().weights[1], 0.);
}

#[test]
fn playback_articulation_keeps_the_attack_and_gesture_drive() {
    let mut s = Session::new(None);
    s.live.idle = false;
    assert!(!s.live.articulate);
    s.call(Source::Socket, "live.set", json!({"voice_src":"play","articulate":true}), &Default::default()).unwrap();
    let mut idle = Idle::new(1);
    let mut step = |input| {
        s.live.playback = Some((Instant::now(), input));
        idle.apply(&mut s, 0., 1. / 30.);
        (s.live.stats.mouth, idle.mouth)
    };
    let (onset, accent) = step(1.);
    assert!((accent - 0.7364).abs() < 0.001);
    assert!((onset / 0.74 - accent).abs() < 0.001);
    for _ in 0..6 { step(0.92); }
    let (high, beat) = step(0.92);
    let (dip, _) = step(0.68);
    assert!(beat > 0.91 && high < 0.65 && high - dip > 0.13);
    let (release, _) = step(0.);
    assert!(release < dip * 0.23);
    s.live.voice = 0.8;
    s.live.voice_at = Some(Instant::now());
    s.live.playback = None;
    idle.apply(&mut s, 1., 0.1);
    assert_eq!(s.live.stats.mouth, idle.mouth);
}

fn triangle(normals: bool) -> Vec<u8> {
    let mut bin: Vec<u8> = [-0.4f32, -0.5, 0., 0.4, -0.5, 0., 0., 0.3, 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    bin.extend([0, 1, 2, 0]);
    let mut nodes: Vec<_> = rat::Socket::ALL
        .iter()
        .map(|s| json!({"name":s.name()}))
        .collect();
    nodes.push(json!({"mesh":0}));
    let mut model = json!({
        "asset":{"version":"2.0"}, "scene":0,
        "scenes":[{"nodes":(0..nodes.len()).collect::<Vec<_>>()}], "nodes":nodes,
        "buffers":[{"byteLength":40}],
        "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":3}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-0.4,-0.5,0],"max":[0.4,0.3,0]},
                     {"bufferView":1,"componentType":5121,"count":3,"type":"SCALAR"}],
        "materials":[{"pbrMetallicRoughness":{"baseColorFactor":[1,0,0,1]}}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0}]}]
    });
    if normals {
        bin.extend(
            [1f32, 0., 0., 0., 1., 0., 0., 0., 1.]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        model["buffers"][0]["byteLength"] = json!(bin.len());
        model["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(json!({"buffer":0,"byteOffset":40,"byteLength":36}));
        model["accessors"]
            .as_array_mut()
            .unwrap()
            .push(json!({"bufferView":2,"componentType":5126,"count":3,"type":"VEC3"}));
        model["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(2);
    }
    let mut doc = serde_json::to_vec(&model).unwrap();
    while doc.len() % 4 != 0 {
        doc.push(b' ');
    }
    let mut bytes = b"glTF\x02\0\0\0".to_vec();
    bytes.extend(((28 + doc.len() + bin.len()) as u32).to_le_bytes());
    for (tag, data) in [(b"JSON", doc), (b"BIN\0", bin)] {
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(tag);
        bytes.extend(data);
    }
    bytes
}

#[test]
fn generated_fit_preserves_corner_normals_tint_and_face_fallback() {
    use ratcam_avatar::{Mat4, fits, mesh};
    let dir = std::env::temp_dir().join(format!("fit-normals-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("items")).unwrap();
    let mut crown = fits::Library::builtin().items["crown.circuit"].clone();
    crown.mesh = fits::MeshSource::File {
        path: "fit.glb".into(),
        fallback: vec![],
    };
    fs::write(dir.join("items/test.ron"), ron::to_string(&crown).unwrap()).unwrap();
    let mut sockets = rat::Sockets::default();
    sockets.0.push((
        crown.socket,
        Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
    ));
    for authored in [true, false] {
        fs::write(dir.join("fit.glb"), triangle(authored)).unwrap();
        let lib = fits::Library::load_with_meshes(Some(&dir), true);
        assert!(lib.errors.is_empty(), "{:?}", lib.errors);
        let mut wardrobe = fits::Wardrobe::default();
        wardrobe.equip(&lib, &crown.id, 0).unwrap();
        let mut scene = mesh::Scene::default();
        fits::build_fits(&lib, &wardrobe, &sockets, &mut scene);
        assert_eq!(scene.tris.len(), 1);
        let t = &scene.tris[0];
        assert_eq!(t.c, [1., 0., 0.]);
        let expected = if authored {
            [Vec3::Y, -Vec3::X, Vec3::Z]
        } else {
            [Vec3::Z; 3]
        };
        for (n, want) in t.shading_normals().into_iter().zip(expected) {
            assert!(n.abs_diff_eq(want, 1e-5), "{n:?} != {want:?}");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn live_pack_frame() {
    // Isolate the process-wide CLI data root from the other tests.
    if std::env::var_os("LIVE_FIXTURE_CHILD").is_none() {
        for named in [false, true] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", "live::tests::live_pack_frame"])
                .env("LIVE_FIXTURE_CHILD", "1")
                .env_remove("RATCAM_GLB");
            if named {
                child.env("RATCAM_GLB", "fixture");
            }
            assert!(child.status().unwrap().success());
        }
        return;
    }
    let root = std::env::temp_dir().join(format!("live-fixture-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = if std::env::var_os("RATCAM_GLB").is_some() {
        root.join("characters/fixture")
    } else {
        root.clone()
    };
    fs::create_dir_all(&dir).unwrap();
    crate::data::take_flag(&["--data-dir".into(), root.display().to_string()]);
    fs::write(
        dir.join("character.json"),
        r#"{"model":"triangle.glb","version":4,"metersPerHeadUnit":1}"#,
    )
    .unwrap();
    assert!(live_session(160, 90).avatar.is_none());
    fs::write(dir.join("triangle.glb"), triangle(false)).unwrap();
    let mut s = live_session(160, 90);
    assert!(s.avatar.is_some());
    let mut cv = raster::Canvas::new(160, 90);
    render_program(&s, &mut cv, 0, None);
    assert!(
        cv.rgba
            .chunks_exact(4)
            .filter(|p| p[0] > p[1].saturating_add(50))
            .count()
            > 100
    );
    s.live.stats.running = true;
    s.live.idle = false;
    let mut idle = Idle::new(1);
    let mut feed = |db| {
        s.call(
            Source::Socket,
            "live.voice",
            json!({"db":db}),
            &Default::default(),
        )
        .unwrap();
        idle.apply(&mut s, 0., 1. / 30.);
        s.mouth_weights()
    };
    assert_eq!(feed(-47.).weights, [0.; 6]);
    let loud = feed(-12.);
    let [aa, ee, oh, m, th, b] = loud.weights;
    assert!(aa > oh && oh > 0. && loud.jaw > 0.);
    assert_eq!([ee, m, th, b], [0.; 4]);
    assert!(aa + oh + loud.jaw <= 1.);
    let release = feed(-80.);
    assert!(release.weights[0] > 0. && release.weights[0] < aa);
    s.live.voice_at = Some(Instant::now() - Duration::from_secs(1));
    s.live.voice = 1.;
    idle.apply(&mut s, 1., 1.);
    assert!(s.live.stats.mouth < 0.001);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn tall_fit_clears_the_top_of_the_frame() {
    let cam = raster::Camera::orbit(Vec3::ZERO, 0., 2., 5.6, 16.);
    let tip = Vec3::new(0., 1.6, 0.);
    let mut scene = ratcam_avatar::mesh::Scene::default();
    scene.tri(&Default::default(), tip, Vec3::X, -Vec3::X, [1.; 3], 0);
    let y = |c: raster::Camera| c.view_proj(16. / 9.).project_point3(tip).y;
    assert!(y(cam) > 1.);
    for shot in [cam, close_frame(cam)] {
        let fitted = headroom(shot, &scene.tris);
        assert_eq!(fitted.eye, cam.eye);
        assert!(y(fitted) < 0.97);
    }
}

#[test]
fn closer_framing_keeps_eye_line_and_raised_paw() {
    let wide = raster::Camera::orbit(Vec3::ZERO, 0., 2., 5.6, 16.);
    let close = close_frame(wide);
    let project = |x: f32, y: f32| {
        let point = wide.view_proj(16. / 9.).inverse()
            .project_point3(Vec3::new(x / 256. - 1., 1. - y / 144., 0.5));
        let ray = point - wide.eye;
        let depth = ray.dot((wide.target - wide.eye).normalize());
        let ndc = close.view_proj(16. / 9.).project_point3(wide.eye + ray * (5.6 / depth));
        ((1. + ndc.x) * 256., (1. - ndc.y) * 144.)
    };
    let (x, y) = project(298., 101.);
    assert!((x - 269.).abs() < 2. && (y - 102.).abs() < 2., "{x}, {y}");
    assert!(project(210., 195.).1 < 220.);
    assert!(project(210., 40.).1 > 25.);
}

#[test]
fn booth_replay_draws_the_box_on_the_pack_and_refuses_the_fallback() {
    // Isolate the process-wide CLI data root from the other tests.
    if std::env::var_os("LIVE_FIXTURE_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "live::tests::booth_replay_draws_the_box_on_the_pack_and_refuses_the_fallback"])
            .env("LIVE_FIXTURE_CHILD", "1")
            .env_remove("RATCAM_GLB")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let root = std::env::temp_dir().join(format!("booth-fixture-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    crate::data::take_flag(&["--data-dir".into(), root.display().to_string()]);
    fs::write(root.join("character.json"), r#"{"model":"triangle.glb","version":4,"metersPerHeadUnit":1}"#).unwrap();
    let levels = vec!["[-12,-120]"; 60].join(",");
    let show = r#","director":{"version":1,"fps":30,"events":[{"frame":0,"cue":{"tool":"graphic_show","id":"bargain_bin"}}]}"#;
    let (w, h) = (640, 360);
    let take = |name: &str, setup: bool, levels: &str, director: &str| {
        let input = root.join(format!("{name}.json"));
        fs::write(&input, format!(r#"{{"seed":19,"warm_frames":2,"settings":{{"voice_src":"play","close_frame":true,"setup_shot":{setup}}},"levels":[{levels}]{director}}}"#)).unwrap();
        let out = root.join(name);
        let args = ["--replay".to_string(), input.display().to_string(), "--out".into(), out.display().to_string()];
        replay::run(&args, w, h, 30., 95).map(|()| {
            let video = fs::read(out.join("frames.mjpg")).unwrap();
            let starts: Vec<usize> = video.windows(3).enumerate().filter(|(_, x)| *x == [0xff, 0xd8, 0xff]).map(|(i, _)| i).collect();
            let frames: Vec<image::RgbImage> = starts.iter().enumerate().map(|(k, &a)| {
                let b = starts.get(k + 1).copied().unwrap_or(video.len());
                image::load_from_memory_with_format(&video[a..b], image::ImageFormat::Jpeg).unwrap().to_rgb8()
            }).collect();
            (fs::read_to_string(out.join("trace.jsonl")).unwrap(), frames)
        })
    };
    let replay = |name: &str, director: &str| take(name, false, &levels, director);
    // No pack: the procedural fallback has no booth framing, so a directed take is refused.
    assert!(replay("fallback", show).unwrap_err().contains("character pack"));
    assert!(take("fallback-setup", true, &levels, "").unwrap_err().contains("character pack"));
    fs::write(root.join("triangle.glb"), triangle(false)).unwrap();
    let (plain_trace, plain) = replay("plain", "").unwrap();
    let (trace, directed) = replay("directed", show).unwrap();
    assert_eq!(plain_trace, trace, "the director never changes acting");
    assert_eq!((plain.len(), directed.len()), (60, 60));
    // Inside the box's left margin: the panel colour once revealed (aim 18 + fade 12), never before.
    let [x0, y0, x1, y1] = crate::booth::graphic_rect(w, h);
    let (x, y) = ((x0 + 0.04 * (x1 - x0)) as u32, ((y0 + y1) * 0.5) as u32);
    let near = |p: &image::Rgb<u8>, c: [u8; 3]| p.0.iter().zip(c).all(|(a, b)| a.abs_diff(b) <= 18);
    let panel = [30, 77, 92];
    assert!(near(directed[45].get_pixel(x, y), panel), "{:?}", directed[45].get_pixel(x, y));
    assert!(!near(plain[45].get_pixel(x, y), panel));
    assert_eq!(directed[0].get_pixel(x, y), plain[0].get_pixel(x, y), "nothing drawn before the reveal");

    // The setup shot: a phrase from frame 70 cuts to medium there, exactly as a journal would.
    assert!(take("both", true, &levels, show).unwrap_err().contains("use one"));
    let speech = [vec!["[-120,-120]"; 70], vec!["[-12,-120]"; 10]].concat().join(",");
    let (wide_trace, wide) = take("setup-off", false, &speech, "").unwrap();
    let (trace, cut) = take("setup-on", true, &speech, "").unwrap();
    assert_eq!(wide_trace, trace, "the setup shot never changes acting");
    let journal = fs::read_to_string(root.join("setup-on/setup.json")).unwrap();
    let j: serde_json::Value = serde_json::from_str(&journal).unwrap();
    assert_eq!(j["events"], serde_json::json!([{"frame": 70, "cue": {"tool": "camera_cut", "name": "medium"}}]));
    assert!(wide[..70] == cut[..70] && wide[70] != cut[70]);
    let (_, by_hand) = take("setup-journal", false, &speech, &format!(r#","director":{journal}"#)).unwrap();
    assert!(cut == by_hand);
    assert!(!root.join("setup-off/setup.json").exists());

    // A camera track: the wide row is the plain picture, a tighter row isn't, and acting never changes.
    let track = |rows: &[[f32; 3]]| format!(r#","camera":{}"#, serde_json::to_string(rows).unwrap());
    let [ax, ay] = crate::booth::ANCHOR;
    let mut rows = vec![[1., ax, ay]; 60];
    rows[30..].fill([0.6, 0.5, 0.45]);
    let (trace, tracked) = take("track", false, &levels, &track(&rows)).unwrap();
    assert_eq!(plain_trace, trace, "a camera track never changes acting");
    assert!(tracked[..30] == plain[..30] && tracked[30] != plain[30]);
    for (name, setup, extra, why) in [
        ("short", false, track(&rows[1..]), "one per output frame"),
        ("far", false, track(&[[1.2, ax, ay]; 60]), "camera row 0"),
        ("two", false, format!("{}{show}", track(&rows)), "use one"),
        ("cuts", true, track(&rows), "use one"),
        ("late", false, r#","no_blink":[[50,60]]"#.into(), "before frame 60"),
        ("back", false, r#","no_blink":[[9,8]]"#.into(), "run forward"),
    ] {
        let error = take(name, setup, &levels, &extra).unwrap_err();
        assert!(error.contains(why), "{name}: {error}");
        assert!(!root.join(name).exists(), "{name}: refused before it wrote anything");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_no_blink_hold_never_snaps_a_blink() {
    let rest = 0.12;
    // Blinks at frames 9 to 12 (under way as the hold starts), 20 to 23 (inside), 29 to 32 (as it ends).
    let acted = |f: usize| if [9, 20, 29].iter().any(|b| (*b..b + 4).contains(&f)) { 0.8 } else { rest };
    let mut stare = replay::Stare::new(vec![[10, 30]]);
    let drawn: Vec<f32> = (0..40).map(|f| {
        let mut rig = ratcam_avatar::RigParams { lids: acted(f), ..Default::default() };
        stare.apply(Some(f), rest, &mut rig);
        assert_eq!(rig.auto_blink, !(13..33).contains(&f), "frame {f}");
        rig.lids
    }).collect();
    let closed: Vec<usize> = (0..40).filter(|f| drawn[*f] > rest).collect();
    assert_eq!(closed, [9, 10, 11, 12], "the first blink finishes, and the last never shows half done");
    let mut warm = ratcam_avatar::RigParams { lids: 0.8, ..Default::default() };
    replay::Stare::new(vec![[0, 5]]).apply(None, rest, &mut warm);
    assert_eq!(warm.lids, 0.8, "warm frames are left alone");
}
