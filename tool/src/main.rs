//! `kbl-tool`: sets up what a Felix Agents run needs on Felix.
//!
//! ```text
//! kbl-tool run create demo --goal "Review PR 12" --budget-usd 5 --workers 4
//! ```

mod agents;
mod arch;
mod backup;
mod code;
mod experiment;
mod felix;
mod members;
mod mutation;
mod pilot;
mod prices;
mod replay;
mod revert;
mod run;
mod source;
mod teams;

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use kbl_core::codec::Codec;
use kbl_core::names::{Resources, RunId, WORKERS_GROUP};
use kbl_core::work::{ReadError, WORK_EVENTS, read};
use kbl_core::work_fold::{Spend, State};

use felix::{Outcome, Session, Target};
use run::NewRun;

#[derive(Parser)]
#[command(version, about = "Set up Felix for a Felix Agents run")]
struct Cli {
    #[command(flatten)]
    target: TargetArgs,
    #[command(subcommand)]
    command: Command,
}

/// Where Felix is. The defaults match the development stack in `dev/`.
#[derive(Args)]
struct TargetArgs {
    #[arg(long, env = "KBL_TENANT", default_value = "agents")]
    tenant: String,
    #[arg(long, env = "KBL_NAMESPACE", default_value = "default")]
    namespace: String,
    #[arg(
        long,
        env = "KBL_FELIX_CONTROL_PLANE",
        default_value = "http://127.0.0.1:8443"
    )]
    control_plane: String,
    /// The development IdP, which signs `agents-admin` in.
    #[arg(long, env = "KBL_IDP", default_value = "http://127.0.0.1:9400")]
    idp: String,
    /// An ID token for the tenant, used instead of asking the development IdP.
    #[arg(long, env = "KBL_ID_TOKEN", hide_env_values = true)]
    id_token: Option<String>,
    /// The broker's QUIC address.
    #[arg(long, env = "KBL_FELIX_BROKER", default_value = "127.0.0.1:5000")]
    broker: String,
    /// The PEM file the broker's certificate is trusted from.
    #[arg(
        long,
        env = "KBL_FELIX_CA_FILE",
        default_value = "dev/state/broker-cert.pem"
    )]
    broker_ca: String,
    /// The name in the broker's certificate.
    #[arg(long, env = "KBL_FELIX_BROKER_NAME", default_value = "localhost")]
    broker_name: String,
}

#[derive(Subcommand)]
enum Command {
    /// Work with runs.
    #[command(subcommand)]
    Run(RunCommand),
    /// Read the work tracker's log.
    #[command(subcommand)]
    Work(WorkCommand),
    /// Set up the organization that holds teams, and back up its log.
    #[command(subcommand)]
    Org(OrgCommand),
    /// Work with teams.
    #[command(subcommand)]
    Team(TeamCommand),
    /// Import prices for the models agents report usage for.
    #[command(subcommand)]
    Prices(PricesCommand),
    /// Add, list and revoke a team's agents on the tracker.
    #[command(subcommand)]
    Agent(agents::AgentCommand),
    /// Add an ingest worker to a team on the tracker.
    #[command(subcommand)]
    Ingest(agents::IngestCommand),
    /// Give or take a team member's role on the tracker.
    #[command(subcommand)]
    Member(members::MemberCommand),
    /// Set up an upstream source for the ingest worker.
    #[command(subcommand)]
    Source(source::SourceCommand),
    /// Check or print the architecture files under `architecture/`.
    #[command(subcommand)]
    Arch(arch::ArchCommand),
    /// Check in CI that a test fails without the change it guards.
    RevertCheck(revert::RevertArgs),
    /// Check in CI that a mutation report scores at least a minimum.
    MutationGate(mutation::MutationArgs),
    /// Turn a SCIP index into the call-graph file CI writes to `kbl-index`.
    CodeIndex(code::IndexArgs),
    /// Print the `code_analysis_read` ingest writes for a call-graph file and
    /// a feature's code links, to check the one on the log.
    CodeEdges(code::EdgesArgs),
}

#[derive(Subcommand)]
enum OrgCommand {
    /// Create the organization's namespace, streams and grants. Safe to run again.
    Init(teams::InitArgs),
    /// Write `org.events` to a backup file. See docs/backup-restore.md.
    Export(backup::ExportArgs),
    /// Load a backup file into an empty `org.events`.
    Import(backup::ImportArgs),
    /// Print the digest of `org.events`, to compare two logs.
    Digest(backup::DigestArgs),
}

