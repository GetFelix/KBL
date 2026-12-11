//! The save file (`KBL_SAVE_FILE`): the GitHub App whose user flow saves a
//! doc as a pull request, where GitHub is, and where the browser comes back
//! to. Off unless set. Docs: docs/design/spec-editor.md "Configuration".

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use reqwest::Url;
use serde::Deserialize;

use crate::auth::settings::{check_scheme, origin, read_secret};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    /// The GitHub App's client id (not its app id).
    client_id: String,
    /// The App's client secret, mode 600 or 400.
    client_secret_file: PathBuf,
    /// The tracker's browser-facing origin. GitHub sends the browser back to
    /// `<public_url>/v1/docs/save/callback`, which must be one of the App's
    /// callback URLs.
    public_url: String,
    /// The dashboard's origin, where the browser goes once the save ended.
    /// Defaults to `public_url`.
    dashboard_url: Option<String>,
    web_url: Option<String>,
    api_url: Option<String>,
    #[serde(default)]
    allow_insecure_http: bool,
}

/// The file, checked, with the secret read.
pub(crate) struct SaveSettings {
    pub(crate) client_id: String,
    pub(crate) client_secret: String,
    pub(crate) public_url: String,
    pub(crate) dashboard_url: String,
    /// GitHub's web origin, for the authorize and token URLs.
    pub(crate) web_url: String,
    /// GitHub's REST API, no trailing slash.
    pub(crate) api_url: String,
}

impl SaveSettings {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read the save file {}", path.display()))?;
        let file: File = serde_json::from_str(&text)
            .with_context(|| format!("parse the save file {}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        Self::from_file(file, base, &|p| read_secret(p))
            .with_context(|| format!("the save file {}", path.display()))
    }

    #[cfg(test)]
    pub(crate) fn parse(text: &str, secrets: &dyn Fn(&Path) -> Result<String>) -> Result<Self> {
        Self::from_file(serde_json::from_str(text)?, Path::new("."), secrets)
    }

    fn from_file(
        file: File,
        base: &Path,
        secrets: &dyn Fn(&Path) -> Result<String>,
    ) -> Result<Self> {
        anyhow::ensure!(!file.client_id.is_empty(), "client_id is empty");
        let secret_path = if file.client_secret_file.is_absolute() {
            file.client_secret_file.clone()
        } else {
            base.join(&file.client_secret_file)
        };
        let client_secret = secrets(&secret_path)?.trim().to_owned();
        anyhow::ensure!(!client_secret.is_empty(), "the client secret is empty");
        let public_url = origin(&file.public_url, "public_url")?;
        let dashboard_url = match &file.dashboard_url {
            Some(d) => origin(d, "dashboard_url")?,
            None => public_url.clone(),
        };
        let url = |raw: Option<&str>, default: &str, what: &str| -> Result<String> {
            let parsed = Url::parse(raw.unwrap_or(default))
                .with_context(|| format!("{what} is not a URL"))?;
            check_scheme(&parsed, file.allow_insecure_http, what)?;
            anyhow::ensure!(
                parsed.query().is_none() && parsed.fragment().is_none(),
                "{what} has no query or fragment"
            );
            Ok(parsed.as_str().trim_end_matches('/').to_owned())
        };
        Ok(Self {
            client_id: file.client_id,
            client_secret,
            public_url,
            dashboard_url,
            web_url: url(file.web_url.as_deref(), "https://github.com", "web_url")?,
            api_url: url(file.api_url.as_deref(), "https://api.github.com", "api_url")?,
        })
    }

    /// Where GitHub sends the browser back.
    pub(crate) fn redirect_uri(&self) -> String {
        format!("{}{CALLBACK_PATH}", self.public_url)
    }

    /// Whether the binding cookie gets `Secure`.
    pub(crate) fn secure(&self) -> bool {
        self.public_url.starts_with("https://")
    }
}

/// The callback route.
pub(crate) const CALLBACK_PATH: &str = "/v1/docs/save/callback";

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(_: &Path) -> Result<String> {
        Ok("s3cret\n".into())
    }

    #[test]
    fn the_file_takes_defaults_and_refuses_what_is_not_safe() {
        let s = SaveSettings::parse(
            r#"{"client_id":"Iv1.abc","client_secret_file":"secret","public_url":"https://kbl.example.com/"}"#,
            &secret,
        )
        .unwrap();
        assert_eq!(s.client_secret, "s3cret");
        assert_eq!(s.dashboard_url, "https://kbl.example.com");
        assert_eq!(s.web_url, "https://github.com");
        assert_eq!(s.api_url, "https://api.github.com");
        assert_eq!(
            s.redirect_uri(),
            "https://kbl.example.com/v1/docs/save/callback"
        );
        for bad in [
            r#"{"client_id":"","client_secret_file":"s","public_url":"https://k"}"#,
            r#"{"client_id":"c","client_secret_file":"s","public_url":"http://kbl.example.com"}"#,
            r#"{"client_id":"c","client_secret_file":"s","public_url":"https://k/path"}"#,
            r#"{"client_id":"c","client_secret_file":"s","public_url":"https://k","api_url":"http://api.example.com"}"#,
            r#"{"client_id":"c","client_secret_file":"s","public_url":"https://k","dashboard_url":"https://d/x"}"#,
            r#"{"client_id":"c","client_secret_file":"s","public_url":"https://k","extra":1}"#,
        ] {
            assert!(SaveSettings::parse(bad, &secret).is_err(), "{bad}");
        }
        let local = SaveSettings::parse(
            r#"{"client_id":"c","client_secret_file":"s","public_url":"http://127.0.0.1:8790","web_url":"http://127.0.0.1:9","api_url":"http://127.0.0.1:9/api"}"#,
            &secret,
        )
        .unwrap();
        assert!(!local.secure());
    }
}
