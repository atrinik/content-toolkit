// Copyright 2026 The Atrinik Project
// SPDX-License-Identifier: MIT

//! Classic art for the layered preview: which face and render values each
//! archetype a map uses has, resolved through the content catalog, and who
//! is credited for each face image.
//!
//! Everything here reads authored content as data. Archetype definitions come
//! from `atrinik-catalog` (the same loader rules as the corpus catalog), and
//! faces are the content's PNG files, identified by file stem. Credits come
//! from the directory-local `LICENSE` records of `atrinik/content`: a line
//! ending in `:` names a credit, and the indented lines under it name the
//! files or directories (relative to that `LICENSE`) it covers.

use crate::{ArchetypeArt, Result, error};
use atrinik_catalog::{
    Catalog, CatalogDocument, CatalogId, CatalogLimits, Definition, Domain, EvidenceReferences,
    FieldRule, LineDocumentLoader, ReferenceKind, Resolution,
};
use atrinik_diagnostics::{Location, Span, SuppressionPolicy};
use atrinik_source::{Document, Limits, RecordKind, SourceId};
use std::{collections::BTreeMap, sync::Arc};

const NAMESPACE: &str = "classic";
/// The longest author or notice the preview catalog accepts.
pub const MAXIMUM_CREDIT_BYTES: usize = 1024;

/// One authored archetype document, by its path relative to the content root.
pub struct ArchetypeSource {
    pub path: String,
    pub document: Document,
}

/// The catalog of the content's archetypes and faces.
pub struct ContentCatalog {
    catalog: Catalog,
    documents: BTreeMap<String, usize>,
    sources: Vec<ArchetypeSource>,
}

