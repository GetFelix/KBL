//! Deploy evidence: the environments a merged root's merge reached, the ones
//! that went back to a commit without it, and the request that reverted it.

use super::*;
use crate::testing::status;

const MERGE: &str = "c0ffee1234c0ffee1234c0ffee1234c0ffee1234";
const LIVE: &str = "1111111111111111111111111111111111111111";
const OLD: &str = "2222222222222222222222222222222222222222";

fn deployment(id: u64, env: &str, sha: &str) -> Value {
    json!({ "id": id, "environment": env, "sha": sha })
}

fn state(rig: &Rig, id: u64, state: &str) {
    rig.gh.on(
        "GET",
        &format!("/deployments/{id}/statuses"),
        ok(json!([{ "state": state }])),
    );
}

impl Rig {
    /// Root 812's request merged as `MERGE`, at format 53.
    async fn merged_root(&self) -> (Ingest<Github<Script>, Fake>, kbl_core::names::ItemId) {
        let (ingest, item) = self.with_pr().await;
        self.finish(&item);
        self.pr(
            pull(|p| {
                p["state"] = json!("closed");
                p["merged"] = json!(true);
                p["merge_commit_sha"] = json!(MERGE);
                p["merged_at"] = json!("2027-01-15T10:00:00Z");
            }),
            vec![],
            vec![],
        );
        ingest.poll(false).await.unwrap();
        (ingest, item)
    }

    fn compare_live(&self, sha: &str, status: &str) {
        self.gh.on(
            "GET",
            &format!("/compare/{MERGE}...{sha}"),
            ok(json!({ "status": status })),
        );
    }

    fn compares(&self) -> usize {
        self.gh
            .sent()
            .iter()
            .filter(|r| r.url.contains("/compare/"))
            .count()
    }
}

#[tokio::test]
async fn a_live_deployment_that_carries_the_merge_is_recorded_and_a_rollback_after_it() {
    let rig = rig_at(kbl_core::work::FORMAT_V53);
    let (ingest, item) = rig.merged_root().await;
    let s = rig.tracker.state();
    assert_eq!(s.items[&item].closed, Some(Closure::Merged));
    assert!(s.items[&item].lane_at_merge.is_some());
    // Production's newest deployment failed, so the one before it is live;
    // staging's newest replaced the older one.
    rig.gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([
            deployment(4, "production", OLD),
            deployment(3, "staging", LIVE),
            deployment(2, "production", LIVE),
            deployment(1, "staging", OLD),
        ])),
    );
    state(&rig, 4, "failure");
    state(&rig, 3, "success");
    state(&rig, 2, "success");
    rig.compare_live(LIVE, "ahead");
    ingest.poll(false).await.unwrap();
    let envs: Vec<_> = rig.tracker.state().items[&item]
        .deploys
        .iter()
        .map(|d| (d.env.clone(), d.sha.clone()))
        .collect();
    assert_eq!(
        envs,
        [
            ("production".to_owned(), LIVE.to_owned()),
            ("staging".to_owned(), LIVE.to_owned())
        ]
    );
    // Nothing moved: no compare is repeated and nothing is written again.
    let before = rig.compares();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.compares(), before);
    assert_eq!(rig.tracker.count("deployed"), 2);
    // Production goes back to a commit without the merge.
    rig.gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([
            deployment(5, "production", OLD),
            deployment(3, "staging", LIVE),
        ])),
    );
    state(&rig, 5, "success");
    rig.compare_live(OLD, "behind");
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let it = &s.items[&item];
    assert_eq!(it.rollbacks, 1);
    let prod = it.deploys.iter().find(|d| d.env == "production").unwrap();
    assert_eq!(prod.rolled_back.as_ref().unwrap().sha, OLD);
    assert_eq!(rig.tracker.count("rolled_back"), 1);
}

