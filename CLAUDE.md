# connectstack: project instructions

An unofficial, open-source Rust client and agent-friendly CLI for the Garmin
Connect API, meant for public GitHub and crates.io. The sibling of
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
- **Tests never reach Garmin.** Live checks are opt-in examples the owner runs
  in their own terminal, never in CI; they print shapes and counts, never
  values, and undo every write. A live login needs the owner's go-ahead each
  time.
- **Prior art is credited.** The Python `garminconnect` library (MIT) is the
  reference for login and endpoints; where it informs code, say so in the
  commit or doc. Whether Garmin app client ids may live in the repo is an
  open ADR question; until it is decided, none are committed.
- **Dependencies are minimal and justified,** as in spinstack's
  `docs/practices.md`, and pass `cargo deny check`.
- Decisions go in `docs/adr/` as numbered ADRs; never edit an accepted one.

## Working here
- `make check` must pass before a commit: fmt, clippy (`-D warnings`), nextest
  and doctests, `cargo doc`, `cargo deny`. Nothing merges red.
- Commit by hand with clear messages; no autocommit.
- Over ssh the login Keychain answers -25308; GUI-session work goes through
  `~/personal/fitcoach-v2/scripts/gui-run.sh`.
