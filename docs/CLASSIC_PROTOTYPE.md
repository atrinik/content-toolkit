# Classic map prototype

`atrinik-content classic` imports a separately supplied Classic map into an
ordinary Tilewright World project (`tilewright.world/1`, written and read with
the released `tilewright-source` and `tilewright-jsonc` 0.2.0 crates). The
generic Tilewright editor owns its preview, saving, history and undo/redo.
The nonpublished `atrinik-classic-adapter` crate owns Classic semantics and
lossless export; there is no renderer, editor, GPU or gameplay dependency in
this repository.
Classic development continues. This is an offline editing prototype with a
schematic or a layered preview, not a runtime cutover or a claim of Classic
visual fidelity.

## Input, output and commands

Linux persistent local ext4, XFS, Btrfs and ZFS filesystems are supported.
Volatile tmpfs (including a tmpfs `/tmp`), overlay, remote and unknown filesystems
are refused even if the filesystem reports a successful fsync. Provision three fresh, distinct,
non-nested directories with mode 0700, outside the canonical input tree: a World
root, immutable adapter-state root, and later a new export root. Paths must be
absolute and canonical without symlinks. The provisioner owns that separation;
no command silently creates an arbitrary root or changes its permissions.

```text
atrinik-content classic import-map [--art] INPUT_ROOT REL_MAP WORLD_ROOT STATE_ROOT SOURCE_COMMIT EXPECTED_ORIGINAL_SHA
atrinik-content classic export-preview STATE_ROOT WORLD_ROOT EXPECTED_ORIGINAL_SHA EXPECTED_WORLD_SHA
atrinik-content classic export-apply STATE_ROOT WORLD_ROOT EXPECTED_ORIGINAL_SHA EXPECTED_WORLD_SHA OUTPUT_ROOT NEW_REL_FILE EXPECTED_OUTPUT_SHA
```

`SOURCE_COMMIT` is the complete lowercase `atrinik/content@main` source revision;
the map SHA-256 is independently supplied and verified. Import returns JSON
with the World revision, placement/movable counts and unsupported features.
The source input is read through the toolkit's existing no-follow reader and
never written. No exit, script or other source reference is followed; only
`--art` reads archetypes and face images, from the same input root (below).

The World root contains ordinary `world.jsonc`, `profile`, `defs` and `planes`
files, plus the strict `tilewright.editor-preview/1` catalog and standalone ATX1
resources in `preview-assets`. Every placement, including floors, is an explicit
object. The profile is `atrinik.classic.schematic`, version `1`. Source-order
ordinal UIDs (`classic_0`, etc.) belong to this import only; archetype names map
injectively to bounded hexadecimal prototype IDs.

Without `--art` the preview is schematic, as described above. With it the
preview is layered (next section).

Adapter state contains exact `original.map`, `import.json` and `baseline/`
source snapshots. Treat this state as immutable; a new import uses new roots.
The manifest records source identity/license, dimensions, mappings/value spans,
exact baseline digests and capability gaps. It is data, never export authority.
The original map remains separately licensed GPL content, outside MIT source
archives. The generated geometric schematic glyphs are newly authored MIT
pixels; no Classic artwork is copied or licensed by this adapter.

Open the World root in the generic editor through its own provisioning helper,
which copies it into a fresh session; editor 1.122.0 (World 0.2.6, renderer
0.8.0) opens, edits and exports it. Move only a UID listed as movable. The
editor saves every edit, undo and redo at once as its own change; there is no
pending, accept or cancel step. Export reads only the committed World files of
the session. Supply the session World's current full revision (the editor's
read-only `lint --json` reports it as `revision`), inspect the JSON
preview (original/output digests and exact value replacements), then
explicitly apply that output digest to a fresh export root. No command has an
overwrite/in-place flag. Repeated publication into an occupied root refuses.

The catalog's view is the editor's starting window: the whole map when it has
at most 4,096 tiles, otherwise the top-left window of at most 64 columns and
as many rows as fit. `editing.area` is `"plane"`, so every window of the map's
plane may edit and the whole map is reachable by panning. Each move lands
inside the current window, so an object cannot be moved across a window
edge, and an agent sandbox, whose view is always the catalog's, edits only
the starting window. A move outside the original map bounds is still refused at
export.

