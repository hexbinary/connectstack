# ADR-0001 · HTTP, login, token lifecycle and protecting the account

**Status:** accepted (2026-12-14) · **Decides:** how connectstack talks to
Garmin Connect, logs in with no human present, keeps and refreshes tokens,
and makes sure it can never get the account blocked. Follows spinstack's
ADR-0001 and ADR-0002 except where it says otherwise.

## Context

Garmin has no public API for an individual's data. The Connect apps log in
through Garmin's SSO and then call `connectapi.garmin.com` with a bearer
token. What is known, from the Python `garminconnect` library (0.3.16, MIT,
`client.py`) and from fitcoach's use of it since 2026-09:

- **The mobile login is one JSON request.** `POST sso.garmin.com/mobile/api/login`
  with the iOS app's SSO client id, username and password answers
  `responseStatus.type` = `SUCCESSFUL` (with a CAS service ticket),
  `MFA_REQUIRED`, `INVALID_USERNAME_PASSWORD` or `CAPTCHA_REQUIRED`, or an
  HTTP 403/429 from Cloudflare. No HTML, no CSRF scraping.
- **The ticket becomes a "DI" OAuth2 token** at
  `diauth.garmin.com/di-oauth2-service/oauth/token` (form POST, Basic auth
  with a DI client id, a Garmin-specific grant type). The access token is a
  JWT that lives about 29 hours and names its own client id; the refresh
  token **rotates**.
- **Refresh** is a form POST to the same URL, `grant_type=refresh_token`.
  No password, no MFA.
- **API calls** are plain HTTPS with `Authorization: Bearer` and the
  Android app's headers. `garminconnect` sends them with plain `requests`:
  no TLS impersonation is needed for reads and writes.
- **Cloudflare fingerprints TLS on the SSO host** since early 2026 (why
  `garth` died). `garminconnect` therefore sends the login, and the refresh
  when it can, through `curl_cffi` impersonating Safari or Chrome. Whether a
  plain rustls client is refused is **not known**: fitcoach has `curl_cffi`
  installed, so it has never tried without.
- **Repeated logins get the account and client id 429-blocked for about 48
  hours.** `garminconnect` makes this worse: its `login()` runs five
  strategies, and three of them rotate through several TLS fingerprints, so
  one call can send the password up to eleven times. Only a wrong password
  or MFA stops the chain; a 429, a 403 or a captcha falls through to the next
  strategy.
- **MFA** state is the SSO session cookies from the login response plus the
  MFA method; the code is posted to `/mobile/api/mfa/verifyCode`, which
  answers with a service ticket like a login does.

connectstack exists to make this login reliable with no human. The owner's
account has no MFA, so unattended password re-login is possible for them;
other users may have MFA.

## Decisions

### 1. reqwest with rustls, async, as spinstack

`reqwest` (`default-features = false`, `rustls`, `json`, `form`), tokio, one
internal HTTP module, `wiremock` in tests, async only. Same reasons as
spinstack ADR-0001 §1–2. All hosts (SSO, DI auth, API) are builder settings
with defaults, so tests point at a mock server.

### 2. One login strategy, one password attempt per call

connectstack implements **the mobile JSON flow only**: login → service
ticket → DI token → one verifying read (`userprofile-service/socialProfile`,
which also gives the display name the API needs in some paths).

- **The password is sent at most once per call.** Any answer other than
  `SUCCESSFUL` or `MFA_REQUIRED` ends the call with an error: no next
  strategy, no other fingerprint, no retry.
- The service-ticket exchange may try the configured DI client ids in order
  (a ticket exchange is not a password attempt), but stops at the first 429.
- The widget and portal flows (HTML pages, CSRF tokens, cookie walks) are
  not implemented. If Garmin ever closes the mobile flow, a new ADR adds a
  replacement; it does not add a chain.

Departure from `garminconnect`, on purpose: its chain trades the account's
safety for a better chance of a token. Here a failed login is cheap (a
human or a later run tries again) and a blocked account is expensive.

### 3. TLS impersonation only if a live probe shows it is needed

Default build: rustls for everything. Before any more code, **one live login
run by the owner** (`examples/probe.rs`, §9) answers the question. Then:

- **Plain rustls works** for login and refresh → no impersonation, ever,
  until Garmin changes; this ADR's consequences stand as written.
