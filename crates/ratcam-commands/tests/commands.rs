use ratcam_commands::{CallOpts, Session, Source, catalogue::catalogue};
use serde_json::json;

fn s() -> Session {
    let mut s = Session::new(None);
    s.display.playing = false;
    s
}
fn call(s: &mut Session, n: &str, p: serde_json::Value) -> Result<serde_json::Value, ratcam_commands::CmdError> {
    s.call(Source::Cli, n, p, &CallOpts::default())
}

#[test]
fn every_command_has_object_schemas_and_a_description() {
    let mut names = std::collections::BTreeSet::new();
    for c in catalogue() {
        assert!(names.insert(c.name), "duplicate {}", c.name);
        assert!(!c.description.is_empty(), "{}", c.name);
        let p = serde_json::to_value((c.params_schema)()).unwrap();
        assert_eq!(p["type"], "object", "{} params must be an object schema", c.name);
        let _ = serde_json::to_value((c.result_schema)()).unwrap();
    }
    for required in ["rig.set", "rig.get", "expression.apply", "emotion.set", "gaze.target", "fit.equip", "fit.unequip", "outfit.save", "outfit.load", "fits.list", "camera.view", "performance.play", "snapshot.render", "state.dump", "history.undo", "history.redo", "commands.list", "commands.describe", "batch"] {
        assert!(names.contains(required), "missing {required}");
    }
}

#[test]
fn unknown_fields_are_rejected_with_a_hint() {
    let mut s = s();
    let e = call(&mut s, "rig.set", json!({"gaze_yew": 10})).unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert!(e.hint.unwrap().contains("describe rig.set"));
}

#[test]
fn params_are_an_object_as_the_schemas_say() {
    let mut s = s();
    for (name, params) in [("live.call", json!(["0123456789abcdef", true])), ("rig.get", json!([])), ("rig.get", json!("")), ("rig.get", json!(0))] {
        assert_eq!(call(&mut s, name, params).unwrap_err().code, "invalid_params", "{name}");
    }
    let status = call(&mut s, "live.call", json!({"call": "never-seen-000000", "up": false})).unwrap();
    assert_eq!(status["phase"], "idle", "the refused call never opened");
    assert!(call(&mut s, "rig.get", json!(null)).is_ok(), "left out is the same as empty");
}

#[test]
fn a_call_signal_is_opaque_repeatable_and_unlogged() {
    let mut s = s();
    let (a, b) = ("0123456789abcdef", "fedcba9876543210");
    assert_eq!(call(&mut s, "live.status", json!({})).unwrap()["setup_shot"], false);
    for (id, up, ok) in [("joel", true, false), (a, true, true), (a, true, true), (b, true, true), (a, true, false), (a, false, true), (b, false, true), (b, false, true), ("never-seen-000000", false, true)] {
        let r = call(&mut s, "live.call", json!({"call": id, "up": up}));
        assert_eq!(r.is_ok(), ok, "{id} {up}: {r:?}");
        let said = format!("{r:?}");
        assert!(!said.contains(a) && !said.contains(b));
    }
    assert_eq!(call(&mut s, "live.call", json!({"call": a, "up": true, "from": "+1"})).unwrap_err().code, "invalid_params");
    assert!(s.activity.is_empty(), "call ids never reach the activity log");
}

#[test]
fn batch_is_atomic_and_one_undo_step() {
    let mut s = s();
    let before = s.model.clone();
    let e = call(&mut s, "batch", json!({"commands": [
        {"command": "rig.set", "params": {"jaw_open": 1.0}},
        {"command": "fit.equip", "params": {"id": "nope"}}
    ]}))
    .unwrap_err();
    assert!(e.message.contains("command 1"));
    assert_eq!(s.model, before, "rolled back");
    assert!(!s.activity.iter().any(|a| a.undo_point));
    call(&mut s, "batch", json!({"commands": [
        {"command": "rig.set", "params": {"jaw_open": 1.0}},
        {"command": "outfit.load", "params": {"name": "Dapper"}}
    ]}))
    .unwrap();
    assert_eq!(s.undo.len(), 1);
    assert!(s.activity[0].undo_point);
    assert_eq!(s.activity.iter().filter(|a| a.undo_point).count(), 1);
    call(&mut s, "history.undo", json!({})).unwrap();
    assert_eq!(s.model, before);
    call(&mut s, "history.redo", json!({})).unwrap();
    assert!(s.model.wardrobe.is_worn("hat.top"));
}

#[test]
fn ui_drags_coalesce_into_one_undo_step() {
    let mut s = s();
    for i in 0..20 {
        s.call(Source::Ui, "rig.set", json!({"lids": i as f32 / 20.0}), &CallOpts { coalesce: Some("slider-lids".into()) }).unwrap();
    }
    assert_eq!(s.undo.len(), 1);
    assert_eq!(s.activity.iter().filter(|a| a.undo_point).count(), 1);
}

#[test]
fn gaze_target_into_the_persp_camera_points_the_eyes_at_it() {
    let mut s = s();
    s.model.rig.head_follow = 0.0;
    call(&mut s, "gaze.target", json!({"point": [0.0, 0.1, 5.0]})).unwrap();
    let r = s.model.rig;
    assert!(r.gaze_yaw.abs() < 0.01 && r.gaze_pitch.abs() < 0.01);
    call(&mut s, "gaze.target", json!({"point": [5.0, 0.1, 0.42]})).unwrap();
    assert_eq!(s.model.rig.gaze_yaw, 40.0, "clamped");
}

