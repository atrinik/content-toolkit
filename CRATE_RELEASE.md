# Public library releases

The seven reusable libraries listed in `policy/crate-release.json` publish to
crates.io: artifact, catalog, diagnostics, schema, source, testkit and transaction.
Each manifest explicitly restricts publication to `crates-io`. The `atrinik-content`
CLI, `atrinik-content-mcp` application and Classic adapter set `publish = false`; their binaries,
crate archives remain individual GitHub release artifacts. Schemas, fixtures,
policy and third-party licenses are retained in a deterministic
`content-assets-VERSION.tar.gz` asset. Every downloadable file is included in the
flat `SHA256SUMS` inventory.

Cargo versions are a separate contract from the semantic-release source version.
The workspace starts at Cargo version `0.1.0`, and its public crates and internal
exact-version dependencies advance together. Change `[workspace.package].version`
and each internal `=VERSION` constraint together when a package's contents change.
A library's embedded `Cargo.lock` is not part of its contents: builds that depend
on a library resolve their own graph and never read it. A `Cargo.lock`-only change
therefore needs no bump, and an already published archive keeps its original,
possibly older, lockfile. The dependency license/source check and Trivy still
check the workspace lockfile. A crate with a bin target keeps its lockfile as
content, because `cargo install --locked` reads it. That guard does not cover
every reader of the embedded lockfile: `cargo install --example NAME --locked`
reads it too. The corpus examples in `atrinik-source` and `atrinik-catalog` are
an accepted exception. They are development tools, and counting them would
bring back a family-wide bump for every lockfile change.
A root `Cargo.toml` change needs a bump unless it only changes
`[workspace.dependencies]` entries that no published crate inherits through
`workspace = true` in a normal, dev, build or target-specific dependency table.
Any other root-manifest or toolchain change still counts. Third-party workspace
dependencies that published crates inherit use caret requirements, so their
semver-compatible updates are lockfile-only. Internal family dependencies stay
exact, as may dependencies that only nonpublished crates use.
`python3 tools/crate_prepare.py bump-version --base BASE_SHA` applies the patch
bump that `check-version` requires, including the workspace `Cargo.lock`
entries, and does nothing when no bump is needed; `check-version` prints this
command when it fails. The `Dependabot crate version` workflow matches only
`dependabot/cargo/` branches, so it does not run on the monthly Dependabot pull
request (`dependabot/monthly-*`), and it skips with a warning until its GitHub
App secrets are configured: run the command yourself and commit the result.
A source-only documentation or CI release can retain the Cargo version if the
packaged library contents are unchanged. Such releases omit already-owned public
crate coordinates and their archives; CLI/application archives remain available.
Supported maintenance source releases still verify the complete package graph,
but omit public registry coordinates and their archives. Only the main source
branch may reserve crate versions for the publisher. In Actions, the actual
GitHub branch ref controls this choice and any conflicting branch selector
fails closed. PR validation compares crate inputs to the base revision. Release preparation compares packaged contents to the
latest release that owns each crate version; an unchanged version with changed
contents fails before semantic-release creates or publishes a GitHub release.

The read-only source-package job calculates the source version with the pinned
commit analyzer and the existing release rules. Only its planning and preparation
steps receive the job's read-only Actions token (`contents: read`) as
`GH_READ_TOKEN`, so their release catalog reads authenticate to `api.github.com`
instead of sharing the runner's anonymous rate limit. `tools/package-release.sh`
unexports it before running any tool and passes it only to `crate_prepare.py prepare`,
whose Cargo and verifier processes run with a cleaned environment. No compiler,
build script or packaging tool inherits it; this limits accidental exposure and
is not a sandbox. Apart from that catalog read, `tools/package-release.sh` packages
and compiles the complete compatibility set without credentials, then prepares
`crate-release.json` before checksums and GitHub publication. Source preparation
uses runner temporary storage outside the checkout; validation and packaging
disable Python bytecode writes before imports. The clean-revision gate still
rejects both tracked edits and unexpected untracked source inputs. The separate write
job repeats semantic-release analysis and validates the exact prepared version
and revision; its preparation hook performs no build or asset mutation. Its final
execution step supplies the Actions token under both `GITHUB_TOKEN` and `GH_TOKEN`
so the pinned semantic-release resolver uses the installation-token Git identity.
A credential-free behavior fixture checks this resolver before token exposure. A separate
inert job finalizes the same payload and signs `crate-release.json` through the
pinned official GitHub provenance action before source publication. This job has
OIDC and attestation-write permissions and runs no Cargo, npm or installation. The
manifest binds the repository identity, immutable source revision and source tag,
exact archive checksums, complete file inventories,
registry metadata and package dependency graph. The registry publisher downloads
these already verified bytes and never runs Cargo, build scripts or package code.
Previously owned library coordinates must already be available through the
production registry API, sparse index and exact archive bytes. Preparation
packages each such coordinate twice on its own, preserving production dependency
checksums in the full canonical `Cargo.lock`, compares every member except its
own VCS revision (and, for a crate without a bin target, its `Cargo.lock`) to the
original, and verifies the original published bytes, never a rebuild, in the
compatibility graph. Only new coordinates and the explicitly nonpublishable
New public candidates share Cargo's new-package registry overlay. The
nonpublished `atrinik-content`, `atrinik-content-mcp` and
`atrinik-classic-adapter` source assets are packaged separately with explicit
local overrides for selected source assets and new public candidates only.
Already published libraries are never overridden. This supports a source-only
application depending on a nonpublished adapter without inserting unused
patches into public archive lockfiles. The complete extracted archive graph
is still independently built and verified before any source assets are retained.
That offline build uses the workspace `Cargo.lock` for each extracted library,
because a reused archive's embedded lockfile can name versions that are no longer
locked or cached; crates with a bin target build with their own lockfile.
Both applications remain source assets and never become registry manifest rows.
Maintenance releases verify their current public-library and nonpublished source-package graph without consulting
main registry ownership, then retain only the application archives.

