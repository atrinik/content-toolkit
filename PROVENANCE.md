# Provenance review

This repository is MIT work governed by evidence-gated provenance. The grantor
registry revision used by the admitted audit is
`atrinik/atrinik@d64a8e958ca2adad783ad8912493d468a805f3fd:AGENTS.md`;
this repository does not maintain a second grantor list.

The admitted translations and copies below retain their exact recorded audit.
For any additional reuse, independent implementation is the default until the
[canonical grant registry](https://github.com/atrinik/atrinik/blob/main/docs/PROVENANCE.md)
is satisfied at an exact source revision through a complete, non-shallow,
rename-aware audit. Every copyrightable portion of the selected separable
material must fall within a grant's recorded past-contribution scope and be
original work solely authored by that grantor. Present-day blame, majority
authorship, a later edit, or an agent-assisted commit cannot establish missing
historical coverage; copied, generated, vendored, embedded third-party, and
conflicting-licensed origins must also be excluded.

Only admitted material may be inspected as implementation reference, copied,
adapted, ported, translated, and MIT-relicensed in this destination. Record the
exact source, destination, transformation, third-party review, grantor, and
canonical registry revision. Every uncovered portion is excluded. The
destination grant neither changes the Classic repository's GPL distribution nor
authorizes using its GPL source as a toolkit build/runtime dependency.

## Audited source

The audit used the complete, non-shallow `atrinik/content` history through
`01b1fdb65c2243df4bafe9c8109fc93229df0121`. Its `tools` tree has 50 paths and
97 commits reachable from the audited revision touching the scope. Complete
history contains these author and
committer identities:

- Alex Tokar `<admin@atokar.net>`
- Edwin Miltenburg `<mamoru@edwinmiltenburg.nl>`
- Zoey Rose `<zoey@zoeysr.com>`
- Zoey Rose `<3865595+zoeyrose@users.noreply.github.com>`
- GitHub `<noreply@github.com>` as merge committer

Consequently the directory is not admitted as a unit. Its historical
`tools/COPYING` is GPL-2.0 license text, and authored fixtures/data are not
implicitly relicensed.

## Narrow admitted translation

Six independently separable model/parser/limit files are admitted under Zoey
Rose's registry row. Each file was introduced once and has no other historical
touch through the audited revision. Commits
`96073eeff1854fc29347fdafd32e622394f24c07` and
`4aa4aebc5c88dffdf57657a34ae20306a57fbebd` have GitHub API author login
`zoeyrose`, GitHub committer `web-flow`, and `verification.verified=true` with
reason `valid`. Blob IDs, exact paths, destination, transformation, grant,
third-party review, and attribution are in `provenance/reuse.json`.

The Rust destination translates only abstract bounded/lossless model concepts.
It copies no Python source, classic implementation, content, fixture, schema,
generated output, or third-party dependency. All destination tests use new
synthetic MIT inputs. Every other audited path is explicitly excluded.

## Reproduction

From a complete `atrinik/content` checkout at the audited revision:

```sh
git rev-parse --is-shallow-repository
git rev-parse 01b1fdb65c2243df4bafe9c8109fc93229df0121
git log 01b1fdb65c2243df4bafe9c8109fc93229df0121 --format='%an <%ae>%x09%cn <%ce>' -- tools | sort -u
git log 01b1fdb65c2243df4bafe9c8109fc93229df0121 --format='%H' -- tools | wc -l
git ls-tree -r --name-only 01b1fdb65c2243df4bafe9c8109fc93229df0121 tools | sort
git log --follow --format='%H%x09%an <%ae>' 01b1fdb65c2243df4bafe9c8109fc93229df0121 -- tools/content_core/parser.py
git rev-parse 01b1fdb65c2243df4bafe9c8109fc93229df0121:tools/content_core/parser.py
```

Run `tools/audit-provenance.sh --source /absolute/content/checkout` to verify
all recorded paths, blobs, one-touch identities, and the unchanged audit head.
It fails if the checkout is shallow or `tools` changed after the audited
revision. Clean-clone CI validates the manifest itself without assuming a
sibling repository.

GitHub signature and identity evidence is reproducible with:

```sh
gh api repos/atrinik/content/commits/96073eeff1854fc29347fdafd32e622394f24c07 --jq '{sha,author:.author.login,committer:.committer.login,verification:.commit.verification}'
gh api repos/atrinik/content/commits/4aa4aebc5c88dffdf57657a34ae20306a57fbebd --jq '{sha,author:.author.login,committer:.committer.login,verification:.commit.verification}'
```

## Linked machine contracts

`provenance/linked-content-materials.json` records two additional independently
separable machine contracts from the same complete content revision: the
authored JSONC limits and classic diagnostic schema. Each has one solely Zoey
Rose change, verified GitHub identity/signature evidence, no embedded or
derived third-party material, an unchanged `content@1.x` copy, and an exact
byte-identical destination. The grant permits their copies here under MIT; it
does not change their historical content-repository terms.

## Classic schematic adapter

`crates/atrinik-classic-adapter` and its synthetic fixtures/geometric ATX1
generator are newly authored MIT work. Its PNG reader is newly written from
the public PNG and DEFLATE specifications. Its credit reader is newly written
for the layout of the content's `LICENSE` data files (a heading line ending in
`:`, then indented file or directory names); the content repository's
`arch/license_check.py` was read to confirm that layout, and none of its code is
copied or translated. The layered preview's archetype lookup reuses this
repository's catalog. Classic interpretation uses this
repository's existing canonical records and transaction APIs, without copying
GPL Python tooling. Tilewright source/JSONC are consumed from released MIT
0.2.0 registry crates. External GPL maps remain outside distributable source
and retain exact bytes/notices in separately provisioned adapter state. No
original Classic art is bundled: the layered preview converts face images only
into a user's provisioned local World root.
