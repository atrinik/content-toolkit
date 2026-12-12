// Copyright 2026 The Atrinik Project
// SPDX-License-Identifier: MIT
//! Explicit Linux prototype commands; no input overwrites or script execution.
use atrinik_classic_adapter::{
    self as adapter, ImportBundle, ImportIdentity, VerifiedBaseline,
    storage::{PrivateRoot, checked_private_root},
};
use atrinik_source::{Limits, SourceId};
use atrinik_transaction::{Control, store::read_source_file};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    ffi::OsString,
    path::Path,
};
use tilewright_source::Overlay;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "classic import-map [--art] INPUT_ROOT REL_MAP WORLD_ROOT STATE_ROOT SOURCE_COMMIT EXPECTED_ORIGINAL_SHA | classic export-preview STATE_ROOT WORLD_ROOT EXPECTED_ORIGINAL_SHA EXPECTED_WORLD_SHA | classic export-apply STATE_ROOT WORLD_ROOT EXPECTED_ORIGINAL_SHA EXPECTED_WORLD_SHA OUTPUT_ROOT NEW_REL_FILE EXPECTED_OUTPUT_SHA";

pub fn run(args: &[OsString]) -> Result<()> {
    let args: Vec<&str> = args
        .iter()
        .map(|a| a.to_str().ok_or("Classic arguments must be UTF-8"))
        .collect::<std::result::Result<_, _>>()?;
    match args.as_slice() {
        [
            "import-map",
            input,
            relative,
            world,
            state,
            commit,
            original,
        ] => import(input, relative, world, state, commit, original, false),
        [
            "import-map",
            "--art",
            input,
            relative,
            world,
            state,
            commit,
            original,
        ] => import(input, relative, world, state, commit, original, true),
        ["export-preview", state, world, original, revision] => {
            export(state, world, original, revision, None)
        }
        [
            "export-apply",
            state,
            world,
            original,
            revision,
            output,
            name,
            expected,
        ] => export(
            state,
            world,
            original,
            revision,
            Some((output, name, expected)),
        ),
        _ => Err(USAGE.into()),
    }
}
fn import(
    input: &str,
    relative: &str,
    world_path: &str,
    state_path: &str,
    commit: &str,
    original: &str,
    with_art: bool,
) -> Result<()> {
    adapter::safe_path(relative)?;
    let file = read_source_file(
        Path::new(input),
        relative,
        SourceId::new("classic:external")?,
        Limits::default(),
        &Control {
            cancelled: &std::sync::atomic::AtomicBool::new(false),
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        },
    )?;
    let source = adapter::parse_original(file.document.source_bytes())?;
    let (art, face_bytes) = if with_art {
        let (table, bytes) = content_art(Path::new(input), &source)?;
        (Some(table), bytes)
    } else {
        (None, BTreeMap::new())
    };
    let bundle = adapter::import_map(
        &source,
        ImportIdentity {
            repository: "atrinik/content".into(),
            commit: commit.into(),
            path: relative.into(),
            original_sha256: original.into(),
            license: "GPL-2.0-only; external authored map, preserve its original notices".into(),
        },
        art,
    )?;
    let mut world = checked_private_root(Path::new(world_path))?;
    let mut state = checked_private_root(Path::new(state_path))?;
    world.ensure_separate(&state)?;
    // Canonical source is a read-only external tree. Neither destination may
    // overlap it; private root admission separately rejects aliases/symlinks.
    let input = std::fs::canonicalize(input)?;
    for destination in [world_path, state_path] {
        let p = Path::new(destination);
        if p.starts_with(&input) || input.starts_with(p) {
            return Err("output root overlaps external authored source".into());
        }
    }
    world.require_empty()?;
    state.require_empty()?;
    let validated = tilewright_source::load_edited_in(
        world.source_root(),
        &adapter::world_options(),
        &bundle.overlay(),
    )
    .map_err(|d| format!("generated World failed validation: {d:?}"))?;
    // Immutable state gets its commit marker last. World manifest is also
    // last: a failed initialization leaves an inert, retained partial root.
    state.publish_fresh("original.map", source.source_bytes())?;
    for (p, b) in &bundle.world_files {
        state.publish_fresh(&format!("baseline/{p}"), b)?;
    }
    state.publish_fresh("import.json", &bundle.manifest_bytes()?)?;
    for (p, b) in bundle
        .world_files
        .iter()
        .filter(|(p, _)| p.as_str() != "world.jsonc")
        .chain(bundle.supplemental_files.iter())
    {
        world.publish_fresh(p, b)?;
    }
    for (p, face) in &bundle.face_files {
        world.publish_fresh(p, &face_bytes[face])?;
    }
    world.publish_fresh("world.jsonc", &bundle.world_files["world.jsonc"])?;
    let loaded = tilewright_source::load_edited_in(
        world.source_root(),
        &adapter::world_options(),
        &Overlay::new(),
    )
    .map_err(|d| format!("published World verification failed; retain roots: {d:?}"))?;
    if loaded.source_digest() != validated.source_digest() {
        return Err("published World revision mismatch; retain roots".into());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"format":"atrinik.classic-import-result/1","world_revision":adapter::hex(&loaded.source_digest()),"original_sha256":original,"world_root":world_path,"adapter_state":state_path,"dimensions":bundle.manifest.dimensions,"objects":bundle.manifest.mappings.len(),"movable":bundle.manifest.mappings.iter().filter(|m|m.movable).count(),"unsupported":bundle.manifest.unsupported,"durable":true})
        )?
    );
    Ok(())
}
fn files(
    root: &PrivateRoot,
    paths: impl IntoIterator<Item = String>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut result = BTreeMap::new();
    let mut total = 0usize;
    for path in paths {
        let bytes = root.read(&path, 8 * 1024 * 1024)?;
        total = total
            .checked_add(bytes.len())
            .ok_or("source byte overflow")?;
        if total > 32 * 1024 * 1024 {
            return Err("source total exceeds 32 MiB".into());
        }
        result.insert(path, bytes);
    }
    Ok(result)
}
fn export(
    state_path: &str,
    world_path: &str,
    original: &str,
    revision: &str,
    destination: Option<(&str, &str, &str)>,
) -> Result<()> {
    let state = checked_private_root(Path::new(state_path))?;
    let world = checked_private_root(Path::new(world_path))?;
    state.ensure_separate(&world)?;
    let source = adapter::parse_original(&state.read("original.map", 8 * 1024 * 1024)?)?;
    let manifest = state.read("import.json", 4 * 1024 * 1024)?;
    let state_names = state.list_files()?;
    if state_names
        .iter()
        .any(|p| p != "original.map" && p != "import.json" && !p.starts_with("baseline/"))
    {
        return Err("unexpected adapter state file".into());
    }
    let baseline_files = files(
        &state,
        state_names
            .iter()
            .filter(|p| p.starts_with("baseline/"))
            .cloned(),
    )?
    .into_iter()
    .map(|(p, b)| (p[9..].to_owned(), b))
    .collect();
    // Use the retained World root and a complete regenerated overlay: no
    // baseline-root path reopening or untrusted manifest path authority.
    let baseline = VerifiedBaseline::verify(
        &source,
        original,
        &manifest,
        &baseline_files,
        world.source_root(),
    )?;
    let names = world.list_files()?;
    // Supplemental assets/catalog are immutable import material. Comparing
    // them catches tampering even though World rightly excludes them from its
    // authored-source digest.
    let identity: adapter::ImportManifest = serde_json::from_slice(&manifest)?;
    let regenerated = adapter::import_map(&source, identity.identity, identity.art)?;
    verify_supplements(&world, &names, &regenerated)?;
    let documents = files(
        &world,
        names
            .into_iter()
            .filter(|p| p != "preview.jsonc" && !p.starts_with("preview-assets/")),
    )?;
    let loaded = tilewright_source::load_edited_in(
        world.source_root(),
        &adapter::world_options(),
        &Overlay::new(),
    )
    .map_err(|d| format!("current World invalid: {d:?}"))?;
    let expected = adapter::parse_digest(revision)?;
    let preview = adapter::preview_export(&source, &baseline, &loaded, expected, &documents)?;
    if let Some((output, name, expected_output)) = destination {
        adapter::safe_path(name)?;
        if expected_output != preview.output_sha256 {
            return Err("output digest differs from explicitly accepted preview".into());
        }
        let mut output = checked_private_root(Path::new(output))?;
        output.ensure_separate(&world)?;
        output.ensure_separate(&state)?;
        // Locks remain held; reload at publication use, including full file
        // bytes/catalog. No optimistic retry or stale revision rebase.
        let reread = files(&world, documents.keys().cloned())?;
        if reread != documents {
            return Err("World changed before export publication".into());
        }
        let current = tilewright_source::load_edited_in(
            world.source_root(),
            &adapter::world_options(),
            &Overlay::new(),
        )
        .map_err(|d| format!("World changed before publication: {d:?}"))?;
        if current.source_digest() != expected {
            return Err("World revision changed before publication".into());
        }
        if state.read("original.map", 8 * 1024 * 1024)? != source.source_bytes()
            || state.read("import.json", 4 * 1024 * 1024)? != manifest
        {
            return Err("adapter state changed before publication".into());
        }
        verify_supplements(&world, &world.list_files()?, &regenerated)?;
        output.publish_fresh(name, &preview.bytes)?;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"format":"atrinik.classic-export-result/1","output_sha256":preview.output_sha256,"path":name,"applied":true,"durable":true,"replacements":preview.replacements})
            )?
        );
    } else {
        println!("{}", serde_json::to_string_pretty(&preview)?);
    }
    Ok(())
}
fn verify_supplements(
    root: &PrivateRoot,
    names: &BTreeSet<String>,
    bundle: &ImportBundle,
) -> Result<()> {
    let actual: BTreeSet<_> = names
        .iter()
        .filter(|p| p.as_str() == "preview.jsonc" || p.starts_with("preview-assets/"))
        .cloned()
        .collect();
    let expected: BTreeSet<_> = bundle
        .supplemental_files
        .keys()
        .chain(bundle.face_files.keys())
        .cloned()
        .collect();
    if actual != expected {
        return Err("preview supplemental inventory changed".into());
    }
    for (p, b) in &bundle.supplemental_files {
        if &root.read(p, 8 * 1024 * 1024)? != b {
            return Err(format!("preview supplemental bytes changed: {p}").into());
        }
    }
    // Face images are not regenerated (export has no content tree); each must
    // still match the digest its import recorded.
    let faces = bundle.manifest.art.as_ref().map(|a| &a.faces);
    for (p, face) in &bundle.face_files {
        let recorded = faces
            .and_then(|f| f.get(face))
            .ok_or("face file without an art record")?;
        if adapter::digest(&root.read(p, 16 * 1024 * 1024 + 12)?) != recorded.sha256 {
            return Err(format!("preview face bytes changed: {p}").into());
        }
    }
    Ok(())
}

