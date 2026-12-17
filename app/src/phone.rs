//! What only the phone app does (docs/design/native-sign-in.md): it takes the `kbl://` links the
//! system hands it, keeps the board's link and the sign-in in the phone's own keychain, and opens
//! the system browser. What the links say is read in `logic/app_sign_in.rs`.
//!
//! iOS hands a link to the app's delegate, which Dioxus passes on as an `Opened` event (see
//! `main.rs`). Android puts it in the activity's intent; the activity is a single task, so a link
//! that comes back while KBL runs replaces the intent (`android/MainActivity.kt`), and
//! [`pump`] reads it.

use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::logic::app_sign_in::{OPEN_LINK, PHONE_REDIRECT};

/// The most links that wait to be read; a new one drops the oldest. Only a sign-in's own link
/// and an open link are kept, so a few is plenty.
const INBOX_MAX: usize = 8;
/// The keychain entry that keeps the board's link between runs. It may carry the view token, so
/// it is kept as a secret.
const LINK_SERVICE: &str = "KBL link";
const LINK_ACCOUNT: &str = "board";

/// `kbl://` links handed to the app and not yet read.
static INBOX: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The board's link, a view link's query, as `KBL_LINK` carries it on desktop.
static LINK: Mutex<Option<String>> = Mutex::new(None);

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes a link the system handed the app. Anything but a sign-in's link or an open link is
/// dropped unread.
pub fn opened(url: &str) {
    if !(url.starts_with(PHONE_REDIRECT) || url.starts_with(OPEN_LINK)) {
        return;
    }
    let mut inbox = lock(&INBOX);
    if inbox.len() >= INBOX_MAX {
        inbox.remove(0);
    }
    inbox.push(url.to_string());
}

/// The oldest waiting link that starts with `start`, taken from the inbox.
pub fn take(start: &str) -> Option<String> {
    pump();
    let mut inbox = lock(&INBOX);
    let at = inbox.iter().position(|u| u.starts_with(start))?;
    Some(inbox.remove(at))
}

/// Before the app starts: the board's link kept from the last run, and on Android the link the
/// app was opened with, if any.
pub fn start() {
    *lock(&LINK) = secret(LINK_SERVICE, LINK_ACCOUNT);
    pump();
}

/// The board's link this run uses: empty until the person opens one.
pub fn link() -> String {
    lock(&LINK).clone().unwrap_or_default()
}

/// Uses `query` as the board's link from now on, and keeps it for the next run.
pub fn set_link(query: &str) {
    *lock(&LINK) = Some(query.to_string());
    keep_secret(LINK_SERVICE, LINK_ACCOUNT, query);
}

/// Opens `url` in the system browser.
pub fn open_browser(url: &str) -> Result<(), String> {
    webbrowser::open(url).map_err(|e| format!("cannot open the browser: {e}"))
}

/// The secret kept as `service` and `account`, if the keychain holds one.
pub fn secret(service: &str, account: &str) -> Option<String> {
    entry(service, account)?
        .get_password()
        .ok()
        .filter(|t| !t.is_empty())
}

/// Keeps `value`, replacing what was there. A keychain the app cannot use leaves it in memory
/// only, so the next run asks again.
pub fn keep_secret(service: &str, account: &str, value: &str) {
    if let Some(e) = entry(service, account)
        && let Err(err) = e.set_password(value)
    {
        dioxus::logger::tracing::warn!("the keychain did not keep {service}: {err}");
    }
}

/// Deletes the secret kept as `service` and `account`.
pub fn forget_secret(service: &str, account: &str) {
    if let Some(e) = entry(service, account) {
        let _ = e.delete_credential();
    }
}

fn entry(service: &str, account: &str) -> Option<keyring_core::Entry> {
    static READY: OnceLock<bool> = OnceLock::new();
    let ready = *READY.get_or_init(|| match native_store() {
        Ok(Some(store)) => {
            keyring_core::set_default_store(store);
            true
        }
        Ok(None) => false,
        Err(e) => {
            dioxus::logger::tracing::warn!("no keychain on this phone: {e}");
            false
        }
    });
    if !ready {
        return None;
    }
    keyring_core::Entry::new(service, account).ok()
}

/// Android's store: each secret sealed with a key the Android Keystore holds, in the app's own
/// shared preferences.
#[cfg(target_os = "android")]
fn native_store() -> keyring_core::Result<Option<std::sync::Arc<keyring_core::CredentialStore>>> {
    Ok(Some(android_native_keyring_store::Store::new()?))
}

/// iOS's data-protection keychain, in the app's own access group and not synced to iCloud.
#[cfg(target_os = "ios")]
fn native_store() -> keyring_core::Result<Option<std::sync::Arc<keyring_core::CredentialStore>>> {
    Ok(Some(apple_native_keyring_store::protected::Store::new()?))
}

/// A mobile build for another system (CI's check on Linux) has no keychain: the sign-in lasts
/// the run.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn native_store() -> keyring_core::Result<Option<std::sync::Arc<keyring_core::CredentialStore>>> {
    Ok(None)
}

/// Reads the link the activity's intent carries now, and takes it when it is new. iOS and other
/// systems hand links over as events instead, so this does nothing there.
pub fn pump() {
    #[cfg(target_os = "android")]
    {
        static LAST: Mutex<Option<String>> = Mutex::new(None);
        let Some(url) = android::intent_link() else {
            return;
        };
        let mut last = lock(&LAST);
        if last.as_deref() != Some(url.as_str()) {
            opened(&url);
            *last = Some(url);
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::JavaVM;
    use jni::objects::{JObject, JString};

    /// `getIntent().getDataString()` on the activity, through JNI.
    pub fn intent_link() -> Option<String> {
        let ctx = ndk_context::android_context();
        // SAFETY: ndk-context hands out the process's JavaVM and the activity, which Dioxus set
        // up before main and which live as long as the app.
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
        let read = env.with_local_frame(8, |env| -> jni::errors::Result<Option<String>> {
            let intent = env
                .call_method(&activity, "getIntent", "()Landroid/content/Intent;", &[])?
                .l()?;
            if intent.is_null() {
                return Ok(None);
            }
            let data = env
                .call_method(&intent, "getDataString", "()Ljava/lang/String;", &[])?
                .l()?;
            if data.is_null() {
                return Ok(None);
            }
            Ok(Some(env.get_string(&JString::from(data))?.into()))
        });
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        read.ok().flatten()
    }
}
