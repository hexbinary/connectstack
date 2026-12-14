//! The command line's definition: every command, flag and help text. The
//! `schema` command is generated from this same definition (ADR-0004 §5),
//! so help and schema cannot disagree.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use connectstack::ids::{ActivityId, DeviceId, ScheduleId, WorkoutId};

use crate::config::StoreKind;

/// Garmin Connect from the command line, for AI agents and people.
#[derive(Debug, Parser)]
#[command(
    name = "connectstack",
    version,
    long_about = "Garmin Connect from the command line, for AI agents and people: \
        your own wellness, training, activities, workouts and exercise catalog.\n\n\
        Output is JSON when piped and a table at a terminal. Every failure \
        prints one JSON object on stderr and exits with a fixed code:\n  \
        0 ok · 1 internal · 2 invalid input · 3 login required (ask the user) · \
        4 login cooling down (never retry before `until`) · 5 rate limited · \
        6 not found · 7 write not allowed · 8 write not reflected, or login refused · \
        9 Garmin or network · 10 Garmin changed its responses\n\n\
        Nothing prompts, except `auth login` at a terminal: a human logs in once, \
        then every command runs unattended, renewing its tokens and (with a \
        remembered password) logging in again by itself, never more than the \
        login guard allows.\n\n\
        Not affiliated with, endorsed by or supported by Garmin.",
    after_help = "Examples:\n  \
        connectstack auth status\n  \
        connectstack wellness sleep --date yesterday\n  \
        connectstack activities list --limit 5\n  \
        connectstack activities get 12345678901 --fields all\n  \
        connectstack schema   # every command, flag and exit code, as JSON\n\n\
        `connectstack <command> --help` describes each command.",
    disable_help_subcommand = true
)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub(crate) global: Global,
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// Flags every command takes.
#[derive(Debug, Args)]
pub(crate) struct Global {
    /// Output format. Default: json when stdout is not a terminal, table
    /// when it is.
    #[arg(long, global = true, value_enum, value_name = "FORMAT")]
    pub(crate) format: Option<Format>,

    /// What to print of each result. Default: a short summary. `all`:
    /// Garmin's object exactly as it came. `a,b.c`: those dotted paths in
    /// Garmin's object (applied to each element of a list); an unknown
    /// name is an error listing the valid ones.
    #[arg(long, global = true, value_name = "FIELDS")]
    pub(crate) fields: Option<String>,

    /// Skip the local cache for this command (and store the fresh result).
    /// Results from the cache carry `cached_at`.
    #[arg(long, global = true)]
    pub(crate) fresh: bool,

    /// Refuse every write (exit 7), for an agent meant only to look. Also
    /// set by `"read_only": true` in the settings file.
    #[arg(long, global = true)]
    pub(crate) read_only: bool,
}

