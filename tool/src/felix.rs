//! Talking to Felix: sign in, create a run's resources through the control
//! plane, then use the broker for the parts only it does.

use std::net::ToSocketAddrs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
pub(crate) use felix_client::ConditionalWrite;
use felix_client::{
    AckMode, BrokerError, ClientConfig, Connection, CursorErrorReason, RetryClass, StartPosition,
    SubscribeCursorError, quic_client_config, root_store_from_pem_file,
};
use kbl_core::org::TokenHash;
use serde_json::{Value, json};
use tokio::time::Instant;

/// Where Felix is and who `kbl-tool` is.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) tenant: String,
    pub(crate) namespace: String,
    pub(crate) control_plane: String,
    pub(crate) idp: String,
    /// An ID token to use instead of asking the development IdP for one.
    pub(crate) id_token: Option<String>,
    pub(crate) broker: String,
    pub(crate) broker_ca: String,
    /// The name the broker's certificate is checked against.
    pub(crate) broker_name: String,
}

/// The audience every ID token from the development IdP is issued for.
const ID_TOKEN_AUDIENCE: &str = "kbl";
/// How long one request to Felix may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a new stream may take to get a broker.
const PLACEMENT_WAIT: Duration = Duration::from_secs(60);
/// How long a read or restore waits for a shard to have a leader. A broker
/// that has just started can take a while to hold its leases.
const LEADERLESS_WAIT: Duration = Duration::from_secs(120);
/// The development stack's administrator, who may create runs.
const ADMIN_SUBJECT: &str = "agents-admin";

/// The id Felix keys a person or service on: sha256 of `issuer|subject`.
pub(crate) fn principal(issuer: &str, subject: &str) -> String {
    TokenHash::of(&format!("{issuer}|{subject}"))
        .as_str()
        .to_owned()
}

pub(crate) fn policy(subject: &str, object: &str, action: &str) -> Value {
    json!({ "subject": subject, "object": object, "action": action })
}

/// How much of a create request was new.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Every item was created: the run is new.
    AllNew,
    /// Every item was already there: the run exists.
    NoneNew,
    /// Some items existed with the same settings and the rest were created.
    Mixed,
}

/// Reads the control plane's reply to a batch create.
fn outcome(body: &Value) -> Result<Outcome> {
    let mut new = 0;
    let mut old = 0;
    for kind in ["streams", "caches"] {
        let items = body[kind]
            .as_array()
            .with_context(|| format!("the reply has no `{kind}` list"))?;
        for item in items {
            match item["status"].as_str() {
                Some("created") => new += 1,
                Some("unchanged") => old += 1,
                other => bail!("the reply gives an item the status {other:?}"),
            }
        }
    }
    Ok(match (new, old) {
        (_, 0) => Outcome::AllNew,
        (0, _) => Outcome::NoneNew,
        _ => Outcome::Mixed,
    })
}

pub(crate) struct Session {
    target: Target,
    http: reqwest::Client,
    id_token: String,
}

impl Session {
    pub(crate) async fn sign_in(target: Target) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()?;
        let id_token = match &target.id_token {
            Some(token) => token.clone(),
            None => {
                let url = format!(
                    "{}/token?sub={ADMIN_SUBJECT}&aud={ID_TOKEN_AUDIENCE}",
                    target.idp
                );
                let body: Value = send(http.get(&url), "ask the identity provider for a token")
                    .await?
                    .json()
                    .await?;
                string(&body, "id_token")?
            }
        };
        Ok(Self {
            target,
            http,
            id_token,
        })
    }

    /// A Felix token for `audience`: `felix-controlplane` or `felix-broker`.
    pub(crate) async fn exchange(&self, audience: &str) -> Result<String> {
        let url = format!(
            "{}/v1/tenants/{}/token/exchange",
            self.target.control_plane, self.target.tenant
        );
        let request = self
            .http
            .post(url)
            .bearer_auth(&self.id_token)
            .json(&json!({ "audience": audience }));
        let body: Value = send(request, "exchange the identity token")
            .await?
            .json()
            .await?;
        string(&body, "felix_token")
    }

    /// Creates the batch and says how much of it was new. The control plane
    /// leaves what already exists alone and creates the rest.
    pub(crate) async fn create_resources(&self, batch: &Value) -> Result<Outcome> {
        let token = self.exchange("felix-controlplane").await?;
        let url = format!(
            "{}/v1/tenants/{}/namespaces/{}/resources",
            self.target.control_plane, self.target.tenant, self.target.namespace
        );
        let request = self.http.post(url).bearer_auth(token).json(batch);
        let body: Value = send(request, "create the run's resources")
            .await?
            .json()
            .await?;
        outcome(&body)
    }

    /// POSTs `body` to `path` under the tenant, with a control-plane `token`.
    /// Says whether it was new: a 409 means it is already there, which is what
    /// makes every setup step safe to run again.
    pub(crate) async fn control_plane_post(
        &self,
        token: &str,
        path: &str,
        body: &Value,
        doing: &str,
    ) -> Result<bool> {
        let url = format!(
            "{}/v1/tenants/{}/{path}",
            self.target.control_plane, self.target.tenant
        );
        let response = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(body)
            .send()
            .await
            .with_context(|| format!("could not {doing}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::CONFLICT {
            return Ok(false);
        }
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            bail!("could not {doing}: {status}: {text}");
        }
        Ok(true)
    }

    /// The same HTTP client, for calls to the tracker.
    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub(crate) async fn broker(&self) -> Result<Broker> {
        let token = self.exchange("felix-broker").await?;
        let roots = root_store_from_pem_file(Path::new(&self.target.broker_ca))
            .context("read the broker's certificate")?;
        let mut config =
            ClientConfig::optimized_defaults(quic_client_config(Some(Arc::new(roots)), false)?);
        config.auth_tenant_id = Some(self.target.tenant.clone());
        config.auth_token = Some(token);
        // The ack carries the record's offset only once it is committed.
        config.ack_on_commit = true;
        let seeds: Vec<_> = self
            .target
            .broker
            .to_socket_addrs()
            .with_context(|| format!("resolve {}", self.target.broker))?
            .collect();
        let client = tokio::time::timeout(
            REQUEST_TIMEOUT,
            Connection::connect_any(&seeds, &self.target.broker_name, config),
        )
        .await
        .context("the broker did not answer in time")?
        .with_context(|| format!("connect to the broker at {}", self.target.broker))?;
        Ok(Broker {
            client: Arc::new(client),
            tenant: self.target.tenant.clone(),
            namespace: self.target.namespace.clone(),
        })
    }
}

