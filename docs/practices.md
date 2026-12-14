# How this project is set up, and why

connectstack follows spinstack's `docs/practices.md` (toolchain, lints,
tests, CI, API conventions) except where this file or an ADR says
otherwise. What is specific to connectstack is here.

## Dependencies

A dependency is code shipped to every user and trusted with their Garmin
session. The policy is spinstack's: a crate is added only when writing it
ourselves would be worse; each is listed below with why; default features
off; optional integrations behind features; `cargo deny` in CI; Dependabot
weekly with a 7-day cooldown.

**Same crates as spinstack, same versions** (ADR-0001 §12): an application
using both builds each crate once. A crate spinstack does not use needs a
reason here saying why spinstack's choice does not fit.

**Direct dependencies of the library**

| Crate | Why | Features |
|---|---|---|
| `reqwest` | HTTP (ADR-0001 §1), as spinstack. | `rustls`, `json`, `form` (the token endpoint's form bodies). Not `cookies`: the MFA step's SSO cookies are carried by `src/cookies.rs`, adapted from spinstack's. |
| `tokio` | Async mutex (one refresh at a time), the blocking pool for file I/O, timers for pacing and the 429 wait. | `sync`, `rt`, `time` |
| `serde`, `serde_json`, `serde_path_to_error` | JSON: Garmin's answers, the session file, the identity file; decode errors name the field's path, never its value. | `derive` (serde) |
| `thiserror` | Derives the error types; nothing at runtime. | default |
| `secrecy`, `zeroize` | Tokens, passwords and SSO cookies print as `[REDACTED]` and are wiped on drop; serialized session buffers are wiped too. | default |
| `base64` | Reading the access token's JWT claims (expiry, client id); the DI endpoint's Basic auth; the encrypted file. | default |
| `jiff` | Timestamps: token expiry, the login guard's record. | `std`, `serde` |
| `url` | Building and checking URLs. Already in the tree via reqwest. | `serde`, to read `service_url` from the identity file: it needs only `serde`, already here, so it adds no crate. spinstack does not enable it. |
| `tracing` | Logs renewals, retries and inconclusive token checks at `debug`; never a value. Already in the tree via reqwest. | `std` |
| `security-framework` (optional, `keychain-macos`, macOS only) | The macOS Keychain for `KeychainStore` and `KeychainPassword`. Already built for reqwest's certificate checks. | none |
| `miniz_oxide` (optional, `fit-unzip`) | The deflate step of reading the FIT file out of Garmin's original-file zip (ADR-0002 §8); the zip itself is read by `src/archive.rs` (one entry, CRC checked, size capped). Pure Rust. Measured: +2 crates (`miniz_oxide`, `adler2`); the `zip` crate would bring a dozen. spinstack has no counterpart. | `with-alloc` |
| `aws-lc-rs` (optional, `encrypted-file`) | AES-256-GCM for `EncryptedFileStore`, and its random key and nonces. Already built by rustls. | `aws-lc-sys` |

**The command line's direct dependencies** (`cli/`, ADR-0004; the
library takes none of them): spinstack CLI's, at its versions.

| Crate | Why | Features |
|---|---|---|
| `clap` | Arguments, subcommands and help from one definition, which `schema` is generated from too. | `std`, `derive`, `help`, `usage`, `error-context`, `suggestions`, `env`; no colour, no wrapping |
| `rpassword` | Reads the password at `auth login` without echoing it. | default |
| `sha2` | Cache file names: a hash of the account and the request. | default |
| `jiff` | As in the library, plus "today" in the system's time zone for `--date`. | `std`, `serde`, `tz-system`, `tzdb-zoneinfo` |
| `serde`, `serde_json`, `tokio`, `zeroize` | As in the library. | as the library |

The CLI's tree is 118 crates (spinstack CLI's: 117).

**Not taken from spinstack:** `sha2` and `getrandom` (spinstack's PKCE has
no counterpart here; the encrypted store takes randomness from
`aws-lc-rs`, which it uses anyway).

**Dev-only:** `tokio` (`macros`, `rt-multi-thread`), `tempfile`,
`wiremock` (the mock Garmin in `tests/`).

The tree with every feature: 99 crates (December 2026), against
spinstack's 107; without `fit-unzip`, 97.

## Tests

As spinstack: nothing reaches Garmin. `tests/login.rs` and
`tests/lifecycle.rs` drive the public API against a mock SSO, DI token
endpoint and API on one `wiremock` server; each mock that answers a login
says how many times it may be called, so a second password request fails
the test. Fixtures and tokens are invented.

Live checks are examples the owner runs in their own terminal, with their
go-ahead each time: `examples/probe.rs` (ADR-0001 §9).

## Releases (ADR-0005)

As spinstack's: one version and one tag for both crates; a tag makes a
draft GitHub release with binaries for macOS and static Linux, the
library's `.crate`, `SHA256SUMS` and a build attestation per file;
publishing the draft publishes both crates to crates.io by trusted
publishing, no stored token. Every archive carries `LICENSE-THIRD-PARTY`.
Steps: `docs/releasing.md`.
