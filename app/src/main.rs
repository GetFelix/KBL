//! KBL's interface in Dioxus: the same page on the web, desktop and phones, drawn from the
//! same fold the TypeScript dashboard reads (kbl-wasm), in the GetFelix design language.

mod app;
mod board;
mod dom;
#[cfg(any(test, feature = "fixture"))]
mod fixture;
mod follow;
// Ported whole from the TypeScript page; later parts of the port use the rest.
#[allow(dead_code)]
mod logic;
#[allow(dead_code)]
mod model;
#[cfg(feature = "native")]
mod native_sign_in;
mod net;
#[cfg(all(feature = "mobile", not(feature = "desktop")))]
mod phone;
mod session;
mod tracker;
mod ui;

fn main() {
    #[cfg(feature = "desktop")]
    {
        use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
        // KBL_WINDOW=WIDTHxHEIGHT sets the first window's size, for screenshots at a set width.
        let (w, h) = std::env::var("KBL_WINDOW")
            .ok()
            .and_then(|s| {
                s.split_once('x')
                    .and_then(|(w, h)| Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?)))
            })
            .unwrap_or((1440.0, 960.0));
        let window = WindowBuilder::new()
            .with_title("KBL")
            .with_inner_size(LogicalSize::new(w, h))
            .with_min_inner_size(LogicalSize::new(360.0, 480.0));
        // The page's own --bg, so the window is not white before the page draws.
        let config = Config::new()
            .with_window(window)
            .with_background_color((0x15, 0x17, 0x29, 0xff));
        dioxus::LaunchBuilder::desktop()
            .with_cfg(config)
            .launch(ui::App);
    }
    #[cfg(all(feature = "mobile", not(feature = "desktop")))]
    {
        use dioxus::mobile::Config;
        use dioxus::mobile::tao::event::Event;
        phone::start();
        // iOS hands the app its kbl:// links as an Opened event; Android's come in the intent,
        // which phone::pump reads.
        let config = Config::new().with_custom_event_handler(|event, _| {
            if let Event::Opened { urls } = event {
                for url in urls {
                    phone::opened(url.as_str());
                }
            }
        });
        dioxus::LaunchBuilder::mobile()
            .with_cfg(config)
            .launch(ui::phone::Root);
    }
    #[cfg(not(any(feature = "desktop", feature = "mobile")))]
    dioxus::launch(ui::App);
}