pub(crate) struct Broker {
    client: Arc<Connection>,
    tenant: String,
    namespace: String,
}

impl Broker {
    /// The connection itself, for a test that tries what `kbl-tool` never does.
    #[cfg(test)]
    pub(crate) fn connection(&self) -> Arc<Connection> {
        Arc::clone(&self.client)
    }

    /// Creates `group` on a one-shard stream, reading from the first record, so
    /// a task posted before any worker joins is still handed out.
    pub(crate) async fn create_group(&self, stream: &str, group: &str) -> Result<()> {
        placed(|| {
            self.client.group_create(
                &self.tenant,
                &self.namespace,
                stream,
                0,
                group,
                StartPosition::Earliest,
            )
        })
        .await
        .with_context(|| format!("create group {group} on {stream}"))?;
        Ok(())
    }

    /// Every record on `stream` with its offset, oldest first.
    pub(crate) async fn read_all(&self, stream: &str) -> Result<Vec<(u64, Vec<u8>)>> {
        Ok(self.read_to_tip(stream).await?.0)
    }

    /// Every record on `stream`, and the offset after the committed log's end.
    /// The tip can pass the last record: a Raft shard's blank entries hold no
    /// record, and a refused conditional publish leaves one.
    pub(crate) async fn read_to_tip(&self, stream: &str) -> Result<(Vec<(u64, Vec<u8>)>, u64)> {
        pages_to_tip(stream, |from| async move {
            let page = self
                .client
                .read(&self.tenant, &self.namespace, stream, 0, from, None, 0)
                .await?;
            let records = page
                .records
                .into_iter()
                .map(|r| (r.offset, r.payload.to_vec()))
                .collect();
            Ok((records, page.next_offset))
        })
        .await
    }

    /// Publishes `payload` only if it would land at `expected`.
    pub(crate) async fn publish_if(
        &self,
        stream: &str,
        payload: Vec<u8>,
        expected: u64,
    ) -> Result<ConditionalWrite> {
        placed(|| {
            self.client.publish_if(
                &self.tenant,
                &self.namespace,
                stream,
                None,
                vec![payload.clone()],
                expected,
            )
        })
        .await
        .with_context(|| format!("publish to {stream}"))
    }

    /// Publishes `payload` and returns the offset the broker gave it.
    pub(crate) async fn publish(&self, stream: &str, payload: Vec<u8>) -> Result<u64> {
        let publisher = self.client.publisher().await?;
        let offset = placed(|| {
            publisher.publish(
                &self.tenant,
                &self.namespace,
                stream,
                payload.clone(),
                AckMode::PerMessage,
            )
        })
        .await
        .with_context(|| format!("publish to {stream}"))?;
        offset.context("the broker did not report an offset")
    }
}