/// Bounds for reading the content's `arch` tree and its art.
const ART_MAXIMUM_ENTRIES: usize = 65_536;
const ART_MAXIMUM_DEPTH: usize = 16;
const ART_MAXIMUM_ARCHETYPE_BYTES: usize = 64 * 1024 * 1024;

/// Resolve the art a map needs from `INPUT_ROOT/arch`: every archetype
/// document and face image name go into the content catalog; then only the
/// faces the map's objects show are read, converted and credited.
fn content_art(
    input: &Path,
    source: &atrinik_source::Document,
) -> Result<(adapter::ArtTable, BTreeMap<String, Vec<u8>>)> {
    use adapter::art::{ArchetypeSource, ContentCatalog, credit};
    let objects = adapter::map_requirements(source)?;
    let archetypes: BTreeSet<&String> = objects.iter().map(|(arch, _)| arch).collect();
    let root = open_root(input)?;
    let (arcs, pngs, license_dirs) = walk_arch(&root)?;
    let mut sources = Vec::new();
    let mut total = 0usize;
    for path in arcs {
        let bytes = read_no_follow(&root, &path, Limits::default().maximum_file_bytes)?
            .ok_or_else(|| format!("archetype document too large: {path}"))?;
        total = total
            .checked_add(bytes.len())
            .filter(|t| *t <= ART_MAXIMUM_ARCHETYPE_BYTES)
            .ok_or("archetype documents exceed 64 MiB")?;
        let document = atrinik_source::Document::parse(
            SourceId::new(format!("content:{path}"))?,
            bytes,
            Limits::default(),
        )?;
        sources.push(ArchetypeSource { path, document });
    }
    let catalog = ContentCatalog::build(sources, &pngs)?;
    let mut table = adapter::ArtTable {
        format: adapter::ART_FORMAT.to_owned(),
        archetypes: BTreeMap::new(),
        faces: BTreeMap::new(),
    };
    for name in archetypes {
        table
            .archetypes
            .insert(name.clone(), catalog.archetype(name)?);
    }
    // The faces objects show: their own, else their archetype's.
    let faces: BTreeSet<String> = objects
        .iter()
        .filter_map(|(arch, face)| face.clone().or_else(|| table.archetypes[arch].face.clone()))
        .collect();
    if faces.len() > adapter::MAXIMUM_FACES {
        return Err("map shows more than 256 faces".into());
    }
    let mut licenses = BTreeMap::new();
    let mut converted = BTreeMap::new();
    let mut art_bytes = 0usize;
    for face in faces {
        // A face with no single image, or one too large or refused by the
        // reader, is drawn as a schematic glyph; the import report counts
        // them.
        let Some(path) = catalog.face_path(&face).map(str::to_owned) else {
            continue;
        };
        if adapter::safe_path(&path).is_err() {
            continue;
        }
        let Some(png) = read_no_follow(&root, &path, adapter::png::MAXIMUM_FILE_BYTES)? else {
            continue;
        };
        let Ok(image) = adapter::png::decode(&png) else {
            continue;
        };
        let atx1 = image.atx1();
        art_bytes = art_bytes
            .checked_add(atx1.len())
            .filter(|t| *t <= adapter::MAXIMUM_ART_BYTES)
            .ok_or("converted faces exceed 32 MiB")?;
        let parts: Vec<&str> = path.split('/').collect();
        for depth in 1..parts.len() {
            let directory = parts[..depth].join("/");
            if license_dirs.contains(&directory) && !licenses.contains_key(&directory) {
                let bytes = read_no_follow(&root, &format!("{directory}/LICENSE"), 1024 * 1024)?
                    .ok_or_else(|| format!("credit record too large: {directory}/LICENSE"))?;
                licenses.insert(directory, bytes);
            }
        }
        let (author, notice) = credit(&path, &licenses);
        table.faces.insert(
            face.clone(),
            adapter::FaceArt {
                source: path,
                source_sha256: adapter::digest(&png),
                sha256: adapter::digest(&atx1),
                width: image.width,
                height: image.height,
                author,
                notice,
            },
        );
        converted.insert(face, atx1);
    }
    Ok((table, converted))
}

