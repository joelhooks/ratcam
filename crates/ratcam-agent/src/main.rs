//! `ratcam`: drive the TD editor's command catalogue from scripts and agents.
//! See `ratcam_commands::cli` for usage.
fn main() {
    std::process::exit(ratcam_commands::cli::main(std::env::args().skip(1).collect()));
}