#[derive(Subcommand)]
enum TeamCommand {
    /// Create a team's namespace and grants, then ask the tracker to serve it.
    Create(teams::CreateTeamArgs),
}

#[derive(Subcommand)]
enum PricesCommand {
    /// Write `price_set` records from a price table, skipping prices already in effect.
    Import(prices::ImportArgs),
}

#[derive(Subcommand)]
enum WorkCommand {
    /// Print `work.events`, one JSON record per line.
    Log,
    /// Fold `work.events` and print what claims cost, in micro-dollars, per
    /// root, reviewer tier and repo.
    Spend,
    /// Write `work.events` to a backup file. See docs/backup-restore.md.
    Export(backup::ExportArgs),
    /// Load a backup file into an empty `work.events`.
    Import(backup::ImportArgs),
    /// Fold `work.events` and print the fold's digest, to compare two logs.
    Digest(backup::DigestArgs),
    /// Print the Metrics tab's numbers for a window as JSON or CSV. Read-only.
    Metrics(experiment::MetricsArgs),
    /// Print the factory scorecard for a window as JSON, Markdown or CSV. Read-only.
    Scorecard(experiment::scorecard::ScorecardArgs),
    /// Print the KBL builds KBL pilot's criteria for a window: raw counts, percentages, untested ones. Read-only.
    Pilot(pilot::PilotArgs),
    /// Replay a candidate policy over the log and print what would have differed. Read-only.
    Replay(replay::ReplayArgs),
}

#[derive(Subcommand)]
enum RunCommand {
    /// Create a run's streams, caches and `workers` group, and log `run_started`.
    Create(CreateArgs),
    /// Print a run's log, one JSON record per line.
    Log {
        /// The run's id.
        run: String,
    },
}

#[derive(Args)]
struct CreateArgs {
    /// The run's id: 1 to 64 letters, digits, `-` or `_`.
    run: String,
    #[arg(long)]
    goal: String,
    /// The most the run may spend, in dollars, such as 5 or 0.25.
    #[arg(long = "budget-usd", value_parser = run::parse_budget, value_name = "DOLLARS")]
    budget_micros: u64,
    /// How many workers the run lists, named w1, w2 and so on.
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=run::MAX_WORKERS as i64))]
    workers: u32,
    /// The OIDC issuer the run's identities sign in with. Defaults to --idp.
    #[arg(long)]
    issuer: Option<String>,
    /// The subject, at that issuer, of a person who may watch the run. Repeatable.
    #[arg(long = "viewer", value_name = "SUBJECT")]
    viewers: Vec<String>,
}

fn main() -> Result<()> {
    kbl_core::legacy_env::adopt();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(serve())
}

async fn serve() -> Result<()> {
    let cli = Cli::parse();
    let target = Target {
        tenant: cli.target.tenant,
        namespace: cli.target.namespace,
        control_plane: cli.target.control_plane.trim_end_matches('/').to_owned(),
        idp: cli.target.idp.trim_end_matches('/').to_owned(),
        id_token: cli.target.id_token,
        broker: cli.target.broker,
        broker_ca: cli.target.broker_ca,
        broker_name: cli.target.broker_name,
    };
    match cli.command {
        Command::Run(RunCommand::Create(args)) => create(target, args).await,
        Command::Run(RunCommand::Log { run }) => log(target, &run).await,
        Command::Work(WorkCommand::Log) => print_stream(target, WORK_EVENTS).await,
        Command::Work(WorkCommand::Spend) => print_spend(target).await,
        Command::Work(WorkCommand::Export(args)) => {
            backup::export(backup::Log::Work, target, args).await
        }
        Command::Work(WorkCommand::Import(args)) => {
            backup::import(backup::Log::Work, target, args).await
        }
        Command::Work(WorkCommand::Metrics(args)) => experiment::metrics(target, args).await,
        Command::Work(WorkCommand::Scorecard(args)) => {
            experiment::scorecard::scorecard(target, args).await
        }
        Command::Work(WorkCommand::Pilot(args)) => pilot::pilot(target, args).await,
        Command::Work(WorkCommand::Replay(args)) => replay::replay(target, args).await,
        Command::Work(WorkCommand::Digest(args)) => {
            backup::digest(backup::Log::Work, target, args).await
        }
        Command::Org(OrgCommand::Export(args)) => {
            backup::export(backup::Log::Org, target, args).await
        }
        Command::Org(OrgCommand::Import(args)) => {
            backup::import(backup::Log::Org, target, args).await
        }
        Command::Org(OrgCommand::Digest(args)) => {
            backup::digest(backup::Log::Org, target, args).await
        }
        Command::Org(OrgCommand::Init(args)) => teams::org_init(target, args).await,
        Command::Team(TeamCommand::Create(args)) => teams::team_create(target, args).await,
        Command::Prices(PricesCommand::Import(args)) => prices::import(target, args).await,
        Command::Agent(command) => agents::run(&target.namespace, command).await,
        Command::Ingest(command) => agents::run_ingest(&target.namespace, command).await,
        Command::Member(command) => members::run(&target.namespace, command).await,
        Command::Source(command) => source::run(command),
        Command::Arch(arch::ArchCommand::History(args)) => arch::history::run(args).await,
        Command::Arch(command) => arch::run(command),
        Command::RevertCheck(args) => revert::run(args),
        Command::MutationGate(args) => mutation::run(args),
        Command::CodeIndex(args) => code::run_index(args),
        Command::CodeEdges(args) => code::run_edges(args),
    }
}

