//! Render the rig without the editor: `cargo run -p ratcam-avatar --example snap -- out.png [outfit]`.
use ratcam_avatar::{fits, mesh::Scene, raster, rat, RigParams, Vec3};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or("snap.png".into());
    let lib = fits::Library::builtin();
    for e in &lib.errors {
        eprintln!("fit error: {e}");
    }
    let mut wd = fits::Wardrobe::default();
    if let Some(o) = args.get(2).and_then(|n| lib.outfit(n)).cloned() {
        for e in wd.wear_outfit(&lib, &o) {
            eprintln!("{e}");
        }
    }
    let rig = RigParams::default();
    let pose = rig.pose(0.5);
    let mut scene = Scene::default();
    let s = rat::build_rat(&pose, &rat::Coat::default(), rat::Overlays::default(), &mut scene);
    fits::build_fits(&lib, &wd, &s, &mut scene);
    let (w, h) = (800, 800);
    let mut cv = raster::Canvas::new(w, h);
    let cam = raster::Camera::orbit(Vec3::new(0.0, -0.1, 0.0), 30.0, 12.0, 6.0, 30.0);
    raster::render(&scene, &cam, &raster::Style { px_scale: 1.5, ..Default::default() }, &mut cv);
    raster::write_png(std::path::Path::new(&out), w, h, &cv.rgba).unwrap();
    println!("{} tris, {} segs -> {out}", scene.tris.len(), scene.segs.len());
}
