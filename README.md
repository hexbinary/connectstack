# connectstack

An unofficial Rust client and agent-friendly command-line tool for the Garmin
Connect API: daily wellness, activities and their details, original FIT
downloads, exercise sets and workouts. Own data only.

**Not affiliated with, endorsed by or supported by Garmin.** Garmin has no
public API for an individual's data; this talks to the same private endpoints
as the Garmin Connect apps, and can break whenever they change.

Status: the library is complete and checked live against a real account:
login and refresh, every read (profile, devices, daily wellness, training
metrics, activities with their samples, splits, exercise sets and original
FIT file, workouts), every write (each verified by reading back, each
undoable), and Garmin's exercise catalog. The command-line tool,
[`connectstack`](https://github.com/hexbinary/connectstack/blob/main/cli/README.md), covers all of it for agents and
people. Decisions are recorded in [`docs/adr/`](https://github.com/hexbinary/connectstack/blob/main/docs/adr/).

## Install

Each release is a version tag, `vX.Y.Z`, shared by the library and the
command line, published on GitHub and on crates.io, with the changes in
[CHANGELOG.md](https://github.com/hexbinary/connectstack/blob/main/CHANGELOG.md).

### The command line

Download your machine's archive from the
[latest release](https://github.com/hexbinary/connectstack/releases/latest):

| Machine | Archive |
|---|---|
| macOS, Apple Silicon | `connectstack-X.Y.Z-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `connectstack-X.Y.Z-x86_64-apple-darwin.tar.gz` |
| Linux, Intel or AMD (x86-64) | `connectstack-X.Y.Z-x86_64-unknown-linux-musl.tar.gz` |
| Linux, ARM (arm64) | `connectstack-X.Y.Z-aarch64-unknown-linux-musl.tar.gz` |

The Linux builds are static and run on any distribution. Then check and
install it:

```sh
V=0.1.0 T=aarch64-apple-darwin    # the version, and your machine from the table
U=https://github.com/hexbinary/connectstack/releases/download/v$V
curl -LO $U/connectstack-$V-$T.tar.gz -LO $U/SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS     # Linux: sha256sum -c --ignore-missing SHA256SUMS
gh attestation verify connectstack-$V-$T.tar.gz --repo hexbinary/connectstack   # optional
tar -xzf connectstack-$V-$T.tar.gz
install connectstack-$V-$T/connectstack ~/.local/bin/  # or anywhere on your PATH
connectstack --version
```

`gh attestation verify` proves the archive was built by this repository's
release workflow from the tagged source.

On macOS the binaries are not signed by Apple. An archive downloaded in a
browser is quarantined: allow it in System Settings → Privacy & Security,
or run `xattr -d com.apple.quarantine connectstack` (`curl` downloads are
not quarantined). After an upgrade, macOS asks once more before
`connectstack` can read a password kept in the Keychain; choose Always
Allow. The encrypted store (over ssh, on Linux) is unaffected.

From source instead, with Rust 1.89 or later:

```sh
cargo install --locked connectstack-cli    # installs the `connectstack` command
```

Then log in once, as a human:

```sh
connectstack auth login --identity identity.json --username you@example.com --remember
```

The identity file holds the values Garmin's own app identifies itself
with, which connectstack does not ship:
[docs/app-identity.md](https://github.com/hexbinary/connectstack/blob/main/docs/app-identity.md) makes it in a minute.

### The library

From [crates.io](https://crates.io/crates/connectstack):

```toml
[dependencies]
connectstack = "0.1"
tokio = { version = "1", features = ["macros", "rt"] }
```

Optional features: `keychain-macos` (the macOS Keychain as a session store
and password source), `encrypted-file` (encrypted session and password
files), `fit-unzip` (the FIT file from an activity's original download).

Each release also carries `connectstack-X.Y.Z.crate`, the packaged source
of that tag, for anyone who vendors dependencies.

## Logging in

Login is the part that matters most (ADR-0001):

- **One password request per call**, never retried, whatever Garmin answers.
- **A login guard** recorded in the session store before every attempt:
  no unattended login within 6 hours of the last one, 24 hours after a
  failure, 48 hours after a 429. A person's login is held back only by a
  429, and can override it.
- **Refresh first**, the rotated token saved before it is used, under a
  lock shared by every process using the store.
- **MFA in two steps**, which may be two processes.
- **Your app identity:** connectstack ships none of Garmin's app
  identifiers; [docs/app-identity.md](https://github.com/hexbinary/connectstack/blob/main/docs/app-identity.md) shows how to
  fill the file in a minute.

The flow is ported from the Python library
[`garminconnect`](https://github.com/cyberjunky/python-garminconnect)
(MIT); see [docs/login.md](https://github.com/hexbinary/connectstack/blob/main/docs/login.md) and
[`LICENSE-THIRD-PARTY`](https://github.com/hexbinary/connectstack/blob/main/LICENSE-THIRD-PARTY).

## Licence

Licensed under either of [Apache License, Version 2.0](https://github.com/hexbinary/connectstack/blob/main/LICENSE-APACHE) or
[MIT license](https://github.com/hexbinary/connectstack/blob/main/LICENSE-MIT), at your option.