impl ContentCatalog {
    /// Build the catalog from every archetype document and every face image
    /// path (relative to the content root, ending in `.png`).
    pub fn build(sources: Vec<ArchetypeSource>, face_paths: &[String]) -> Result<Self> {
        let loader = LineDocumentLoader::new(
            Domain::Archetype,
            NAMESPACE,
            1,
            [
                (b"arch".to_vec(), FieldRule::EmbeddedObject),
                (
                    b"face".to_vec(),
                    FieldRule::Reference {
                        domain: Domain::Face,
                        kind: ReferenceKind::Face,
                        optional: true,
                    },
                ),
            ],
        )
        .map_err(|e| error(format!("archetype loader: {e}")))?;
        let mut documents = Vec::new();
        let mut index = BTreeMap::new();
        for (i, source) in sources.iter().enumerate() {
            documents.push(
                loader
                    .load_objects(&source.document, EvidenceReferences::default())
                    .map_err(|e| error(format!("archetypes in {}: {e}", source.path)))?,
            );
            index.insert(source.document.source_id().as_str().to_owned(), i);
        }
        // One catalog document per image, so a face resolves to the path of
        // exactly one image (two images with one name are ambiguous).
        for path in face_paths {
            let stem = path
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".png"))
                .ok_or_else(|| error("face path must name a .png file"))?;
            // An image whose name is no catalog identity is not a face any
            // archetype can name; leave it out rather than refuse the map.
            let source = format!("content:{path}");
            let (Ok(id), Ok(source_id)) = (
                CatalogId::new(Domain::Face, NAMESPACE, stem),
                SourceId::new(&source),
            ) else {
                continue;
            };
            let marker = Document::parse(
                source_id,
                Arc::<[u8]>::from(&b"face\n"[..]),
                Limits::default(),
            )
            .map_err(|e| error(e.to_string()))?;
            documents.push(CatalogDocument::new(
                marker.source_id().clone(),
                marker.revision(),
                1,
                vec![Definition::new(id, Location::new(source, Span::new(0, 0)))],
            ));
        }
        let catalog = Catalog::build(
            documents,
            CatalogLimits::default(),
            SuppressionPolicy::default(),
        )
        .map_err(|e| error(format!("content catalog: {e}")))?;
        Ok(Self {
            catalog,
            documents: index,
            sources,
        })
    }

    /// The render values of one archetype: its own `layer`, `sub_layer`, `z`
    /// and `face`, and whether it is part of a multipart object (a `More`
    /// record joins it to the next or previous part).
    pub fn archetype(&self, name: &str) -> Result<ArchetypeArt> {
        let id = CatalogId::new(Domain::Archetype, NAMESPACE, name)
            .map_err(|e| error(format!("archetype {name}: {e}")))?;
        let definition = match self.catalog.resolve(&id) {
            Resolution::Found(definition) => definition,
            Resolution::Missing => return Err(error(format!("unknown archetype {name}"))),
            Resolution::Ambiguous => return Err(error(format!("ambiguous archetype {name}"))),
        };
        if definition.inherits.is_some() {
            return Err(error(format!("archetype {name} inherits; not supported")));
        }
        let face = definition
            .references
            .iter()
            .find(|r| r.kind == ReferenceKind::Face)
            .map(|r| r.target.local().to_owned());
        let source = &self.sources[*self
            .documents
            .get(&definition.location.source)
            .ok_or_else(|| error(format!("archetype {name} has no source document")))?];
        let document = &source.document;
        let records = document.records();
        let start = records
            .iter()
            .position(|r| {
                matches!(r.kind, RecordKind::ObjectStart { name: span } if span == definition.location.span)
            })
            .ok_or_else(|| error(format!("archetype {name} start not found")))?;
        let (fields, end) = object_fields(document, start, &["layer", "sub_layer", "z"])
            .map_err(|e| error(format!("archetype {name}: {}", e.0)))?;
        let joined = |record: Option<&atrinik_source::Record>| {
            record.is_some_and(|r| {
                r.kind == RecordKind::Directive
                    && document.bytes(r.content).is_ok_and(|b| b == b"More")
            })
        };
        let significant = |r: &&atrinik_source::Record| {
            !matches!(r.kind, RecordKind::Blank | RecordKind::Comment)
        };
        let tail = joined(records[..start].iter().rev().find(significant));
        let multipart = tail || joined(records[end + 1..].iter().find(significant));
        // A head's footprint: the bounding box of its parts' x/y offsets,
        // when the head is at (0, 0) and every part is at or after it.
        let footprint = if multipart && !tail {
            part_footprint(document, start)
                .map_err(|e| error(format!("archetype {name} parts: {}", e.0)))?
        } else {
            None
        };
        let value = |key: &str| -> Result<i64> {
            match fields.get(key).map(Vec::as_slice) {
                None => Ok(0),
                Some([first, rest @ ..]) if rest.iter().all(|v| v == first) => {
                    crate::integer(first)
                        .map_err(|_| error(format!("archetype {name} {key} is not an integer")))
                }
                Some(_) => Err(error(format!("archetype {name} repeats {key}"))),
            }
        };
        Ok(ArchetypeArt {
            layer: value("layer")?,
            sub_layer: value("sub_layer")?,
            z: value("z")?,
            face,
            multipart,
            footprint,
        })
    }

    /// The content path of a face's image, when exactly one image has that
    /// name.
    #[must_use]
    pub fn face_path(&self, face: &str) -> Option<&str> {
        let id = CatalogId::new(Domain::Face, NAMESPACE, face).ok()?;
        match self.catalog.resolve(&id) {
            Resolution::Found(definition) => definition.location.source.strip_prefix("content:"),
            Resolution::Missing | Resolution::Ambiguous => None,
        }
    }
}

/// The top-level values of `keys` in the object starting at record `start`
/// (fields of embedded `arch` objects excluded), and its end record.
fn object_fields<'a>(
    document: &'a Document,
    start: usize,
    keys: &[&'a str],
) -> Result<(BTreeMap<&'a str, Vec<String>>, usize)> {
    let records = document.records();
    let mut fields: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut embedded = 0usize;
    for (i, record) in records.iter().enumerate().skip(start + 1) {
        match record.kind {
            RecordKind::Field { key, value } => {
                let key = text(document, key)?;
                if key == "arch" {
                    embedded += 1;
                } else if embedded == 0
                    && let Some(key) = keys.iter().find(|k| **k == key)
                {
                    fields
                        .entry(key)
                        .or_default()
                        .push(text(document, value)?.to_owned());
                }
            }
            RecordKind::ObjectEnd if embedded > 0 => embedded -= 1,
            RecordKind::ObjectEnd => return Ok((fields, i)),
            RecordKind::ObjectStart { .. } => return Err(error("object is not closed")),
            _ => {}
        }
    }
    Err(error("object is not closed"))
}

