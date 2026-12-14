# Architecture decision records

One file per decision, numbered. An accepted ADR is never edited: a later ADR
supersedes it and says so.

| ADR | Decides | Status |
|---|---|---|
| [0001](0001-http-login-and-token-lifecycle.md) | HTTP, one-attempt login, token lifecycle, login guard, app identity, prior art, two products | accepted |
| [0002](0002-library-organization-and-endpoints.md) | Module layout, lossless typed views, the endpoints, verified writes, exercise catalog, FIT unzip | accepted |
| [0003](0003-typed-views-are-accessors.md) | Typed views hold Garmin's JSON as it came and offer typed accessors (refines 0002 §2) | accepted |
| [0004](0004-agent-friendly-cli.md) | The command line: commands, output, exit codes, MFA in two steps, password over ssh, runnable undo, cache | accepted |
| [0005](0005-releases.md) | Releases: one tag, GitHub binaries with attestations, crates.io by trusted publishing | accepted |