const NO_FOLLOW: rustix::fs::OFlags = rustix::fs::OFlags::RDONLY
    .union(rustix::fs::OFlags::CLOEXEC)
    .union(rustix::fs::OFlags::NOFOLLOW)
    .union(rustix::fs::OFlags::NONBLOCK);

fn open_directory(parent: impl rustix::fd::AsFd, name: &str) -> Result<rustix::fd::OwnedFd> {
    Ok(rustix::fs::openat(
        parent,
        name,
        NO_FOLLOW | rustix::fs::OFlags::DIRECTORY,
        rustix::fs::Mode::empty(),
    )
    .map_err(|e| format!("content directory {name}: {e}"))?)
}

/// Open the absolute input root once, one component at a time from `/`,
/// never following a link, as the transaction store opens its roots.
fn open_root(input: &Path) -> Result<rustix::fd::OwnedFd> {
    if !input.is_absolute() {
        return Err("input root must be absolute".into());
    }
    let mut directory = open_directory(rustix::fs::CWD, "/")?;
    for part in input.components().skip(1) {
        let part = part.as_os_str().to_str().ok_or("input root is not UTF-8")?;
        if matches!(part, "." | "..") {
            return Err("input root must be canonical".into());
        }
        directory = open_directory(&directory, part)?;
    }
    Ok(directory)
}

