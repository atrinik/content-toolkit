// Copyright 2026 The Atrinik Project
// SPDX-License-Identifier: MIT

//! Lossless, bounded Classic map import and coordinate-only export.
//!
//! Original Classic records remain authoritative. The schematic World is a
//! deliberately limited projection; it never executes or follows source data.
#![forbid(unsafe_code)]

use atrinik_source::{Document, Limits, RecordKind, SourceId};
use atrinik_transaction::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};
use tilewright_source::{Overlay, SourceRoot, World};

pub mod art;
pub mod png;
#[cfg(target_os = "linux")]
pub mod storage;

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 65_536;
const MAX_DEPTH: usize = 16;
const MAX_ARCHETYPES: usize = 256;
const MAX_DIMENSION: i64 = 128;
const PROFILE: &str = "atrinik.classic.schematic";

#[derive(Debug)]
pub struct AdapterError(pub String);
impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for AdapterError {}
type Result<T> = std::result::Result<T, AdapterError>;
fn error(message: impl Into<String>) -> AdapterError {
    AdapterError(message.into())
}
fn convert(e: impl fmt::Display) -> AdapterError {
    error(e.to_string())
}

#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes).into())
}

/// Exact source identity for display and stale-source fencing; never executed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportIdentity {
    pub repository: String,
    pub commit: String,
    pub path: String,
    pub original_sha256: String,
    pub license: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldAddress {
    pub record: usize,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub uid: String,
    pub ordinal: usize,
    pub archetype: String,
    pub prototype: String,
    pub at: [i64; 2],
    pub x: Option<FieldAddress>,
    pub y: Option<FieldAddress>,
    pub movable: bool,
    /// The object's render layer, sub-layer and elevation in the layered
    /// preview; absent in the schematic one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<Placement>,
}

/// Where the layered preview draws one object. Read-only: export refuses any
/// change to it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub layer: String,
    pub sub_layer: i64,
    pub z: i64,
}

pub const ART_FORMAT: &str = "atrinik.classic-art/1";
/// The most faces one layered import converts.
pub const MAXIMUM_FACES: usize = 256;
/// The most ATX1 bytes one layered import writes: with the 32 MiB of
/// generated World and catalog files, a World root stays within the 64 MiB
/// the adapter's roots list, and within the editor's 64 MiB of resources.
pub const MAXIMUM_ART_BYTES: usize = 32 * 1024 * 1024;
/// Classic layers 0 to 7, by index, as World render layer names.
pub const LAYER_NAMES: [&str; 8] = [
    "sys", "floor", "mask", "item", "item2", "wall", "living", "effect",
];
/// The profile's render-layer order: the two ground layers first, as the
/// editor requires, then the system layer under every standing layer.
const RENDER_ORDER: [usize; 8] = [1, 2, 0, 3, 4, 5, 6, 7];
const GROUND_LAYERS: [usize; 2] = [1, 2];
const LAYERED_PROFILE: &str = "atrinik.classic.layered";

/// The authored art a layered import used, recorded in its manifest so that
/// export can regenerate the same World and catalog without the content
/// tree. It is data, never export authority: export still writes only
/// coordinate values at addresses regenerated from the original map.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtTable {
    pub format: String,
    /// Exactly the archetypes the map places.
    pub archetypes: BTreeMap<String, ArchetypeArt>,
    /// Exactly the faces the map shows that have an image.
    pub faces: BTreeMap<String, FaceArt>,
}

/// An archetype's own render values, before the map's per-object overrides.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchetypeArt {
    pub layer: i64,
    pub sub_layer: i64,
    pub z: i64,
    pub face: Option<String>,
    pub multipart: bool,
    /// The tiles a multipart head covers, `[w, h]` from the head; absent
    /// for single-tile archetypes, tails and shapes the preview cannot
    /// draw, which stay one tile wide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint: Option<[u16; 2]>,
}

/// One face image converted to ATX1.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceArt {
    /// The PNG's path relative to the content root.
    pub source: String,
    pub source_sha256: String,
    /// The ATX1 file's SHA-256.
    pub sha256: String,
    pub width: u32,
    pub height: u32,
    pub author: String,
    pub notice: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportManifest {
    pub format: String,
    pub identity: ImportIdentity,
    pub dimensions: [i64; 2],
    pub profile: String,
    pub profile_version: String,
    pub baseline: BTreeMap<String, String>,
    pub mappings: Vec<Mapping>,
    pub unsupported: Vec<String>,
    /// The art of a layered import; absent for the schematic preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art: Option<ArtTable>,
}

/// All generated bytes; callers publish only into new private task roots.
#[derive(Clone, Debug)]
pub struct ImportBundle {
    pub world_files: BTreeMap<String, Vec<u8>>,
    /// Catalog and schematic glyphs, generated here.
    pub supplemental_files: BTreeMap<String, Vec<u8>>,
    /// Face images of a layered import: preview path to the face it holds.
    /// The caller converts and writes them; their digests are in the art
    /// table.
    pub face_files: BTreeMap<String, String>,
    pub manifest: ImportManifest,
}
impl ImportBundle {
    pub fn manifest_bytes(&self) -> Result<Vec<u8>> {
        encode_bounded(&self.manifest, 4 * 1024 * 1024)
    }
    #[must_use]
    pub fn overlay(&self) -> Overlay {
        self.world_files
            .iter()
            .map(|(p, b)| {
                (
                    p.clone(),
                    Some(String::from_utf8(b.clone()).expect("generated JSON is UTF-8")),
                )
            })
            .collect()
    }
}

