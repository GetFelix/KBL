//! `member add` and `member remove`: the decider grant, written by the tracker
//! to `org.events`. See docs/design/feature-spaces.md, "Who may do what".

use anyhow::{Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::agents::{TrackerArgs, send};

#[derive(Subcommand)]
pub(crate) enum MemberCommand {
    /// Grant a member the decider role, for some repos or all of them.
    Add(AddArgs),
    /// End a member's decider role. They stay in the team.
    Remove(RemoveArgs),
}

/// The roles `member` writes today. Others come with adding people.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Role {
    Decider,
}

#[derive(Args)]
pub(crate) struct AddArgs {
    /// The person, as named in the team.
    person: String,
    #[arg(long, value_enum)]
    role: Role,
    /// A source the grant covers, such as `github:GetFelix/felix`. Repeat it
    /// for more. Without one the grant covers every source of the team.
    #[arg(long = "repo")]
    repos: Vec<String>,
    #[command(flatten)]
    tracker: TrackerArgs,
}

#[derive(Args)]
pub(crate) struct RemoveArgs {
    person: String,
    #[arg(long, value_enum)]
    role: Role,
    #[command(flatten)]
    tracker: TrackerArgs,
}

pub(crate) async fn run(namespace: &str, command: MemberCommand) -> Result<()> {
    let http = reqwest::Client::new();
    match command {
        MemberCommand::Add(args) => {
            let Role::Decider = args.role;
            let req = http
                .post(args.tracker.team_url(namespace, "members"))
                .json(&add_body(&args));
            let body = send(req, &args.tracker).await?;
            println!("{}", added_line(&args, &body));
        }
        MemberCommand::Remove(args) => {
            let Role::Decider = args.role;
            if args.person.contains('/') {
                bail!("a person is a name, not a path");
            }
            let tail = format!("members/{}/decider", args.person);
            let req = http.delete(args.tracker.team_url(namespace, &tail));
            let body = send(req, &args.tracker).await?;
            let line = match body["changed"].as_bool() {
                Some(true) => format!("{} is no longer a decider", args.person),
                _ => format!("{} was not a decider", args.person),
            };
            println!("{line}");
        }
    }
    Ok(())
}

pub(crate) fn add_body(args: &AddArgs) -> Value {
    json!({ "person": args.person, "role": "decider", "repos": args.repos })
}

pub(crate) fn added_line(args: &AddArgs, body: &Value) -> String {
    let scope = if args.repos.is_empty() {
        "every repo of the team".to_owned()
    } else {
        args.repos.join(", ")
    };
    match body["changed"].as_bool() {
        Some(true) => format!("{} is a decider on {scope}", args.person),
        _ => format!("{} was already a decider on {scope}", args.person),
    }
}