/// The largest footprint side the preview accepts.
pub const MAXIMUM_FOOTPRINT: u16 = 64;

/// The footprint of the multipart object whose head starts at record
/// `start`: every part joined to it by `More`, with its `x`/`y` offset (0
/// when absent). `None`, so the object stays one tile wide, when the head is
/// not at (0, 0), a part lies before it, a side exceeds
/// [`MAXIMUM_FOOTPRINT`], or the parts cannot be read (a `More` not followed
/// by an object, or a missing, repeated or non-integer offset).
fn part_footprint(document: &Document, start: usize) -> Result<Option<[u16; 2]>> {
    let records = document.records();
    let significant =
        |i: &usize| !matches!(records[*i].kind, RecordKind::Blank | RecordKind::Comment);
    let limit = i64::from(MAXIMUM_FOOTPRINT);
    let mut offsets = Vec::new();
    let mut part = start;
    loop {
        let Ok((fields, end)) = object_fields(document, part, &["x", "y"]) else {
            return Ok(None);
        };
        let axis = |key: &str| match fields.get(key).map(Vec::as_slice) {
            None => Some(0),
            Some([value]) => crate::integer(value).ok(),
            Some(_) => None,
        };
        let (Some(x), Some(y)) = (axis("x"), axis("y")) else {
            return Ok(None);
        };
        if !(0..limit).contains(&x) || !(0..limit).contains(&y) {
            return Ok(None);
        }
        offsets.push([x, y]);
        let Some(more) = (end + 1..records.len()).find(significant) else {
            break;
        };
        if records[more].kind != RecordKind::Directive
            || document
                .bytes(records[more].content)
                .map_err(|e| error(e.to_string()))?
                != b"More"
        {
            break;
        }
        let Some(next) = (more + 1..records.len())
            .find(significant)
            .filter(|i| matches!(records[*i].kind, RecordKind::ObjectStart { .. }))
        else {
            return Ok(None);
        };
        if offsets.len() >= usize::from(MAXIMUM_FOOTPRINT) * usize::from(MAXIMUM_FOOTPRINT) {
            return Ok(None);
        }
        part = next;
    }
    if offsets[0] != [0, 0] {
        return Ok(None);
    }
    // Every offset is in 0..64, so each side is 1..=64 and fits u16.
    let side = |axis: usize| offsets.iter().map(|o| o[axis]).max().unwrap_or(0) as u16 + 1;
    Ok(Some([side(0), side(1)]))
}

fn text(document: &Document, span: Span) -> Result<&str> {
    std::str::from_utf8(document.bytes(span).map_err(|e| error(e.to_string()))?)
        .map_err(|e| error(e.to_string()))
}

/// The credit of one face image: an author and a notice, both at most
/// [`MAXIMUM_CREDIT_BYTES`] bytes without control characters.
///
/// `licenses` maps a directory (relative to the content root, such as
/// `arch/floors`) to the bytes of its `LICENSE` file. Directories are read
/// from the top: the first `LICENSE` with an entry naming the next path
/// component (a covered directory or the file itself) credits the face.
#[must_use]
pub fn credit(face_path: &str, licenses: &BTreeMap<String, Vec<u8>>) -> (String, String) {
    let parts: Vec<&str> = face_path.split('/').collect();
    for depth in 1..parts.len() {
        let directory = parts[..depth].join("/");
        let Some(bytes) = licenses.get(&directory) else {
            continue;
        };
        let text = String::from_utf8_lossy(bytes);
        let mut heading: Option<&str> = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !line.starts_with(char::is_whitespace) {
                heading = trimmed
                    .strip_suffix(':')
                    .map(str::trim)
                    .filter(|h| !h.is_empty());
                continue;
            }
            let (entry, note) = trimmed
                .split_once(char::is_whitespace)
                .map_or((trimmed, ""), |(entry, note)| (entry, note.trim()));
            if let Some(heading) = heading.filter(|_| entry == parts[depth]) {
                let author = heading.split(" - ").next().unwrap_or(heading).trim();
                let note = if note.is_empty() {
                    String::new()
                } else {
                    format!(" ({note})")
                };
                return (
                    bounded(if author.is_empty() { heading } else { author }),
                    bounded(&format!(
                        "{heading}{note}. Credit record: {directory}/LICENSE in atrinik/content."
                    )),
                );
            }
        }
    }
    (
        "Unattributed".to_owned(),
        "atrinik/content has no credit record for this face (see its ATTRIBUTION_STATUS.md); \
         its author and license are unknown."
            .to_owned(),
    )
}

