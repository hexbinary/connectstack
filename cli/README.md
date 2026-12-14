# connectstack-cli

`connectstack`: Garmin Connect from the command line, for AI agents and
people, built on the [connectstack](https://github.com/hexbinary/connectstack/blob/main/README.md) library. Your own
wellness, training, activities, workouts and Garmin's exercise catalog.

**Not affiliated with, endorsed by or supported by Garmin.**

```sh
# Once, by a human (docs/app-identity.md makes identity.json):
connectstack auth login --identity identity.json --username you@example.com --remember

# Then, unattended:
connectstack wellness sleep --date yesterday
connectstack activities list --limit 5
connectstack activities get 12345678901 --fields all
connectstack schema    # every command, flag, summary field and exit code
```

- JSON when piped, a table at a terminal; a short summary by default,
  Garmin's whole object with `--fields all`, chosen paths with
  `--fields a.b,c`.
- Every failure is one JSON object on stderr with a fixed exit code that
  says what to do (`connectstack --help`).
- Writes are marked `[writes]`, read back to confirm, rehearsable with
  `--dry-run`, refused with `--read-only`, logged locally, and print a
  runnable `undo` (`connectstack undo --from FILE`).
- Logins are guarded: never more than one password request per command,
  and no unattended login within 6 hours of the last, 24 after a
  failure, 48 after a 429.

Install: [the main README](https://github.com/hexbinary/connectstack/blob/main/README.md#install). Design:
[ADR-0004](https://github.com/hexbinary/connectstack/blob/main/docs/adr/0004-agent-friendly-cli.md).
