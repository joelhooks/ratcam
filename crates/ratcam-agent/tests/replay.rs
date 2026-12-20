use std::{fs, process::Command};

#[test]
fn fixed_step_warms_offscreen_and_matches_before_listening() {
    let root = std::env::temp_dir().join(format!("ratcam-replay-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let capture = |name: &str, shift: bool| {
        let input = root.join(format!("{name}.json"));
        fs::write(&input, format!(r#"{{"seed":19,"warm_frames":3,"settings":{{"voice_src":"play","weight_shift":{shift}}},"levels":[[-120,-120],[-12,-120],[-120,-120]]}}"#)).unwrap();
        let path = root.join(name);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ratcam"));
        cmd.env_remove("RATCAM_GLB")
            .arg("live")
            .arg("--data-dir")
            .arg(&root)
            .args(["--size", "96x54", "--replay"])
            .arg(input)
            .arg("--out")
            .arg(&path);
        assert!(cmd.status().unwrap().success());
        assert!(
            !cmd.status().unwrap().success(),
            "must not overwrite a take"
        );
        let trace = fs::read_to_string(path.join("trace.jsonl")).unwrap();
        assert_eq!(trace.lines().count(), 3);
        assert!(trace.lines().next().unwrap().contains("\"mouth\":0.0"));
        assert!(!trace.lines().nth(1).unwrap().contains("\"mouth\":0.0"));
        let video = fs::read(path.join("frames.mjpg")).unwrap();
        assert!(video.starts_with(&[0xff, 0xd8]));
        (trace, video)
    };
    let baseline = capture("baseline", false);
    assert_eq!(baseline, capture("repeat", false));
    assert_eq!(baseline, capture("shift", true));
    fs::remove_dir_all(root).unwrap();
}