#[test]
fn built_in_paws_follow_cues_and_keep_the_prop_in_hand() {
    let mut s = s();
    let socket = |s: &Session| {
        ratcam_commands::render::build_scene(s, Default::default())
            .1
            .get(ratcam_avatar::rat::Socket::PropR)
    };
    let original = socket(&s);
    call(&mut s, "fit.equip", json!({"id": "prop.usb-scepter"})).unwrap();
    let held = socket(&s);
    assert_ne!(original, held);
    call(&mut s, "performance.play", json!({"cues": [
        {"t": 0.05, "command": "rig.set", "params": {"arm_r_raise": 2, "paw_r_bend": -2, "arm_l_out": -2}},
        {"t": 0.15, "command": "rig.set", "params": {"relative": true, "arm_r_raise": -0.25}}
    ]})).unwrap();
    s.tick(0.1);
    assert_eq!(s.model.rig.arm_r_raise, 1.);
    assert_eq!(s.model.rig.paw_r_bend, -1.);
    assert_eq!(s.model.rig.arm_l_out, -1.);
    assert_ne!(socket(&s), held);
    s.tick(0.1);
    assert_eq!(s.model.rig.arm_r_raise, 0.75);
    call(&mut s, "rig.set", json!({"show_arms": false})).unwrap();
    call(&mut s, "expression.apply", json!({"preset": "happy-bruxing"})).unwrap();
    assert!(s.model.rig.pose(0.).arms.is_none());
    assert_eq!(socket(&s), original);
    assert_eq!(s.model.rig.arm_r_raise, 0.75);
    call(&mut s, "rig.reset", json!({})).unwrap();
    assert!(!s.model.rig.show_arms);
    assert_eq!(s.model.rig.arm_r_raise, 0.);
    assert_eq!(s.model.rig.arm_l_out, 0.);
    assert_eq!(s.model.rig.paw_r_bend, 0.);
}

#[test]
fn performance_cues_fire_on_tick() {
    let mut s = s();
    call(&mut s, "performance.play", json!({"cues": [
        {"t": 0.1, "command": "expression.apply", "params": {"preset": "happy-bruxing"}},
        {"t": 0.3, "command": "fit.equip", "params": {"id": "hat.wizard"}}
    ]}))
    .unwrap();
    for _ in 0..30 {
        s.tick(1.0 / 60.0);
    }
    assert_eq!(s.model.preset.as_deref(), Some("happy-bruxing"));
    assert!(s.model.wardrobe.is_worn("hat.wizard"));
}

#[test]
fn fit_list_reports_named_fixable_errors() {
    let dir = std::env::temp_dir().join(format!("ratcam-fits-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("items")).unwrap();
    std::fs::create_dir_all(dir.join("outfits")).unwrap();
    std::fs::write(dir.join("items/broken.ron"), "Item(id: \"x\", name: \"X\", socket: head_tip, variants: [], mesh: Recipe([]))").unwrap();
    std::fs::write(dir.join("items/needs.ron"), "Item(id: \"hat.halo\", name: \"Halo\", socket: head_top, requires: [\"crown.circut\"], variants: [Variant(id: \"gold\", base: (1,1,0))], mesh: Recipe([Part(shape: Torus(0.3, 0.02, 12, 3, 360.0))]))").unwrap();
    let mut s = Session::new(Some(dir.clone()));
    let v = call(&mut s, "fits.list", json!({})).unwrap();
    let errs = v["errors"].as_array().unwrap();
    assert!(errs.iter().any(|e| e["file"] == "broken.ron"), "{errs:?}");
    assert!(errs.iter().any(|e| e["file"] == "hat.halo" && e["hint"].as_str().unwrap().contains("crown.circuit")), "{errs:?}");
    assert!(v["items"].as_array().unwrap().iter().any(|i| i["id"] == "hat.halo"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn data_root_init_characters_and_fits() {
    let root = std::env::temp_dir().join(format!("ratcam-data-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    ratcam_commands::data::set_flag(root.clone());
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/data");
    let mut s = s();
    let p = call(&mut s, "data.paths", json!({})).unwrap();
    assert_eq!(p["source"], "flag");
    assert_eq!(p["has_fits"], false);
    let init = call(&mut s, "data.init", json!({"from": example.display().to_string()})).unwrap();
    assert!(init["copied"].as_array().unwrap().iter().any(|c| c.as_str().unwrap().ends_with("character.json")));
    std::fs::create_dir_all(root.join("characters/shitrat/models")).unwrap();
    std::fs::write(
        root.join("characters/plague/character.json").tap_dir(),
        r#"{"name":"plague","model":"liveportrait_animals_v1.1","coat":{"fur":[0.2,0.2,0.22]}}"#,
    )
    .unwrap();
    let chars = call(&mut s, "character.list", json!({})).unwrap();
    let names: Vec<&str> = chars.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"shitrat") && names.contains(&"plague"), "{names:?}");
    let shit = chars.as_array().unwrap().iter().find(|c| c["name"] == "shitrat").unwrap();
    assert_eq!(shit["origin"], "data");
    assert_eq!(shit["models"], json!(["models"]));
    let r = call(&mut s, "character.load", json!({"name": "plague"})).unwrap();
    assert_eq!(r["coat_applied"], true);
    assert_eq!(s.model.coat.fur, [0.2, 0.2, 0.22]);
    let f = call(&mut s, "fits.list", json!({})).unwrap();
    assert!(f["dir"].as_str().unwrap().starts_with(root.to_str().unwrap()));
    let _ = std::fs::remove_dir_all(&root);
}

trait TapDir {
    fn tap_dir(self) -> Self;
}
impl TapDir for std::path::PathBuf {
    fn tap_dir(self) -> Self {
        std::fs::create_dir_all(self.parent().unwrap()).unwrap();
        self
    }
}
