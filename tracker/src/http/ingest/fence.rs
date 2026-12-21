//! The epoch fence on what a leased worker writes: state, status and records.
//! Design: docs/design/sources.md#state-leases-and-workers.

use std::collections::BTreeMap;

use kbl_core::names::Key;
use serde::Deserialize;

use super::leases;
use crate::felix::Broker;
use crate::http::{Call, Response, StatusCode, refused};

/// The leases a write says it is made under.
#[derive(Deserialize)]
pub(super) struct Claim {
    instance: String,
    /// Source id to the epoch the worker holds it at.
    epochs: BTreeMap<String, u64>,
}

/// Refuses a write about `sources` unless none of them has ever been leased,
/// or `claim` names one of the leased ones at the epoch `worker` holds it at
/// now. A source no connection of the team serves has no lease, and one no
/// worker has taken has no epoch, so there is nothing to fence.
pub(super) async fn check<B: Broker>(
    call: &Call<B>,
    worker: &Key,
    claim: Option<&Claim>,
    sources: &[String],
) -> Result<(), Box<Response>> {
    let Some(org) = call.teams.org().map(|o| o.org.clone()) else {
        return Ok(());
    };
    let team = call.team.name();
    let Some(connected) = org.with_view(|state, _| state.leased_sources(team)) else {
        return Err(Box::new(crate::http::org_unavailable()));
    };
    let me = claim.and_then(|c| {
        let instance = Key::new(c.instance.clone()).ok()?;
        Some((leases::member(worker, &instance), &c.epochs))
    });
    let mut fenced = false;
    for source in sources
        .iter()
        .filter_map(|s| connected.get(&s.to_ascii_lowercase()))
    {
        let lease = match call.tracker().source_lease(source).await {
            Ok(Some((l, _))) => l,
            Ok(None) => continue,
            Err(_) => {
                return Err(Box::new(refused(
                    StatusCode::BAD_GATEWAY,
                    "could not read the source's lease",
                    "felix_unavailable",
                )));
            }
        };
        fenced = true;
        let held = me.as_ref().is_some_and(|(me, epochs)| {
            lease.holder.as_deref() == Some(me.as_str())
                && epochs
                    .iter()
                    .any(|(s, e)| s.eq_ignore_ascii_case(source) && *e == lease.epoch)
        });
        if held {
            return Ok(());
        }
    }
    if !fenced {
        return Ok(());
    }
    Err(Box::new(refused(
        StatusCode::CONFLICT,
        "this worker does not hold the source's current lease",
        "stale_lease",
    )))
}
