//! Browser device sign-in. Device and bearer credentials stay within the configured API origin.
use crate::{
    Result,
    client::{Api, ApiBase, ApiError, AuthReply, Body, loopback, workspace_id},
    session::{Session, Store, valid_token},
};
use reqwest::{Method, Url};
use serde_json::{Value, json};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const DEVICE_TIMEOUT: u64 = 600;

pub fn login(base: ApiBase, no_browser: bool) -> Result<Value> {
    let store = Store::new(&base.origin)?;
    if let Some(existing) = store.load()? {
        let token = existing.token.clone();
        let api = Api::new(base.clone(), Some(existing))?;
        let reply = api.auth(
            Method::GET,
            "/v1/cli/whoami",
            Body::None,
            true,
            REQUEST_TIMEOUT,
        )?;
        if reply.status != 401 {
            success(reply, "check the saved sign-in")?;
            return Err(
                "a session is already saved for this API. Run `spritesmith logout` first".into(),
            );
        }
        if !store.remove(&token)? {
            return Err("the saved sign-in changed. Run `spritesmith login` again".into());
        }
    }
    let local = base.local;
    let api = Api::new(base.clone(), None)?;
    let device = success(
        api.auth(
            Method::POST,
            "/v1/cli/device",
            Body::Json(json!({})),
            false,
            REQUEST_TIMEOUT,
        )?,
        "start sign-in",
    )?;
    let code = device["device_code"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512 && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or("the sign-in API returned an invalid device response")?;
    let user_code = device["user_code"]
        .as_str()
        .filter(|s| {
            s.len() == 9
                && s.bytes().enumerate().all(|(i, b)| {
                    if i == 4 {
                        b == b'-'
                    } else {
                        b.is_ascii_uppercase() || b.is_ascii_digit()
                    }
                })
        })
        .ok_or("the sign-in API returned an invalid verification code")?;
    let address = device["verification_uri"]
        .as_str()
        .filter(|s| verification_url(s, local))
        .ok_or("the sign-in API returned an untrusted verification URL")?;
    let expires_in = device["expires_in"]
        .as_u64()
        .filter(|s| *s > 0)
        .ok_or("the sign-in API returned an invalid expiration")?;
    let interval = device["interval"]
        .as_u64()
        .filter(|s| (1..=DEVICE_TIMEOUT).contains(s))
        .ok_or("the sign-in API returned an invalid polling interval")?;
    let expires = Instant::now() + Duration::from_secs(expires_in.min(DEVICE_TIMEOUT));
    let mut interval = Duration::from_secs(interval);
    eprintln!("Open {address} and enter code {user_code} to sign in.");
    if !no_browser && !open_browser(address) {
        eprintln!("The browser could not open automatically. Open the address above to continue.");
    }

    loop {
        let remaining = expires.saturating_duration_since(Instant::now());
        thread::sleep(interval.min(remaining));
        let remaining = expires.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("the sign-in code expired. Run `spritesmith login` again".into());
        }
        let answer = match api.auth(
            Method::POST,
            "/v1/cli/token",
            Body::Json(json!({"device_code": code})),
            false,
            remaining.min(REQUEST_TIMEOUT),
        ) {
            Ok(answer) => answer,
            Err(error)
                if error
                    .downcast_ref::<reqwest::Error>()
                    .is_some_and(reqwest::Error::is_timeout) =>
            {
                interval = (interval * 2).min(Duration::from_secs(DEVICE_TIMEOUT));
                continue;
            }
            Err(error) => return Err(error),
        };
        if answer.status == 400 {
            match answer.json["error"].as_str() {
                Some("authorization_pending") => continue,
                Some("slow_down") => {
                    interval += Duration::from_secs(5);
                    continue;
                }
                Some("access_denied") => return Err("sign-in was denied in the browser".into()),
                Some("expired_token" | "invalid_grant") => {
                    return Err(
                        "the sign-in code is no longer valid. Run `spritesmith login` again".into(),
                    );
                }
                _ => (),
            }
        }
        let value = success(answer, "complete sign-in")?;
        let token = value["access_token"]
            .as_str()
            .filter(|s| valid_token(s))
            .ok_or("the sign-in API returned an invalid session")?;
        if value["token_type"].as_str() != Some("Bearer") {
            return Err("the sign-in API returned an invalid session type".into());
        }
        let username = value["username"]
            .as_str()
            .ok_or("the sign-in API omitted the username")?
            .replace(token, "[redacted]")
            .replace(code, "[redacted]");
        let session = Session {
            token: token.to_owned(),
            workspace: None,
        };
        if let Err(error) = store.save_login(&session) {
            if let Ok(api) = Api::new(base, Some(session)) {
                let _ = api.auth(
                    Method::POST,
                    "/v1/cli/logout",
                    Body::Json(json!({})),
                    true,
                    REQUEST_TIMEOUT,
                );
            }
            return Err(error);
        }
        return Ok(json!({"username": username}));
    }
}

pub fn logout(base: ApiBase) -> Result<Value> {
    let store = Store::new(&base.origin)?;
    let Some(session) = store.load()? else {
        return Ok(json!({"signed_out": true}));
    };
    let token = session.token.clone();
    let api = Api::new(base, Some(session))?;
    let reply = api.auth(
        Method::POST,
        "/v1/cli/logout",
        Body::Json(json!({})),
        true,
        REQUEST_TIMEOUT,
    )?;
    if reply.status != 401 {
        let value = success(reply, "sign out")?;
        if value["ok"].as_bool() != Some(true) {
            return Err(
                "the sign-in API did not confirm sign-out. Run `spritesmith logout` again".into(),
            );
        }
    }
    if !store.remove(&token)? {
        return Err(
            "a different sign-in replaced this one. Run `spritesmith logout` again to sign it out"
                .into(),
        );
    }
    Ok(json!({"signed_out": true}))
}