Library dependencies publish in topological order after their exact versions and
checksums become visible on crates.io. Retries accept only an existing identical
version; an existing version with a different checksum fails closed. Mutable
download counters and release notes do not change the verified release and
archive identities. Before publication, the verifier checks the manifest
attestation signature using the preinstalled official GitHub CLI (2.68 or later)
with an empty configuration and no child-process credentials. GitHub
attestation-storage bundles use bounded Snappy decoding; the certificate must
identify this repository, protected main, the exact source revision, hosted
runner and `release.yml` signer. The exact attested run attempt must have
succeeded. An unrelated green run or an attestation's unverified run claim
cannot substitute for producer proof.

After semantic-release completes, protected-main automation dispatches
`publish-crate.yml` with the exact source release ID, revision and manifest digest.
The publisher uses the `crates-io-release` environment and a short-lived crates.io
OIDC credential. Hourly reconciliation repairs a missed dispatch or interrupted
publication from immutable GitHub release assets. A draft, prerelease, moved tag,
changed asset or mismatched source revision cannot authorize publication.
Before redispatch, reconciliation requires successful required GitHub Actions
checks on that graph's exact source revision, using the publisher's check
selection rules. Absent, pending or unsuccessful checks defer that release and
allow other eligible graphs to be considered, with at most one dispatch per run.
Each deferred release is reported as JSON with its source ID, revision and a
fixed reason; the final status distinguishes deferral from completed scanning or
dispatch. These are scheduling results, not evidence of successful publication.
Deferral writes no persistent state and is reevaluated on every reconciliation.
Check API failures, incomplete or oversized inventories, lineage conflicts and
registry conflicts still fail closed. All catalog lineage is validated before
dispatch, and the publisher independently repeats its full evidence checks.
Reconciliation cannot repair failed historical validation or authorize recovery
of an immutable release or a reserved coordinate.

## Durable publication intent

Before its first registry PUT, the publisher atomically creates a typed intent
commit and reserves `refs/tags/crate-upload-intent/CRATE/VERSION` in this
repository. Its GitHub contents-write token is available only to the inert
upload step and is never given to Cargo or the cryptographic verifier. The
intent records the exact source release, producer run, archive and manifest
digests and a random nonce. Only acknowledged ref creation and matching
readback permit publication. The namespace does not modify main or create a
source release.

An existing intent blocks every subsequent PUT for that coordinate across
workflow runs and source releases. Matching confirmed registry bytes can be
skipped; a crash, ambiguous response or public registry absence cannot
authorize another write. Owner-reviewed recovery preserves the intent evidence
and requires authoritative confirmation that no publication was accepted
before explicitly removing the reservation and authorizing a fresh attempt.
Automation never deletes or resets an intent.

## One-time owner setup

The seven names are initially unregistered. crates.io Trusted Publishing cannot
create their initial releases. The repository owner must bootstrap those names
locally using a crates.io API token and the same verified release archives, then
configure each crate's Trusted Publishing identity for the repository ID in the
policy, workflow `publish-crate.yml`, environment `crates-io-release`, and GitHub
OIDC audience. The token stays on the owner's machine; CI accepts only OIDC.
Enable owner-enforced immutable GitHub releases before the first source tag
through repository governance. Every registry write requires a published source
release whose public API record reports `immutable: true`. The source workflow
does not query administration-only settings. If repository setup produces a
mutable source release, publication fails closed; preserve its assets and obtain
explicit owner review for recovery. Automation never deletes or rewrites it.
Configure the
protected environment and workflow permissions before activating publication. Preparing this source does not perform bootstrap, change repository
settings or activate a publisher.

After the reviewed tooling is on `main` and an immutable source release exists,
run the owner bootstrap from a local terminal with explicit public account
coordinates:

```sh
python3 tools/crate_release.py bootstrap \
  --release-id SOURCE_RELEASE_ID --revision FULL_SOURCE_SHA \
  --manifest-sha256 MANIFEST_SHA256 \
  --expected-owner CRATES_IO_LOGIN --expected-owner-id CRATES_IO_ACCOUNT_ID
```

The helper verifies the complete release first, requires terminal confirmation,
and reads the token through a hidden prompt. It accepts only initially absent
names and verifies owner identity after publication. crates.io exposes no token
identity API, so the owner must create the short-lived token in that verified
account. The owner also needs a separate existing `gh` login with repository
contents-write permission; its GitHub actor must match the expected owner before
reserving the intent. The registry token never reaches `gh`. Never supply the
registry token in environment variables or workflow secrets.

Use the helper's `--help` for read-only verification and reconciliation interfaces.
Retain the exact source release coordinates and successful checksum evidence for
bootstrap and recovery. Never recover by rebuilding or replacing release assets.

The Classic adapter is explicitly `publish = false`. It is included only in the
source-package graph needed to build the CLI; it is not a registry coordinate
or an addition to `policy/crate-release.json`.
