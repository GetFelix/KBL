//! The one platform seam: a WebSocket, a sleep, the clock and the link the app was opened
//! with. The browser build uses the browser's own; desktop and phones use tokio.

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures_util::StreamExt;

/// What arrives on a socket.
pub enum Incoming {
    Text(String),
    Closed,
}

/// An open socket: frames out through `send`, frames in from `next`.
pub struct Socket {
    out: UnboundedSender<String>,
    inbox: UnboundedReceiver<Incoming>,
    #[cfg(feature = "web")]
    ws: web_sys::WebSocket,
}

impl Socket {
    pub fn send(&self, text: String) {
        #[cfg(feature = "web")]
        {
            let _ = self.ws.send_with_str(&text);
            let _ = &self.out;
        }
        #[cfg(not(feature = "web"))]
        let _ = self.out.unbounded_send(text);
    }

    /// The next frame, or `Closed` once the connection is over.
    pub async fn next(&mut self) -> Incoming {
        self.inbox.next().await.unwrap_or(Incoming::Closed)
    }

    pub fn close(&self) {
        #[cfg(feature = "web")]
        let _ = self.ws.close();
        self.out.close_channel();
    }
}

#[cfg(feature = "web")]
pub async fn open(url: &str) -> Result<Socket, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let ws =
        web_sys::WebSocket::new(url).map_err(|_| format!("{url} is not a WebSocket address"))?;
    let (tx, inbox) = unbounded::<Incoming>();
    let (opened_tx, opened) = futures_channel::oneshot::channel::<bool>();
    let opened_tx = std::rc::Rc::new(std::cell::RefCell::new(Some(opened_tx)));

    let on_open = {
        let opened_tx = opened_tx.clone();
        Closure::<dyn FnMut()>::new(move || {
            if let Some(t) = opened_tx.borrow_mut().take() {
                let _ = t.send(true);
            }
        })
    };
    let on_message = {
        let tx = tx.clone();
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
            if let Some(text) = e.data().as_string() {
                let _ = tx.unbounded_send(Incoming::Text(text));
            }
        })
    };
    let on_close = {
        let tx = tx.clone();
        Closure::<dyn FnMut()>::new(move || {
            if let Some(t) = opened_tx.borrow_mut().take() {
                let _ = t.send(false);
            }
            let _ = tx.unbounded_send(Incoming::Closed);
            tx.close_channel();
        })
    };
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    // The socket owns its handlers for as long as it lives.
    on_open.forget();
    on_message.forget();
    on_close.forget();
    if !opened.await.unwrap_or(false) {
        return Err("the gateway closed the connection".into());
    }
    let (out, _) = unbounded();
    Ok(Socket { out, inbox, ws })
}

