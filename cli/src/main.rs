//! `connectstack`: an agent-friendly command line for the Garmin Connect
//! API, built on the connectstack library (ADR-0004).
//!
//! Data goes to stdout (JSON when piped), every failure to stderr as one
//! JSON object with a fixed exit code, and nothing ever prompts except
//! `auth login` at a terminal.

mod args;
mod auth;
mod cache;
mod catalog;
mod config;
mod dates;
mod fail;
mod output;
mod paths;
mod read;
mod schema;
mod session;
mod view;
mod write;

use std::process::ExitCode;

use clap::Parser as _;

use crate::args::{ActivitiesCommand, Command, TrainingCommand, WorkoutsCommand};
use crate::fail::CliError;

fn main() -> ExitCode {
    let cli = match args::Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => return fail::from_clap(&err),
    };
    let fields = match view::Fields::parse(cli.global.fields.as_deref()) {
        Ok(fields) => fields,
        Err(err) => return err.report(),
    };
    let out = output::Output::new(cli.global.format, fields);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => return CliError::internal(format!("starting the runtime: {err}")).report(),
    };
    match runtime.block_on(run(cli.command, &cli.global, &out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => err.report(),
    }
}

/// Whether a command writes to the account.
fn writes(command: &Command) -> bool {
    matches!(
        command,
        Command::Undo { .. }
            | Command::Training {
                command: TrainingCommand::ZonesSet { .. }
            }
            | Command::Activities {
                command: ActivitiesCommand::SetsSet { .. }
            }
            | Command::Workouts {
                command: WorkoutsCommand::Create { .. }
                    | WorkoutsCommand::Delete { .. }
                    | WorkoutsCommand::Schedule { .. }
                    | WorkoutsCommand::Unschedule { .. }
                    | WorkoutsCommand::Send { .. }
            }
    )
}

async fn run(
    command: Command,
    global: &args::Global,
    out: &output::Output,
) -> Result<(), CliError> {
    if let Command::Schema = command {
        out.object(&schema::document());
        return Ok(());
    }
    let paths = paths::Paths::resolve()?;
    match command {
        Command::Auth { command } => return auth::run(command, &paths, out).await,
        Command::Cache { command } => {
            match command {
                args::CacheCommand::Status => out.object(&cache::status(&paths)),
                args::CacheCommand::Clear => {
                    let removed = cache::clear(&paths)
                        .map_err(|err| CliError::local("emptying the cache", &err))?;
                    out.object(&serde_json::json!({ "cleared": removed }));
                }
            }
            return Ok(());
        }
        _ => {}
    }
    let config = config::Config::load(&paths)?
        .ok_or_else(|| CliError::login_required("not logged in on this machine"))?;
    let client = session::client(&config, &paths, false)?;

    if writes(&command) {
        let writer = write::Writer {
            client: &client,
            paths: &paths,
            out,
            read_only: config.read_only || global.read_only,
        };
        return match command {
            Command::Undo { from, write } => writer.undo(&from, write.dry_run).await,
            Command::Training { command } => writer.training(command).await,
            Command::Activities { command } => writer.activities(command).await,
            Command::Workouts { command } => writer.workouts(command).await,
            _ => Err(CliError::internal("unhandled write")),
        };
    }

    let cache = cache::Cache::new(&paths, &config.username, global.fresh);
    let reader = read::Reader {
        client: &client,
        cache: &cache,
        out,
    };
    match command {
        Command::Profile => reader.profile().await,
        Command::Settings => reader.settings().await,
        Command::Devices { command } => reader.devices(command).await,
        Command::Wellness { command } => reader.wellness(command).await,
        Command::Training { command } => reader.training(command).await,
        Command::Activities { command } => reader.activities(command).await,
        Command::Workouts { command } => reader.workouts(command).await,
        Command::Exercises { command } => reader.exercises(command).await,
        _ => Err(CliError::internal("unhandled command")),
    }
}
