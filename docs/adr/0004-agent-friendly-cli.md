# ADR-0004 · An agent-friendly command line

**Status:** accepted (2026-12-14) · **Decides:** the shape of
connectstack's command-line tool. Follows spinstack ADR-0003 (the same
author's accepted design for the same problem) in everything this ADR
does not change; the differences are Garmin's: the login guard, two-step
MFA, the app identity file, a password usable over ssh, and verified
writes that carry their undo.

## Context

The library (ADR-0001 to ADR-0003) covers the login, every read and write
fitcoach relies on, and the exercise catalog, each checked live. An AI
agent with a shell cannot use it without writing Rust; a command line
closes that gap. An agent is its first user, a human second, so the
reasons in spinstack ADR-0003's context apply unchanged: context is the
budget, errors must say what to do, an agent retries, and it must never
hold a secret.

## Decisions

### 1. A workspace member, binary `connectstack`

`connectstack-cli` in `cli/`, binary `connectstack`, as spinstack's. The
library takes no CLI dependencies; the CLI's are measured and listed in
`docs/practices.md`, and are spinstack CLI's (clap with the same
features, rpassword, sha2) at the same versions.

### 2. Commands: noun then verb, one per library action

| Command | Library |
|---|---|
| `auth login` · `auth mfa` · `auth status` · `auth refresh` · `auth logout` | §6 |
| `profile` · `settings` | `social_profile`, `user_settings` |
| `devices list` · `devices settings ID` · `devices last-used` | devices |
| `wellness summary` · `sleep` · `hrv` · `body-battery` · `stress` · `heart-rate` `--date D` | wellness |
| `wellness weigh-ins --from D --to D` | `weigh_ins` |
| `training readiness` · `status` `--date D` · `training vo2max --from --to` · `training zones` | training |
| `training zones-set --from FILE` [writes] | `set_hr_zones` |
| `activities list` · `get ID` · `details ID` · `splits ID` · `sets ID` | activities |
| `activities sets-set --from FILE` [writes] | `set_exercise_sets` |
| `activities fit ID --out PATH` | `original_file` (writes a local file only) |
| `workouts list` · `get ID` · `scheduled ID` | workouts |
| `workouts create --from FILE` · `delete ID` · `schedule ID --date D` · `unschedule ID` · `send ID [--device ID]` [writes] | workouts |
| `exercises search TERM` · `exercises check CATEGORY [NAME]` | exercises |
| `undo --from FILE` [writes] | `Client::undo` |
| `schema` · `cache status` · `cache clear` | §5, §8 |

Ids are accepted exactly as output prints them, so one command's output
feeds the next. `--date` defaults to today in the system's time zone;
`yesterday` and `today` are accepted.

No raw `get_json` command: it cannot tell whose data a path reads
(ADR-0002 §3).

### 3. Output: small by default, everything on request

As spinstack ADR-0003 §3: JSON when piped, a table at a terminal,
`--format json|ndjson|table`; lists as `{"items": [...], "next": ...}`;
data on stdout, errors on stderr.

- **Default view:** a few named values per command, from the library's
  accessors (sleep: date, score, duration, stage minutes; an activity:
  id, name, type, start, duration, distance, heart rate). Units in the
  name (`duration_s`, `distance_m`, `weight_kg`).
- **`--fields all`** prints Garmin's object as it came (ADR-0003: lossless),
  and **`--fields a.b,c`** picks dotted paths in it. Unknown paths are an
  error listing the top-level names.
- **Time series** (heart rate, stress, body battery, activity samples)
  are left out unless asked: `--samples`, thinned with `--every N`.

### 4. Errors and exit codes

One JSON object on stderr, a fixed code, nothing ever prompts (§6's
`auth login` at a terminal excepted).

| Exit | `error` | Carries | The agent should |
|---|---|---|---|
| 0 | — | — | — |
| 2 | `invalid_input` | which flag, why | fix the command |
| 3 | `login_required` | `mfa`; hint: a human runs `connectstack auth login` (or `auth mfa --code`) | stop and ask the user |
| 4 | `login_cooling_down` | `until`, `reason` | stop; never retry before then |
| 5 | `rate_limited` | `retry_after_s` | wait, then retry a read once; never a write |
| 6 | `not_found` | what | check the id |
| 7 | `write_not_allowed` | read-only mode | stop and ask the user |
| 8 | `not_reflected` · `login_rejected` · `login_blocked` | expected / found and the `undo`; Garmin's refusal | read again; for a write, run its `undo` if it must be reverted |
| 9 | `upstream` · `network` | status, no body | retry later |
| 10 | `decode` · `archive` | the field path / reason | report it: Garmin changed something |
| 1 | `internal` | — | report it |