pub fn whoami(base: ApiBase) -> Result<Value> {
    let session = session(&Store::new(&base.origin)?)?;
    account(&Api::new(base, Some(session))?)
}

pub fn workspace(base: ApiBase, target: Option<&str>) -> Result<Value> {
    let store = Store::new(&base.origin)?;
    let session = session(&store)?;
    let explicit = base.workspace.clone();
    let selected = explicit
        .as_deref()
        .or(session.workspace.as_deref())
        .unwrap_or("personal")
        .to_owned();
    let token = session.token.clone();
    let identity = account(&Api::new(base, Some(session))?)?;
    let organizations = identity["organizations"]
        .as_array()
        .ok_or("missing workspace list")?;
    let Some(target) = target else {
        return Ok(json!({"selected": selected, "organizations": organizations}));
    };
    let workspace = if target == "personal" {
        None
    } else if let Some(id) = organizations
        .iter()
        .filter_map(|org| org["id"].as_str())
        .find(|id| *id == target)
    {
        Some(id.to_owned())
    } else {
        let mut matches = organizations
            .iter()
            .filter(|org| org["name"].as_str() == Some(target))
            .filter_map(|org| org["id"].as_str());
        let id = matches
            .next()
            .ok_or("workspace not found. Run `spritesmith workspace list`")?;
        if matches.next().is_some() {
            return Err("multiple workspaces have that name. Select by ID".into());
        }
        Some(id.to_owned())
    };
    store.set_workspace(&token, workspace.clone())?;
    let saved = workspace.as_deref().unwrap_or("personal");
    if let Some(override_id) = explicit.as_deref().filter(|id| *id != saved) {
        eprintln!(
            "The organization in the API base overrides the saved workspace for this invocation."
        );
        return Ok(json!({"selected": override_id, "saved": saved}));
    }
    Ok(json!({"selected": saved}))
}

fn session(store: &Store) -> Result<Session> {
    store
        .load()?
        .ok_or_else(|| "sign in with `spritesmith login` first".into())
}

fn account(api: &Api) -> Result<Value> {
    let value = success(
        api.auth(
            Method::GET,
            "/v1/cli/whoami",
            Body::None,
            true,
            REQUEST_TIMEOUT,
        )?,
        "read the signed-in account",
    )?;
    let field = |value: &Value| {
        value
            .as_str()
            .map(|s| api.redact(s))
            .ok_or("the sign-in API returned an invalid account")
    };
    let organizations = value["organizations"]
        .as_array()
        .ok_or("the sign-in API returned an invalid workspace list")?
        .iter()
        .map(|org| {
            let id = field(&org["id"])?;
            if !workspace_id(&id) {
                return Err("the sign-in API returned an invalid workspace ID");
            }
            Ok(json!({"id": id, "name": field(&org["name"])?, "role": field(&org["role"])?}))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(json!({
        "username": field(&value["username"])?,
        "expires_at": field(&value["expires_at"])?,
        "organizations": organizations,
    }))
}

fn success(reply: AuthReply, action: &str) -> Result<Value> {
    if (200..300).contains(&reply.status) {
        return Ok(reply.json);
    }
    let message = if reply.status == 401 {
        "unauthorized. Run `spritesmith login` to sign in again".to_owned()
    } else {
        format!("could not {action} (API status {})", reply.status)
    };
    Err(Box::new(ApiError {
        status: reply.status,
        message,
    }))
}

fn verification_url(raw: &str, local: bool) -> bool {
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/device"
        && (raw == "https://app.spritesmith.ai/device"
            || (local
                && url.as_str() == raw
                && matches!(url.scheme(), "http" | "https")
                && loopback(&url)))
}

fn open_browser(address: &str) -> bool {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/open");
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = if std::env::var_os("WSL_INTEROP").is_some()
        && std::path::Path::new("/mnt/c/Windows/System32/rundll32.exe").is_file()
    {
        let mut command = Command::new("/mnt/c/Windows/System32/rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let mut command = Command::new("xdg-open");
    // A launcher may wait for the browser to exit. Sign-in polling starts immediately.
    match command
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            thread::spawn(move || {
                if !child.wait().is_ok_and(|status| status.success()) {
                    eprintln!(
                        "The browser could not open automatically. Open the address above to continue."
                    );
                }
            });
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::verification_url;

    #[test]
    fn verification_links_are_limited_to_the_production_app_or_local_development() {
        assert!(verification_url("https://app.spritesmith.ai/device", false));
        assert!(verification_url("http://localhost:4000/device", true));
        assert!(verification_url("http://[::1]:4000/device", true));
        for address in [
            "https://evil.invalid/device",
            "https://app.spritesmith.ai.evil.invalid/device",
            "https://app.spritesmith.ai:8080/device",
            "https://app.spritesmith.ai/device?token=secret",
            "https://sm:secret@app.spritesmith.ai/device",
            "https://app.spritesmith.ai/device#auth",
            "http://localhost:4000/device",
        ] {
            assert!(!verification_url(address, false), "{address}");
        }
    }
}
