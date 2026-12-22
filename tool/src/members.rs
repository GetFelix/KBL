//! `member add` and `member remove`: a member's role and decider grant, written
//! by the tracker to `org.events`. See docs/design.md, "Roles inside a team".

use anyhow::{Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::agents::{TrackerArgs, send};

#[derive(Subcommand)]
pub(crate) enum MemberCommand {
    /// Give a person a role in the team, or a member the decider grant, for
    /// some repos or all of them. A new person's token is printed once.
    Add(AddArgs),
    /// Take a person out of the team, or with `--role decider` end only their
    /// decider grant.
    Remove(RemoveArgs),
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Role {
    Viewer,
    Reviewer,
    Triager,
    Admin,
    Decider,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Reviewer => "reviewer",
            Self::Triager => "triager",
            Self::Admin => "admin",
            Self::Decider => "decider",
        }
    }
}

#[derive(Args)]
pub(crate) struct AddArgs {
    /// The person's name.
    person: String,
    #[arg(long, value_enum)]
    role: Role,
    /// A source the role covers, such as `github:GetFelix/felix`. Repeat it
    /// for more. Without one it covers every source of the team.
    #[arg(long = "repo")]
    repos: Vec<String>,
    #[command(flatten)]
    tracker: TrackerArgs,
}

#[derive(Args)]
pub(crate) struct RemoveArgs {
    person: String,
    /// `decider` ends that grant alone. Without it the person leaves the team.
    #[arg(long, value_enum)]
    role: Option<Role>,
    #[command(flatten)]
    tracker: TrackerArgs,
}

pub(crate) async fn run(namespace: &str, command: MemberCommand) -> Result<()> {
    let http = reqwest::Client::new();
    match command {
        MemberCommand::Add(args) => {
            let req = http
                .post(args.tracker.team_url(namespace, "members"))
                .json(&add_body(&args));
            let body = send(req, &args.tracker).await?;
            println!("{}", added_line(&args, &body));
            if let Some(token) = body["token"].as_str() {
                println!("{}'s token, shown once: {token}", args.person);
            }
        }
        MemberCommand::Remove(args) => {
            if args.person.contains('/') {
                bail!("a person is a name, not a path");
            }
            let tail = match args.role {
                None => format!("members/{}", args.person),
                Some(Role::Decider) => format!("members/{}/decider", args.person),
                Some(_) => bail!("leave out --role to take a person out of the team"),
            };
            let req = http.delete(args.tracker.team_url(namespace, &tail));
            let body = send(req, &args.tracker).await?;
            let changed = body["changed"].as_bool() == Some(true);
            println!("{}", removed_line(&args.person, args.role, changed));
        }
    }
    Ok(())
}

fn removed_line(person: &str, role: Option<Role>, changed: bool) -> String {
    match (role, changed) {
        (Some(_), true) => format!("{person} is no longer a decider"),
        (Some(_), false) => format!("{person} was not a decider"),
        (None, true) => format!("{person} is no longer in the team"),
        (None, false) => format!("{person} was not in the team"),
    }
}

pub(crate) fn add_body(args: &AddArgs) -> Value {
    json!({ "person": args.person, "role": args.role.name(), "repos": args.repos })
}

pub(crate) fn added_line(args: &AddArgs, body: &Value) -> String {
    let scope = if args.repos.is_empty() {
        "every repo of the team".to_owned()
    } else {
        args.repos.join(", ")
    };
    let role = args.role.name();
    let article = if args.role == Role::Admin { "an" } else { "a" };
    match body["changed"].as_bool() {
        Some(true) => format!("{} is {article} {role} on {scope}", args.person),
        _ => format!("{} was already {article} {role} on {scope}", args.person),
    }
}
