//! The person routes of a feature space (docs/design/feature-spaces.md#routes).
//! Each finds the caller's role here and leaves the check against the feature
//! (owner, closed, numbers, version) to the tracker, under its core lock, so a
//! refused call writes nothing.

use kbl_core::org::Role;
use kbl_core::work::{DocKind, DocRole, RelKind, ThreadKind};

use super::*;
use crate::tracker::features::{EdgeAct, FeatureAct, NewFeature};

/// The caller's person and role in the call's team: an org admin by token,
/// then the role the org log grants. With an org log a token-file person with
/// no role there has none, so a revoked person stays revoked, as in
/// `sources.rs#who`. Without an org log a person of the team's token file is
/// an org admin, as `/v1/me` says.
pub(super) fn role_of<B: Broker>(
    call: &Call<B>,
    headers: &HeaderMap,
) -> Result<(Key, Role), Box<Response>> {
    let person = call.person().map_err(|d| Box::new(denied(d)))?;
    if bearer(headers).is_some_and(|t| call.teams.org_admin(t).is_some()) {
        return Ok((person, Role::OrgAdmin));
    }
    let granted = match call.teams.org() {
        Some(o) => o.org.role_in(call.team.name(), &person),
        None => call.team.has_file_person(&person).then_some(Role::OrgAdmin),
    };
    match granted {
        Some(role) => Ok((person, role)),
        None => Err(Box::new(refused(
            StatusCode::FORBIDDEN,
            "this call is for a person of the team",
            "not_a_team_person",
        ))),
    }
}

