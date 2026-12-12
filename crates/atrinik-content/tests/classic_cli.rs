// Copyright 2026 The Atrinik Project
// SPDX-License-Identifier: MIT
#![cfg(target_os = "linux")]
use atrinik_classic_adapter::{digest, hex, world_options};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "classic-cli-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        for name in ["input", "world", "state", "output", "moved"] {
            let p = root.join(name);
            fs::create_dir(&p).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self(root)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().into()
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_atrinik-content"))
            .arg("classic")
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> serde_json::Value {
        let o = self.run(args);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const MAP:&[u8]=b"# Newly authored MIT fixture\r\narch map\nwidth 5\nheight 5\nend\narch marker\nx 1\r\ny 2\nunknown keep\nmsg\nopaque message\nendmsg\nend\n";
#[test]
fn cli_import_preview_explicit_new_export_move_and_refusals() {
    let f = Fixture::new();
    fs::write(f.0.join("input/map"), MAP).unwrap();
    let original = digest(MAP);
    let commit = "0".repeat(40);
    let imported = f.ok(&[
        "import-map",
        &f.path("input"),
        "map",
        &f.path("world"),
        &f.path("state"),
        &commit,
        &original,
    ]);
    let revision = imported["world_revision"].as_str().unwrap();
    let preview = f.ok(&[
        "export-preview",
        &f.path("state"),
        &f.path("world"),
        &original,
        revision,
    ]);
    assert_eq!(preview["output_sha256"], original);
    assert_eq!(preview["replacements"].as_array().unwrap().len(), 0);
    assert!(fs::read_dir(f.0.join("output")).unwrap().next().is_none());
    f.ok(&[
        "export-apply",
        &f.path("state"),
        &f.path("world"),
        &original,
        revision,
        &f.path("output"),
        "map",
        &original,
    ]);
    assert_eq!(fs::read(f.0.join("output/map")).unwrap(), MAP);
    assert!(
        !f.run(&[
            "export-apply",
            &f.path("state"),
            &f.path("world"),
            &original,
            revision,
            &f.path("output"),
            "map",
            &original
        ])
        .status
        .success()
    );
    assert!(
        !f.run(&[
            "export-apply",
            &f.path("state"),
            &f.path("world"),
            &original,
            revision,
            &f.path("moved"),
            "../escape",
            &original
        ])
        .status
        .success()
    );
    let chunk = f.0.join("world/planes/main/layers/0/0_0.jsonc");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&chunk).unwrap()).unwrap();
    value["objects"][0]["at"] = serde_json::json!([3, 4]);
    fs::write(&chunk, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    assert!(
        !f.run(&[
            "export-preview",
            &f.path("state"),
            &f.path("world"),
            &original,
            revision
        ])
        .status
        .success()
    );
    let revision = hex(
        &tilewright_source::load_with(&f.0.join("world"), &world_options())
            .unwrap()
            .source_digest(),
    );
    let moved = f.ok(&[
        "export-preview",
        &f.path("state"),
        &f.path("world"),
        &original,
        &revision,
    ]);
    let moved_sha = moved["output_sha256"].as_str().unwrap();
    f.ok(&[
        "export-apply",
        &f.path("state"),
        &f.path("world"),
        &original,
        &revision,
        &f.path("moved"),
        "map",
        moved_sha,
    ]);
    assert_eq!(
        fs::read(f.0.join("moved/map")).unwrap(),
        String::from_utf8_lossy(MAP)
            .replace("x 1\r\ny 2", "x 3\r\ny 4")
            .as_bytes()
    );
    assert_eq!(fs::read(f.0.join("input/map")).unwrap(), MAP);
    value["objects"][0]["z"] = serde_json::json!(7);
    fs::write(&chunk, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    let bad_revision = hex(
        &tilewright_source::load_with(&f.0.join("world"), &world_options())
            .unwrap()
            .source_digest(),
    );
    assert!(
        !f.run(&[
            "export-preview",
            &f.path("state"),
            &f.path("world"),
            &original,
            &bad_revision
        ])
        .status
        .success()
    );
}
#[test]
fn cli_refuses_source_links_and_tampered_manifest() {
    let f = Fixture::new();
    fs::write(f.0.join("input/map"), MAP).unwrap();
    symlink("map", f.0.join("input/link")).unwrap();
    let original = digest(MAP);
    let commit = "0".repeat(40);
    assert!(
        !f.run(&[
            "import-map",
            &f.path("input"),
            "link",
            &f.path("world"),
            &f.path("state"),
            &commit,
            &original
        ])
        .status
        .success()
    );
    let imported = f.ok(&[
        "import-map",
        &f.path("input"),
        "map",
        &f.path("world"),
        &f.path("state"),
        &commit,
        &original,
    ]);
    let revision = imported["world_revision"].as_str().unwrap();
    let p = f.0.join("state/import.json");
    let mut manifest: serde_json::Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    manifest["mappings"][0]["x"]["start"] = serde_json::json!(0);
    fs::write(p, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(
        !f.run(&[
            "export-preview",
            &f.path("state"),
            &f.path("world"),
            &original,
            revision
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(f.0.join("input/map")).unwrap(), MAP);
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
/// A 2x1 RGBA PNG in one stored deflate block: generated pixels, no art.
fn png() -> Vec<u8> {
    let raw = [0u8, 255, 0, 0, 255, 0, 0, 255, 128];
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    let mut zlib = vec![0x78, 0x01, 1, raw.len() as u8, 0, !(raw.len() as u8), 0xff];
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let mut bytes = (data.len() as u32).to_be_bytes().to_vec();
        let mut checked = kind.to_vec();
        checked.extend_from_slice(data);
        bytes.extend_from_slice(&checked);
        bytes.extend_from_slice(&crc32(&checked).to_be_bytes());
        bytes
    };
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(b"IDAT", &zlib));
    bytes.extend(chunk(b"IEND", &[]));
    bytes
}
const ART_MAP: &[u8] =
    b"arch map\nwidth 3\nheight 3\nend\narch tile\nend\narch marker\nx 1\ny 2\nsub_layer 1\nend\n";
#[test]
fn cli_layered_import_converts_credits_and_round_trips_moves() {
    let f = Fixture::new();
    let input = f.0.join("input");
    fs::create_dir_all(input.join("arch/items")).unwrap();
    fs::write(input.join("map"), ART_MAP).unwrap();
    fs::write(
        input.join("arch/items/things.arc"),
        "Object tile\nface tile.101\nlayer 1\nend\nObject marker\nface marker.111\nlayer 4\nend\n",
    )
    .unwrap();
    fs::write(input.join("arch/items/marker.111.png"), png()).unwrap();
    fs::write(
        input.join("arch/LICENSE"),
        "Fixture Author - MIT:\n\titems\n",
    )
    .unwrap();
    let original = digest(ART_MAP);
    let commit = "0".repeat(40);
    let args = |world: &str, state: &str| {
        vec![
            "import-map".to_owned(),
            "--art".to_owned(),
            f.path("input"),
            "map".to_owned(),
            f.path(world),
            f.path(state),
            commit.clone(),
            original.clone(),
        ]
    };
    let imported = f.ok(&args("world", "state")
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>());
    let unsupported = imported["unsupported"].to_string();
    // tile.101 has no image: a schematic glyph stands in, and is reported.
    assert!(unsupported.contains("drawn as schematic glyphs: 1 prototypes"));
    let catalog: serde_json::Value =
        serde_json::from_slice(&fs::read(f.0.join("world/preview.jsonc")).unwrap()).unwrap();
    assert_eq!(catalog["format"], "tilewright.editor-preview/2");
    let face = &catalog["resources"][0];
    assert_eq!(face["license"], "project");
    assert_eq!(face["author"], "Fixture Author");
    assert_eq!(
        face["notice"],
        "Fixture Author - MIT. Credit record: arch/LICENSE in atrinik/content."
    );
    let atx1 = fs::read(f.0.join("world/preview-assets/face_0.atx1")).unwrap();
    assert_eq!(
        atx1,
        [
            b"ATX1".as_slice(),
            &[2, 0, 0, 0, 1, 0, 0, 0],
            &[255, 0, 0, 255, 0, 0, 255, 128]
        ]
        .concat()
    );
    assert_eq!(face["sha256"], digest(&atx1));
    let revision = imported["world_revision"].as_str().unwrap().to_owned();
    let preview = f.ok(&[
        "export-preview",
        &f.path("state"),
        &f.path("world"),
        &original,
        &revision,
    ]);
    assert_eq!(preview["output_sha256"], original);
    // A changed face image refuses export even though World excludes it.
    let asset = f.0.join("world/preview-assets/face_0.atx1");
    let mut changed = atx1.clone();
    changed[12] ^= 1;
    fs::write(&asset, &changed).unwrap();
    assert!(
        !f.run(&[
            "export-preview",
            &f.path("state"),
            &f.path("world"),
            &original,
            &revision
        ])
        .status
        .success()
    );
    fs::write(&asset, &atx1).unwrap();
    // The marker's sub-layer is read-only; its position moves.
    let chunk = f.0.join("world/planes/main/layers/0/0_0.jsonc");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&chunk).unwrap()).unwrap();
    assert_eq!(value["objects"][1]["sub_layer"], 1);
    value["objects"][1]["sub_layer"] = serde_json::json!(2);
    fs::write(&chunk, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    let load = || {
        hex(
            &tilewright_source::load_with(&f.0.join("world"), &world_options())
                .unwrap()
                .source_digest(),
        )
    };
    assert!(
        !f.run(&[
            "export-preview",
            &f.path("state"),
            &f.path("world"),
            &original,
            &load()
        ])
        .status
        .success()
    );
    value["objects"][1]["sub_layer"] = serde_json::json!(1);
    value["objects"][1]["at"] = serde_json::json!([2, 0]);
    fs::write(&chunk, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    let revision = load();
    let moved = f.ok(&[
        "export-preview",
        &f.path("state"),
        &f.path("world"),
        &original,
        &revision,
    ]);
    f.ok(&[
        "export-apply",
        &f.path("state"),
        &f.path("world"),
        &original,
        &revision,
        &f.path("moved"),
        "map",
        moved["output_sha256"].as_str().unwrap(),
    ]);
    assert_eq!(
        fs::read(f.0.join("moved/map")).unwrap(),
        String::from_utf8_lossy(ART_MAP)
            .replace("x 1\ny 2", "x 2\ny 0")
            .as_bytes()
    );
    // An archetype whose every object names its own face needs only that
    // face, not the archetype's.
    let overridden: &[u8] = b"arch map\nwidth 1\nheight 1\nend\narch tile\nface marker.111\nend\n";
    fs::write(input.join("map"), overridden).unwrap();
    for name in ["world3", "state3"] {
        fs::create_dir(f.0.join(name)).unwrap();
        fs::set_permissions(f.0.join(name), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let imported = f.ok(&[
        "import-map",
        "--art",
        &f.path("input"),
        "map",
        &f.path("world3"),
        &f.path("state3"),
        &commit,
        &digest(overridden),
    ]);
    assert!(!imported["unsupported"].to_string().contains("glyphs"));
    fs::write(input.join("map"), ART_MAP).unwrap();
    // Odd image names are no faces and an empty credit heading credits
    // nothing; neither refuses the import.
    fs::write(input.join("arch/items/odd name.png"), png()).unwrap();
    fs::write(input.join("arch/items/LICENSE"), ":\n\tmarker.111.png\n").unwrap();
    let fresh = |n: &str| {
        for name in [format!("world{n}"), format!("state{n}")] {
            fs::create_dir(f.0.join(&name)).unwrap();
            fs::set_permissions(f.0.join(&name), fs::Permissions::from_mode(0o700)).unwrap();
        }
        args(&format!("world{n}"), &format!("state{n}"))
    };
    f.ok(&fresh("4").iter().map(String::as_str).collect::<Vec<_>>());
    let catalog: serde_json::Value =
        serde_json::from_slice(&fs::read(f.0.join("world4/preview.jsonc")).unwrap()).unwrap();
    assert_eq!(catalog["resources"][0]["author"], "Fixture Author");
    // Links and hard links under arch refuse the import.
    let refusal = |n: &str| {
        let o = f.run(&fresh(n).iter().map(String::as_str).collect::<Vec<_>>());
        assert!(!o.status.success());
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    symlink("marker.111.png", input.join("arch/items/link.png")).unwrap();
    assert!(refusal("5").contains("content link refused: arch/items/link.png"));
    fs::remove_file(input.join("arch/items/link.png")).unwrap();
    symlink("items", input.join("arch/linked")).unwrap();
    assert!(refusal("5b").contains("content link refused: arch/linked"));
    fs::remove_file(input.join("arch/linked")).unwrap();
    fs::hard_link(
        input.join("arch/items/marker.111.png"),
        f.0.join("hard.png"),
    )
    .unwrap();
    assert!(refusal("6").contains("single-link"));
    fs::remove_file(f.0.join("hard.png")).unwrap();
    // A map showing more than 256 faces refuses before reading any image.
    let many: String = (0..257)
        .map(|i| format!("arch marker\nface many_{i}.111\nend\n"))
        .collect();
    let many = format!("arch map\nwidth 1\nheight 1\nend\n{many}");
    fs::write(input.join("map"), &many).unwrap();
    let mut too_many = fresh("7");
    too_many[7] = digest(many.as_bytes());
    let refused = f.run(&too_many.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("more than 256 faces"));
    fs::write(input.join("map"), ART_MAP).unwrap();
    // An archetype the content does not define refuses the import.
    fs::write(input.join("arch/items/things.arc"), "Object tile\nend\n").unwrap();
    for name in ["world2", "state2"] {
        fs::create_dir(f.0.join(name)).unwrap();
        fs::set_permissions(f.0.join(name), fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(
        !f.run(
            &args("world2", "state2")
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
        )
        .status
        .success()
    );
}
