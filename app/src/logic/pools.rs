//! Starting a project's agents from the page (docs/design/kbl-builds-kbl.md, step 10). The
//! tracker lists each supervisor that polled it or was asked, with its project binding, its pool
//! and its latest request (`GET /v1/work/pools`). The page records a request naming a supervisor
//! and a count; the supervisor applies it with its own pool and answers. No command leaves the
//! page. A port of the TypeScript page's `pools.ts`.

use serde_json::{Value, json};

use super::writes::Request;

#[derive(Clone, Debug, PartialEq)]
pub struct PoolAck {
    pub applied: bool,
    pub reason: Option<String>,
    pub live: f64,
    pub at_ms: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoolRequest {
    pub request: String,
    pub count: f64,
    pub by: String,
    pub at_ms: f64,
    pub ack: Option<PoolAck>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoolRow {
    pub supervisor: String,
    /// `github:getfelix/kbl`, lowercased like the page's project keys; None when unbound.
    pub project: Option<String>,
    /// The repo as the binding spells it, for display.
    pub repo: Option<String>,
    pub online: bool,
    pub seen_ms: Option<f64>,
    pub live: f64,
    pub target: Option<f64>,
    pub paused: Option<String>,
    pub busy: f64,
    pub request: Option<PoolRequest>,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn parse_request(v: &Value) -> Option<PoolRequest> {
    let r = v.as_object()?;
    let request = text(r.get("request")?)?;
    let count = num(r.get("count")?)?;
    let ack = r.get("ack").and_then(Value::as_object).and_then(|a| {
        Some(PoolAck {
            applied: a.get("applied")?.as_bool()?,
            reason: a.get("reason").and_then(text),
            live: a.get("live").and_then(num).unwrap_or(0.0),
            at_ms: a.get("at_ms").and_then(num).unwrap_or(0.0),
        })
    });
    Some(PoolRequest {
        request,
        count,
        by: r.get("by").and_then(text).unwrap_or_default(),
        at_ms: r.get("at_ms").and_then(num).unwrap_or(0.0),
        ack,
    })
}

/// The tracker's `GET /v1/work/pools` answer, or None for a shape this page does not read.
pub fn parse_pools(body: &Value) -> Option<Vec<PoolRow>> {
    let list = body.get("supervisors")?.as_array()?;
    Some(
        list.iter()
            .filter_map(|v| {
                let r = v.as_object()?;
                let supervisor = text(r.get("supervisor")?)?;
                let p = r.get("project").and_then(Value::as_object);
                let source = p.and_then(|p| p.get("source")).and_then(text);
                let repo = p.and_then(|p| p.get("repo")).and_then(text);
                let project = match (&source, &repo) {
                    (Some(s), Some(r)) if !s.is_empty() && !r.is_empty() => {
                        Some(format!("{s}:{r}").to_lowercase())
                    }
                    _ => None,
                };
                Some(PoolRow {
                    supervisor,
                    project,
                    repo,
                    online: r.get("online").and_then(Value::as_bool) == Some(true),
                    seen_ms: r.get("seen_ms").and_then(num),
                    live: r.get("live").and_then(num).unwrap_or(0.0),
                    target: r.get("target").and_then(num),
                    paused: r.get("paused").and_then(text),
                    busy: r.get("busy").and_then(num).unwrap_or(0.0),
                    request: r.get("request").and_then(parse_request),
                })
            })
            .collect(),
    )
}

/// The supervisors serving `project`, or every one with no project. A pool is never picked for
/// another project.
pub fn pools_for(rows: &[PoolRow], project: Option<&str>) -> Vec<PoolRow> {
    match project {
        Some(p) => rows
            .iter()
            .filter(|r| r.project.as_deref() == Some(p))
            .cloned()
            .collect(),
        None => rows.to_vec(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolTone {
    Ok,
    Wait,
    Warn,
    Off,
}

impl PoolTone {
    pub fn key(self) -> &'static str {
        match self {
            PoolTone::Ok => "ok",
            PoolTone::Wait => "wait",
            PoolTone::Warn => "warn",
            PoolTone::Off => "off",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoolStatus {
    /// Requested, Acknowledged, Running, Waiting for work, Supervisor offline, Refused, Paused,
    /// Stopped.
    pub label: String,
    pub tone: PoolTone,
    /// What the label rests on, in a sentence.
    pub detail: String,
}

/// How long after its answer a request still reads Acknowledged, before the counts take over.
pub const ACK_SHOWN_MS: f64 = 15_000.0;

fn workers(n: f64) -> String {
    format!("{n} {}", if n == 1.0 { "worker" } else { "workers" })
}

fn status(label: impl Into<String>, tone: PoolTone, detail: impl Into<String>) -> PoolStatus {
    PoolStatus {
        label: label.into(),
        tone,
        detail: detail.into(),
    }
}

/// Where a supervisor's pool stands, most pressing first: offline, a request not yet answered or
/// refused, a pause, then the counts. A target with fewer live workers is Waiting for work, not
/// running: the pool starts a worker only for ready work its filter matches.
pub fn pool_status(r: &PoolRow, now: f64) -> PoolStatus {
    let req = r.request.as_ref();
    if !r.online {
        let asked = match req {
            Some(q) if q.ack.is_none() => {
                format!(" Your request for {} waits for it.", workers(q.count))
            }
            _ => String::new(),
        };
        let detail = match r.seen_ms {
            None => format!(
                "{} has not checked in since the tracker started.{asked} Start it with kbl-mcp and its supervise config.",
                r.supervisor
            ),
            Some(_) => format!(
                "{} has not checked in for over a minute.{asked} Check that its kbl-mcp is running.",
                r.supervisor
            ),
        };
        return status("Supervisor offline", PoolTone::Off, detail);
    }
    if let Some(q) = req.filter(|q| q.ack.is_none()) {
        let detail = if q.count == 0.0 {
            "Asked to stop its pool; waiting for the supervisor to answer.".to_string()
        } else {
            format!(
                "Asked for {}; waiting for the supervisor to answer.",
                workers(q.count)
            )
        };
        return status("Requested", PoolTone::Wait, detail);
    }
    if let Some(a) = req.and_then(|q| q.ack.as_ref()).filter(|a| !a.applied) {
        return status(
            "Refused",
            PoolTone::Warn,
            format!(
                "The supervisor refused the request: {}.",
                a.reason.as_deref().unwrap_or("no reason given")
            ),
        );
    }
    if let Some(p) = r.paused.as_deref().filter(|p| !p.is_empty()) {
        return status(
            "Paused",
            PoolTone::Warn,
            format!("The pool is paused: {p}. A new request starts it again."),
        );
    }
    let target = r.target.unwrap_or(0.0);
    let counts = format!("{}/{} live, {} busy", r.live, target, r.busy);
    if let Some(q) = req
        && let Some(a) = &q.ack
        && now - a.at_ms < ACK_SHOWN_MS
    {
        let detail = if q.count == 0.0 {
            "The supervisor stopped its pool.".to_string()
        } else {
            format!(
                "The supervisor applied the request for {} ({counts}).",
                workers(q.count)
            )
        };
        return status("Acknowledged", PoolTone::Ok, detail);
    }
    if target == 0.0 && r.live == 0.0 {
        return status(
            "Stopped",
            PoolTone::Off,
            "No pool is running for this supervisor.",
        );
    }
    if r.live < target && r.busy == 0.0 {
        return status(
            format!("Waiting for work ({}/{} live)", r.live, target),
            PoolTone::Wait,
            "The pool starts a worker when ready work matches its project. See Why nothing is moving on Home.",
        );
    }
    let detail = if r.live < target {
        format!("{} more start as ready work matches.", target - r.live)
    } else {
        "The pool keeps itself full while ready work matches.".to_string()
    };
    status(format!("Running ({counts})"), PoolTone::Ok, detail)
}

/// A request id the tracker accepts as a key: letters, digits and `-`, under 64 characters, new
/// each time. `random` is in [0, 1).
pub fn new_request_id(now: f64, random: f64) -> String {
    let tail = (random * 36f64.powi(8)).floor() as u64;
    format!("pool-{}-{:0>8}", base36(now.max(0.0) as u64), base36(tail))
}

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// The count to ask for, from what the person typed: 0 to 64 workers, or None.
pub fn request_count(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.is_empty() || t.len() > 2 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<u32>().ok().filter(|n| *n <= 64)
}

/// Why the tracker refused a request, in words a person can act on.
pub fn refused_text(why: &str) -> Option<&'static str> {
    Some(match why {
        "unknown_supervisor" => "The tracker has not heard from that supervisor since it started.",
        "supervisor_not_bound" => {
            "That supervisor has no project in its config, so the page cannot start it for one."
        }
        "wrong_project" => "That supervisor serves another project.",
        "duplicate" => "This request was already recorded; nothing more was started.",
        _ => return None,
    })
}

/// The project a request names, from the page's project key (`github:getfelix/kbl`): the
/// tracker refuses it unless it is the supervisor's own binding, so a pool is never pointed
/// elsewhere. None for no project or `unassigned`.
pub fn pool_project(key: Option<&str>) -> Option<(String, String)> {
    let key = key?;
    let at = key.find(':')?;
    if at == 0 || at == key.len() - 1 {
        return None;
    }
    Some((key[..at].to_string(), key[at + 1..].to_string()))
}

/// The write that asks `supervisor` for `count` workers, on `project` when the page shows one.
pub fn pool_request(request: &str, supervisor: &str, count: u32, project: Option<&str>) -> Request {
    let mut body = json!({ "request": request, "supervisor": supervisor, "count": count });
    if let Some((source, repo)) = pool_project(project) {
        body["project"] = json!({ "source": source, "repo": repo });
    }
    Request {
        path: "/v1/work/pools/request".into(),
        body,
        note: None,
        then: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(online: bool) -> PoolRow {
        PoolRow {
            supervisor: "sup-b".into(),
            project: Some("github:getfelix/kbl".into()),
            repo: Some("GetFelix/kbl".into()),
            online,
            seen_ms: Some(1.0),
            live: 0.0,
            target: Some(0.0),
            paused: None,
            busy: 0.0,
            request: None,
        }
    }

    #[test]
    fn parses_the_tracker_answer() {
        let body = json!({ "supervisors": [
            { "supervisor": "sup-b", "project": { "source": "github", "repo": "GetFelix/KBL" },
              "online": true, "seen_ms": 5, "live": 2, "target": 3, "busy": 1,
              "request": { "request": "pool-1", "count": 3, "by": "gabriel", "at_ms": 4,
                           "ack": { "applied": true, "live": 2, "at_ms": 6 } } },
            { "supervisor": "sup-x" },
            { "no": "name" }
        ]});
        let rows = parse_pools(&body).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].project.as_deref(), Some("github:getfelix/kbl"));
        assert_eq!(
            rows[0].request.as_ref().unwrap().ack.as_ref().unwrap().live,
            2.0
        );
        assert_eq!(rows[1].project, None);
        assert!(!rows[1].online);
        assert!(parse_pools(&json!({})).is_none());
        assert_eq!(pools_for(&rows, Some("github:getfelix/kbl")).len(), 1);
        assert_eq!(pools_for(&rows, None).len(), 2);
    }

    #[test]
    fn status_reads_most_pressing_first() {
        assert_eq!(pool_status(&row(false), 0.0).label, "Supervisor offline");
        let mut r = row(true);
        assert_eq!(pool_status(&r, 0.0).label, "Stopped");
        r.request = Some(PoolRequest {
            request: "pool-1".into(),
            count: 2.0,
            by: String::new(),
            at_ms: 0.0,
            ack: None,
        });
        assert_eq!(pool_status(&r, 0.0).label, "Requested");
        r.request.as_mut().unwrap().ack = Some(PoolAck {
            applied: true,
            reason: None,
            live: 0.0,
            at_ms: 100.0,
        });
        r.target = Some(2.0);
        assert_eq!(pool_status(&r, 200.0).label, "Acknowledged");
        assert_eq!(
            pool_status(&r, 100.0 + ACK_SHOWN_MS).label,
            "Waiting for work (0/2 live)"
        );
        r.live = 2.0;
        r.busy = 1.0;
        assert_eq!(
            pool_status(&r, 100.0 + ACK_SHOWN_MS).label,
            "Running (2/2 live, 1 busy)"
        );
        r.request.as_mut().unwrap().ack.as_mut().unwrap().applied = false;
        assert_eq!(pool_status(&r, 0.0).tone, PoolTone::Warn);
    }

    #[test]
    fn counts_ids_and_requests() {
        assert_eq!(request_count(" 3 "), Some(3));
        assert_eq!(request_count("64"), Some(64));
        assert_eq!(request_count("65"), None);
        assert_eq!(request_count("100"), None);
        assert_eq!(request_count("-1"), None);
        assert_eq!(request_count(""), None);
        let id = new_request_id(1_700_000_000_000.0, 0.5);
        assert!(id.starts_with("pool-") && id.len() < 64);
        assert!(id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        assert_eq!(
            pool_project(Some("github:getfelix/kbl")),
            Some(("github".into(), "getfelix/kbl".into()))
        );
        assert_eq!(pool_project(Some("unassigned")), None);
        let req = pool_request("pool-1", "sup-b", 2, None);
        assert!(req.body.get("project").is_none());
        assert_eq!(req.body["count"], 2);
        assert!(refused_text("duplicate").is_some());
    }
}
