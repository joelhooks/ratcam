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
        let lens = if name == "wide-lens" { "false" } else { "true" };
        fs::write(&input, format!(r#"{{"seed":19,"warm_frames":3,"settings":{{"voice_src":"play","close_frame":{lens}}},"levels":[{levels}]{director}}}"#)).unwrap();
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
    // The face anchor is measured on the close_frame lens; other lenses are refused.
    assert!(run("wide-lens", journal).is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn booth_record_round_trips_jsonl_and_never_overwrites() {
    use std::io::Write;
    use std::process::Stdio;
    let root = std::env::temp_dir().join(format!("ratcam-booth-cli-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let out = root.join("journal.json");
    let record = |input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ratcam"))
            .args(["booth", "record", "--frames", "739", "--out"]).arg(&out)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let lines = [
        r#"{"frame":90,"cue":{"tool":"camera_cut","name":"medium"}}"#,
        r#"{"frame":100,"cue":{"tool":"camera_push_in"}}"#,
        r#"{"frame":300,"cue":{"tool":"graphic_show","id":"bargain_bin"}}"#,
        r#"{"frame":400,"cue":{"tool":"graphic_show_text","text":"hi"}}"#,
    ];
    let o = record(&(lines.join("\n") + "\n"));
    assert!(o.status.success());
    let replies: Vec<serde_json::Value> = String::from_utf8(o.stdout).unwrap().lines()
        .map(|l| serde_json::from_str(l).unwrap()).collect();
    let accepted: Vec<bool> = replies.iter().map(|r| r["accepted"].as_bool().unwrap()).collect();
    assert_eq!(accepted, [true, false, true, false]);
    let j: serde_json::Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(j["version"], 1);
    assert_eq!(j["events"].as_array().unwrap().len(), 2);
    assert_eq!(j["events"][1]["cue"]["id"], "bargain_bin");
    // Never overwrites a journal, and leaves no temp files behind.
    assert!(!record(lines[0]).status.success());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    let bad = Command::new(env!("CARGO_BIN_EXE_ratcam"))
        .args(["booth", "record", "--frames", "99999999", "--out"]).arg(root.join("big.json"))
        .stdin(Stdio::null()).output().unwrap();
    assert!(!bad.status.success());
    let tools = Command::new(env!("CARGO_BIN_EXE_ratcam")).args(["booth", "tools"]).output().unwrap();
    let schema: serde_json::Value = serde_json::from_slice(&tools.stdout).unwrap();
    assert_eq!(schema["guards"]["gap_frames"], 60);
    fs::remove_dir_all(root).unwrap();
}