Export regenerates the catalog and resources and compares them byte for byte,
so an export needs the adapter version that made the import. After upgrading
the adapter, import again into new roots.

## Layered preview with Classic art

`import-map --art` reads `INPUT_ROOT/arch` (an `atrinik/content` checkout)
through descriptor-relative opens that never follow a link, and within
bounds: at most 65,536 entries, depth 16, 64 MiB of archetype documents.
A link anywhere under `arch` or in the input root's path, or a file it reads
(archetype documents, the faces the map shows and their credit records) that
has more than one hard link or changes while it is read, refuses the import.
Every archetype document and face image name goes into an `atrinik-catalog`
catalog, with the corpus catalog's archetype rules; a face is the PNG image
whose file stem is its name. Then only what the map uses is read:

- For each archetype the map places: its own `layer`, `sub_layer`, `z` and
  `face`, and whether a `More` record joins it to another part (multipart).
  A multipart head's footprint is the bounding box of its parts' `x`/`y`
  offsets, when the head is at (0, 0), no part lies before it and each side
  is at most 64 tiles.
  An unknown, duplicated or inheriting archetype, or a repeated conflicting
  value, refuses the import.
- For each object: the map's own `layer`, `sub_layer`, `z` and `face`
  override the archetype's. Layers must be 0 to 7, `sub_layer` fit 16 bits
  and `z` 32 bits.
- For each face shown: its image, converted to ATX1 (straight-alpha RGBA8)
  by a bounded PNG reader in the adapter. Only the first frame and default
  facing are shown: the face named by `face`, never an animation frame or
  a direction. A face with no single image, an image over 8 MiB, or one the
  reader refuses is drawn as an MIT schematic glyph and counted in the
  import report; an image whose name is no catalog identity is no face.
  A map that shows more than 256 faces, or whose converted faces exceed
  32 MiB, refuses the import.

The World profile is `atrinik.classic.layered`, version `1`. Its render
layers are the Classic layers by name: `floor` (1) and `mask` (2) first, as
the editor's ground layers, then `sys` (0), `item` (3), `item2` (4), `wall`
(5), `living` (6) and `effect` (7). Each object carries its layer and, when
not 0, its `sub_layer` and `z`. Each archetype is one prototype, plus one per
other face its objects name (`arch_<hex>.<n>`). A prototype is drawn as
ground art when all its objects are on a ground layer with `z` 0, otherwise
as standing art: ground art cannot be raised, and standing art puts the same
image at the same place, lifted by `z`. A multipart head's prototype
carries its `footprint` and is drawn as standing art across it (isometric
ground covers one tile); the editor still moves and edits it by its head
tile. A multipart object without a larger footprint (a lone tail part,
parts all at the head, a shape the rule above excludes, or parts that cannot
be read) is drawn at its head tile only, one tile wide; it never refuses the
import. Both
are reported. The catalog's prototype `footprint` member needs Tilewright
editor 1.125.0 or later; an older editor refuses the catalog.

The catalog is `tilewright.editor-preview/2`, presentation `authored`. Face
resources have the license `project`; the schematic glyphs stay `MIT`. Each
face's author and notice come from the directory-local `LICENSE` records of
`atrinik/content`: from the top of the path down, the first record that names
the next directory or the file itself credits the image, with the record's
heading as the notice. An image no record covers is credited "Unattributed",
with a notice that its author and license are unknown. These credits are the
content repository's own records, not a license review: whether the art may be
copied, rendered or shared is for the person using it to check, and the
editor marks every image it makes while project art is loaded.

The manifest records the art it used (each archetype's values, and each face's
source path, PNG and ATX1 digests, size and credit). Export regenerates the
World and catalog from the original map and that record, without the content
tree, and checks every face file against its recorded digest. The record is
data, never export authority: export still writes only coordinate values at
addresses regenerated from the original map, and refuses any change to a
layer, sub-layer, z, face or prototype. Those values are compared with the
record in adapter state, which nothing the caller supplies pins: rewriting the
record and its baseline together changes what export accepts as unchanged,
never which bytes it writes.

Converted art and imported Worlds belong only in the provisioned local roots;
never commit them, attach them to issues or bundle them. This repository's tests
use generated pixels and newly authored MIT archetype and credit fixtures.