#[tokio::test]
async fn a_merged_revert_of_the_request_is_recorded_once() {
    let rig = rig_at(kbl_core::work::FORMAT_V53);
    let (ingest, item) = rig.merged_root().await;
    let merged = |n: u64, body: &str, base: &str| {
        json!({
            "number": n, "body": body, "merged_at": "2027-01-16T10:00:00Z",
            "base": { "ref": base, "repo": { "default_branch": "main" } }
        })
    };
    rig.gh.on(
        "GET",
        "/pulls?state=closed",
        ok(json!([
            // Into another branch: undoes nothing on the default one.
            merged(2290, "Reverts GetFelix/felix#2210", "release-1"),
            // Names another repo's request.
            merged(2291, "Reverts GetFelix/other#2210", "main"),
            merged(
                2292,
                "Reverts GetFelix/felix#2210\n\nBroke staging.",
                "main"
            ),
        ])),
    );
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    assert_eq!(
        s.items[&item].reverted.as_ref().unwrap().pr,
        "GetFelix/felix#2292"
    );
    assert_eq!(rig.tracker.count("reverted"), 1);
}

#[tokio::test]
async fn below_format_53_the_deploy_step_writes_nothing() {
    let rig = rig();
    let (ingest, _) = rig.merged_root().await;
    rig.gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([deployment(1, "production", LIVE)])),
    );
    state(&rig, 1, "success");
    rig.compare_live(LIVE, "ahead");
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("deployed"), 0);
}

#[test]
fn the_repo_the_deploy_step_starts_with_rotates() {
    let order = |turn| rotated(vec!["a", "b", "c"], turn);
    assert_eq!(order(0), ["a", "b", "c"]);
    assert_eq!(order(1), ["b", "c", "a"]);
    assert_eq!(order(5), ["c", "a", "b"]);
    assert_eq!(order(3), ["a", "b", "c"]);
    assert!(rotated(Vec::<u8>::new(), 7).is_empty());
}

#[tokio::test]
async fn a_compare_github_cannot_answer_writes_no_rollback_and_is_tried_again() {
    let rig = rig_at(kbl_core::work::FORMAT_V53);
    let (ingest, item) = rig.merged_root().await;
    rig.gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([deployment(2, "production", LIVE)])),
    );
    state(&rig, 2, "success");
    rig.compare_live(LIVE, "ahead");
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("deployed"), 1);
    // Production now runs a commit GitHub has no compare for.
    rig.gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([deployment(3, "production", OLD)])),
    );
    state(&rig, 3, "success");
    rig.gh.on(
        "GET",
        &format!("/compare/{MERGE}...{OLD}"),
        status(404, &[]),
    );
    let before = rig.compares();
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("rolled_back"), 0);
    assert_eq!(rig.tracker.state().items[&item].rollbacks, 0);
    // Nothing was cached: each poll asked again.
    assert_eq!(rig.compares(), before + 2);
    // Once GitHub answers, the rollback is real.
    rig.compare_live(OLD, "behind");
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("rolled_back"), 1);
}

#[tokio::test]
async fn a_refused_revert_is_not_asked_for_again_every_poll() {
    let rig = rig_at(kbl_core::work::FORMAT_V53);
    let (ingest, _) = rig.merged_root().await;
    rig.gh.on(
        "GET",
        "/pulls?state=closed",
        ok(json!([{
            "number": 2292, "body": "Reverts GetFelix/felix#2210",
            "merged_at": "2027-01-16T10:00:00Z",
            "base": { "ref": "main", "repo": { "default_branch": "main" } }
        }])),
    );
    rig.tracker.refuse_kind(Some("reverted"));
    let listings = || {
        rig.gh
            .sent()
            .iter()
            .filter(|r| r.url.contains("/pulls?state=closed"))
            .count()
    };
    let before = listings();
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    assert_eq!(listings(), before + 1);
    assert_eq!(rig.tracker.count("reverted"), 0);
}

#[tokio::test]
async fn the_rules_for_a_repo_name_the_environments_to_watch() {
    let rig = rig();
    let rule = |name: &str, envs: Value| {
        json!({ "name": name, "repo": "GetFelix/felix", "mode": "admit",
                "labels_all": [name], "deploy_environments": envs })
    };
    let only = |rules: Value| rig.ingest(rules).deploy_environments("getfelix/FELIX");
    assert_eq!(
        only(json!([rule("a", json!(["production"]))])),
        ["production"]
    );
    assert_eq!(
        only(json!([
            rule("a", json!(["production"])),
            rule("b", json!(["staging", "production"]))
        ])),
        ["production", "staging"]
    );
    // A rule with no list watches everything, so the union is everything.
    assert!(
        only(json!([
            rule("a", json!(["production"])),
            rule("b", json!([]))
        ]))
        .is_empty()
    );
}