#[cfg(not(feature = "web"))]
pub async fn open(url: &str) -> Result<Socket, String> {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let (stream, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| format!("cannot reach the gateway: {e}"))?;
    let (mut sink, mut source) = stream.split();
    let (out, mut outbox) = unbounded::<String>();
    let (tx, inbox) = unbounded::<Incoming>();
    tokio::spawn(async move {
        while let Some(text) = outbox.next().await {
            if sink.send(Message::text(text)).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    tokio::spawn(async move {
        while let Some(Ok(m)) = source.next().await {
            match m {
                Message::Text(t) => {
                    let _ = tx.unbounded_send(Incoming::Text(t.to_string()));
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        let _ = tx.unbounded_send(Incoming::Closed);
    });
    Ok(Socket { out, inbox })
}

pub async fn sleep(ms: u32) {
    #[cfg(feature = "web")]
    gloo_timers::future::TimeoutFuture::new(ms).await;
    #[cfg(not(feature = "web"))]
    tokio::time::sleep(std::time::Duration::from_millis(ms.into())).await;
}

/// A random word, for a key that names one request across retries.
pub fn random_u64() -> u64 {
    #[cfg(feature = "web")]
    return ((js_sys::Math::random() * 4_294_967_296.0) as u64) << 32
        | (js_sys::Math::random() * 4_294_967_296.0) as u64;
    #[cfg(not(feature = "web"))]
    {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(now_ms().to_bits());
        h.finish()
    }
}

/// Milliseconds since the epoch.
pub fn now_ms() -> f64 {
    #[cfg(feature = "web")]
    return js_sys::Date::now();
    #[cfg(not(feature = "web"))]
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// The query string the app was opened with: the page's own address on the web, on desktop the
/// `KBL_LINK` view link, so the same link opens the same board in both, and on a phone the
/// `kbl://open` link the person last opened.
pub fn opened_with() -> String {
    #[cfg(feature = "web")]
    return web_sys::window()
        .and_then(|w| w.location().search().ok())
        .unwrap_or_default();
    #[cfg(all(feature = "mobile", not(any(feature = "web", feature = "desktop"))))]
    return crate::phone::link();
    #[cfg(not(any(feature = "web", all(feature = "mobile", not(feature = "desktop")))))]
    std::env::var("KBL_LINK")
        .ok()
        .and_then(|l| l.split_once('?').map(|(_, q)| q.to_string()))
        .unwrap_or_default()
}

/// Puts `search` in the address without a reload, so a reload or a shared link opens the same
/// view. `push` adds a history entry; otherwise the current one is replaced. Desktop has no address.
pub fn set_address(search: &str, push: bool) {
    #[cfg(feature = "web")]
    if let Some(w) = web_sys::window()
        && let Ok(h) = w.history()
    {
        let path = w.location().pathname().unwrap_or_else(|_| "/".into());
        let url = if search.is_empty() {
            path
        } else {
            format!("{path}?{search}")
        };
        let _ = if push {
            h.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url))
        } else {
            h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url))
        };
    }
    #[cfg(not(feature = "web"))]
    ADDRESS.with(|a| *a.borrow_mut() = Some(search.trim_start_matches('?').to_string()));
    let _ = (search, push);
}

#[cfg(not(feature = "web"))]
thread_local! {
    /// Desktop and mobile have no address bar, so the view's address is kept here, starting
    /// from the `KBL_LINK` view link.
    static ADDRESS: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// What the web build keeps in localStorage, for this run only.
    static LOCAL: std::cell::RefCell<std::collections::BTreeMap<String, String>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// Drops the view's address, so the next board starts from its own link.
#[cfg(all(feature = "mobile", not(feature = "desktop")))]
pub fn forget_address() {
    ADDRESS.with(|a| *a.borrow_mut() = None);
}

/// The address's query string now, after any view changes.
pub fn current_search() -> String {
    #[cfg(feature = "web")]
    return opened_with();
    #[cfg(not(feature = "web"))]
    ADDRESS
        .with(|a| a.borrow().clone())
        .unwrap_or_else(opened_with)
}

/// A value this browser keeps for the viewer across tabs and reloads, such as saved views.
/// None when storage is missing or blocked; the page works without it. Desktop keeps it for
/// the run.
pub fn local_get(key: &str) -> Option<String> {
    #[cfg(feature = "web")]
    return web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(key).ok().flatten());
    #[cfg(not(feature = "web"))]
    LOCAL.with(|l| l.borrow().get(key).cloned())
}

pub fn local_set(key: &str, value: &str) {
    #[cfg(feature = "web")]
    if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = s.set_item(key, value);
    }
    #[cfg(not(feature = "web"))]
    LOCAL.with(|l| l.borrow_mut().insert(key.to_string(), value.to_string()));
}

pub fn local_remove(key: &str) {
    #[cfg(feature = "web")]
    if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = s.remove_item(key);
    }
    #[cfg(not(feature = "web"))]
    LOCAL.with(|l| l.borrow_mut().remove(key));
}

/// Every key kept, for the drafts that start with their prefix.
pub fn local_keys() -> Vec<String> {
    #[cfg(feature = "web")]
    {
        let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
            return Vec::new();
        };
        let n = s.length().unwrap_or(0);
        (0..n).filter_map(|i| s.key(i).ok().flatten()).collect()
    }
    #[cfg(not(feature = "web"))]
    LOCAL.with(|l| l.borrow().keys().cloned().collect())
}

/// A set that reports whether the value was kept: storage can be full or blocked.
pub fn local_try_set(key: &str, value: &str) -> bool {
    #[cfg(feature = "web")]
    return web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .is_some_and(|s| s.set_item(key, value).is_ok());
    #[cfg(not(feature = "web"))]
    {
        local_set(key, value);
        true
    }
}

/// The page's origin, which a draft is kept under so it matches the TypeScript page's. An app
/// window has none, so it uses the tracker it was opened with.
pub fn origin() -> String {
    #[cfg(feature = "web")]
    return web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default();
    #[cfg(not(feature = "web"))]
    tracker_base().unwrap_or_else(|| "app".into())
}

/// Sends the browser to `url`, such as GitHub to approve a save. The desktop and phone apps open
/// their saves in the system browser instead.
#[cfg(not(feature = "native"))]
pub fn go(url: &str) {
    #[cfg(feature = "web")]
    if let Some(w) = web_sys::window() {
        let _ = w.location().set_href(url);
    }
    let _ = url;
}