- **Refused** (403 or a Cloudflare challenge on the SSO host) → an optional
  Cargo feature `impersonate` routes only the login, MFA and refresh
  requests through a client that mimics a mobile browser's TLS handshake
  (candidates: `wreq`; it builds BoringSSL from C and is heavy, which is why
  it would be optional and measured first). API calls stay on rustls either
  way. That would be a second ADR, with the measured crate count.

### 4. Tokens: the library owns the lifecycle

As spinstack ADR-0001 §4, adapted:

- `TokenSet` = DI access token, refresh token, DI client id, expiry (read
  from the JWT's `exp`, without verifying the signature; it is our own
  token, used only to schedule a refresh).
- A `TokenStore` trait (load, save, lock), with `MemoryStore`, `FileStore`
  (0600, atomic rename, `std::fs::File::lock` on a sibling lock file),
  `KeychainStore` (feature `keychain-macos`, `security-framework`) and
  `EncryptedFileStore` (feature `encrypted-file`, AES-256-GCM via
  `aws-lc-rs`), exactly as spinstack ADR-0002 §3–4.
- Refresh 15 minutes before expiry. One refresh at a time in the process;
  across processes, under the store's lock, re-reading the store first.
- **The rotated token set is saved before it is used.** If the save fails,
  the call fails.
- On a 401 from the API: refresh once, retry the request once.

### 5. Unattended re-login, at most once, never in a loop

When the refresh token is refused (400 `invalid_grant` or 401 from DI auth):

1. If a `PasswordSource` is configured and the **login guard** (§6) allows
   it, log in once (§2) and save the tokens.
2. Otherwise return `Error::LoginRequired`.

`PasswordSource` as spinstack: `KeychainPassword` (macOS), or a closure the
caller supplies. Never a plain file.

### 6. The login guard, persisted in the store

Every password attempt, attended or not, is recorded in the token store
(time and outcome) before the request is sent, so a crash mid-login still
counts. Unattended logins are refused, with `Error::LoginCoolingDown
{ until }`, when:

| Last attempt | Unattended login refused for |
|---|---|
| any attempt, even successful | 6 hours (a floor: a token that keeps dying cannot turn into a login per run) |
| rejected password, captcha, 403, unexpected answer | 24 hours |
| 429 | 48 hours, Garmin's known block |

An explicit `login_with_password` (a human at `auth login`) is not blocked
by the first two rows; during a 429 cooldown it refuses unless the caller
passes `force`, because trying inside a block extends it. A successful
login clears the 24 and 48 hour rows, not the 6 hour floor. Lengths are
builder settings with these defaults.

### 7. MFA in two invocations

`login_with_password` returns `LoginOutcome::MfaRequired { method }` and
saves an `MfaContinuation` (the SSO session cookies, the method, a creation
time) in the token store, sealed like the tokens. `complete_mfa(code)`
loads it, posts the code once, exchanges the ticket, saves the tokens and
deletes the continuation. A continuation older than 10 minutes is deleted
and refused. A wrong code is `Error::MfaRejected` and leaves the
continuation for a second try. An unattended re-login that meets MFA
records it, returns `Error::LoginRequired { mfa: true }`, and does not
retry until a human completes it.

This path can only be tested against a mock: the owner's account has no
MFA. The docs say so until someone verifies it live.

### 8. Pacing and API retries

