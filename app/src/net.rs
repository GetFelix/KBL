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

/// Milliseconds since the epoch.
pub fn now_ms() -> f64 {
    #[cfg(feature = "web")]
    return js_sys::Date::now();
    #[cfg(not(feature = "web"))]
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// The query string the app was opened with: the page's own address on the web, and on
/// desktop the `KBL_LINK` view link, so the same link opens the same board in both.
pub fn opened_with() -> String {
    #[cfg(feature = "web")]
    return web_sys::window()
        .and_then(|w| w.location().search().ok())
        .unwrap_or_default();
    #[cfg(not(feature = "web"))]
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
    let _ = (search, push);
}

/// The address's query string now, after any view changes.
pub fn current_search() -> String {
    opened_with()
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