## Export boundary

Only coordinate changes on top-level blocks containing exactly one existing
`x` and one existing `y` value are supported. Positions remain inside the
original 1..128 by 1..128 map bounds, on the same plane and spatial layer.
Omitted coordinates project as zero and remain read-only. Repeated identical
coordinates project read-only; conflicting repeats refuse import. Malformed
nesting, extra headers and structural ambiguity refuse import. Classic `arch`
is interpreted over canonical Field records; messages remain parser-owned.

Export regenerates the complete baseline and source addresses from the original
bytes, compares the supplied manifest and baseline against that regeneration,
and checks the independently supplied original and current World revisions.
It compares the entire authoritative World document inventory and canonical
contents against the coordinate-only projection, plus all typed World parts.
Changed prototypes, order, inventory, schema, profile, definitions, terrain,
fields, custom data, portals or structures refuse export. Cross-chunk movement
also refuses if the editor changes source order. JSONC whitespace/comments may
change only when the complete canonical comparison still matches; an identity
or selected-field diff is never sufficient. Supplemental catalog/resources must
still match the import bytes; UI capabilities are not the security boundary.

Approved values go through the canonical `Transaction::replace_value` engine.
The result is reparsed and reimported, and unchanged byte ranges are checked.
No-op export is byte-identical, including unknown fields, comments, messages,
line endings and nested inventory. Nothing regenerates the whole Classic map.

Private-root admission binds a retained read-only directory FD to its Linux
mount ID and device using bounded kernel mount evidence. The persistent, writable
filesystem policy is rechecked through that FD and no-follow descendant opens
at publication; a retargeted opening path cannot redirect those probes. This
composes with the World feature/ACL checks, which alone also admit volatile
filesystems. Root creation/separation remains the explicit caller's responsibility.

Private-root publication holds retained directory handles and an exclusive
cooperative lock. It refuses unchecked filesystems, wrong owner/mode, ACL/label
problems, links, traversal and occupied stage/final names. Each fresh file is
staged, synced, reread, renamed, directory-synced and reread. Uncertain outcomes
report stage/final, applied and durable state; surviving evidence is retained,
and that handle blocks retries. Import writes the World manifest and state
manifest last; a failed initialization leaves retained partial roots that must
not be opened as a successful import. Publication does not claim isolation from
hostile processes with the same UID or arbitrary root-alias provisioning.

## Coverage and bounds

The external representative map is `maps/shattered_islands/deserted_tutorial_island/ship_lower_deck`
at content revision `a032ed24ce8a49eddcce704cba4e0465dad29071`, 6,985 bytes,
SHA-256 `53bc6fcb836588d21a48d3dbeba4ad496c168836dba41b4d4eaaf535ecb807a9`.
It has a 5×14 footprint and 151 top-level placements; 107 have unique explicit
x/y coordinates. Its World projection is byte-identical to the one imported from
the earlier 7,055-byte revision (SHA-256 `ab84048e…`), which differed only in
seven `no_pass` lines the projection does not carry. Stacked placements and
omitted defaults are represented. Original z/align/zoom, layer/sub-layer, lighting, direction/animation, sky,
celestial data, music, region, messages and exits are retained and reported.
The schematic preview reproduces none of their gameplay or rendering; the
layered one draws layer, sub-layer, z and the first frame of each face, and
nothing else.
Nested inventories are preserved read-only in original source, not rendered.
Structural insertion/deletion, terrain paint, map resizing and coordinate
insertion require a separately reviewed adapter extension.

Caps: 8 MiB source/file, 65,536 records, Classic nesting 16, 128² map cells,
256 archetypes/resources and diagnostics, 4 MiB manifest, 32 MiB generated or
loaded source workspace. JSON output uses a bounded writer that refuses oversized
escaped text before growing its output buffer beyond the limit. Filesystem enumeration has 4,096 entry, 16-level and
64 MiB total bounds. World parser limits are explicit. Tests use newly authored
MIT fixtures with mixed newlines, unknown fields, nested inventory, messages,
default/repeated coordinates, hostile edits, stale/tampered authority, and
publication fault/lock/privacy/root-retarget cases. Original public map and art
are not bundled in tests or release archives.