At least 500 ms between requests from one client. On a 429 from the API:
one retry after `Retry-After`, or 60 s when absent (fitcoach's value); a
second 429 is `Error::RateLimited`. A 429 from SSO or DI auth is never
retried (§2, §6). No quota headers exist to read.

### 9. The live probe

`examples/probe.rs`, run only by the owner in their own terminal, with
their go-ahead each time:

1. Reads the password from the Keychain (or the terminal without echo).
2. Checks the login guard; refuses inside a cooldown.
3. Sends **one** mobile login with plain rustls; then the ticket exchange,
   one refresh, and one API read.
4. Prints only shapes: each step's HTTP status, the `responseStatus.type`
   value, whether a Cloudflare challenge page came back, token lifetimes in
   hours, the JSON field names of the API read. Never a token, id, name or
   value.
5. Saves the tokens to connectstack's own store, so the login is not wasted
   and later endpoint work starts from it.

connectstack logs in as its own session, separate from fitcoach's: never
importing fitcoach's token, because two programs sharing one rotating
refresh token log each other out.

### 10. App identity: the caller supplies it

The flow needs values that identify Garmin's own apps: the iOS SSO client
id and service URL, the DI client ids, the Android user agent and
`X-Garmin-*` headers. They are public in `garminconnect`'s MIT source.
None of them is in the repository.

- The builder requires an `AppIdentity` holding them and fails to build
  without one. The CLI reads it from its config file, filled once at
  setup (`auth setup` or by hand).
- `docs/app-identity.md` says exactly where to find each value: which
  constant in which file of `garminconnect`'s published source, and what
  each is for, so a user fills the config in a couple of minutes. It
  names constants, never values.
- The `probe` example and the tests take them from the caller and from
  synthetic stand-ins respectively.

Why: spinstack's rule for Peloton's client id, and the reversible choice.
Values committed to a public repository stay in its history; if the rule
is relaxed later, a new ADR adds defaults.

### 11. Prior art: `garminconnect`, under its MIT licence

The flow in §2, §4 and §7 follows `garminconnect` (MIT, Copyright (c)
2020-2026 Ron Klinkien). Its licence allows reuse, copying and
modification on one condition: its copyright and permission notice go
with every copy of a substantial portion. So:

- `docs/login.md` describes the flow step by step and credits
  `garminconnect`, with the version it was read from.
- Code translated closely from it (request shapes, the order of steps,
  response handling) is allowed. Each such Rust file says so in its module
  docs, and `LICENSE-THIRD-PARTY` holds the full MIT notice. That file is
  in the published crate's `include` list.
- Commits that port a piece name it ("ported from garminconnect 0.3.16,
  `Client._do_mobile_login`").
- The departures in §2 and §6 are ours and are documented as such.

This replaces spinstack's clean-room rule for this crate, as CLAUDE.md
already says. connectstack's own licence (MIT OR Apache-2.0) is unchanged:
MIT-licensed parts can be distributed under both.

### 12. Two products, one dependency stack with spinstack

connectstack ships what spinstack does:

1. **The library**, `connectstack`, at the repository root.
2. **An agent-friendly CLI**, `connectstack-cli` (binary `connectstack`),
   a workspace member, shaped after spinstack ADR-0003; its own ADR
   (ADR-0002 here) fixes the commands, output and exit codes.

A native application may later use both connectstack and spinstack. So
connectstack uses **the same crates as spinstack, at compatible versions**
wherever they serve the same purpose (reqwest 0.13 with rustls, tokio,
serde, jiff, secrecy, thiserror, base64, url, security-framework,
aws-lc-rs; clap and rpassword in the CLI), so an application depending on
both compiles each crate once. A crate spinstack does not use needs a
reason in `docs/practices.md` that says why spinstack's choice does not
fit. Dependabot keeps both moving; a version bump in one is checked
against the other.

## Consequences

- MSRV stays 1.89. Direct dependencies admitted, each added to a
  `docs/practices.md` table (written when the code lands) with its measured
  cost: `reqwest`, `tokio`, `serde`, `serde_json`, `serde_path_to_error`,
  `thiserror`, `secrecy`, `zeroize`, `tracing`, `url`, `base64` (JWT
  payload), `jiff`; optional `security-framework`, `aws-lc-rs`; dev-only
  `wiremock`, `tempfile`.
- One `Error`, `#[non_exhaustive]`: `LoginRequired { mfa }`,
  `LoginRejected`, `LoginBlocked` (captcha/403), `LoginCoolingDown { until }`,
  `MfaRejected`, `RateLimited`, `NotFound`, `Decode`, `Store`, `Upstream`.
  No response bodies, tokens or usernames in any message, with tests.
- Every login, refresh and MFA request goes through one module, so the
  optional `impersonate` transport (§3), if the probe calls for it, swaps
  in there and nowhere else.
- The order of work: this ADR → auth core with mock-server tests → probe →
  one live login → endpoints → ADR-0002 (the CLI) → CLI.
- A second machine sharing one store is not supported.

## Resolved in review (2026-12-14)

a. App identity: supplied by the caller for now; the docs make the values
   easy to find (§10).
b. Reimplementing `garminconnect`'s flow: yes, as its MIT licence allows,
   with its notice kept (§11).
c. Cooldowns: 6 h floor, 24 h after a failure, 48 h after a 429 (§6).
d. Impersonation: acceptable behind an optional feature if the probe shows
   it is needed; the probe decides (§3).
e. Visibility and publishing: left to a release ADR.
f. Added in review: two products (library and CLI), and the same
   dependency stack as spinstack where possible, for a later application
   using both (§12).
