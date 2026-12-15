# Changelog

All notable changes are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crates
follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.1] - 2026-12-14

### Changed

- A remembered password in an encrypted file (`EncryptedPassword`) now
  has the username sealed with it, and is checked on load: a file copied
  from another account is never used, as in spinstack. The format is
  `connectstack-encrypted-password-v2`; a 0.1.0 file is not read. **After
  upgrading, run `connectstack auth login --remember` once** to keep the
  password again. Until then a dead refresh token stops with
  `password_unavailable` (exit 3), and no login is attempted.

## [0.1.0] - 2026-12-14

The first release. Every method and command below was run against a real
account in December 2026.

### Logging in (ADR-0001)

- The mobile SSO login, ported from the Python `garminconnect` 0.3.16
  (MIT; notice in `LICENSE-THIRD-PARTY`), with plain rustls: no TLS
  impersonation needed (checked live).
- One password request per call, never retried, whatever Garmin answers.
- A login guard recorded before every attempt: no unattended login within
  6 hours of the last, 24 after a failure, 48 after a 429.
- Tokens refreshed 15 minutes before expiry, the rotated set saved before
  use, under a lock shared by every process.
- MFA in two steps, which may be two processes.
- Session stores: memory, owner-only file, encrypted file
  (`encrypted-file`), macOS Keychain (`keychain-macos`); remembered
  passwords in the Keychain or an encrypted file.
- The app identity is the caller's; none ships (`docs/app-identity.md`).

### The library (ADR-0002, ADR-0003)

- Reads: social profile, user settings, devices, device settings, device
  last used; daily summary, sleep, HRV, body battery, stress, heart rate,
  weigh-ins; training readiness, training status, VO2 max, heart-rate
  zones; activities (one page, or every page in a range), an activity, its
  samples by metric name, laps, exercise sets, the original file (and the
  FIT file inside it, with `fit-unzip`); workouts and one workout; a
  calendar entry; Garmin's exercise catalog with search.
- Writes, each read back to confirm, never repeated after a 429, each
  returning its undo: exercise sets, heart-rate zones, create, delete,
  schedule and unschedule a workout, send a workout to a device (the one
  write Garmin offers no read for: reported unverified).
- Typed views that keep Garmin's JSON exactly as it came: typed accessors
  over it, serialized back unchanged; a surprising value is `None`, never
  a failed request.

### The command line (`connectstack-cli`, binary `connectstack`, ADR-0004)

- A command for every library action, `schema` describing them all.
- JSON when piped, a table at a terminal; a summary by default, Garmin's
  object with `--fields all`, dotted paths with `--fields a.b`.
- Fixed exit codes, one JSON error object on stderr saying what to do.
- `auth login` (once, by a human), `auth mfa`, `auth status`, `auth
  refresh`, `auth logout`; the password remembered in the Keychain, or
  encrypted where the Keychain is unavailable (ssh, Linux).
- Writes: `--dry-run`, `--yes` for whole replacements, read-only mode, a
  local audit log, and `connectstack undo --from FILE`.
- A local cache, owner-only, with lifetimes by kind and day; `--fresh`.

### Releases (ADR-0005)

- Binaries for macOS (Apple Silicon, Intel) and static Linux (x86_64,
  arm64), with checksums and build attestations; both crates on
  crates.io.