/// Open a directory below the root by its relative path, one component at a
/// time, never following a link.
fn open_below(root: &rustix::fd::OwnedFd, relative: &str) -> Result<rustix::fd::OwnedFd> {
    let mut parts = relative.split('/');
    let mut directory = open_directory(root, parts.next().ok_or("empty content path")?)?;
    for part in parts {
        directory = open_directory(&directory, part)?;
    }
    Ok(directory)
}

/// List `INPUT_ROOT/arch` through descriptor-relative opens that never follow
/// a link: archetype documents, PNG images and the directories that hold a
/// `LICENSE` file, as sorted paths relative to the root. A link anywhere
/// under `arch` refuses. Queued directories are paths, opened when listed,
/// so the walk holds a bounded number of descriptors.
fn walk_arch(root: &rustix::fd::OwnedFd) -> Result<(Vec<String>, Vec<String>, BTreeSet<String>)> {
    use rustix::fs::{Dir, FileType};
    let (mut arcs, mut pngs, mut licenses) = (Vec::new(), Vec::new(), BTreeSet::new());
    let mut pending = vec![("arch".to_owned(), 0usize)];
    let mut seen = 0usize;
    while let Some((path, depth)) = pending.pop() {
        let directory = open_below(root, &path)?;
        let mut entries = Dir::read_from(&directory)?;
        while let Some(entry) = entries.read() {
            let entry = entry?;
            let name = entry
                .file_name()
                .to_str()
                .map_err(|_| "content path is not UTF-8")?
                .to_owned();
            if name == "." || name == ".." {
                continue;
            }
            seen += 1;
            if seen > ART_MAXIMUM_ENTRIES {
                return Err("content arch tree exceeds 65,536 entries".into());
            }
            let child = format!("{path}/{name}");
            let kind = match entry.file_type() {
                FileType::Unknown => FileType::from_raw_mode(
                    rustix::fs::statat(
                        &directory,
                        name.as_str(),
                        rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
                    )?
                    .st_mode,
                ),
                kind => kind,
            };
            match kind {
                FileType::Directory => {
                    if depth + 1 > ART_MAXIMUM_DEPTH {
                        return Err("content arch tree too deep".into());
                    }
                    pending.push((child, depth + 1));
                }
                FileType::RegularFile if name == "LICENSE" => {
                    licenses.insert(path.clone());
                }
                FileType::RegularFile if name.ends_with(".arc") => arcs.push(child),
                FileType::RegularFile if name.ends_with(".png") => pngs.push(child),
                FileType::Symlink => return Err(format!("content link refused: {child}").into()),
                _ => {}
            }
        }
    }
    arcs.sort();
    pngs.sort();
    Ok((arcs, pngs, licenses))
}