/// Replace control characters with spaces and cut to the byte bound on a
/// character boundary, marking a cut with an ellipsis.
fn bounded(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.len() <= MAXIMUM_CREDIT_BYTES {
        return clean;
    }
    let mut cut = MAXIMUM_CREDIT_BYTES - '…'.len_utf8();
    while !clean.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &clean[..cut])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(path: &str, text: &str) -> ArchetypeSource {
        ArchetypeSource {
            path: path.into(),
            document: Document::parse(
                SourceId::new(format!("content:{path}")).unwrap(),
                Arc::<[u8]>::from(text.as_bytes()),
                Limits::default(),
            )
            .unwrap(),
        }
    }
    // Newly authored MIT fixtures in the Classic archetype syntax.
    fn catalog() -> ContentCatalog {
        ContentCatalog::build(
            vec![
                source(
                    "arch/items/things.arc",
                    "Object plain\nname plain\nend\n\nObject chair\nface chair.111\nlayer 4\nsub_layer 2\nz -3\nend\n",
                ),
                source(
                    "arch/big/big.arc",
                    "Object big\nface big.111\nlayer 5\nend\nMore\nObject big_2\nface big.111\nx 1\nend\n",
                ),
                source(
                    "arch/items/chest.arc",
                    "Object chest\narch coin\nlayer 7\nface coin.101\nend\nlayer 3\nface chest.101\nend\n",
                ),
                source(
                    "arch/items/twice.arc",
                    "Object twice\nlayer 3\nlayer 4\nend\nObject dup\nend\n",
                ),
                source("arch/other/dup.arc", "Object dup\nend\n"),
                source(
                    "arch/big/square.arc",
                    "Object square\nface big.111\nend\nMore\n# part\nObject square_2\nx 1\nend\nMore\nObject square_3\ny 1\nend\nMore\nObject square_4\nx 1\ny 1\narch inside\nx 9\nend\nend\n\nObject single\nend\n",
                ),
                source(
                    "arch/big/odd.arc",
                    "Object odd\nend\nMore\nObject odd_2\nx -1\nend\n",
                ),
                source(
                    "arch/big/broken.arc",
                    "Object huge\nend\nMore\nObject huge_2\nx 9223372036854775807\nend\n\nObject wide\nend\nMore\nObject wide_2\nx 64\nend\n\nObject word\nend\nMore\nObject word_2\nx one\nend\n\nObject twice_x\nend\nMore\nObject twice_x_2\nx 1\nx 2\nend\n\nObject stacked\nend\nMore\nObject stacked_2\nend\n\nObject dangling\nend\nMore\n",
                ),
            ],
            &[
                "arch/items/chair.111.png".into(),
                "arch/big/big.111.png".into(),
                "arch/a/same.101.png".into(),
                "arch/b/same.101.png".into(),
            ],
        )
        .unwrap()
    }

    #[test]
    fn archetypes_resolve_face_layer_and_multipart_from_the_catalog() {
        let c = catalog();
        assert_eq!(
            c.archetype("chair").unwrap(),
            ArchetypeArt {
                layer: 4,
                sub_layer: 2,
                z: -3,
                face: Some("chair.111".into()),
                multipart: false,
                footprint: None,
            }
        );
        assert_eq!(
            c.archetype("plain").unwrap(),
            ArchetypeArt {
                layer: 0,
                sub_layer: 0,
                z: 0,
                face: None,
                multipart: false,
                footprint: None,
            }
        );
        assert!(c.archetype("big").unwrap().multipart);
        assert!(c.archetype("big_2").unwrap().multipart);
        // A head covers its parts' bounding box; a tail, a lone object and a
        // part before the head stay one tile.
        assert_eq!(c.archetype("big").unwrap().footprint, Some([2, 1]));
        assert_eq!(c.archetype("square").unwrap().footprint, Some([2, 2]));
        assert_eq!(c.archetype("big_2").unwrap().footprint, None);
        assert_eq!(c.archetype("square_4").unwrap().footprint, None);
        assert_eq!(c.archetype("single").unwrap().footprint, None);
        assert!(!c.archetype("single").unwrap().multipart);
        let odd = c.archetype("odd").unwrap();
        assert!(odd.multipart && odd.footprint.is_none());
        // Unreadable or oversized parts leave the object one tile wide and
        // never refuse the import; parts all at the head give [1, 1].
        for name in ["huge", "wide", "word", "twice_x", "dangling"] {
            let art = c.archetype(name).unwrap();
            assert!(art.multipart && art.footprint.is_none(), "{name}");
        }
        assert_eq!(c.archetype("stacked").unwrap().footprint, Some([1, 1]));
        // An embedded inventory object's fields belong to it, not the parent.
        let chest = c.archetype("chest").unwrap();
        assert_eq!((chest.layer, chest.face.as_deref()), (3, Some("chest.101")));
        assert!(c.archetype("twice").is_err());
        assert!(c.archetype("dup").is_err());
        assert!(c.archetype("missing").is_err());
        assert_eq!(c.face_path("chair.111"), Some("arch/items/chair.111.png"));
        assert_eq!(c.face_path("same.101"), None);
        assert_eq!(c.face_path("chest.101"), None);
    }

    #[test]
    fn credits_come_from_the_first_covering_license_record() {
        let licenses = BTreeMap::from([
            (
                "arch".to_owned(),
                b"Jane Doe - https://example.org - CC BY 3.0:\n\titems\n\nUnlisted:\n".to_vec(),
            ),
            (
                "arch/items".to_owned(),
                b"Inner Author - GPLv2:\n\tchair.111.png\n".to_vec(),
            ),
            (
                "arch/floors".to_owned(),
                b"Tile Maker - Freeware:\n\tgrass (recoloured by someone)\n\tsand.101.png\n"
                    .to_vec(),
            ),
        ]);
        let (author, notice) = credit("arch/items/chair.111.png", &licenses);
        assert_eq!(author, "Jane Doe");
        assert_eq!(
            notice,
            "Jane Doe - https://example.org - CC BY 3.0. Credit record: arch/LICENSE in atrinik/content."
        );
        let (author, notice) = credit("arch/floors/grass/grass.101.png", &licenses);
        assert_eq!(author, "Tile Maker");
        assert!(
            notice.contains("(recoloured by someone)") && notice.contains("arch/floors/LICENSE")
        );
        assert_eq!(
            credit("arch/floors/sand.101.png", &licenses).0,
            "Tile Maker"
        );
        let (author, notice) = credit("arch/floors/stone.101.png", &licenses);
        assert_eq!(author, "Unattributed");
        assert!(notice.contains("ATTRIBUTION_STATUS.md"));
        let long = BTreeMap::from([(
            "arch".to_owned(),
            format!("{}\u{7}é:\n\tx.png\n", "a".repeat(2000)).into_bytes(),
        )]);
        let (author, notice) = credit("arch/x.png", &long);
        assert!(author.len() <= MAXIMUM_CREDIT_BYTES && notice.len() <= MAXIMUM_CREDIT_BYTES);
        assert!(notice.ends_with('…') && !notice.chars().any(char::is_control));
    }
}