async fn create(target: Target, args: CreateArgs) -> Result<()> {
    let run = NewRun {
        run: RunId::new(&args.run).map_err(|e| anyhow::anyhow!("{e}"))?,
        goal: args.goal,
        budget_micros: args.budget_micros,
        workers: args.workers,
    };
    let resources = run.resources();
    let started = run.started(now_ms()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let roles = run::grants::roles(&target.tenant, &target.namespace, &run)?;
    let issuer = args
        .issuer
        .unwrap_or_else(|| target.idp.clone())
        .trim_end_matches('/')
        .to_owned();

    let target_namespace = target.namespace.clone();
    let session = Session::sign_in(target).await?;
    // Connect first: creating the resources spends the run id, so every
    // failure we can see coming has to happen before it.
    let broker = session.broker().await?;
    match session.create_resources(&run::batch(&resources)).await? {
        Outcome::AllNew => {}
        Outcome::NoneNew => bail!(
            "run {} already exists. Pick another id; a run is never created twice.",
            args.run
        ),
        Outcome::Mixed => bail!(
            "some of run {}'s resources already existed, so it is now incomplete. Pick another id.",
            args.run
        ),
    }
    broker
        .create_group(&resources.tasks(), WORKERS_GROUP)
        .await?;
    run::grants::grant(&session, &roles, &issuer, &args.viewers)
        .await
        .context("the run's resources exist, but its roles are incomplete. Pick another id")?;
    let offset = broker
        .publish(&resources.log(), started.encode())
        .await
        .context("the run's resources exist, but run_started may not have been written")?;

    println!(
        "created run {} ({} resources)",
        args.run,
        resources.all().len()
    );
    println!(
        "  log      {} (run_started at offset {offset})",
        resources.log()
    );
    println!("  tasks    {} (group {WORKERS_GROUP})", resources.tasks());
    let names: Vec<_> = roles.iter().map(|role| role.name.as_str()).collect();
    println!(
        "  roles    {}, each for subject {}/{}/<role> at {issuer}",
        names.join(", "),
        target_namespace,
        args.run
    );
    Ok(())
}

async fn log(target: Target, run: &str) -> Result<()> {
    let run = RunId::new(run).map_err(|e| anyhow::anyhow!("{e}"))?;
    print_stream(target, &Resources::new(run).log()).await
}

async fn print_stream(target: Target, stream: &str) -> Result<()> {
    let broker = Session::sign_in(target).await?.broker().await?;
    for (_, payload) in broker.read_all(stream).await? {
        println!("{}", String::from_utf8_lossy(&payload));
    }
    Ok(())
}

async fn print_spend(target: Target) -> Result<()> {
    let broker = Session::sign_in(target).await?.broker().await?;
    let records = broker.read_all(WORK_EVENTS).await?;
    println!("{}", serde_json::to_string_pretty(&spend(&records)?)?);
    Ok(())
}

/// The fold's spend over `records`.
fn spend(records: &[(u64, Vec<u8>)]) -> Result<Spend> {
    Ok(fold_log(records)?.spend())
}

/// Folds `records`. A record of a newer format than this build reads stops it,
/// since every total after it would be short.
pub(crate) fn fold_log(records: &[(u64, Vec<u8>)]) -> Result<State> {
    let mut state = State::default();
    for (offset, payload) in records {
        match read(payload) {
            Ok(rec) => state.apply(*offset, &rec),
            Err(ReadError::Newer { v }) => {
                bail!("work.events has a format {v} record at offset {offset}; update kbl-tool")
            }
            // Not a record, so nothing the fold would take.
            Err(ReadError::Malformed(_)) => {}
        }
    }
    Ok(state)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests;