/// Parse with adapter-specific canonical parser bounds.
pub fn parse_original(bytes: &[u8]) -> Result<Document> {
    Document::parse(
        SourceId::new("classic:original").map_err(convert)?,
        Arc::<[u8]>::from(bytes),
        Limits {
            maximum_file_bytes: MAX_BYTES,
            maximum_records: MAX_RECORDS,
            maximum_nesting: MAX_DEPTH,
            maximum_edits: MAX_RECORDS,
            ..Limits::default()
        },
    )
    .map_err(convert)
}

#[derive(Default)]
struct Block {
    arch: String,
    fields: BTreeMap<String, Vec<(usize, String)>>,
    nested: bool,
}
struct ParsedMap {
    dimensions: [i64; 2],
    objects: Vec<Block>,
    features: BTreeSet<String>,
}

fn parse_map(source: &Document) -> Result<ParsedMap> {
    if source.source_bytes().len() > MAX_BYTES
        || source.records().len() > MAX_RECORDS
        || source.diagnostics().has_errors()
        || source.diagnostics().truncated()
    {
        return Err(error("source diagnostics or adapter bounds refuse import"));
    }
    let mut stack: Vec<Block> = Vec::new();
    let mut blocks = Vec::new();
    let mut features = BTreeSet::new();
    for (index, record) in source.records().iter().enumerate() {
        match record.kind {
            RecordKind::Field { key, value } => {
                let key =
                    std::str::from_utf8(source.bytes(key).map_err(convert)?).map_err(convert)?;
                let value =
                    std::str::from_utf8(source.bytes(value).map_err(convert)?).map_err(convert)?;
                if key == "arch" {
                    if stack.len() >= MAX_DEPTH {
                        return Err(error("Classic arch nesting exceeds 16"));
                    }
                    if value.is_empty()
                        || value.len() > 128
                        || !value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                    {
                        return Err(error("archetype name must be a bounded ASCII identity"));
                    }
                    if let Some(parent) = stack.last_mut() {
                        parent.nested = true;
                    }
                    stack.push(Block {
                        arch: value.to_owned(),
                        ..Block::default()
                    });
                } else {
                    let block = stack
                        .last_mut()
                        .ok_or_else(|| error("field outside Classic arch block"))?;
                    block
                        .fields
                        .entry(key.to_owned())
                        .or_default()
                        .push((index, value.to_owned()));
                    if !matches!(key, "x" | "y" | "width" | "height") {
                        features.insert(format!("preserved field: {key}"));
                    }
                }
            }
            RecordKind::ObjectEnd => {
                let block = stack.pop().ok_or_else(|| error("unmatched Classic end"))?;
                if stack.is_empty() {
                    blocks.push(block);
                } else {
                    features.insert(
                        "nested inventory retained in original; not rendered or editable"
                            .to_owned(),
                    );
                }
            }
            RecordKind::RawBlockStart | RecordKind::RawBlock | RecordKind::RawBlockEnd => {
                if stack.is_empty() {
                    return Err(error("message outside Classic block"));
                }
                features.insert("messages retained verbatim; never executed".to_owned());
            }
            RecordKind::Blank | RecordKind::Comment => {}
            _ => return Err(error("unsupported or ambiguous Classic structural record")),
        }
    }
    if !stack.is_empty() {
        return Err(error("unclosed Classic arch block"));
    }
    if blocks.is_empty() || blocks[0].arch != "map" || blocks[0].nested {
        return Err(error("first block must be one unnested map header"));
    }
    let header = blocks.remove(0);
    let dimensions = [
        required_integer(&header, "width")?,
        required_integer(&header, "height")?,
    ];
    if dimensions.iter().any(|d| !(1..=MAX_DIMENSION).contains(d)) {
        return Err(error("map dimensions must be 1..128"));
    }
    if blocks.iter().any(|b| b.arch == "map") {
        return Err(error("repeated map header"));
    }
    features.insert("exits, scripts, music and all external references are retained but never followed or executed".to_owned());
    if features.len() > 256 {
        return Err(error("diagnostic feature bound exceeded"));
    }
    Ok(ParsedMap {
        dimensions,
        objects: blocks,
        features,
    })
}
fn integer(value: &str) -> Result<i64> {
    let trimmed = value.trim_matches([' ', '\t']);
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_digit() || i == 0 && b == b'-')
    {
        return Err(error("coordinate/dimension must be a decimal integer"));
    }
    trimmed.parse().map_err(convert)
}
fn required_integer(block: &Block, key: &str) -> Result<i64> {
    match block.fields.get(key).map(Vec::as_slice) {
        Some([(_, v)]) => integer(v),
        _ => Err(error(format!("missing or repeated {key}"))),
    }
}
fn coordinate(block: &Block, key: &str) -> Result<(i64, Option<usize>, bool)> {
    match block.fields.get(key).map(Vec::as_slice) {
        None => Ok((0, None, false)),
        Some([(r, v)]) => Ok((integer(v)?, Some(*r), true)),
        // Repeated values have no unambiguous movement authority. Identical
        // values can be projected; conflicting values refuse the whole import.
        Some(values) => {
            let first = integer(&values[0].1)?;
            if values.iter().any(|(_, v)| integer(v).ok() != Some(first)) {
                return Err(error("conflicting repeated coordinate"));
            }
            Ok((first, None, false))
        }
    }
}
fn address(source: &Document, record: Option<usize>) -> Option<FieldAddress> {
    record.and_then(|record| match source.records()[record].kind {
        RecordKind::Field { value, .. } => Some(FieldAddress {
            record,
            start: value.start,
            end: value.end,
        }),
        _ => None,
    })
}
fn validate_identity(identity: &ImportIdentity, source: &Document) -> Result<()> {
    if identity.repository != "atrinik/content" && identity.repository != "authored/fixture" {
        return Err(error("unsupported source repository"));
    }
    if identity.commit.len() != 40
        || !identity
            .commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(error("source commit must be full lowercase SHA"));
    }
    safe_path(&identity.path)?;
    if identity.original_sha256 != source.revision().to_string() {
        return Err(error("original SHA-256 precondition failed"));
    }
    if identity.license.is_empty() || identity.license.len() > 256 {
        return Err(error("source license required and bounded"));
    }
    Ok(())
}
pub fn safe_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.len() > 512
        || path.split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || part.len() > 128
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
    {
        return Err(error(
            "path must be portable relative components without traversal",
        ));
    }
    Ok(())
}
fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    encode_bounded(value, MAX_BYTES)
}

