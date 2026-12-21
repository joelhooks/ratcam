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

#[test]
fn a_booth_journal_reframes_without_touching_the_performance() {
    let root = std::env::temp_dir().join(format!("ratcam-booth-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let levels = vec!["[-12,-120]"; 140].join(",");
    let run = |name: &str, director: &str| {
        let input = root.join(format!("{name}.json"));
        fs::write(&input, format!(r#"{{"seed":19,"warm_frames":3,"settings":{{"voice_src":"play"}},"levels":[{levels}]{director}}}"#)).unwrap();
        let path = root.join(name);
        let status = Command::new(env!("CARGO_BIN_EXE_ratcam"))
            .env_remove("RATCAM_GLB")
            .arg("live").arg("--data-dir").arg(&root)
            .args(["--size", "96x54", "--replay"]).arg(input).arg("--out").arg(&path)
            .status().unwrap();
        status.success().then(|| (fs::read_to_string(path.join("trace.jsonl")).unwrap(), fs::read(path.join("frames.mjpg")).unwrap()))
    };
    let journal = r#","director":{"version":1,"fps":30,"events":[{"frame":10,"cue":{"tool":"camera_cut","name":"medium"}},{"frame":70,"cue":{"tool":"graphic_show","id":"bargain_bin"}}]}"#;
    let plain = run("plain", "").unwrap();
    let directed = run("directed", journal).unwrap();
    assert_eq!(plain.0, directed.0, "the director never changes acting");
    assert_ne!(plain.1, directed.1, "the director changes the picture");
    // Frames before the first beat are identical: split on JPEG start-of-image markers.
    let frames = |v: &[u8]| v.windows(3).enumerate().filter(|(_, w)| *w == [0xff, 0xd8, 0xff]).map(|(i, _)| i).collect::<Vec<_>>();
    let (a, b) = (frames(&plain.1), frames(&directed.1));
    assert_eq!(a.len(), 140);
    assert_eq!(plain.1[..a[10]], directed.1[..b[10]]);
    assert_eq!(run("repeat", journal).unwrap(), directed);
    // Journals the adapter would refuse are refused here too.
    let gap = r#","director":{"version":1,"fps":30,"events":[{"frame":10,"cue":{"tool":"camera_cut","name":"close"}},{"frame":20,"cue":{"tool":"camera_cut","name":"medium"}}]}"#;
    assert!(run("gap", gap).is_none());
    let free = r#","director":{"version":1,"fps":30,"events":[{"frame":10,"cue":{"tool":"graphic_show","id":"https://example.com/x.png"}}]}"#;
    assert!(run("free", free).is_none());
    fs::remove_dir_all(root).unwrap();
}