/// Reads pages from offset 0 until an empty one. `read` returns a page's
/// records and the offset after it. A shard with no leader is waited out, since
/// a read has no effect to repeat.
async fn pages_to_tip<F, Fut>(stream: &str, mut read: F) -> Result<(Vec<(u64, Vec<u8>)>, u64)>
where
    F: FnMut(u64) -> Fut,
    Fut: Future<Output = Result<(Vec<(u64, Vec<u8>)>, u64)>>,
{
    let mut out = Vec::new();
    let mut from = 0;
    loop {
        let (records, next) = match leaderless(|| read(from)).await {
            Ok(page) => page,
            // Felix refuses an offset past its tail: `from` is the tip.
            Err(e) if past_the_tail(&e) => return Ok((out, from)),
            Err(e) => return Err(e.context(format!("read {stream} from offset {from}"))),
        };
        if records.is_empty() {
            // A page of blank offsets (refused conditional publishes) holds no
            // record but still moves the cursor; only a stalled one is the tip.
            if next > from {
                from = next;
                continue;
            }
            return Ok((out, from));
        }
        out.extend(records);
        anyhow::ensure!(
            next > from,
            "reading {stream} did not advance past offset {from}"
        );
        from = next;
    }
}

/// What a broker says while its shard has no leader to serve the request.
const LEADERLESS: [&str; 8] = [
    "no longer holds a lease",
    "lease lapsed",
    "publish not served",
    "this broker is not serving the shard",
    "no committed mark yet",
    "shard is not assigned to any broker",
    "still opening",
    "is not open on this broker yet",
];

/// What a broker says while a new stream's shard has no owner yet or is still
/// opening. A 0.8 broker says the shard's Raft group "is not open on this broker
/// yet" until it has joined the group.
const NOT_READY: [&str; 3] = [
    "shard is not assigned to any broker",
    "still opening",
    "is not open on this broker yet",
];

/// Runs `op`, trying again while the broker says the shard is not ready. The
/// control plane places a new stream's shard after it answers the create. No
/// other failure is retried: a second publish could land twice.
async fn placed<T, F, Fut>(mut op: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let deadline = Instant::now() + PLACEMENT_WAIT;
    loop {
        match op().await {
            Err(err) if Instant::now() < deadline && is_not_ready(&err) => {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            done => return done,
        }
    }
}

/// The bounded wait every read and restore step shares: how long is left and
/// how long to sleep before the next try.
pub(crate) struct Patience {
    deadline: Instant,
    wait: Duration,
}

impl Patience {
    pub(crate) fn new() -> Self {
        Self {
            deadline: Instant::now() + LEADERLESS_WAIT,
            wait: Duration::from_millis(250),
        }
    }

    /// Sleeps and returns true if `err` is a shard with no leader and the wait
    /// is not used up; false means the caller should give the error up.
    pub(crate) async fn again(&mut self, err: &anyhow::Error) -> bool {
        if Instant::now() >= self.deadline || !is_leaderless(err) {
            return false;
        }
        tokio::time::sleep(self.wait).await;
        self.wait = (self.wait * 2).min(Duration::from_secs(4));
        true
    }
}

/// Runs `op` again while the broker says the shard has no leader, up to the
/// bound. Only for calls that are safe to repeat, such as reads.
pub(crate) async fn leaderless<T, F, Fut>(mut op: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut patience = Patience::new();
    loop {
        match op().await {
            Err(err) if patience.again(&err).await => {}
            done => return done,
        }
    }
}

fn past_the_tail(err: &anyhow::Error) -> bool {
    err.downcast_ref::<SubscribeCursorError>()
        .is_some_and(|c| c.reason == CursorErrorReason::InFuture)
}

/// Whether the broker says the shard has no leader to take the request right
/// now: a lost lease, a shard that moved, or one not yet open. Nothing else is
/// transient.
pub(crate) fn is_leaderless(err: &anyhow::Error) -> bool {
    let text = format!("{err:#}");
    LEADERLESS.iter().any(|marker| text.contains(marker))
}

fn is_not_ready(err: &anyhow::Error) -> bool {
    // Felix classes a refusal it sends before applying anything as retry or
    // retry_after.
    if let Some(broker) = err.downcast_ref::<BrokerError>()
        && matches!(broker.retry, RetryClass::Retry | RetryClass::RetryAfter)
    {
        return true;
    }
    // An older broker sends no class, only the words.
    let text = format!("{err:#}");
    NOT_READY.iter().any(|marker| text.contains(marker))
}

async fn send(request: reqwest::RequestBuilder, doing: &str) -> Result<reqwest::Response> {
    let response = request
        .send()
        .await
        .with_context(|| format!("could not {doing}"))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let text = response.text().await.unwrap_or_default();
    bail!("could not {doing}: {status}: {text}")
}

fn string(body: &Value, field: &str) -> Result<String> {
    body[field]
        .as_str()
        .map(str::to_owned)
        .with_context(|| format!("the reply has no `{field}`"))
}

#[cfg(test)]
mod tests;
