# connectstack

An unofficial Rust client and agent-friendly command-line tool for the Garmin
Connect API: daily wellness, activities and their details, original FIT
downloads, exercise sets and workouts. Own data only.

**Not affiliated with, endorsed by or supported by Garmin.** Garmin has no
public API for an individual's data; this talks to the same private endpoints
as the Garmin Connect apps, and can break whenever they change.

Status: the login and session core is built, tested against a mock server,
and verified once against Garmin (login, refresh and an API read, with
plain rustls; see [docs/login.md](docs/login.md)). Endpoints and the
command-line tool come next. Decisions are recorded in
[`docs/adr/`](docs/adr/).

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
  identifiers; [docs/app-identity.md](docs/app-identity.md) shows how to
  fill the file in a minute.

The flow is ported from the Python library
[`garminconnect`](https://github.com/cyberjunky/python-garminconnect)
(MIT); see [docs/login.md](docs/login.md) and `LICENSE-THIRD-PARTY`.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.
