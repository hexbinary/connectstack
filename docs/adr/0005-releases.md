# ADR-0005 · Releases: GitHub binaries and crates.io

**Status:** accepted (2026-12-14) · **Decides:** how connectstack is
versioned, built, released and published. The owner asked for the release
process spinstack uses; this is spinstack ADR-0004 (releases on GitHub)
and ADR-0005 (publishing to crates.io) together, adapted. Supersedes
CLAUDE.md's and the manifests' "not published until a release ADR says
so".

## Context

The library and the CLI are complete and checked live (ADR-0001 to
ADR-0004); the repository is public. Building the CLI from source takes a
Rust toolchain and 118 crates, too much for someone who wants a tool or an
agent's setup script. Rust users want the library from crates.io, which
this repository's own `cargo deny` rules require of a dependency, and
docs.rs documents. `connectstack` and `connectstack-cli` are free on
crates.io (checked 2026-12-14).

## Decision

### 1. One version, one tag

The library and the CLI share `[workspace.package] version` and are
released together under one tag, `vX.Y.Z`. Semantic versioning; before
1.0 a breaking change bumps the minor version. For the CLI, breaking means
a changed or removed command, flag, output field or exit code; the schema
snapshot (`cli/tests/schema.json`) shows it in review.

### 2. A tag makes a draft release

Pushing `vX.Y.Z` on `main` runs `.github/workflows/release.yml`: all of CI
again on the tagged commit; checks that the tag equals the version, the
CLI pins exactly that version of the library, `CHANGELOG.md` has the
version's section and the commit is on `main`; the builds; `cargo package
--workspace`, so both crates build alone as crates.io will see them;
`SHA256SUMS`; a GitHub build attestation for every file; a **draft**
release with the changelog section as its notes. Started by hand, the
workflow builds everything and releases nothing.

### 3. The artifacts

| Artifact | For |
|---|---|
| `connectstack-X.Y.Z-aarch64-apple-darwin.tar.gz` | macOS, Apple Silicon |
| `connectstack-X.Y.Z-x86_64-apple-darwin.tar.gz` | macOS, Intel (cross-compiled) |
| `connectstack-X.Y.Z-x86_64-unknown-linux-musl.tar.gz` | Linux x86_64, static |
| `connectstack-X.Y.Z-aarch64-unknown-linux-musl.tar.gz` | Linux arm64, static |
| `connectstack-X.Y.Z.crate` | the library's source, as `cargo package` makes it |
| `SHA256SUMS` | checksums of all of the above |

Each archive holds the `connectstack` binary, `cli/README.md` and the
licences, **`LICENSE-THIRD-PARTY` included**: the binary contains code
ported from `garminconnect`, whose MIT licence asks for its notice in
every copy (ADR-0001 §11). Windows is not built.

### 4. Publishing the draft publishes to crates.io

The draft is the maintainer's last review. Pressing **Publish release**
runs `.github/workflows/publish.yml`: from the tag, `cargo publish` for
the library, then the CLI, skipping a crate already at that version (so
it can be rerun by hand after a partial failure). The CLI requires exactly
its own version of the library (`version = "=X.Y.Z"` beside the `path`),
so `cargo install connectstack-cli` builds the pair the binaries were
built from.

Authentication is crates.io trusted publishing (`rust-lang/crates-io-
auth-action`, pinned): no stored token. Trusted publishing needs the crate
to exist, so the **first version of each crate is uploaded by hand** by
the maintainer, from the tag, with a short-lived token revoked afterwards
(`docs/releasing.md`). The first release, 0.1.0, goes to GitHub and
crates.io together.

Publishing cannot be undone: a crates.io version can be yanked, never
deleted or reused. Yank only a version that does not build or is unsafe
to use; the fix is always a new version.

### 5. Written here, not generated

As spinstack: a hand-written workflow, GitHub's own actions plus the
toolchain action CI already uses, every action pinned to a commit,
least-privilege permissions, `persist-credentials: false`. No cargo-dist,
no release-plz.

### 6. No code signing for now

The macOS binaries are not signed or notarized. A binary downloaded in a
browser is quarantined until allowed (one fetched with `curl` is not), and
Keychain items are tied to a program's signature, so after an upgrade
macOS asks once more before the CLI reads a Keychain-remembered password.
The encrypted store (ssh, Linux) is unaffected. Revisit if it matters to
users.

### 7. The app identity stays with the user

ADR-0001 §10 holds in the binaries: no Garmin app identifier ships.
`docs/app-identity.md` makes the identity file in a minute;
`auth login --identity FILE` keeps it.

## Consequences

- `publish = ["crates-io"]` in both manifests; the CLI pins the library's
  version; `include` lists add `CHANGELOG.md` (library) and
  `LICENSE-THIRD-PARTY` (both); the CLI's licence files are links to the
  repository's.
- New: `release.yml`, `publish.yml`, `CHANGELOG.md`, `docs/releasing.md`,
  and an Install section in the README with absolute links (crates.io and
  docs.rs show it outside the repository).
- The maintainer creates the `crates-io` environment on GitHub and, after
  the first upload, a trusted publisher for each crate on crates.io.
- Every release bumps the version and the CLI's pin together.
