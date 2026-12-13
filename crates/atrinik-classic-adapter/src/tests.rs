// Copyright 2026 The Atrinik Project
// SPDX-License-Identifier: MIT
use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Root(PathBuf);
impl Root {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "classic-adapter-test-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn source(&self) -> SourceRoot {
        SourceRoot::new(&self.0)
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const SOURCE:&[u8]=b"# Newly authored MIT fixture\r\narch map\nwidth 5\r\nheight 6\nunknown keep\nmsg\narch text is not structure\nend\nendmsg\nend\narch marker\nx 1\r\ny\t2\nunknown  retained\r\narch coin\nquantity 3\nend\nend\narch floor\ny 1\nend\narch repeated\nx 2\nx 2\ny 2\nend\n";
fn identity(bytes: &[u8]) -> ImportIdentity {
    ImportIdentity {
        repository: "authored/fixture".into(),
        commit: "0".repeat(40),
        path: "synthetic.map".into(),
        original_sha256: digest(bytes),
        license: "MIT".into(),
    }
}
fn setup() -> (Root, Document, ImportBundle, VerifiedBaseline) {
    let root = Root::new();
    let source = parse_original(SOURCE).unwrap();
    let bundle = import_map(&source, identity(SOURCE), None).unwrap();
    let baseline = VerifiedBaseline::verify(
        &source,
        &digest(SOURCE),
        &bundle.manifest_bytes().unwrap(),
        &bundle.world_files,
        &root.source(),
    )
    .unwrap();
    (root, source, bundle, baseline)
}
fn world(root: &Root, files: &BTreeMap<String, Vec<u8>>) -> World {
    load_projection(&root.source(), files).unwrap()
}
fn change(files: &mut BTreeMap<String, Vec<u8>>, path: &str, edit: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_slice(&files[path]).unwrap();
    edit(&mut v);
    files.insert(path.into(), encode(&v).unwrap());
}
const CHUNK: &str = "planes/main/layers/0/0_0.jsonc";
#[test]
fn mixed_bytes_defaults_inventory_messages_and_noop_are_lossless() {
    let (r, s, b, v) = setup();
    let w = world(&r, &b.world_files);
    assert_eq!(b.manifest.mappings.len(), 3);
    assert!(b.manifest.mappings[0].movable);
    assert!(!b.manifest.mappings[1].movable);
    assert!(!b.manifest.mappings[2].movable);
    assert!(
        b.manifest
            .unsupported
            .iter()
            .any(|s| s.contains("nested inventory"))
    );
    assert_eq!(
        preview_export(&s, &v, &w, w.source_digest(), &b.world_files)
            .unwrap()
            .bytes,
        SOURCE
    );
}
#[test]
fn coordinate_move_export_reimport_undo_redo_preserves_unrelated_bytes() {
    let (r, s, b, v) = setup();
    let mut files = b.world_files.clone();
    change(&mut files, CHUNK, |j| j["objects"][0]["at"] = json!([3, 4]));
    let w = world(&r, &files);
    let moved = preview_export(&s, &v, &w, w.source_digest(), &files).unwrap();
    assert_eq!(moved.replacements.len(), 2);
    assert_eq!(
        moved.bytes,
        String::from_utf8_lossy(SOURCE)
            .replace("x 1\r\ny\t2", "x 3\r\ny\t4")
            .as_bytes()
    );
    let undo = world(&r, &b.world_files);
    assert_eq!(
        preview_export(&s, &v, &undo, undo.source_digest(), &b.world_files)
            .unwrap()
            .bytes,
        SOURCE
    );
    assert_eq!(
        preview_export(&s, &v, &w, w.source_digest(), &files)
            .unwrap()
            .bytes,
        moved.bytes
    );
}
#[test]
fn unsupported_world_changes_are_never_silently_omitted() {
    let (r, s, b, v) = setup();
    let edits: Vec<fn(&mut Value)> = vec![
        (|j| j["objects"][0]["z"] = json!(1)),
        (|j| j["objects"][0]["sub_layer"] = json!(1)),
        (|j| j["objects"][0]["proto"] = j["objects"][1]["proto"].clone()),
        (|j| j["objects"].as_array_mut().unwrap().swap(0, 1)),
        (|j| {
            j["objects"].as_array_mut().unwrap().remove(0);
        }),
        (|j| j["objects"][1]["at"] = json!([1, 1])),
        (|j| j["objects"][2]["at"] = json!([1, 1])),
        (|j| j["objects"][0]["custom"] = json!({"fixture/hidden":true})),
        (|j| j["objects"][0]["inventory"] = json!([{"proto":j["objects"][0]["proto"].clone()}])),
        (|j| j["objects"][0]["at"] = json!([9, 9])),
    ];
    for edit in edits {
        let mut f = b.world_files.clone();
        change(&mut f, CHUNK, edit);
        if let Ok(w) = load_projection(&r.source(), &f) {
            assert!(preview_export(&s, &v, &w, w.source_digest(), &f).is_err());
        }
    }
    let mut f = b.world_files.clone();
    change(&mut f, "planes/main/plane.jsonc", |j| {
        j["title"] = json!("changed")
    });
    let w = world(&r, &f);
    assert!(preview_export(&s, &v, &w, w.source_digest(), &f).is_err());
    let mut f = b.world_files.clone();
    change(&mut f, "profile/profile.jsonc", |j| {
        j["projection"]["tile_width"] = json!(64)
    });
    let w = world(&r, &f);
    assert!(preview_export(&s, &v, &w, w.source_digest(), &f).is_err());
}
#[test]
fn corrupt_state_spans_baseline_original_and_revisions_fail_closed() {
    let (r, s, b, v) = setup();
    let w = world(&r, &b.world_files);
    assert!(preview_export(&s, &v, &w, [0; 32], &b.world_files).is_err());
    let changed = parse_original(
        &String::from_utf8_lossy(SOURCE)
            .replace("unknown keep", "unknown changed")
            .into_bytes(),
    )
    .unwrap();
    assert!(preview_export(&changed, &v, &w, w.source_digest(), &b.world_files).is_err());
    let mut manifest = b.manifest.clone();
    manifest.mappings[0].x.as_mut().unwrap().start = 0;
    assert!(
        VerifiedBaseline::verify(
            &s,
            &digest(SOURCE),
            &encode(&manifest).unwrap(),
            &b.world_files,
            &r.source()
        )
        .is_err()
    );
    let mut corrupt = b.world_files.clone();
    corrupt.get_mut("world.jsonc").unwrap().push(b' ');
    assert!(
        VerifiedBaseline::verify(
            &s,
            &digest(SOURCE),
            &b.manifest_bytes().unwrap(),
            &corrupt,
            &r.source()
        )
        .is_err()
    );
    assert!(
        VerifiedBaseline::verify(
            &s,
            &"0".repeat(64),
            &b.manifest_bytes().unwrap(),
            &b.world_files,
            &r.source()
        )
        .is_err()
    );
    let mut files = b.world_files.clone();
    files.insert("extra.jsonc".into(), b"{}".to_vec());
    assert!(preview_export(&s, &v, &w, w.source_digest(), &files).is_err());
}
#[test]
fn malformed_ambiguous_structure_and_bounds_refuse_import() {
    for text in [
        "arch map\nwidth 129\nheight 1\nend\n",
        "arch map\nwidth 1\nheight 1\nend\nend\n",
        "arch map\nwidth 1\nheight 1\nend\narch marker\n",
        "arch map\nwidth 1\nheight 1\nend\narch marker\nx 0\nx 1\nend\n",
        "arch map\nwidth 1\nwidth 1\nheight 1\nend\n",
        "arch map\nwidth 1\nheight 1\nend\narch marker\nx -1\nend\n",
        "arch map\nwidth 1\nheight 1\nmsg\nunterminated",
    ] {
        let s = parse_original(text.as_bytes()).unwrap();
        assert!(
            import_map(&s, identity(text.as_bytes()), None).is_err(),
            "{text}"
        );
    }
    let text = format!(
        "arch map\nwidth 1\nheight 1\nend\n{}{}",
        "arch nested\n".repeat(17),
        "end\n".repeat(17)
    );
    let s = parse_original(text.as_bytes()).unwrap();
    assert!(import_map(&s, identity(text.as_bytes()), None).is_err());
    assert!(parse_original(&vec![b'a'; MAX_BYTES + 1]).is_err());
    for p in ["../map", "/map", "a//b", "a\\b", "a/./b"] {
        assert!(safe_path(p).is_err());
    }
}
#[test]
fn deterministic_fresh_authored_assets_have_exact_atx1_contract() {
    let (_, _, b, _) = setup();
    for (p, bytes) in b.supplemental_files {
        if p.ends_with(".atx1") {
            assert_eq!(&bytes[..4], b"ATX1");
            assert_eq!(bytes.len(), 12 + 48 * 32 * 4);
        }
    }
}

#[test]
fn view_fits_the_editor_window_and_the_whole_plane_is_editable() {
    let catalog = |width: i64, height: i64| -> Value {
        let text = format!(
            "arch map\nwidth {width}\nheight {height}\nend\narch marker\nx {}\ny {}\nend\n",
            width - 1,
            height - 1
        );
        let source = parse_original(text.as_bytes()).unwrap();
        let bundle = import_map(&source, identity(text.as_bytes()), None).unwrap();
        serde_json::from_slice(&bundle.supplemental_files["preview.jsonc"]).unwrap()
    };
    for (dimensions, bounds) in [
        ([5, 6], [0, 0, 5, 6]),
        ([64, 64], [0, 0, 64, 64]),
        ([10, 128], [0, 0, 10, 128]),
        ([65, 64], [0, 0, 64, 64]),
        ([128, 40], [0, 0, 64, 40]),
        ([128, 128], [0, 0, 64, 64]),
        ([40, 128], [0, 0, 40, 102]),
        ([33, 128], [0, 0, 33, 124]),
    ] {
        let catalog = catalog(dimensions[0], dimensions[1]);
        assert_eq!(catalog["view"]["bounds"], json!(bounds), "{dimensions:?}");
        assert_eq!(catalog["editing"]["area"], json!("plane"));
    }
    for width in 1..=MAX_DIMENSION {
        for height in 1..=MAX_DIMENSION {
            let [x, y, w, h] = view_bounds([width, height]);
            assert_eq!([x, y], [0, 0]);
            assert!((1..=width).contains(&w) && (1..=height).contains(&h));
            assert!(w * h <= 4096, "{width}x{height}");
            if width * height <= 4096 {
                assert_eq!([w, h], [width, height]);
            }
        }
    }
}

#[test]
fn encoded_output_budget_includes_escaping_and_final_newline() {
    assert_eq!(encode_bounded(&"a", 4).unwrap(), b"\"a\"\n");
    assert!(encode_bounded(&"a", 3).is_err());
    assert!(encode_bounded(&"\n".repeat(1024), 1024).is_err());
    assert!(encode_bounded(&vec!["entry"; 100], 64).is_err());
}

const LAYERED: &[u8] = b"# Newly authored MIT fixture\narch map\nwidth 4\nheight 4\nend\narch tile\ny 1\nend\narch tile\nx 1\ny 1\nz 3\nend\narch chair\nx 2\ny 2\nlayer 5\nsub_layer 1\nend\narch chair\nx 3\ny 3\nface chair_alt.111\nend\narch big\nx 0\ny 3\nend\narch tile\nx 2\ny 0\nend\n";
fn face(source: &str) -> FaceArt {
    FaceArt {
        source: source.into(),
        source_sha256: "1".repeat(64),
        sha256: "2".repeat(64),
        width: 48,
        height: 23,
        author: "Fixture Author".into(),
        notice: "Fixture notice".into(),
    }
}
fn art_table() -> ArtTable {
    let archetype = |layer, face: &str, multipart| ArchetypeArt {
        layer,
        sub_layer: 0,
        z: 0,
        face: Some(face.into()),
        multipart,
        footprint: multipart.then_some([2, 2]),
    };
    ArtTable {
        format: ART_FORMAT.into(),
        archetypes: BTreeMap::from([
            ("big".into(), archetype(5, "big.111", true)),
            ("chair".into(), archetype(4, "chair.111", false)),
            ("tile".into(), archetype(1, "tile.101", false)),
        ]),
        faces: BTreeMap::from([
            ("chair.111".into(), face("arch/items/chair.111.png")),
            ("chair_alt.111".into(), face("arch/items/chair_alt.111.png")),
            ("tile.101".into(), face("arch/floors/tile.101.png")),
        ]),
    }
}
fn layered() -> (Root, Document, ImportBundle, VerifiedBaseline) {
    let root = Root::new();
    let source = parse_original(LAYERED).unwrap();
    let bundle = import_map(&source, identity(LAYERED), Some(art_table())).unwrap();
    let baseline = VerifiedBaseline::verify(
        &source,
        &digest(LAYERED),
        &bundle.manifest_bytes().unwrap(),
        &bundle.world_files,
        &root.source(),
    )
    .unwrap();
    (root, source, bundle, baseline)
}
fn json_file(files: &BTreeMap<String, Vec<u8>>, path: &str) -> Value {
    serde_json::from_slice(&files[path]).unwrap()
}

#[test]
fn layered_import_projects_classic_layers_faces_and_anchors() {
    let (r, _, b, _) = layered();
    world(&r, &b.world_files);
    let profile = json_file(&b.world_files, "profile/profile.jsonc");
    assert_eq!(profile["id"], json!("atrinik.classic.layered"));
    assert_eq!(
        profile["render_layers"],
        json!([
            "floor", "mask", "sys", "item", "item2", "wall", "living", "effect"
        ])
    );
    assert_eq!(profile["ground_layers"], json!(["floor", "mask"]));
    let objects = json_file(&b.world_files, CHUNK)["objects"].clone();
    let layers: Vec<_> = objects
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (o["layer"].clone(), o["sub_layer"].clone(), o["z"].clone()))
        .collect();
    assert_eq!(
        layers,
        [
            (json!("floor"), Value::Null, Value::Null),
            (json!("floor"), Value::Null, json!(3)),
            (json!("wall"), json!(1), Value::Null),
            (json!("item2"), Value::Null, Value::Null),
            (json!("wall"), Value::Null, Value::Null),
            (json!("floor"), Value::Null, Value::Null),
        ]
    );
    // The chair with its own face is a second prototype of the same archetype.
    let chair = format!("arch_{}", hex_text("chair"));
    assert_eq!(objects[2]["proto"], json!(chair));
    assert_eq!(objects[3]["proto"], json!(format!("{chair}.1")));
    let catalog = json_file(&b.supplemental_files, "preview.jsonc");
    assert_eq!(catalog["format"], json!("tilewright.editor-preview/2"));
    assert_eq!(catalog["presentation"], json!("authored"));
    assert_eq!(catalog["editing"]["area"], json!("plane"));
    let resources = catalog["resources"].as_array().unwrap();
    // Three faces as project art, one MIT glyph for the face without an image.
    assert_eq!(resources.len(), 4);
    assert_eq!(resources[0]["license"], json!("project"));
    assert_eq!(resources[0]["author"], json!("Fixture Author"));
    assert_eq!(resources[3]["id"], json!("symbol_0"));
    assert_eq!(resources[3]["license"], json!("MIT"));
    assert_eq!(b.face_files.len(), 3);
    assert_eq!(
        b.face_files.values().cloned().collect::<Vec<_>>(),
        ["chair.111", "chair_alt.111", "tile.101"]
    );
    // A raised floor object makes its whole prototype standing art.
    let anchors: BTreeMap<String, String> = catalog["prototypes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["proto"].as_str().unwrap().to_owned(),
                p["anchor"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(anchors[&format!("arch_{}", hex_text("tile"))], "standing");
    // The multipart head carries its footprint; single-tile entries none.
    let big = format!("arch_{}", hex_text("big"));
    for p in catalog["prototypes"].as_array().unwrap() {
        let expected = if p["proto"] == json!(big) {
            json!([2, 2])
        } else {
            Value::Null
        };
        assert_eq!(p["footprint"], expected);
    }
    assert!(anchors.values().all(|a| a == "standing"));
    for line in [
        "multipart objects drawn across their footprint, from their head tile: 1 archetypes",
        "faces without one matching image drawn as schematic glyphs: 1 prototypes",
        "ground-layer prototypes drawn as standing art: 1",
    ] {
        assert!(b.manifest.unsupported.iter().any(|u| u == line), "{line}");
    }
    assert!(
        !b.manifest
            .unsupported
            .iter()
            .any(|u| u == "preserved field: layer" || u.starts_with("schematic only"))
    );
}

#[test]
fn layered_ground_prototype_without_z_is_ground_art() {
    let text = b"arch map\nwidth 2\nheight 2\nend\narch tile\nend\narch tile\nx 1\nend\n";
    let source = parse_original(text).unwrap();
    let mut table = art_table();
    table.archetypes.retain(|name, _| name == "tile");
    table.faces.retain(|name, _| name == "tile.101");
    let bundle = import_map(&source, identity(text), Some(table)).unwrap();
    let catalog = json_file(&bundle.supplemental_files, "preview.jsonc");
    assert_eq!(catalog["prototypes"][0]["anchor"], json!("ground"));
}

#[test]
fn layered_moves_export_exactly_and_render_values_stay_read_only() {
    let (r, s, b, v) = layered();
    let w = world(&r, &b.world_files);
    assert_eq!(
        preview_export(&s, &v, &w, w.source_digest(), &b.world_files)
            .unwrap()
            .bytes,
        LAYERED
    );
    let mut files = b.world_files.clone();
    change(&mut files, CHUNK, |j| j["objects"][2]["at"] = json!([1, 3]));
    let w = world(&r, &files);
    let moved = preview_export(&s, &v, &w, w.source_digest(), &files).unwrap();
    assert_eq!(
        moved.bytes,
        String::from_utf8_lossy(LAYERED)
            .replace("x 2\ny 2\nlayer 5", "x 1\ny 3\nlayer 5")
            .as_bytes()
    );
    let edits: Vec<fn(&mut Value)> = vec![
        (|j| j["objects"][2]["layer"] = json!("item")),
        (|j| j["objects"][2]["sub_layer"] = json!(2)),
        (|j| {
            j["objects"][2].as_object_mut().unwrap().remove("sub_layer");
        }),
        (|j| j["objects"][1]["z"] = json!(4)),
        (|j| j["objects"][0]["z"] = json!(1)),
        (|j| j["objects"][3]["proto"] = j["objects"][2]["proto"].clone()),
    ];
    for edit in edits {
        let mut f = b.world_files.clone();
        change(&mut f, CHUNK, edit);
        if let Ok(w) = load_projection(&r.source(), &f) {
            assert!(preview_export(&s, &v, &w, w.source_digest(), &f).is_err());
        }
    }
}

#[test]
fn art_tables_out_of_range_or_not_matching_the_map_refuse() {
    let source = parse_original(LAYERED).unwrap();
    let edits: Vec<fn(&mut ArtTable)> = vec![
        |t| t.format = "other".into(),
        |t| {
            t.archetypes.remove("big");
        },
        |t| {
            t.archetypes
                .insert("extra".into(), t.archetypes["big"].clone());
        },
        |t| t.archetypes.get_mut("big").unwrap().layer = 8,
        |t| t.archetypes.get_mut("big").unwrap().sub_layer = 40_000,
        |t| t.archetypes.get_mut("big").unwrap().z = i64::from(i32::MAX) + 1,
        |t| {
            t.faces
                .insert("unused.111".into(), face("arch/unused.111.png"));
        },
        |t| t.faces.get_mut("tile.101").unwrap().sha256 = "X".repeat(64),
        |t| t.faces.get_mut("tile.101").unwrap().width = 0,
        |t| t.faces.get_mut("tile.101").unwrap().height = 9000,
        |t| t.faces.get_mut("tile.101").unwrap().author = String::new(),
        |t| t.faces.get_mut("tile.101").unwrap().notice = "a\nb".into(),
        |t| t.faces.get_mut("tile.101").unwrap().notice = "n".repeat(1025),
        |t| t.faces.get_mut("tile.101").unwrap().source = "../tile.png".into(),
        |t| t.archetypes.get_mut("big").unwrap().footprint = Some([0, 1]),
        |t| t.archetypes.get_mut("big").unwrap().footprint = Some([65, 1]),
        |t| t.archetypes.get_mut("chair").unwrap().footprint = Some([2, 1]),
        // Three 2048x2047 faces are more than the 32 MiB of converted art.
        |t| {
            for f in t.faces.values_mut() {
                (f.width, f.height) = (2048, 2047);
            }
        },
    ];
    for edit in edits {
        let mut table = art_table();
        edit(&mut table);
        assert!(import_map(&source, identity(LAYERED), Some(table)).is_err());
    }
    for text in [
        "arch map\nwidth 1\nheight 1\nend\narch tile\nlayer 8\nend\n",
        "arch map\nwidth 1\nheight 1\nend\narch tile\nlayer 1\nlayer 2\nend\n",
        "arch map\nwidth 1\nheight 1\nend\narch tile\nz high\nend\n",
        "arch map\nwidth 1\nheight 1\nend\narch tile\nsub_layer 32768\nend\n",
    ] {
        let mut table = art_table();
        table.archetypes.retain(|name, _| name == "tile");
        table.faces.retain(|name, _| name == "tile.101");
        let s = parse_original(text.as_bytes()).unwrap();
        assert!(
            import_map(&s, identity(text.as_bytes()), Some(table)).is_err(),
            "{text}"
        );
    }
    // A manifest whose art table was changed no longer matches its baseline.
    let (r, s, b, _) = layered();
    let mut manifest = b.manifest.clone();
    manifest
        .art
        .as_mut()
        .unwrap()
        .archetypes
        .get_mut("big")
        .unwrap()
        .layer = 6;
    assert!(
        VerifiedBaseline::verify(
            &s,
            &digest(LAYERED),
            &encode(&manifest).unwrap(),
            &b.world_files,
            &r.source()
        )
        .is_err()
    );
}

#[test]
fn schematic_manifests_stay_free_of_layered_members() {
    let (_, _, b, _) = setup();
    let manifest = String::from_utf8(b.manifest_bytes().unwrap()).unwrap();
    assert!(!manifest.contains("\"art\"") && !manifest.contains("\"render\""));
    assert!(b.face_files.is_empty());
}

#[test]
fn multipart_without_a_footprint_stays_one_tile_and_is_reported() {
    let source = parse_original(LAYERED).unwrap();
    let mut table = art_table();
    table.archetypes.get_mut("big").unwrap().footprint = None;
    let bundle = import_map(&source, identity(LAYERED), Some(table)).unwrap();
    let catalog = json_file(&bundle.supplemental_files, "preview.jsonc");
    assert!(
        catalog["prototypes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p.get("footprint").is_none())
    );
    assert!(bundle.manifest.unsupported.iter().any(
        |u| u == "multipart objects drawn at their head tile only, one tile wide: 1 archetypes"
    ));
}

#[test]
fn ground_multipart_with_a_footprint_is_standing_art() {
    let text = b"arch map\nwidth 2\nheight 2\nend\narch tile\nend\n";
    let source = parse_original(text).unwrap();
    let mut table = art_table();
    table.archetypes.retain(|name, _| name == "tile");
    table.faces.retain(|name, _| name == "tile.101");
    let tile = table.archetypes.get_mut("tile").unwrap();
    (tile.multipart, tile.footprint) = (true, Some([2, 1]));
    let bundle = import_map(&source, identity(text), Some(table)).unwrap();
    let catalog = json_file(&bundle.supplemental_files, "preview.jsonc");
    assert_eq!(catalog["prototypes"][0]["anchor"], json!("standing"));
    assert_eq!(catalog["prototypes"][0]["footprint"], json!([2, 1]));
}