pub(super) fn not_member() -> Response {
    refused(
        StatusCode::CONFLICT,
        "that person is not in this team",
        "not_member",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateBody {
    title: String,
    repo: String,
    /// The source the repo is read through. Defaults to `github`.
    source: Option<String>,
    owner: Option<Key>,
    upstream: Option<String>,
    items: Option<u32>,
    max_depth: Option<u8>,
}

pub(super) async fn create<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<CreateBody>,
) -> Response {
    let (person, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    let owner = b.owner.unwrap_or_else(|| person.clone());
    if !call.teams.is_member(&call.team, &owner) {
        return not_member();
    }
    let new = NewFeature {
        title: b.title,
        source: b.source.unwrap_or_else(|| "github".into()),
        repo: b.repo,
        owner,
        upstream: b.upstream,
        items: b.items,
        max_depth: b.max_depth,
    };
    reply(
        call.keyed(rk, call.tracker().feature_create(person, role, new))
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FeatureBody {
    feature: ItemId,
}

/// The page's data and what the caller may do on it. Any person of the team reads it.
pub(super) async fn get<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<FeatureBody>,
) -> Response {
    let (person, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    // Read from the org log, never from the body, as the write routes do.
    let decider = (call.teams.org()).and_then(|o| o.org.decider_in(call.team.name(), &person));
    reply(
        call.tracker()
            .feature_get_for(&b.feature, &person, role, decider.as_deref())
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SpecCopyBody {
    feature: ItemId,
    commit: String,
}

/// The copy ingest stored of the spec at one of the feature's published
/// commits, for the page's diff. Any person of the team reads it, as the page
/// that names the commit; it writes nothing.
pub(super) async fn spec_copy<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<SpecCopyBody>,
) -> Response {
    if let Err(res) = role_of(&call, &headers) {
        return *res;
    }
    reply(
        call.tracker()
            .feature_spec_copy(&b.feature, &b.commit)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DocTextBody {
    feature: ItemId,
    doc: u32,
}

/// The text ingest stored of a linked doc at its newest read, for the editor to
/// start from. Any person of the team reads it, as the docs list that names the
/// doc; it writes nothing.
pub(super) async fn doc_text<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<DocTextBody>,
) -> Response {
    if let Err(res) = role_of(&call, &headers) {
        return *res;
    }
    reply(call.tracker().feature_doc_text(&b.feature, b.doc).await)
}

/// How many feature ids `mine` answers with at most.
const MINE_CAP: usize = 200;

/// The open features the caller owns, holds unfinished work under, or may decide.
/// Any person of the team asks; the answer is only theirs, read from the token's
/// person and the org log, never the body. It also says the caller's role and
/// whether they may create a feature.
pub(super) async fn mine<B: Broker>(call: Call<B>, headers: HeaderMap) -> Response {
    let (person, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    let decider = (call.teams.org()).and_then(|o| o.org.decider_in(call.team.name(), &person));
    reply(
        (call.tracker())
            .feature_mine(&person, role, decider.as_deref(), MINE_CAP)
            .await
            .map(|(features, truncated)| {
                // The dashboard shows "New feature" from this; the create route decides again.
                json!({
                    "features": features,
                    "truncated": truncated,
                    "role": role,
                    "create": role >= Role::Triager,
                })
            }),
    )
}

/// Runs `act` on `feature` for the caller. A commit or accept refused because
/// the ruling set moved answers with the set as it is now, so the person can
/// see what changed before committing again.
async fn act<B: Broker>(
    call: &Call<B>,
    headers: &HeaderMap,
    rk: Option<RequestKey>,
    feature: ItemId,
    act: FeatureAct,
) -> Response {
    let (person, role) = match role_of(call, headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    // Read from the org log, never from the body.
    let decider = (call.teams.org()).and_then(|o| o.org.decider_in(call.team.name(), &person));
    if let FeatureAct::Owner { owner } = &act
        && !call.teams.is_member(&call.team, owner)
    {
        return not_member();
    }
    let done = call
        .keyed(
            rk,
            call.tracker()
                .feature_act(person, role, decider, &feature, act),
        )
        .await;
    let moved = matches!(&done, Err(Error::Refused { why }) if why == "rulings_moved");
    let mut res = reply(done);
    if moved && let Ok(now) = call.tracker().feature_get(&feature).await {
        let body = json!({
            "error": "refused: rulings_moved",
            "why": "rulings_moved",
            "version": now["version"],
            "rulings": now["rulings"],
            "current": now["current"],
        });
        res = (StatusCode::CONFLICT, Json(body)).into_response();
    }
    res
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OwnerBody {
    feature: ItemId,
    owner: Key,
}

pub(super) async fn owner<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<OwnerBody>,
) -> Response {
    let owner = FeatureAct::Owner { owner: b.owner };
    act(&call, &headers, rk, b.feature, owner).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkBody {
    feature: ItemId,
    repo: String,
    path: String,
}

pub(super) async fn link_spec<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<LinkBody>,
) -> Response {
    let link = FeatureAct::LinkSpec {
        repo: b.repo,
        path: b.path,
    };
    act(&call, &headers, rk, b.feature, link).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PublishBody {
    feature: ItemId,
    commit: String,
    #[serde(default)]
    covers: Vec<u32>,
    /// Ask for a new `split` item; the first commit of a spec opens one anyway.
    #[serde(default)]
    resplit: bool,
}

pub(super) async fn publish<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<PublishBody>,
) -> Response {
    let publish = FeatureAct::Publish {
        commit: b.commit,
        covers: b.covers,
        resplit: b.resplit,
    };
    act(&call, &headers, rk, b.feature, publish).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApprovePlanBody {
    feature: ItemId,
    /// The gated `split` item whose plan starts.
    split: ItemId,
}

pub(super) async fn approve_plan<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ApprovePlanBody>,
) -> Response {
    let approve = FeatureAct::ApprovePlan { split: b.split };
    act(&call, &headers, rk, b.feature, approve).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ThreadBody {
    feature: ItemId,
    kind: ThreadKind,
    text: String,
    reply_to: Option<u32>,
}

pub(super) async fn thread<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ThreadBody>,
) -> Response {
    let entry = FeatureAct::Thread {
        kind: b.kind,
        text: b.text,
        reply_to: b.reply_to,
    };
    act(&call, &headers, rk, b.feature, entry).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResolveBody {
    feature: ItemId,
    entry: u32,
}

pub(super) async fn resolve<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ResolveBody>,
) -> Response {
    let resolve = FeatureAct::Resolve { entry: b.entry };
    act(&call, &headers, rk, b.feature, resolve).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CommitBody {
    feature: ItemId,
    title: String,
    text: String,
    expected_version: u64,
    /// Writes the ruling an accept reserved, when its own did not land.
    from_proposal: Option<u32>,
    /// Built items this ruling invalidates; none by default.
    #[serde(default)]
    affects: Vec<ItemId>,
    /// Links between components it decides, by their lifted ids.
    #[serde(default)]
    edges: Vec<kbl_core::architecture::Edge>,
}

pub(super) async fn commit<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<CommitBody>,
) -> Response {
    let commit = FeatureAct::Commit {
        title: b.title,
        text: b.text,
        expected_version: b.expected_version,
        supersedes: None,
        from_proposal: b.from_proposal,
        affects: b.affects,
        edges: b.edges,
    };
    act(&call, &headers, rk, b.feature, commit).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SupersedeBody {
    feature: ItemId,
    supersedes: u32,
    title: String,
    text: String,
    expected_version: u64,
    #[serde(default)]
    affects: Vec<ItemId>,
    /// The new ruling's links. The old one's are not carried over.
    #[serde(default)]
    edges: Vec<kbl_core::architecture::Edge>,
}

pub(super) async fn supersede<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<SupersedeBody>,
) -> Response {
    let commit = FeatureAct::Commit {
        title: b.title,
        text: b.text,
        expected_version: b.expected_version,
        supersedes: Some(b.supersedes),
        from_proposal: None,
        affects: b.affects,
        edges: b.edges,
    };
    act(&call, &headers, rk, b.feature, commit).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProposeBody {
    feature: ItemId,
    title: String,
    text: String,
    /// The heading slug of the spec section the proposal is about.
    section: Option<String>,
    #[serde(default)]
    edges: Vec<kbl_core::architecture::Edge>,
}

pub(super) async fn propose<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ProposeBody>,
) -> Response {
    let propose = FeatureAct::Propose {
        title: b.title,
        text: b.text,
        section: b.section,
        edges: b.edges,
    };
    act(&call, &headers, rk, b.feature, propose).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AcceptBody {
    feature: ItemId,
    proposal: u32,
    expected_version: u64,
    /// An edited text to commit instead of the proposal's.
    text: Option<String>,
    #[serde(default)]
    affects: Vec<ItemId>,
    /// Links to commit instead of the proposal's.
    edges: Option<Vec<kbl_core::architecture::Edge>>,
}

pub(super) async fn accept<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<AcceptBody>,
) -> Response {
    let accept = FeatureAct::Accept {
        proposal: b.proposal,
        expected_version: b.expected_version,
        text: b.text,
        affects: b.affects,
        edges: b.edges,
    };
    act(&call, &headers, rk, b.feature, accept).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RejectBody {
    feature: ItemId,
    proposal: u32,
    reason: String,
}

pub(super) async fn reject<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<RejectBody>,
) -> Response {
    let reject = FeatureAct::Reject {
        proposal: b.proposal,
        reason: b.reason,
    };
    act(&call, &headers, rk, b.feature, reject).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReasonBody {
    feature: ItemId,
    reason: String,
}

/// Sets a feature's holdout scenarios: only someone who may decide it.
pub(super) async fn scenarios<B: Broker>(
    call: &Call<B>,
    headers: &HeaderMap,
    rk: Option<RequestKey>,
    feature: ItemId,
    scenarios: Vec<kbl_core::work::Holdout>,
) -> Response {
    act(
        call,
        headers,
        rk,
        feature,
        FeatureAct::Scenarios { scenarios },
    )
    .await
}

pub(super) async fn close<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ReasonBody>,
) -> Response {
    let close = FeatureAct::Close { reason: b.reason };
    act(&call, &headers, rk, b.feature, close).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetryBody {
    feature: ItemId,
    ruling: u32,
}

/// Puts a failed write-back comment back in the queue. Owner or admin.
pub(super) async fn retry_writeback<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<RetryBody>,
) -> Response {
    let retry = FeatureAct::RetryWriteback { ruling: b.ruling };
    act(&call, &headers, rk, b.feature, retry).await
}

pub(super) async fn reopen<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ReasonBody>,
) -> Response {
    let reopen = FeatureAct::Reopen { reason: b.reason };
    act(&call, &headers, rk, b.feature, reopen).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StaleBody {
    feature: ItemId,
    items: Vec<ItemId>,
    why: String,
}

/// Marks built items stale by hand. Owner or decider.
pub(super) async fn stale<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<StaleBody>,
) -> Response {
    let stale = FeatureAct::Stale {
        items: b.items,
        why: b.why,
    };
    act(&call, &headers, rk, b.feature, stale).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BudgetBody {
    feature: ItemId,
    items: Option<u32>,
    max_depth: Option<u8>,
}

/// Raises the feature's work budget within the ceiling. Owner or admin.
pub(super) async fn budget<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<BudgetBody>,
) -> Response {
    let budget = FeatureAct::Budget {
        items: b.items,
        max_depth: b.max_depth,
    };
    act(&call, &headers, rk, b.feature, budget).await
}

/// The docs page. Any person of the team reads it, as the feature page: the
/// caller's role and grant come from the token and the org log, never the body.
pub(super) async fn docs_get<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<FeatureBody>,
) -> Response {
    let (person, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    let decider = (call.teams.org()).and_then(|o| o.org.decider_in(call.team.name(), &person));
    let saving = call.teams.saves().cloned();
    if let Some(saves) = &saving {
        super::saves::sweep(saves, &call, &b.feature).await;
    }
    reply(
        call.tracker()
            .feature_docs_get(
                &b.feature,
                &person,
                role,
                decider.as_deref(),
                saving.is_some(),
            )
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DocLinkBody {
    feature: ItemId,
    doc_kind: DocKind,
    repo: String,
    path: String,
    title: String,
}

/// Links a repo file to the feature. Owner, decider or admin.
pub(super) async fn doc_link<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<DocLinkBody>,
) -> Response {
    let link = FeatureAct::DocLink {
        kind: b.doc_kind,
        repo: b.repo,
        path: b.path,
        title: b.title,
    };
    act(&call, &headers, rk, b.feature, link).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DocBody {
    feature: ItemId,
    doc: u32,
}

/// Takes a doc off the feature, with its rels and item links. Owner, decider or admin.
pub(super) async fn doc_unlink<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<DocBody>,
) -> Response {
    let unlink = FeatureAct::DocUnlink { doc: b.doc };
    act(&call, &headers, rk, b.feature, unlink).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RelBody {
    feature: ItemId,
    from: u32,
    to: u32,
    rel: RelKind,
}

pub(super) async fn doc_rel<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<RelBody>,
) -> Response {
    let rel = FeatureAct::DocRel {
        from: b.from,
        to: b.to,
        rel: b.rel,
    };
    act(&call, &headers, rk, b.feature, rel).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RelRemoveBody {
    feature: ItemId,
    rel: u32,
}

pub(super) async fn doc_rel_remove<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<RelRemoveBody>,
) -> Response {
    let remove = FeatureAct::DocRelRemove { rel: b.rel };
    act(&call, &headers, rk, b.feature, remove).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ItemDocBody {
    feature: ItemId,
    item: ItemId,
    doc: u32,
    role: DocRole,
    section: Option<String>,
}

pub(super) async fn item_doc<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ItemDocBody>,
) -> Response {
    let link = FeatureAct::ItemDoc {
        item: b.item,
        doc: b.doc,
        role: b.role,
        section: b.section,
    };
    act(&call, &headers, rk, b.feature, link).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ItemDocRemoveBody {
    feature: ItemId,
    item: ItemId,
    doc: u32,
}

pub(super) async fn item_doc_remove<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<ItemDocRemoveBody>,
) -> Response {
    let remove = FeatureAct::ItemDocRemove {
        item: b.item,
        doc: b.doc,
    };
    act(&call, &headers, rk, b.feature, remove).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EdgeBody {
    feature: ItemId,
    item: ItemId,
    on: ItemId,
    #[serde(default)]
    why: String,
}

async fn edge<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    rk: Option<RequestKey>,
    b: EdgeBody,
    how: EdgeAct,
) -> Response {
    let edge = FeatureAct::Edge {
        item: b.item,
        on: b.on,
        how,
    };
    act(&call, &headers, rk, b.feature, edge).await
}

pub(super) async fn edge_add<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<EdgeBody>,
) -> Response {
    let how = EdgeAct::Add { why: b.why.clone() };
    edge(call, headers, rk, b, how).await
}

pub(super) async fn edge_remove<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<EdgeBody>,
) -> Response {
    edge(call, headers, rk, b, EdgeAct::Remove).await
}

pub(super) async fn edge_dismiss<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<EdgeBody>,
) -> Response {
    edge(call, headers, rk, b, EdgeAct::Dismiss).await
}

pub(super) async fn edge_restore<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<EdgeBody>,
) -> Response {
    edge(call, headers, rk, b, EdgeAct::Restore).await
}

/// Asks for an analysis of the feature's docs. It only counts the ask until
/// the analysis item exists. Owner, decider or triager.
pub(super) async fn analysis_request<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<FeatureBody>,
) -> Response {
    act(&call, &headers, rk, b.feature, FeatureAct::AnalysisRequest).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkDecideBody {
    feature: ItemId,
    proposal: u32,
    /// Why, on a reject.
    reason: Option<String>,
}

/// Accepts an analysis link proposal: the fold checks it again and adds what it
/// proposes, naming the proposal. Triager or above.
pub(super) async fn analysis_accept<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<LinkDecideBody>,
) -> Response {
    if b.reason.is_some() {
        return reply(Err(Error::Invalid("an accept takes no reason".into())));
    }
    let accept = FeatureAct::AnalysisAccept { q: b.proposal };
    act(&call, &headers, rk, b.feature, accept).await
}

/// Turns an analysis link proposal down, with a reason. Triager or above.
pub(super) async fn analysis_reject<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<LinkDecideBody>,
) -> Response {
    let reject = FeatureAct::AnalysisReject {
        q: b.proposal,
        reason: b.reason.unwrap_or_default(),
    };
    act(&call, &headers, rk, b.feature, reject).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CodeLinkBody {
    feature: ItemId,
    item: ItemId,
    repo: String,
    symbol: String,
}

/// Says an item changes or reads a code symbol. Triager and above.
pub(super) async fn code_link<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<CodeLinkBody>,
) -> Response {
    let link = FeatureAct::ItemCode {
        item: b.item,
        repo: b.repo,
        symbol: b.symbol,
    };
    act(&call, &headers, rk, b.feature, link).await
}

pub(super) async fn code_unlink<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<CodeLinkBody>,
) -> Response {
    let unlink = FeatureAct::ItemCodeRemove {
        item: b.item,
        repo: b.repo,
        symbol: b.symbol,
    };
    act(&call, &headers, rk, b.feature, unlink).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SymbolsBody {
    feature: ItemId,
    repo: String,
    #[serde(default)]
    query: String,
}

/// Symbols of a repo's call graph that start with `query`, for the link
/// form. Viewer and above, rate limited per person; it writes nothing.
pub(super) async fn code_symbols<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<SymbolsBody>,
) -> Response {
    let (person, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    if role < Role::Viewer {
        return refused(
            StatusCode::FORBIDDEN,
            "searching code is for a viewer and above",
            "viewer_required",
        );
    }
    let found = call
        .tracker()
        .feature_code_symbols(&person, &b.feature, &b.repo, &b.query)
        .await;
    if matches!(&found, Err(Error::Refused { why }) if why == "rate_limited") {
        let mut res = refused(
            StatusCode::TOO_MANY_REQUESTS,
            "too many searches: wait a minute and search again",
            "rate_limited",
        );
        res.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return res;
    }
    reply(found)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchitectureBody {
    #[serde(default)]
    repo: Option<String>,
}

/// The repos whose architecture files ingest has read, or one repo's tree,
/// for the architecture map. Any person of the team; it writes nothing.
pub(super) async fn architecture<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<ArchitectureBody>,
) -> Response {
    if let Err(res) = role_of(&call, &headers) {
        return *res;
    }
    reply(call.tracker().architecture_read(b.repo.as_deref()).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchitectureHistoryBody {
    repo: String,
    #[serde(default)]
    before: Option<u64>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    at: Option<u64>,
}

/// A repo's architecture changes, newest first, or one change with what it
/// changed. Any person of the team; it writes nothing.
pub(super) async fn architecture_history<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<ArchitectureHistoryBody>,
) -> Response {
    if let Err(res) = role_of(&call, &headers) {
        return *res;
    }
    reply(
        call.tracker()
            .architecture_history_read(&b.repo, b.before, b.limit, b.at)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SliceBody {
    feature: ItemId,
    repo: String,
}

/// The slice of the call graph around a feature's linked code, for the call
/// graph view. Any person of the team, as the docs page.
pub(super) async fn code_slice<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<SliceBody>,
) -> Response {
    if let Err(res) = role_of(&call, &headers) {
        return *res;
    }
    reply(call.tracker().feature_code_slice(&b.feature, &b.repo).await)
}