/// Every write takes this.
#[derive(Debug, Clone, Args)]
pub(crate) struct WriteFlags {
    /// Show what would change, from a fresh read, without changing
    /// anything.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

/// Writes that replace a whole state take this too.
#[derive(Debug, Clone, Args)]
pub(crate) struct Confirm {
    /// Confirm replacing the whole state. Without it the command refuses
    /// (exit 2); --dry-run needs no confirmation.
    #[arg(long)]
    pub(crate) yes: bool,
}

/// One day.
#[derive(Debug, Clone, Args)]
pub(crate) struct Day {
    /// The day: `YYYY-MM-DD`, `today` or `yesterday` (in this machine's
    /// time zone).
    #[arg(long, default_value = "today", value_name = "DATE")]
    pub(crate) date: String,
}

/// A range of days.
#[derive(Debug, Clone, Args)]
pub(crate) struct Range {
    /// The first day (`YYYY-MM-DD`, `today`, `yesterday`). Default: 29
    /// days before --to.
    #[arg(long, value_name = "DATE")]
    pub(crate) from: Option<String>,
    /// The last day. Default: today.
    #[arg(long, default_value = "today", value_name = "DATE")]
    pub(crate) to: String,
}

/// Time series, left out unless asked for.
#[derive(Debug, Clone, Args)]
pub(crate) struct Samples {
    /// Include the time series (readings through the day or activity).
    #[arg(long)]
    pub(crate) samples: bool,
    /// Keep every Nth reading of the series.
    #[arg(long, default_value_t = 1, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub(crate) every: u32,
}

/// Paging for list commands.
#[derive(Debug, Clone, Args)]
pub(crate) struct Paging {
    /// Items per page.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
    pub(crate) limit: u32,
    /// Which page, from 0. A full page says which flags fetch the next one
    /// (`"next"` in JSON).
    #[arg(long, default_value_t = 0)]
    pub(crate) page: u32,
}

impl Paging {
    /// The flags that fetch the page after this one.
    pub(crate) fn next_flags(&self) -> String {
        let next = self.page.saturating_add(1);
        if self.limit == 10 {
            format!("--page {next}")
        } else {
            format!("--page {next} --limit {}", self.limit)
        }
    }
}

/// How results are printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// One compact JSON value.
    Json,
    /// One JSON value per line; a list prints one item per line.
    Ndjson,
    /// Aligned text for people.
    Table,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Log in, finish an MFA login, check the login, log out.
    #[command(
        long_about = "Log in, finish an MFA login, check the login, log out.\n\n\
            `auth login` is the one step a human does. Afterwards every command \
            renews its tokens by itself, and with --remember logs in again by \
            itself when they die, within the login guard: never within 6 hours \
            of the last login, 24 after a failure, 48 after Garmin's 429."
    )]
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// The account's profile: display name, name, preferences.
    Profile,
    /// The account's settings: units, formats, physical data, sleep times.
    Settings,
    /// The account's devices.
    Devices {
        #[command(subcommand)]
        command: DevicesCommand,
    },
    /// Daily wellness: summary, sleep, HRV, body battery, stress, heart
    /// rate, weigh-ins.
    Wellness {
        #[command(subcommand)]
        command: WellnessCommand,
    },
    /// Training: readiness, status, VO2 max, heart-rate zones.
    Training {
        #[command(subcommand)]
        command: TrainingCommand,
    },
    /// Activities: list, details, laps, exercise sets, the FIT file.
    Activities {
        #[command(subcommand)]
        command: ActivitiesCommand,
    },
    /// Workouts: the library, the calendar, sending to a device.
    Workouts {
        #[command(subcommand)]
        command: WorkoutsCommand,
    },
    /// Garmin's exercise catalog: the names exercise sets and strength
    /// workouts use.
    Exercises {
        #[command(subcommand)]
        command: ExercisesCommand,
    },
    /// [writes] Reverse a write, from the `undo` it printed.
    #[command(
        long_about = "WRITES TO YOUR GARMIN ACCOUNT: performs the `undo` \
            a write printed (in its `write.undo`, or a not_reflected error's \
            `undo`), putting back what that write changed.\n\n\
            --dry-run shows what it would do.",
        after_help = "Examples:\n  \
            connectstack workouts delete 12345 > deleted.json\n  \
            connectstack undo --from deleted.json"
    )]
    Undo {
        /// A JSON file holding a write's report, a `not_reflected` error, or
        /// the undo object itself. `-` reads standard input.
        #[arg(long, value_name = "FILE")]
        from: PathBuf,
        #[command(flatten)]
        write: WriteFlags,
    },
    /// Every command, flag, summary field and exit code, as JSON.
    Schema,
    /// The local cache of results.
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum AuthCommand {
    /// Log in with your Garmin password, once (a human step).
    #[command(
        long_about = "Log in with your Garmin password, once (a human step).\n\n\
            Sends the password exactly once, whatever Garmin answers. Reads it \
            without echo at a terminal, or from standard input with \
            --password-stdin; never from an argument or the environment.\n\n\
            If Garmin asks for a one-time code, this exits 3 with \"mfa\": true \
            and `auth mfa --code CODE` finishes the login, from any shell, \
            within ten minutes.\n\n\
            Refused inside a 429 block (48 hours) unless --force: trying \
            inside Garmin's block extends it.",
        after_help = "Examples:\n  \
            connectstack auth login --identity identity.json --username you@example.com --remember\n  \
            security find-generic-password -s garmin -w | connectstack auth login --username you@example.com --password-stdin"
    )]
    Login {
        /// The app identity file (docs/app-identity.md). Needed the first
        /// time; kept in the settings directory afterwards.
        #[arg(long, value_name = "FILE")]
        identity: Option<PathBuf>,
        /// Your Garmin username (email). Needed the first time.
        #[arg(long, value_name = "EMAIL")]
        username: Option<String>,
        /// Read the password from standard input instead of a prompt.
        #[arg(long)]
        password_stdin: bool,
        /// Keep the password for unattended re-login: in the Keychain, or
        /// encrypted beside the session with --store encrypted.
        #[arg(long)]
        remember: bool,
        /// Where to keep the session: the macOS Keychain (needs a desktop
        /// session) or encrypted files (ssh, Linux). Default: keychain on
        /// macOS at the desktop, encrypted otherwise; then as before.
        #[arg(long, value_enum)]
        store: Option<StoreKind>,
        /// Log in even inside a 429 block. Each try extends Garmin's block.
        #[arg(long)]
        force: bool,
    },
    /// Finish a login that is waiting for its one-time code.
    #[command(after_help = "Examples:\n  \
            connectstack auth mfa --code 123456")]
    Mfa {
        /// The code Garmin sent.
        #[arg(long, value_name = "CODE", required_unless_present = "code_stdin")]
        code: Option<String>,
        /// Read the code from standard input.
        #[arg(long, conflicts_with = "code")]
        code_stdin: bool,
    },
    /// Whether a login is usable, when it expires, and the login guard's
    /// state. Sends nothing to Garmin.
    Status,
    /// Renew the tokens now (they renew by themselves when needed).
    Refresh,
    /// Forget the tokens (and with --forget-password the password). The
    /// login guard's record is kept.
    Logout {
        /// Also delete the remembered password.
        #[arg(long)]
        forget_password: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum DevicesCommand {
    /// The devices registered to the account.
    List,
    /// One device's settings (about 135 fields; use --fields).
    Settings {
        /// The device id, as `devices list` prints it.
        id: DeviceId,
    },
    /// The device that last uploaded.
    LastUsed,
}

#[derive(Debug, Subcommand)]
pub(crate) enum WellnessCommand {
    /// The day's totals: steps, calories, heart rate, stress, body battery.
    #[command(after_help = "Examples:\n  connectstack wellness summary --date yesterday")]
    Summary {
        #[command(flatten)]
        day: Day,
    },
    /// The night's sleep, filed under the day it ended.
    Sleep {
        #[command(flatten)]
        day: Day,
    },
    /// The night's heart-rate variability.
    Hrv {
        #[command(flatten)]
        day: Day,
    },
    /// Body battery: charged, drained, readings.
    BodyBattery {
        #[command(flatten)]
        day: Day,
        #[command(flatten)]
        samples: Samples,
    },
    /// Stress: average, maximum, readings.
    Stress {
        #[command(flatten)]
        day: Day,
        #[command(flatten)]
        samples: Samples,
    },
    /// Heart rate: resting, range, readings.
    HeartRate {
        #[command(flatten)]
        day: Day,
        #[command(flatten)]
        samples: Samples,
    },
    /// Weigh-ins over a range of days.
    WeighIns {
        #[command(flatten)]
        range: Range,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum TrainingCommand {
    /// Training readiness, each time Garmin computed it that day.
    Readiness {
        #[command(flatten)]
        day: Day,
    },
    /// Training status as of the day.
    Status {
        #[command(flatten)]
        day: Day,
    },
    /// VO2 max for each day in the range that has one.
    Vo2max {
        #[command(flatten)]
        range: Range,
    },
    /// Heart-rate zones, per sport.
    Zones,
    /// [writes] Replace every sport's heart-rate zones.
    #[command(
        long_about = "WRITES TO YOUR GARMIN ACCOUNT: replaces every \
            sport's heart-rate zones with those in the file, then reads them \
            back to confirm.\n\n\
            The file holds the list `training zones --fields all` prints, \
            edited. Needs --yes; --dry-run shows the change. Undo: the \
            output's `write.undo` puts the previous zones back.",
        after_help = "Examples:\n  \
            connectstack training zones --fields all > zones.json\n  \
            connectstack training zones-set --from zones.json --yes"
    )]
    ZonesSet {
        /// The zones, as JSON. `-` reads standard input.
        #[arg(long, value_name = "FILE")]
        from: PathBuf,
        #[command(flatten)]
        confirm: Confirm,
        #[command(flatten)]
        write: WriteFlags,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ActivitiesCommand {
    /// Activities, newest first.
    #[command(after_help = "Examples:\n  \
            connectstack activities list --limit 5\n  \
            connectstack activities list --from 2026-01-01 --to 2026-01-31 --type running")]
    List {
        /// Only those started on or after this day.
        #[arg(long, value_name = "DATE")]
        from: Option<String>,
        /// Only those started on or before this day. Default: today, when
        /// --from is given.
        #[arg(long, value_name = "DATE")]
        to: Option<String>,
        /// Only this parent type, e.g. `running`, `cycling`,
        /// `fitness_equipment` (Garmin refuses child types such as
        /// `strength_training`; filter on `type` instead).
        #[arg(long = "type", value_name = "TYPE")]
        activity_type: Option<String>,
        #[command(flatten)]
        paging: Paging,
    },
    /// One activity.
    Get {
        /// The activity id, as `activities list` prints it.
        id: ActivityId,
    },
    /// An activity's recorded samples: metric names and counts by default.
    #[command(after_help = "Examples:\n  \
            connectstack activities details 12345678901 --metrics directHeartRate,directSpeed --every 10")]
    Details {
        /// The activity id.
        id: ActivityId,
        /// Samples to ask Garmin for (it thins the recording to this many).
        #[arg(long, default_value_t = 2000, value_name = "N")]
        max_samples: u32,
        /// Print these metrics' values (Garmin's keys, as the summary lists
        /// them).
        #[arg(long, value_name = "KEYS", value_delimiter = ',')]
        metrics: Vec<String>,
        /// Keep every Nth sample of the metrics printed.
        #[arg(long, default_value_t = 1, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        every: u32,
    },
    /// An activity's laps.
    Splits {
        /// The activity id.
        id: ActivityId,
    },
    /// A strength activity's exercise sets.
    Sets {
        /// The activity id.
        id: ActivityId,
    },
    /// [writes] Replace a strength activity's exercise sets.
    #[command(
        long_about = "WRITES TO YOUR GARMIN ACCOUNT: replaces every \
            exercise set of the activity the file names (`activityId`), then \
            reads them back to confirm.\n\n\
            The file holds what `activities sets ID --fields all` prints, \
            edited; check exercise names with `exercises check`. Needs --yes; \
            --dry-run shows the change. Undo: the output's `write.undo` puts \
            the previous sets back.",
        after_help = "Examples:\n  \
            connectstack activities sets 12345678901 --fields all > sets.json\n  \
            connectstack activities sets-set --from sets.json --yes"
    )]
    SetsSet {
        /// The sets, as JSON. `-` reads standard input.
        #[arg(long, value_name = "FILE")]
        from: PathBuf,
        #[command(flatten)]
        confirm: Confirm,
        #[command(flatten)]
        write: WriteFlags,
    },
    /// Save the FIT file the device recorded (a local file; the account is
    /// not changed).
    Fit {
        /// The activity id.
        id: ActivityId,
        /// Where to write it.
        #[arg(long, value_name = "PATH")]
        out: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum WorkoutsCommand {
    /// The workout library, newest first.
    List {
        #[command(flatten)]
        paging: Paging,
    },
    /// One workout, with its steps.
    Get {
        /// The workout id, as `workouts list` prints it.
        id: WorkoutId,
    },
    /// One calendar entry.
    Scheduled {
        /// The entry's id, as `workouts schedule` prints it.
        id: ScheduleId,
    },
    /// [writes] Add a workout to the library.
    #[command(
        long_about = "WRITES TO YOUR GARMIN ACCOUNT: adds the workout \
            in the file to the library, then reads it back to confirm.\n\n\
            The file holds Garmin's workout JSON (as `workouts get ID --fields \
            all` prints it) without `workoutId`. --dry-run shows it without \
            sending. Undo: the output's `write.undo` deletes it.",
        after_help = "Examples:\n  connectstack workouts create --from intervals.json"
    )]
    Create {
        /// The workout, as JSON. `-` reads standard input.
        #[arg(long, value_name = "FILE")]
        from: PathBuf,
        #[command(flatten)]
        write: WriteFlags,
    },
    /// [writes] Delete a workout from the library.
    #[command(long_about = "WRITES TO YOUR GARMIN ACCOUNT: deletes the workout \
            from the library, then confirms it is gone.\n\n\
            --dry-run shows what would be deleted. Undo: the output's \
            `write.undo` creates it again, with a new id.")]
    Delete {
        /// The workout id.
        id: WorkoutId,
        #[command(flatten)]
        write: WriteFlags,
    },
    /// [writes] Put a workout on the calendar.
    #[command(
        long_about = "WRITES TO YOUR GARMIN ACCOUNT: schedules the \
            workout on the day, then reads the calendar entry back to \
            confirm.\n\n\
            --dry-run shows it without sending. Undo: the output's \
            `write.undo` takes it off the calendar.",
        after_help = "Examples:\n  connectstack workouts schedule 12345 --date 2026-03-01"
    )]
    Schedule {
        /// The workout id.
        id: WorkoutId,
        /// The day (`YYYY-MM-DD`, `today`, `yesterday`).
        #[arg(long, value_name = "DATE")]
        date: String,
        #[command(flatten)]
        write: WriteFlags,
    },
    /// [writes] Take a workout off the calendar (it stays in the library).
    #[command(long_about = "WRITES TO YOUR GARMIN ACCOUNT: removes the \
            calendar entry, then confirms it is gone. The workout stays in \
            the library.\n\n\
            --dry-run shows what would be removed. Undo: the output's \
            `write.undo` schedules it again, as a new entry.")]
    Unschedule {
        /// The calendar entry's id.
        id: ScheduleId,
        #[command(flatten)]
        write: WriteFlags,
    },
    /// [writes] Send a workout to a device (unverified).
    #[command(long_about = "WRITES TO YOUR GARMIN ACCOUNT: queues the workout \
            for the device's next sync (the device last used, unless \
            --device).\n\n\
            NOT VERIFIED: Garmin offers no read of a device's queue, so the \
            output says `\"verified\": false`. There is no undo; the workout \
            reaches the watch at its next sync.")]
    Send {
        /// The workout id.
        id: WorkoutId,
        /// The device id, as `devices list` prints it. Default: the device
        /// last used.
        #[arg(long, value_name = "ID")]
        device: Option<DeviceId>,
        #[command(flatten)]
        write: WriteFlags,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ExercisesCommand {
    /// Exercises whose name contains the words, ignoring case.
    #[command(after_help = "Examples:\n  connectstack exercises search \"bench press\"")]
    Search {
        /// Words to look for, e.g. `bench press`.
        term: String,
        #[command(flatten)]
        paging: Paging,
    },
    /// Whether the catalog has a category (and an exercise in it): exits 0
    /// if it does, 6 if not.
    #[command(
        after_help = "Examples:\n  connectstack exercises check BENCH_PRESS BARBELL_BENCH_PRESS"
    )]
    Check {
        /// Garmin's category key, e.g. `BENCH_PRESS`.
        category: String,
        /// Garmin's exercise key, e.g. `BARBELL_BENCH_PRESS`.
        name: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum CacheCommand {
    /// The cache's size and entries' ages.
    Status,
    /// Empty the cache.
    Clear,
}
