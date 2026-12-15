# connectstack: project instructions

An unofficial, open-source Rust client and agent-friendly CLI for the Garmin
Connect API, public on GitHub (`hexbinary/connectstack`) and crates.io
(`connectstack`, `connectstack-cli`). The sibling of
`~/workspace/spinstack` (Peloton): follow its conventions unless an ADR here
says otherwise. Read `README.md`, then `docs/adr/`.

## Rules
- **Login is the product.** Reliable, unattended token refresh and re-login
  without a human is the reason this crate exists. Never loop a login: repeated
  logins get the account blocked for about 48 hours.
- **Neutral naming.** The crate is `connectstack`. "Garmin" appears only to say
  what the crate talks to, with the not-affiliated notice. No logos.
- **Own data only.** Nothing that reads another member's data.
- **Fixtures are synthetic.** Never commit a captured response from a real
  account, a HAR file, a real user id, name, timestamp or location.
- **Tests never reach Garmin.** Live checks are opt-in examples, never in CI;
  they print shapes and counts, never values, and undo every write.
- **Who runs live checks** (owner's decisions, 2026-12-14): Claude may run
  read-only checks and write checks that undo themselves, with the library
  examples (saved session in `~/.config/connectstack/`, no password source)
  or the `connectstack` CLI. A password login typed by a human is the
  owner's alone.
- **Checks that could log in need permission.** The CLI has the remembered
  password, so a check could trigger its one guarded unattended login when
  the tokens die. Run such checks only with the owner's permission; a
  permission given in a session lasts for the rest of that session,
  otherwise ask first. Without it, run CLI checks only while `auth status`
  shows tokens well before expiry or unattended logins blocked.
- **Prior art is credited.** The Python `garminconnect` library (MIT) is the
  reference for login and endpoints; where it informs code, say so in the
  commit or doc. No Garmin app identifier (client ids, user agents, app
  headers) is ever committed: the caller supplies them (ADR-0001 §10).
- **Dependencies are minimal and justified** (`docs/practices.md`, after
  spinstack's), and pass `cargo deny check`.
- Decisions go in `docs/adr/` as numbered ADRs; never edit an accepted one.

## Working here
- `make check` must pass before a commit: fmt, clippy (`-D warnings`), nextest
  and doctests, `cargo doc`, `cargo deny`. Nothing merges red.
- Commit by hand with clear messages; no autocommit.
- **Releases** follow `docs/releasing.md` (ADR-0005), every step of
  "Every release" including the README's `V=` line. When the owner says to
  release, Claude prepares the release commit, pushes it and, once CI is
  green, pushes the tag: that makes only a draft. Publishing the draft is the owner's (it publishes both
  crates to crates.io by trusted publishing; no token is ever handled),
  unless the owner asks Claude to. Check `git branch` first: a manual
  publish can leave the checkout detached on a tag.
- **The owner's `connectstack` is the crates.io release** in
  `~/.cargo/bin` (`cargo install connectstack-cli --locked`), not a local
  build. Live CLI checks with it test the release; to check unreleased
  code live, run `cargo run -p connectstack-cli --release --` (same
  saved session and guard). After a release, offer to upgrade it.
- Over ssh the login Keychain answers -25308; run Keychain work in the
  desktop login session (the owner has a script that does this).
