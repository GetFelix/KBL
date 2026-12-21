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

/// Refuses a write about `sources` unless none of them is leased, or `claim`
/// names one of the leased ones at the epoch `worker` holds it at now. A
/// source no connection of the team serves has no lease, so nothing to fence.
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
    let Some(leased) = org.with_view(|state, _| state.leased_sources(team)) else {
        return Err(Box::new(crate::http::org_unavailable()));
    };
    let needed: Vec<&String> = sources
        .iter()
        .filter_map(|s| leased.get(&s.to_ascii_lowercase()))
        .collect();
    if needed.is_empty() {
        return Ok(());
    }
    let stale = || {
        Box::new(refused(
            StatusCode::CONFLICT,
            "this worker does not hold the source's current lease",
            "stale_lease",
        ))
    };
    let Some(claim) = claim else {
        return Err(stale());
    };
    let Ok(instance) = Key::new(claim.instance.clone()) else {
        return Err(stale());
    };
    let me = leases::member(worker, &instance);
    for source in needed {
        let Some(epoch) = claim
            .epochs
            .iter()
            .find(|(s, _)| s.eq_ignore_ascii_case(source))
            .map(|(_, e)| *e)
        else {
            continue;
        };
        match call.tracker().source_lease(source).await {
            Ok(Some((l, _))) if l.holder.as_deref() == Some(&me) && l.epoch == epoch => {
                return Ok(());
            }
            Ok(_) => {}
            Err(_) => {
                return Err(Box::new(refused(
                    StatusCode::BAD_GATEWAY,
                    "could not read the source's lease",
                    "felix_unavailable",
                )));
            }
        }
    }
    Err(stale())
}
