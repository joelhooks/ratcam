//! Synthetic GLB: two meshes share target index zero but not its name. The first
//! is skinned; the second and a socket inherit a non-identity joint transform.
use glam::{Mat4, Vec3};
use ratcam_avatar::glb::{Asset, Pose};
use serde_json::json;

fn fixture() -> Vec<u8> {
    let mut blob = Vec::new();
    let mut views = Vec::new();
    let mut add = |bytes: &[u8]| {
        views.push(json!({"buffer":0,"byteOffset":blob.len(),"byteLength":bytes.len()}));
        blob.extend_from_slice(bytes);
        while blob.len() % 4 != 0 {
            blob.push(0);
        }
    };
    let floats = |nums: &[f32]| {
        nums.iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>()
    };
    add(&floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.]));
    add(&[0, 0, 1, 0, 2, 0]);
    add(&[0; 12]);
    add(&floats(&[1., 0., 0., 0.].repeat(3)));
    add(&floats(&Mat4::from_translation(-Vec3::X).to_cols_array()));
    add(&floats(&[1., 0., 0.].repeat(3)));
    add(&floats(&[0., 0.].repeat(3)));
    add(&floats(&[0.5, 1., 1.].repeat(3)));
    let mut img = Vec::new();
    let mut png = png::Encoder::new(&mut img, 1, 1);
    png.set_color(png::ColorType::Rgb);
    png.write_header()
        .unwrap()
        .write_image_data(&[128, 255, 0])
        .unwrap();
    add(&img);
    let mut doc = serde_json::to_vec(&json!({
        "asset":{"version":"2.0"}, "scene":0, "scenes":[{"nodes":[2,1]}],
        "nodes":[{"name":"prop_r","translation":[0,1,0]}, {"mesh":0,"skin":0,"translation":[10,0,0]},
                 {"name":"head","translation":[1,0,0],"children":[0,3]}, {"mesh":1}],
        "skins":[{"joints":[2],"inverseBindMatrices":4}],
        "meshes":[{"extras":{"targetNames":["blink"]},"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":2,"WEIGHTS_0":3,"TEXCOORD_0":6,"COLOR_0":7,"NORMAL":5},"indices":1,"targets":[{"POSITION":5}],"material":0}]},
                  {"extras":{"targetNames":["jaw_open"]},"primitives":[{"attributes":{"POSITION":0},"indices":1,"targets":[{"POSITION":5}]}]}],
        "images":[{"bufferView":8,"mimeType":"image/png"}],"textures":[{"source":0}],
        "materials":[{"name":"Groom","alphaMode":"MASK","alphaCutoff":0.3,"doubleSided":true,"pbrMetallicRoughness":{"baseColorFactor":[0.5,1,1,1],"baseColorTexture":{"index":0}}}],
        "buffers":[{"byteLength":blob.len()}], "bufferViews":views,
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"},
            {"bufferView":2,"componentType":5121,"count":3,"type":"VEC4"},
            {"bufferView":3,"componentType":5126,"count":3,"type":"VEC4"},
            {"bufferView":4,"componentType":5126,"count":1,"type":"MAT4"},
            {"bufferView":5,"componentType":5126,"count":3,"type":"VEC3","min":[1,0,0],"max":[1,0,0]},
            {"bufferView":6,"componentType":5126,"count":3,"type":"VEC2"},
            {"bufferView":7,"componentType":5126,"count":3,"type":"VEC3"}
        ]
    })).unwrap();
    while doc.len() % 4 != 0 {
        doc.push(b' ');
    }
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend(((28 + doc.len() + blob.len()) as u32).to_le_bytes());
    for (tag, data) in [(b"JSON", doc), (b"BIN\0", blob)] {
        glb.extend((data.len() as u32).to_le_bytes());
        glb.extend(tag);
        glb.extend(data);
    }
    glb
}

#[test]
fn morph_then_skin_and_attach_in_world_space() {
    let asset = Asset::decode(&fixture(), 0.5).unwrap();
    let mut pose = Pose::default();
    let rest = asset.pose(&pose);
    let mesh = &rest.meshes[0];
    assert_eq!(mesh.indices, &[0, 1, 2]);
    assert_eq!(mesh.positions[0], Vec3::ZERO);
    assert!(mesh.material.double_sided);
    assert_eq!(mesh.material.cutoff, Some(0.3));
    assert_eq!(mesh.material.name.as_deref(), Some("Groom"));
    assert_eq!(mesh.vertex_normals[0], Vec3::X);
    let color = mesh.base_color(0);
    assert!((color.x - 0.053965).abs() < 1e-5 && color.y == 1. && color.z == 0.);
    pose.weights.insert("blink".into(), 0.5);
    pose.bones.insert(
        "head".into(),
        Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
    );
    let frame = asset.pose(&pose);
    let near = |a: Vec3, b| assert!(a.abs_diff_eq(b, 1e-5), "{a:?} vs {b:?}");
    near(frame.meshes[0].positions[0], Vec3::new(2., -1., 0.));
    near(frame.meshes[1].positions[0], 2. * Vec3::X);
    near(frame.meshes[0].vertex_normals[0], Vec3::Y);
    near(
        frame.sockets["prop_r"].transform_point3(Vec3::ZERO),
        Vec3::ZERO,
    );
    pose.weights.insert("jaw_open".into(), 2.);
    near(
        asset.pose(&pose).meshes[1].positions[0],
        Vec3::new(2., 2., 0.),
    );
}

#[test]
fn invalid_scale_or_missing_binary_chunk_is_not_a_model() {
    assert!(Asset::decode(&fixture(), 0.).is_err());
    assert!(Asset::decode(br#"{"asset":{"version":"2.0"}}"#, 0.06).is_err());
}
