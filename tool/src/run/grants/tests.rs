use kbl_core::names::RunId;

use super::*;

fn of_run() -> Vec<Role> {
    let run = NewRun {
        run: RunId::new("r1").unwrap(),
        goal: "g".into(),
        budget_micros: 1,
        workers: 2,
    };
    roles("t", "ns", &run).unwrap()
}

fn role<'a>(roles: &'a [Role], name: &str) -> &'a Role {
    roles.iter().find(|r| r.name == name).unwrap()
}

fn has(role: &Role, object: &str, action: &str) -> bool {
    role.policies
        .iter()
        .any(|p| p["object"] == object && p["action"] == action)
}

#[test]
fn a_run_has_a_role_per_agent_and_for_the_runtime_and_viewers() {
    let roles = of_run();
    let names: Vec<_> = roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["planner", "w1", "w2", "runtime", "viewer"]);
    assert_eq!(role(&roles, "w1").subject, "ns/r1/w1");
    assert_eq!(role(&roles, "w1").role, "role:kbl-run.ns.r1.w1");
    for r in &roles {
        assert!(r.policies.iter().all(|p| p["subject"] == r.role.as_str()));
    }
}

#[test]
fn a_worker_writes_only_its_own_and_the_shared_board_keys() {
    let roles = of_run();
    let w1 = role(&roles, "w1");
    let written: Vec<_> = w1
        .policies
        .iter()
        .filter(|p| p["action"] == WRITE)
        .filter_map(|p| {
            p["object"]
                .as_str()?
                .strip_prefix("cache:t/ns/agents.board.r1")
        })
        .collect();
    assert_eq!(written, ["/w1-*", "/shared-*"]);
}

#[test]
fn every_grant_names_this_runs_resources() {
    for r in of_run() {
        for p in &r.policies {
            let object = p["object"].as_str().unwrap();
            let name = object.split('/').nth(2).unwrap();
            assert!(
                name.starts_with("agents.") && name.ends_with(".r1"),
                "{object}"
            );
        }
    }
}

#[test]
fn only_the_planner_posts_tasks_and_only_workers_take_them() {
    let tasks = "stream:t/ns/agents.tasks.r1";
    let workers = "group:t/ns/agents.tasks.r1/workers";
    for r in of_run() {
        assert_eq!(has(&r, tasks, PUBLISH), r.name == "planner", "{}", r.name);
        assert_eq!(
            has(&r, workers, CONSUME),
            r.name.starts_with('w'),
            "{}",
            r.name
        );
    }
}

#[test]
fn the_viewer_publishes_and_writes_nothing() {
    let roles = of_run();
    for p in &role(&roles, "viewer").policies {
        assert!(p["action"] != PUBLISH && p["action"] != WRITE, "{p}");
    }
}
