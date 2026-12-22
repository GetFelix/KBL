//! A run's Felix roles: the grant table in docs/design.md, as RBAC policies and
//! the principals they are assigned to.

use anyhow::Result;
use kbl_core::names::{AgentName, Resources, WORKERS_GROUP};
use serde_json::{Value, json};

use super::NewRun;
use crate::felix::{Session, policy, principal};

/// Felix lets `stream.subscribe` work a stream's consumer groups unless the
/// principal is granted particular groups there. The viewer is granted this
/// one, which no worker reads, so it cannot take or settle a worker's task.
const VIEWER_GROUP: &str = "viewer";

const PUBLISH: &str = "stream.publish";
const SUBSCRIBE: &str = "stream.subscribe";
const CONSUME: &str = "group.consume";
const READ: &str = "cache.read";
const WRITE: &str = "cache.write";

#[derive(Debug, Clone, Copy)]
enum Kind<'a> {
    Planner,
    Worker(&'a AgentName),
    Runtime,
    Viewer,
}

/// One role of a run and the identity it is made for.
#[derive(Debug)]
pub(crate) struct Role {
    /// `planner`, `w1`, `runtime` or `viewer`.
    pub(crate) name: String,
    /// The OIDC subject of the run's own identity for this role.
    pub(crate) subject: String,
    role: String,
    policies: Vec<Value>,
}

/// The roles of `run`: one per agent, then the runtime's and the viewers'.
pub(crate) fn roles(tenant: &str, namespace: &str, run: &NewRun) -> Result<Vec<Role>> {
    let resources = run.resources();
    let mut kinds = Vec::new();
    let agents = run.agents()?;
    for agent in &agents {
        kinds.push((
            agent.name.as_str(),
            if agent.role == "planner" {
                Kind::Planner
            } else {
                Kind::Worker(&agent.name)
            },
        ));
    }
    kinds.push(("runtime", Kind::Runtime));
    kinds.push(("viewer", Kind::Viewer));

    let id = resources.run().as_str();
    Ok(kinds
        .into_iter()
        .map(|(name, kind)| {
            // No name holds a `.` or a `/`, so two runs never share a role or a subject.
            let role = format!("role:kbl-run.{namespace}.{id}.{name}");
            let policies = grants(tenant, namespace, &resources, kind)
                .into_iter()
                .map(|(object, action)| policy(&role, &object, action))
                .collect();
            Role {
                name: name.to_owned(),
                subject: format!("{namespace}/{id}/{name}"),
                role,
                policies,
            }
        })
        .collect())
}

/// What one role may do, as (object, action).
fn grants(
    tenant: &str,
    namespace: &str,
    run: &Resources,
    kind: Kind<'_>,
) -> Vec<(String, &'static str)> {
    let stream = |name: String| format!("stream:{tenant}/{namespace}/{name}");
    let cache = |name: String| format!("cache:{tenant}/{namespace}/{name}");
    let group = |group: &str| format!("group:{tenant}/{namespace}/{}/{group}", run.tasks());
    let log = stream(run.log());
    let tasks = stream(run.tasks());
    let msgs = stream(run.msgs());
    let board = cache(run.board());
    let leases = cache(run.leases());
    let alive = cache(run.alive());
    let results = cache(run.results());
    let blobs = cache(run.blobs());
    let spend = cache(run.spend());

    match kind {
        Kind::Planner => vec![
            (log, PUBLISH),
            (tasks, PUBLISH),
            (msgs.clone(), PUBLISH),
            (msgs, SUBSCRIBE),
            (format!("{board}/plan-*"), WRITE),
            (board, READ),
            (leases, WRITE),
            (alive, READ),
            (results, READ),
            (blobs.clone(), WRITE),
            (blobs, READ),
            (spend, READ),
        ],
        Kind::Worker(name) => vec![
            (log, PUBLISH),
            (group(WORKERS_GROUP), CONSUME),
            (msgs.clone(), PUBLISH),
            (msgs, SUBSCRIBE),
            (format!("{board}/{name}-*"), WRITE),
            (format!("{board}/shared-*"), WRITE),
            (board, READ),
            (leases, WRITE),
            (results.clone(), WRITE),
            // A claim looks for a result before it hands a task to the model.
            (results, READ),
            (blobs.clone(), WRITE),
            (blobs, READ),
            (spend, READ),
        ],
        Kind::Runtime => vec![
            (log, PUBLISH),
            (alive, WRITE),
            (blobs.clone(), WRITE),
            (blobs, READ),
            (spend, WRITE),
        ],
        Kind::Viewer => vec![
            (log, SUBSCRIBE),
            (tasks, SUBSCRIBE),
            (group(VIEWER_GROUP), CONSUME),
            (msgs, SUBSCRIBE),
            (board, READ),
            (leases, READ),
            (alive, READ),
            (results, READ),
            (blobs, READ),
            (spend, READ),
        ],
    }
}

/// Creates the roles in Felix and assigns each to its identity at `issuer`.
/// The viewers' role also goes to each of `viewers`, subjects at the same issuer.
pub(crate) async fn grant(
    session: &Session,
    roles: &[Role],
    issuer: &str,
    viewers: &[String],
) -> Result<()> {
    let token = session.exchange("felix-controlplane").await?;
    for role in roles {
        for body in &role.policies {
            session
                .control_plane_post(&token, "rbac/policies", body, "grant a run's role")
                .await?;
        }
        let mut subjects = vec![&role.subject];
        if role.name == "viewer" {
            subjects.extend(viewers);
        }
        for subject in subjects {
            let body = json!({ "user": principal(issuer, subject), "role": role.role });
            session
                .control_plane_post(&token, "rbac/groupings", &body, "assign a run's role")
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;