fn encode_bounded(value: &impl Serialize, maximum: usize) -> Result<Vec<u8>> {
    use std::io::Write as _;
    struct Bounded {
        bytes: Vec<u8>,
        maximum: usize,
    }
    impl std::io::Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let length = self
                .bytes
                .len()
                .checked_add(bytes.len())
                .filter(|length| *length <= self.maximum)
                .ok_or_else(|| std::io::Error::other("generated JSON byte limit exceeded"))?;
            if length > self.bytes.capacity() {
                let capacity = self
                    .bytes
                    .capacity()
                    .saturating_mul(2)
                    .max(length)
                    .min(self.maximum);
                self.bytes
                    .try_reserve_exact(capacity - self.bytes.len())
                    .map_err(std::io::Error::other)?;
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded {
        bytes: Vec::new(),
        maximum,
    };
    serde_json::to_writer_pretty(&mut output, value).map_err(convert)?;
    output.write_all(b"\n").map_err(convert)?;
    Ok(output.bytes)
}

fn insert(
    files: &mut BTreeMap<String, Vec<u8>>,
    path: impl Into<String>,
    value: Value,
) -> Result<()> {
    files.insert(path.into(), encode(&value)?);
    Ok(())
}

/// A block's single value of `key`: absent, or one value (identical repeats
/// project as one). Conflicting repeats refuse the import.
fn single<'a>(block: &'a Block, key: &str) -> Result<Option<&'a str>> {
    match block.fields.get(key).map(Vec::as_slice) {
        None => Ok(None),
        Some([(_, first), rest @ ..]) if rest.iter().all(|(_, v)| v == first) => {
            Ok(Some(first.trim_matches([' ', '\t'])))
        }
        Some(_) => Err(error(format!("conflicting repeated {key}"))),
    }
}

/// What a layered import needs from the content: each object's archetype
/// and the face it names itself, if any, in source order.
pub fn map_requirements(source: &Document) -> Result<Vec<(String, Option<String>)>> {
    let parsed = parse_map(source)?;
    parsed
        .objects
        .iter()
        .map(|block| {
            Ok((
                block.arch.clone(),
                single(block, "face")?.map(str::to_owned),
            ))
        })
        .collect()
}