/// A number in [0, 1) for keys that must differ between requests, such as a pool request's
/// id. Not for secrets.
pub fn random() -> f64 {
    #[cfg(feature = "web")]
    {
        js_sys::Math::random()
    }
    #[cfg(not(feature = "web"))]
    {
        use std::hash::{BuildHasher, RandomState};
        use std::sync::atomic::{AtomicU64, Ordering};
        static CALLS: AtomicU64 = AtomicU64::new(0);
        // RandomState is seeded afresh per process; the counter keeps calls apart within one.
        let h = RandomState::new().hash_one(CALLS.fetch_add(1, Ordering::Relaxed));
        (h >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Whether the viewer is on a Mac, where Mod is ⌘.
pub fn on_mac() -> bool {
    #[cfg(feature = "web")]
    {
        web_sys::window()
            .and_then(|w| w.navigator().platform().ok())
            .is_some_and(|p| p.starts_with("Mac") || p.starts_with("iP"))
    }
    #[cfg(not(feature = "web"))]
    {
        cfg!(target_os = "macos") || cfg!(target_os = "ios")
    }
}

/// Query strings from the browser's back and forward buttons. Desktop has none, so its
/// stream ends at once.
pub fn on_history() -> UnboundedReceiver<String> {
    let (tx, rx) = unbounded::<String>();
    #[cfg(feature = "web")]
    if let Some(w) = web_sys::window() {
        use wasm_bindgen::JsCast;
        use wasm_bindgen::closure::Closure;
        let on_pop = Closure::<dyn FnMut()>::new(move || {
            let search = web_sys::window()
                .and_then(|w| w.location().search().ok())
                .unwrap_or_default();
            let _ = tx.unbounded_send(search);
        });
        let _ = w.add_event_listener_with_callback("popstate", on_pop.as_ref().unchecked_ref());
        on_pop.forget();
    }
    #[cfg(not(feature = "web"))]
    drop(tx);
    rx
}

/// One request to the tracker.
pub struct Http<'a> {
    pub method: &'a str,
    /// A path at the tracker's origin on the web; a whole address from `tracker_base` elsewhere.
    pub url: String,
    pub bearer: Option<String>,
    /// A JSON body.
    pub body: Option<String>,
    /// Sends the tracker's sign-on cookie and the page's own mark (`x-kbl-auth`), which the
    /// tracker asks of refresh and sign-out. The web build only: no other build holds the cookie.
    pub session_cookie: bool,
    pub timeout_ms: u32,
}

/// Sends `req` and gives back the status and body text, or why no answer came ("timed out"
/// when the time ran out).
#[cfg(feature = "web")]
pub async fn http(req: Http<'_>) -> Result<(u16, String), String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let err = |e: wasm_bindgen::JsValue| {
        e.dyn_ref::<js_sys::Error>()
            .map(|e| String::from(e.message()))
            .unwrap_or_else(|| "the request failed".into())
    };
    let headers = web_sys::Headers::new().map_err(err)?;
    if let Some(t) = &req.bearer {
        headers
            .set("authorization", &format!("Bearer {t}"))
            .map_err(err)?;
    }
    if req.body.is_some() {
        headers
            .set("content-type", "application/json")
            .map_err(err)?;
    }
    if req.session_cookie {
        headers.set("x-kbl-auth", "1").map_err(err)?;
    }
    let abort = web_sys::AbortController::new().map_err(err)?;
    let init = web_sys::RequestInit::new();
    init.set_method(req.method);
    init.set_headers(&headers);
    init.set_signal(Some(&abort.signal()));
    // Same origin only: the tracker's cookie goes with a sign-on call and with nothing else.
    init.set_credentials(if req.session_cookie {
        web_sys::RequestCredentials::SameOrigin
    } else {
        web_sys::RequestCredentials::Omit
    });
    if let Some(b) = &req.body {
        init.set_body(&wasm_bindgen::JsValue::from_str(b));
    }
    let window = web_sys::window().ok_or("no window")?;
    let timer = {
        let abort = abort.clone();
        gloo_timers::callback::Timeout::new(req.timeout_ms, move || abort.abort())
    };
    let sent = JsFuture::from(window.fetch_with_str_and_init(&req.url, &init)).await;
    let res: web_sys::Response = match sent {
        Ok(r) => r.unchecked_into(),
        Err(e) => {
            drop(timer);
            return Err(if abort.signal().aborted() {
                "timed out".into()
            } else {
                err(e)
            });
        }
    };
    let text = match res.text() {
        Ok(p) => JsFuture::from(p)
            .await
            .ok()
            .and_then(|t| t.as_string())
            .unwrap_or_default(),
        Err(_) => String::new(),
    };
    drop(timer);
    Ok((res.status(), text))
}

#[cfg(not(feature = "web"))]
pub async fn http(req: Http<'_>) -> Result<(u16, String), String> {
    // Desktop and phones hold no sign-on cookie, so a sign-on call has nowhere to go.
    if req.session_cookie || !req.url.contains("://") {
        return Err("no tracker for sign-on here".into());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(req.timeout_ms.into()))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| e.to_string())?;
    let mut r = client.request(method, &req.url);
    if let Some(t) = &req.bearer {
        r = r.bearer_auth(t);
    }
    if let Some(b) = req.body {
        r = r.header("content-type", "application/json").body(b);
    }
    let res = r.send().await.map_err(|e| {
        if e.is_timeout() {
            "timed out".to_string()
        } else {
            e.to_string()
        }
    })?;
    let status = res.status().as_u16();
    Ok((status, res.text().await.unwrap_or_default()))
}