/// Read one file below `root` through descriptor-relative opens that never
/// follow a link. The file must be regular with one link and must not change
/// while it is read. `None` when it holds more than `maximum` bytes.
fn read_no_follow(
    root: &rustix::fd::OwnedFd,
    relative: &str,
    maximum: usize,
) -> Result<Option<Vec<u8>>> {
    use std::io::Read as _;
    use std::os::unix::fs::MetadataExt as _;
    adapter::safe_path(relative)?;
    let (parent, last) = relative
        .rsplit_once('/')
        .ok_or("content file outside arch")?;
    let directory = open_below(root, parent)?;
    let mut file = std::fs::File::from(
        rustix::fs::openat(&directory, last, NO_FOLLOW, rustix::fs::Mode::empty())
            .map_err(|e| format!("content file {relative}: {e}"))?,
    );
    let before = file.metadata()?;
    if !before.is_file() || before.nlink() != 1 {
        return Err(format!("content file must be a regular single-link file: {relative}").into());
    }
    if before.len() > maximum as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    if bytes.len() as u64 != before.len()
        || after.len() != before.len()
        || after.mtime() != before.mtime()
        || after.mtime_nsec() != before.mtime_nsec()
    {
        return Err(format!("content file changed while read: {relative}").into());
    }
    Ok(Some(bytes))
}