// Hex encoding is injective, portable and stable, without lossy sanitizing.
fn hex_text(text: &str) -> String {
    text.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
fn bounded_text(text: &str, maximum: usize) -> bool {
    !text.is_empty() && text.len() <= maximum && !text.chars().any(char::is_control)
}
fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_art(table: &ArtTable, archetypes: &BTreeSet<String>) -> Result<()> {
    if table.format != ART_FORMAT {
        return Err(error("unsupported art table format"));
    }
    if table.archetypes.keys().ne(archetypes.iter()) {
        return Err(error("art table archetypes differ from the map's"));
    }
    for (name, a) in &table.archetypes {
        if !(0..=7).contains(&a.layer)
            || i16::try_from(a.sub_layer).is_err()
            || i32::try_from(a.z).is_err()
            || a.face.as_deref().is_some_and(|f| !bounded_text(f, 128))
            || a.footprint.is_some_and(|f| {
                f.iter()
                    .any(|side| !(1..=art::MAXIMUM_FOOTPRINT).contains(side))
                    || !a.multipart
            })
        {
            return Err(error(format!("archetype {name} art record out of range")));
        }
    }
    if table.faces.len() > MAXIMUM_FACES {
        return Err(error("face count exceeds 256"));
    }
    let mut art_bytes = 0u64;
    for (face, f) in &table.faces {
        safe_path(&f.source)?;
        if !bounded_text(face, 128)
            || !is_digest(&f.source_sha256)
            || !is_digest(&f.sha256)
            || !(1..=png::MAXIMUM_SIDE).contains(&f.width)
            || !(1..=png::MAXIMUM_SIDE).contains(&f.height)
            || u64::from(f.width) * u64::from(f.height) > png::MAXIMUM_PIXELS
            || !bounded_text(&f.author, art::MAXIMUM_CREDIT_BYTES)
            || !bounded_text(&f.notice, art::MAXIMUM_CREDIT_BYTES)
        {
            return Err(error(format!("face {face} art record invalid")));
        }
        art_bytes += u64::from(f.width) * u64::from(f.height) * 4 + 12;
    }
    if art_bytes > MAXIMUM_ART_BYTES as u64 {
        return Err(error("converted faces exceed 32 MiB"));
    }
    Ok(())
}

/// Import a map. Without `art` the preview is schematic: one MIT glyph per
/// archetype on one render layer. With it the preview is layered: Classic
/// render layers, each object's layer, sub-layer and z, and the content's
/// face images (first frame, default facing).
pub fn import_map(
    source: &Document,
    identity: ImportIdentity,
    art: Option<ArtTable>,
) -> Result<ImportBundle> {
    validate_identity(&identity, source)?;
    let parsed = parse_map(source)?;
    let arches: BTreeSet<_> = parsed.objects.iter().map(|b| b.arch.clone()).collect();
    if arches.len() > MAX_ARCHETYPES {
        return Err(error("archetype/resource count exceeds 256"));
    }
    if let Some(table) = &art {
        validate_art(table, &arches)?;
    }
    let mut unsupported = parsed.features;
    // Each object's face and placement (layered only).
    let mut looks: Vec<(Option<String>, Option<Placement>)> = Vec::new();
    for block in &parsed.objects {
        let Some(table) = &art else {
            looks.push((None, None));
            continue;
        };
        let own = &table.archetypes[&block.arch];
        let value = |key: &str, default: i64| -> Result<i64> {
            single(block, key)?.map_or(Ok(default), |v| {
                integer(v).map_err(|_| error(format!("{key} must be a decimal integer")))
            })
        };
        let layer = value("layer", own.layer)?;
        let sub_layer = value("sub_layer", own.sub_layer)?;
        let z = value("z", own.z)?;
        if !(0..=7).contains(&layer) {
            return Err(error("Classic layer outside 0..7"));
        }
        if i16::try_from(sub_layer).is_err() || i32::try_from(z).is_err() {
            return Err(error("sub_layer or z out of range"));
        }
        let face = single(block, "face")?
            .map(str::to_owned)
            .or_else(|| own.face.clone());
        looks.push((
            face,
            Some(Placement {
                layer: LAYER_NAMES[layer as usize].to_owned(),
                sub_layer,
                z,
            }),
        ));
    }
    // One prototype per archetype, and in the layered preview one more per
    // other face its objects name: `arch_<hex>` and `arch_<hex>.<n>`.
    let mut protos: BTreeMap<(String, Option<String>), String> = BTreeMap::new();
    for (block, (face, _)) in parsed.objects.iter().zip(&looks) {
        protos.insert((block.arch.clone(), face.clone()), String::new());
    }
    let mut variant = BTreeMap::<&str, usize>::new();
    for ((arch, face), proto) in &mut protos {
        let default = art.as_ref().and_then(|t| t.archetypes[arch].face.clone());
        *proto = if art.is_none() || *face == default {
            format!("arch_{}", hex_text(arch))
        } else {
            let n = variant.entry(arch.as_str()).or_default();
            *n += 1;
            format!("arch_{}.{n}", hex_text(arch))
        };
        if !tilewright_source::is_identifier(proto) {
            return Err(error("mapped archetype exceeds World identifier limit"));
        }
    }
    if protos.len() > MAX_ARCHETYPES {
        return Err(error("prototype count exceeds 256"));
    }
    let mut mappings = Vec::new();
    for (ordinal, (block, (face, render))) in parsed.objects.iter().zip(&looks).enumerate() {
        let (x, xr, xe) = coordinate(block, "x")?;
        let (y, yr, ye) = coordinate(block, "y")?;
        if x < 0 || y < 0 || x >= parsed.dimensions[0] || y >= parsed.dimensions[1] {
            return Err(error("object coordinates outside original map bounds"));
        }
        if !xe || !ye {
            unsupported.insert("omitted or repeated coordinates: projected default/identical value, movement disabled".to_owned());
        }
        mappings.push(Mapping {
            uid: format!("classic_{ordinal}"),
            ordinal,
            archetype: block.arch.clone(),
            prototype: protos[&(block.arch.clone(), face.clone())].clone(),
            at: [x, y],
            x: address(source, xr),
            y: address(source, yr),
            movable: xe && ye,
            render: render.clone(),
        });
    }
    let world_files = project(&mappings, parsed.dimensions, art.as_ref())?;
    let mut supplemental_files = BTreeMap::new();
    let mut face_files = BTreeMap::new();
    let mut resources = Vec::new();
    let mut prototypes = Vec::new();
    let mut face_resources = BTreeMap::new();
    if let Some(table) = &art {
        let used: BTreeSet<_> = looks.iter().filter_map(|(f, _)| f.as_deref()).collect();
        if table.faces.keys().any(|f| !used.contains(f.as_str())) {
            return Err(error("art table names a face the map does not show"));
        }
        for (index, (face, f)) in table.faces.iter().enumerate() {
            let resource = format!("face_{index}");
            let path = format!("preview-assets/{resource}.atx1");
            resources.push(json!({"id":resource,"path":path,"sha256":f.sha256,"width":f.width,"height":f.height,"license":"project","author":f.author,"notice":f.notice}));
            face_files.insert(path, face.clone());
            face_resources.insert(face.clone(), resource);
        }
    }
    let (mut glyphs, mut standing_floors) = (0usize, 0usize);
    let (mut multipart, mut footprinted) = (BTreeSet::new(), BTreeSet::new());
    for ((arch, face), proto) in &protos {
        let resource = match face.as_ref().and_then(|f| face_resources.get(f)) {
            Some(resource) => resource.clone(),
            None => {
                let resource = format!("symbol_{glyphs}");
                let path = format!("preview-assets/{resource}.atx1");
                let bytes = schematic_asset(glyphs);
                resources.push(json!({"id":resource,"path":path,"sha256":digest(&bytes),"width":48,"height":32,"license":"MIT","author":"The Atrinik Project","notice":"Newly authored geometric schematic glyph; no Classic art reused"}));
                supplemental_files.insert(path, bytes);
                glyphs += 1;
                resource
            }
        };
        // Ground art lies on the tile and may not be raised; a ground-layer
        // prototype with any raised object is drawn standing instead, which
        // puts the same art at the same place, lifted by z.
        // A multi-tile footprint is drawn as standing art: isometric ground
        // covers exactly one tile.
        let footprint = art
            .as_ref()
            .and_then(|t| t.archetypes[arch].footprint)
            .filter(|f| *f != [1, 1]);
        let mut ground = art.is_some() && footprint.is_none();
        let mut has_ground = false;
        for render in mappings
            .iter()
            .filter(|m| &m.prototype == proto)
            .filter_map(|m| m.render.as_ref())
        {
            let on_ground = GROUND_LAYERS
                .iter()
                .any(|&l| LAYER_NAMES[l] == render.layer);
            has_ground |= on_ground;
            if !on_ground || render.z != 0 {
                ground = false;
            }
        }
        if has_ground && !ground {
            standing_floors += 1;
        }
        if footprint.is_some() {
            footprinted.insert(arch.clone());
        } else if art.as_ref().is_some_and(|t| t.archetypes[arch].multipart) {
            multipart.insert(arch.clone());
        }
        let anchor = if ground { "ground" } else { "standing" };
        let mut entry = json!({"proto":proto,"resource":resource,"anchor":anchor});
        if let Some(footprint) = footprint {
            entry["footprint"] = json!(footprint);
        }
        prototypes.push(entry);
    }
    let editing = json!({"movable_uids":mappings.iter().filter(|m|m.movable).map(|m|m.uid.clone()).collect::<Vec<_>>(),"terrain":[],"fields":[],"area":"plane"});
    let view = json!({"plane":"main","layer":0,"bounds":view_bounds(parsed.dimensions)});
    let profile = if art.is_some() {
        LAYERED_PROFILE
    } else {
        PROFILE
    };
    if art.is_some() {
        for field in ["layer", "sub_layer", "z", "face"] {
            unsupported.remove(&format!("preserved field: {field}"));
        }
        unsupported.insert("layered preview: Classic layer, sub_layer, z and face are drawn and read-only; only the first frame and default facing are shown, with no animation, direction, align/zoom offsets, lighting or double drawing".to_owned());
        if !footprinted.is_empty() {
            unsupported.insert(format!(
                "multipart objects drawn across their footprint, from their head tile: {} archetypes",
                footprinted.len()
            ));
        }
        if !multipart.is_empty() {
            unsupported.insert(format!(
                "multipart objects drawn at their head tile only, one tile wide: {} archetypes",
                multipart.len()
            ));
        }
        if glyphs > 0 {
            unsupported.insert(format!(
                "faces without one matching image drawn as schematic glyphs: {glyphs} prototypes"
            ));
        }
        if standing_floors > 0 {
            unsupported.insert(format!(
                "ground-layer prototypes drawn as standing art: {standing_floors}"
            ));
        }
        insert(
            &mut supplemental_files,
            "preview.jsonc",
            json!({
                "format":"tilewright.editor-preview/2","profile":{"id":profile,"version":"1"},
                "view":view,"presentation":"authored","resources":resources,"prototypes":prototypes,"editing":editing
            }),
        )?;
    } else {
        unsupported.insert("schematic only: no inherited archetype/gameplay semantics, original art, animation, align/zoom, lighting, occlusion or multipart parity".to_owned());
        insert(
            &mut supplemental_files,
            "preview.jsonc",
            json!({
                "format":"tilewright.editor-preview/1","profile":{"id":profile,"version":"1"},
                "view":view,"presentation":"schematic","resources":resources,"prototypes":prototypes,"editing":editing
            }),
        )?;
    }
    if unsupported.len() > 256 {
        return Err(error("diagnostic feature bound exceeded"));
    }
    let manifest = ImportManifest {
        format: "atrinik.classic-import/1".to_owned(),
        identity,
        dimensions: parsed.dimensions,
        profile: profile.to_owned(),
        profile_version: "1".to_owned(),
        baseline: world_files
            .iter()
            .map(|(p, b)| (p.clone(), digest(b)))
            .collect(),
        mappings,
        unsupported: unsupported.into_iter().collect(),
        art,
    };
    encode_bounded(&manifest, 4 * 1024 * 1024)?;
    let mut total = 0usize;
    for bytes in world_files.values().chain(supplemental_files.values()) {
        if bytes.len() > MAX_BYTES {
            return Err(error("generated file exceeds 8 MiB"));
        }
        total = total
            .checked_add(bytes.len())
            .ok_or_else(|| error("generated byte overflow"))?;
    }
    if total > 32 * 1024 * 1024 {
        return Err(error("generated workspace exceeds 32 MiB"));
    }
    Ok(ImportBundle {
        world_files,
        supplemental_files,
        face_files,
        manifest,
    })
}

/// The editor draws, picks and edits one view window of at most 4,096 tiles
/// and tiles the plane with windows of that size. A map that fits is one
/// window; a larger one starts at the top-left window of at most 64 columns
/// and as many rows as fit, and `editing.area: "plane"` lets every window of
/// the plane edit, so the whole map is reachable by panning.
fn view_bounds(dimensions: [i64; 2]) -> [i64; 4] {
    const MAXIMUM_VIEW_TILES: i64 = 4096;
    let [width, height] = dimensions;
    if width * height <= MAXIMUM_VIEW_TILES {
        return [0, 0, width, height];
    }
    let columns = width.min(64);
    [0, 0, columns, height.min(MAXIMUM_VIEW_TILES / columns)]
}

fn project(
    mappings: &[Mapping],
    dimensions: [i64; 2],
    art: Option<&ArtTable>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let (profile, render_layers, ground_layers, title) = match art {
        None => (
            PROFILE,
            vec!["schematic"],
            vec![],
            "Classic schematic preview",
        ),
        Some(_) => (
            LAYERED_PROFILE,
            RENDER_ORDER.iter().map(|&l| LAYER_NAMES[l]).collect(),
            GROUND_LAYERS.iter().map(|&l| LAYER_NAMES[l]).collect(),
            "Classic layered preview",
        ),
    };
    insert(
        &mut files,
        "world.jsonc",
        json!({"format":"tilewright.world/1","profile":"profile/profile.jsonc","planes":["main"]}),
    )?;
    insert(
        &mut files,
        "profile/profile.jsonc",
        json!({"format":"tilewright.profile/1","id":profile,"version":"1","projection":{"kind":"isometric","tile_width":48,"tile_height":24},"render_layers":render_layers,"ground_layers":ground_layers,"definition_types":{"proto":{"schema":"schema/proto.jsonc"}},"object_fields":"schema/empty.jsonc","zone_properties":"schema/empty.jsonc"}),
    )?;
    insert(
        &mut files,
        "profile/schema/proto.jsonc",
        json!({"format":"tilewright.schema/1","fields":{"layer":{"type":"string","required":true,"values":render_layers}}}),
    )?;
    insert(
        &mut files,
        "profile/schema/empty.jsonc",
        json!({"format":"tilewright.schema/1","fields":{}}),
    )?;
    insert(
        &mut files,
        "planes/main/plane.jsonc",
        json!({"format":"tilewright.plane/1","id":"main","title":title,"kind":"shared","chunk_size":32}),
    )?;
    let layer_of = |m: &Mapping| -> Result<&str> {
        match (art, &m.render) {
            (None, None) => Ok("schematic"),
            (Some(table), Some(_)) => table
                .archetypes
                .get(&m.archetype)
                .map(|a| LAYER_NAMES[usize::try_from(a.layer).unwrap_or(0).min(7)])
                .ok_or_else(|| error("mapping archetype missing from art table")),
            _ => Err(error("mapping placement does not match the preview kind")),
        }
    };
    for m in mappings {
        insert(
            &mut files,
            format!("defs/proto/{}.jsonc", m.prototype),
            json!({"format":"tilewright.def/1","type":"proto","id":m.prototype,"fields":{"layer":layer_of(m)?}}),
        )?;
    }
    // Precreate the bounded footprint so moving into an empty chunk does not
    // change the source inventory or acquire authority for a new file.
    for cy in 0..=(dimensions[1] - 1) / 32 {
        for cx in 0..=(dimensions[0] - 1) / 32 {
            let mut objects = Vec::new();
            for m in mappings
                .iter()
                .filter(|m| m.at[0] / 32 == cx && m.at[1] / 32 == cy)
            {
                let mut object = json!({"uid":m.uid,"at":[m.at[0]%32,m.at[1]%32],"proto":m.prototype,"layer":"schematic"});
                if let Some(render) = &m.render {
                    object["layer"] = json!(render.layer);
                    if render.sub_layer != 0 {
                        object["sub_layer"] = json!(render.sub_layer);
                    }
                    if render.z != 0 {
                        object["z"] = json!(render.z);
                    }
                }
                objects.push(object);
            }
            insert(
                &mut files,
                format!("planes/main/layers/0/{cx}_{cy}.jsonc"),
                json!({"format":"tilewright.chunk/1","plane":"main","layer":0,"chunk":[cx,cy],"objects":objects}),
            )?;
        }
    }
    Ok(files)
}

// Original geometric pixels, deterministic and independent of Classic art.
fn schematic_asset(index: usize) -> Vec<u8> {
    let mut bytes = b"ATX1".to_vec();
    bytes.extend(48u32.to_le_bytes());
    bytes.extend(32u32.to_le_bytes());
    let color = [
        80 + (index * 41 % 160) as u8,
        80 + (index * 67 % 160) as u8,
        80 + (index * 97 % 160) as u8,
    ];
    for y in 0i32..32 {
        for x in 0i32..48 {
            let diamond = (x - 24).abs() + 2 * (y - 20).abs() <= 22;
            let glyph = (x - 24).abs() <= 3 && (4..=20).contains(&y);
            bytes.extend(if glyph {
                [245, 245, 245, 255]
            } else if diamond {
                [color[0], color[1], color[2], 255]
            } else {
                [0, 0, 0, 0]
            });
        }
    }
    bytes
}

/// Explicit conservative load limits for this adapter's small World trees.
#[must_use]
pub fn world_options() -> tilewright_source::LoadOptions {
    tilewright_source::LoadOptions {
        limits: tilewright_jsonc::Limits {
            max_input_bytes: MAX_BYTES,
            max_values: 500_000,
            ..tilewright_jsonc::Limits::default()
        },
        maximum_files: 1024,
        maximum_entries: 4096,
        maximum_total_bytes: 32 * 1024 * 1024,
        maximum_diagnostics: 256,
    }
}
fn load_projection(root: &SourceRoot, files: &BTreeMap<String, Vec<u8>>) -> Result<World> {
    let overlay = files
        .iter()
        .map(|(p, b)| {
            Ok((
                p.clone(),
                Some(std::str::from_utf8(b).map_err(convert)?.to_owned()),
            ))
        })
        .collect::<Result<Overlay>>()?;
    tilewright_source::load_edited_in(root, &world_options(), &overlay)
        .map_err(|d| error(format!("World validation failed: {d:?}")))
}

/// Regenerated authority: construction verifies exact manifest and baseline.
/// The caller supplies the original digest independently of untrusted state.
pub struct VerifiedBaseline {
    bundle: ImportBundle,
    world: World,
}
impl VerifiedBaseline {
    pub fn verify(
        source: &Document,
        expected_original: &str,
        manifest_bytes: &[u8],
        baseline_files: &BTreeMap<String, Vec<u8>>,
        baseline_root: &SourceRoot,
    ) -> Result<Self> {
        if expected_original != source.revision().to_string()
            || manifest_bytes.len() > 4 * 1024 * 1024
        {
            return Err(error("stale original or oversized manifest"));
        }
        // The strict canonical JSONC parser rejects duplicate keys before serde.
        let text = std::str::from_utf8(manifest_bytes).map_err(convert)?;
        tilewright_jsonc::Document::parse(
            text,
            &tilewright_jsonc::Limits {
                max_input_bytes: 4 * 1024 * 1024,
                ..tilewright_jsonc::Limits::default()
            },
        )
        .map_err(convert)?;
        let manifest: ImportManifest = serde_json::from_slice(manifest_bytes).map_err(convert)?;
        let bundle = import_map(source, manifest.identity.clone(), manifest.art.clone())?;
        if bundle.manifest != manifest || &bundle.world_files != baseline_files {
            return Err(error(
                "manifest/mappings/baseline differs from regenerated original authority",
            ));
        }
        let world = load_projection(baseline_root, &bundle.world_files)?;
        Ok(Self { bundle, world })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Replacement {
    pub uid: String,
    pub field: String,
    pub address: FieldAddress,
    pub before: String,
    pub after: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct ExportPreview {
    pub original_sha256: String,
    pub world_sha256: String,
    pub output_sha256: String,
    pub replacements: Vec<Replacement>,
    pub unsupported: Vec<String>,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

/// Compare the WHOLE validated World, permitting only eligible coordinates.
/// `current_documents` must contain the entire authoritative source inventory;
/// callers obtain it with bounded rooted enumeration (not manifest paths).
pub fn preview_export(
    source: &Document,
    baseline: &VerifiedBaseline,
    current: &World,
    expected_world: [u8; 32],
    current_documents: &BTreeMap<String, Vec<u8>>,
) -> Result<ExportPreview> {
    if current.source_digest() != expected_world {
        return Err(error("stale current World revision"));
    }
    if source.revision().to_string() != baseline.bundle.manifest.identity.original_sha256 {
        return Err(error("stale original revision"));
    }
    let mut mappings = baseline.bundle.manifest.mappings.clone();
    if current.object_uids().len() != mappings.len() {
        return Err(error("unsupported added/deleted/inventory UID"));
    }
    let dimensions = baseline.bundle.manifest.dimensions;
    for m in &mut mappings {
        let object = current
            .object(&m.uid)
            .ok_or_else(|| error("missing original UID"))?;
        let location = current
            .object_location(&m.uid)
            .ok_or_else(|| error("missing UID location"))?;
        if location.plane != "main" || location.chunk.0 != 0 || location.path.len() != 1 {
            return Err(error("unsupported plane/layer/inventory move"));
        }
        let at = object
            .at
            .ok_or_else(|| error("missing placed-object coordinate"))?;
        let x = location
            .chunk
            .1
            .checked_mul(32)
            .and_then(|v| v.checked_add(i64::from(at[0])))
            .ok_or_else(|| error("coordinate overflow"))?;
        let y = location
            .chunk
            .2
            .checked_mul(32)
            .and_then(|v| v.checked_add(i64::from(at[1])))
            .ok_or_else(|| error("coordinate overflow"))?;
        if x < 0 || y < 0 || x >= dimensions[0] || y >= dimensions[1] {
            return Err(error("move outside original bounds"));
        }
        if [x, y] != m.at && !m.movable {
            return Err(error(
                "source coordinates omitted/repeated; move unsupported",
            ));
        }
        m.at = [x, y];
    }
    let art = baseline.bundle.manifest.art.as_ref();
    let expected_files = project(&mappings, dimensions, art)?;
    // Full canonical DOCUMENT comparison catches metadata/custom/schema and
    // structural changes even when a typed projection omits a source member.
    if expected_files.keys().ne(current_documents.keys()) {
        return Err(error("authoritative World source inventory changed"));
    }
    for (path, expected) in &expected_files {
        if canonical(expected)? != canonical(&current_documents[path])? {
            return Err(error(format!("unsupported World change in {path}")));
        }
    }
    // Additionally compare every typed part against baseline with positions
    // normalized back, including all fields/inventory/terrain/order.
    if current.profile() != baseline.world.profile()
        || current.definitions() != baseline.world.definitions()
    {
        return Err(error("unsupported profile/definition change"));
    }
    let mut planes = current.planes().clone();
    let plane = planes
        .get_mut("main")
        .ok_or_else(|| error("missing main plane"))?;
    let mut objects = BTreeMap::new();
    for chunk in plane.chunks.values_mut() {
        for object in chunk.objects.drain(..) {
            let uid = object.uid.clone().ok_or_else(|| error("UID-less object"))?;
            if objects.insert(uid, object).is_some() {
                return Err(error("duplicate UID"));
            }
        }
    }
    for m in &baseline.bundle.manifest.mappings {
        let mut object = objects
            .remove(&m.uid)
            .ok_or_else(|| error("missing object"))?;
        object.at = Some([
            u16::try_from(m.at[0] % 32).map_err(convert)?,
            u16::try_from(m.at[1] % 32).map_err(convert)?,
        ]);
        plane
            .chunks
            .get_mut(&(0, m.at[0] / 32, m.at[1] / 32))
            .ok_or_else(|| error("missing original chunk"))?
            .objects
            .push(object);
    }
    if !objects.is_empty() || &planes != baseline.world.planes() {
        return Err(error("unsupported full World semantic change"));
    }
    let mut transaction = Transaction::new(Arc::new(source.clone()));
    let mut replacements = Vec::new();
    for (original, moved) in baseline.bundle.manifest.mappings.iter().zip(&mappings) {
        for (axis, name, address) in [(0, "x", &original.x), (1, "y", &original.y)] {
            if original.at[axis] == moved.at[axis] {
                continue;
            }
            let address = address
                .as_ref()
                .ok_or_else(|| error("missing coordinate authority"))?;
            let before = std::str::from_utf8(&source.source_bytes()[address.start..address.end])
                .map_err(convert)?;
            let after = moved.at[axis].to_string();
            transaction
                .replace_value(address.record, after.as_bytes())
                .map_err(convert)?;
            replacements.push(Replacement {
                uid: original.uid.clone(),
                field: name.to_owned(),
                address: address.clone(),
                before: before.to_owned(),
                after,
            });
        }
    }
    replacements.sort_by_key(|r| r.address.start);
    let output = transaction.preview().map_err(convert)?;
    // Reimport the output, checking the same ordinal/semantic mapping policy.
    let mut identity = baseline.bundle.manifest.identity.clone();
    identity.original_sha256 = output.revision().to_string();
    let reimport = import_map(&output, identity, art.cloned())?;
    if reimport.world_files != expected_files {
        return Err(error(
            "export reimport differs from intended World projection",
        ));
    }
    verify_untouched(source.source_bytes(), output.source_bytes(), &replacements)?;
    Ok(ExportPreview {
        original_sha256: source.revision().to_string(),
        world_sha256: hex(&expected_world),
        output_sha256: output.revision().to_string(),
        replacements,
        unsupported: baseline.bundle.manifest.unsupported.clone(),
        bytes: output.source_bytes().to_vec(),
    })
}
fn canonical(bytes: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(bytes).map_err(convert)?;
    let d = tilewright_jsonc::Document::parse(text, &world_options().limits).map_err(convert)?;
    Ok(d.canonical(d.root()))
}
fn verify_untouched(before: &[u8], after: &[u8], replacements: &[Replacement]) -> Result<()> {
    let (mut b, mut a) = (0usize, 0usize);
    for r in replacements {
        if r.address.start < b || r.address.end > before.len() {
            return Err(error("overlapping/outside export replacement"));
        }
        let n = r.address.start - b;
        if after.get(a..a + n) != Some(&before[b..r.address.start]) {
            return Err(error("untouched export bytes changed"));
        }
        a += n;
        if after.get(a..a + r.after.len()) != Some(r.after.as_bytes()) {
            return Err(error("replacement verification failed"));
        }
        a += r.after.len();
        b = r.address.end;
    }
    if after.get(a..) != Some(&before[b..]) {
        return Err(error("untouched export suffix changed"));
    }
    Ok(())
}
#[must_use]
pub fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn parse_digest(text: &str) -> Result<[u8; 32]> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(error("expected full lowercase SHA-256"));
    }
    let mut result = [0u8; 32];
    for (i, b) in result.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(convert)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