No message holds a secret, a token, a username or a response body.

### 5. `schema` and help

As spinstack ADR-0003 §5: `connectstack schema` describes every command,
flag, default view, output shape, exit code, and for writes `writes`,
`changes`, `undo`; generated from the parser's definitions; help and
schema checked against committed copies in tests.

### 6. Secrets and the login

- **App identity** (ADR-0001 §10): `auth login --identity FILE` copies the
  file into the CLI's settings directory once; `docs/app-identity.md`
  says how to make it.
- **`auth login`** is the one human step: password from the terminal
  without echo, or `--password-stdin`. Never an argument or environment
  variable. It honours the login guard: inside a 429 block it refuses
  unless `--force`.
- **MFA in two steps:** `auth login` exits 3 with `"mfa": true` and says
  where the code went; `auth mfa --code CODE` (or `--code-stdin`) finishes
  it within ten minutes, from any shell.
- **`--remember`** keeps the password for unattended re-login:
  - in a GUI session on macOS, in the Keychain (`KeychainPassword`), with
    the session in the Keychain too;
  - **elsewhere (ssh, Linux), sealed in an encrypted file** beside the
    encrypted session, under the same key in its own owner-only file.
    *(Departure from spinstack ADR-0003 §6, which keeps no password
    outside the Keychain: connectstack exists to log in again unattended,
    and its owner works over ssh.)*
- With a remembered password, every command logs in again by itself when
  the refresh token dies, within the login guard (ADR-0001 §6).
- `auth status` reports whether tokens are stored and when they expire,
  the last login attempt, whether MFA is pending, whether a password is
  remembered, and until when an unattended login would be refused. No
  command prints a token or the password.

### 7. Writes: allowed, unmistakable, rehearsable, recorded, undoable

As spinstack ADR-0003 §7: allowed by default; `read_only` in the settings
or `--read-only` refuses them (exit 7); help opens with `WRITES TO YOUR
GARMIN ACCOUNT:`; output starts with a `"write"` object (`performed`,
`action`, `changed`, `before`, `after`, `verified`, `undo`); `--dry-run`
reads the current state and shows what would change; whole-state
replacements (`training zones-set`, `activities sets-set`) need `--yes`;
every write is appended to a local audit log (time, command, ids,
outcome; no values).

Connectstack's addition: **the undo is runnable.** A write prints its
`undo` as JSON, and `connectstack undo --from FILE` performs it, so
`… > done.json` then `connectstack undo --from done.json` reverses a
write. A write that read back wrong exits 8 with the same `undo`.

`workouts send` is marked unverified in its help and output (Garmin
offers no read of a device's queue, ADR-0002 §6).

### 8. Local cache

As spinstack ADR-0003 §8, with Garmin's lifetimes:

| What | Kept for |
|---|---|
| An activity, its details, splits and FIT file | until evicted (a finished activity does not change; sets are dropped on `sets-set`) |
| Wellness and training for days before yesterday | 24 hours (Garmin revises recent days as devices sync) |
| Yesterday's and today's | 5 minutes |
| Profile, settings, devices, zones, workouts | 1 hour, dropped on any write to them |
| The exercise catalog | 7 days |
| Schedule entries | never (writes read them back) |

Owner-only, no secrets, `cached_at` in output, `--fresh` to bypass.

### 9. Tests

As spinstack ADR-0003 §10: the binary against wiremock through hidden
host overrides; every exit code tested; schema and help compared with
committed copies. Live checks stay examples, run as CLAUDE.md allows.

## Consequences

- The repository becomes a two-crate workspace; CI covers both.
- New dependencies in the CLI only, spinstack CLI's at its versions.
- The library gains an encrypted password file (feature
  `encrypted-file`).
- The output shapes, field names and exit codes become a promise to
  agents.

## Resolved in review (2026-12-14)

a. The password may be remembered outside the Keychain, sealed in an
   encrypted file whose key is in its own owner-only file, for ssh and
   Linux (§6).
b. Otherwise spinstack's CLI design stands.