/// Where the tracker is. The web build talks only to its own origin, so this is empty there.
/// Desktop and phones take it from the link's `tracker=`, and only an https address (or http
/// on this machine): a person token is sent nowhere else.
pub fn tracker_base() -> Option<String> {
    #[cfg(feature = "web")]
    return Some(String::new());
    #[cfg(not(feature = "web"))]
    crate::logic::views::parse_query(&opened_with())
        .into_iter()
        .find(|(k, _)| k == "tracker")
        .and_then(|(_, v)| valid_tracker(&v).map(str::to_string))
}

/// A day and month as `21 Nov`, in this device's time zone on the web and in UTC elsewhere.
pub fn day_month(ms: f64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    #[cfg(all(feature = "web", not(test)))]
    {
        let d = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
        format!("{} {}", d.get_date(), MONTHS[d.get_month() as usize % 12])
    }
    #[cfg(not(all(feature = "web", not(test))))]
    {
        // Days since 1970 to a civil date (Howard Hinnant's algorithm).
        let z = (ms / 86_400_000.0).floor() as i64 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        format!("{d} {}", MONTHS[(m - 1) as usize])
    }
}

/// An https address, or http on this machine, with no user, query or fragment.
#[cfg(any(not(feature = "web"), test))]
pub fn valid_tracker(raw: &str) -> Option<&str> {
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.split('/').next()?;
    if authority.is_empty() || authority.contains('@') || raw.contains(['?', '#']) {
        return None;
    }
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next()?
    } else {
        authority.split(':').next()?
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Some(raw),
        "http"
            if matches!(
                host.to_ascii_lowercase().as_str(),
                "localhost" | "127.0.0.1" | "[::1]"
            ) =>
        {
            Some(raw)
        }
        _ => None,
    }
}

/// The page's own path and query, which a sign-in comes back to.
pub fn here() -> String {
    #[cfg(feature = "web")]
    if let Some(w) = web_sys::window() {
        let l = w.location();
        return format!(
            "{}{}",
            l.pathname().unwrap_or_else(|_| "/".into()),
            l.search().unwrap_or_default()
        );
    }
    "/".into()
}

/// Reloads the page, after a sign-out. Desktop has no page to reload.
#[cfg(feature = "web")]
pub fn reload() {
    #[cfg(feature = "web")]
    if let Some(w) = web_sys::window() {
        let _ = w.location().reload();
    }
}

/// The start of a calendar day where the viewer is, in milliseconds. A native build has no
/// time zone database, so it takes the day in UTC.
pub fn day_start_ms(y: i32, m: u32, d: u32) -> f64 {
    #[cfg(feature = "web")]
    {
        js_sys::Date::new_with_year_month_day(y as u32, m as i32 - 1, d as i32).get_time()
    }
    #[cfg(not(feature = "web"))]
    {
        crate::logic::writes::utc_day_ms(y, m, d)
    }
}

#[cfg(test)]
mod tests {
    use super::valid_tracker;

    #[test]
    fn a_tracker_is_https_or_this_machine() {
        assert!(valid_tracker("https://tracker.example").is_some());
        assert!(valid_tracker("http://localhost:8080").is_some());
        assert!(valid_tracker("http://tracker.example").is_none());
        assert!(valid_tracker("https://user@tracker.example").is_none());
        assert!(valid_tracker("https://tracker.example/?x=1").is_none());
        assert!(valid_tracker("tracker.example").is_none());
    }
}
