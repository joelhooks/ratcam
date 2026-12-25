use std::process::Command;

#[test]
fn help_precedes_dispatch_and_never_renders() {
    let rat = env!("CARGO_BIN_EXE_ratcam");
    let usage = Command::new(rat).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&usage.stdout).contains("ratcam eval [--param"));
    for args in ["eval --batch missing.json", "run rig.inspect", "commands list", "commands describe", "socket", "batch", "booth tools"] {
        let reply = Command::new(rat).args(args.split_whitespace()).arg("--help").output().unwrap();
        assert!(reply.status.success(), "{args}");
        assert_eq!(reply.stdout, usage.stdout, "{args}");
    }
}
