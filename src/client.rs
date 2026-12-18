//! The HTTP layer: one authenticated call against the API, with the token confined to https or loopback.
use crate::{Result, session::Session};
use reqwest::{
    Method, Url,
    blocking::Client,
    header::{ACCEPT, CONTENT_TYPE},
};
use serde_json::Value;
use std::{io::Read, net::IpAddr, time::Duration};

pub const DEFAULT_API: &str = "https://api.spritesmith.ai";
const BODY_LIMIT: u64 = 256 << 20;
const AUTH_LIMIT: u64 = 32 << 10;

pub enum Body {
    None,
    Json(Value),
    Multipart(Multipart),
}

/// A multipart/form-data body assembled by hand, so no extra dependency is needed.
pub struct Multipart {
    boundary: String,
    data: Vec<u8>,
}
impl Multipart {
    pub fn new() -> Self {
        Self {
            boundary: format!("spritesmith-{}", uuid::Uuid::new_v4().simple()),
            data: Vec::new(),
        }
    }
    fn header(&mut self, disposition: &str, content_type: Option<&str>) {
        self.data.extend(
            format!(
                "--{}\r\nContent-Disposition: form-data; {disposition}\r\n",
                self.boundary
            )
            .as_bytes(),
        );
        if let Some(content_type) = content_type {
            self.data
                .extend(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        self.data.extend(b"\r\n");
    }
    pub fn text(&mut self, name: &str, value: &str) {
        self.header(&format!("name=\"{name}\""), None);
        self.data.extend(value.as_bytes());
        self.data.extend(b"\r\n");
    }
    pub fn file(&mut self, name: &str, filename: &str, content_type: &str, bytes: &[u8]) {
        let filename: String = filename
            .chars()
            .map(|c| {
                if c == '"' || c.is_control() || c == '\\' {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        self.header(
            &format!("name=\"{name}\"; filename=\"{filename}\""),
            Some(content_type),
        );
        self.data.extend(bytes);
        self.data.extend(b"\r\n");
    }
    fn finish(mut self) -> (String, Vec<u8>) {
        self.data
            .extend(format!("--{}--\r\n", self.boundary).as_bytes());
        (
            format!("multipart/form-data; boundary={}", self.boundary),
            self.data,
        )
    }
}

pub struct Reply {
    pub content_type: String,
    pub body: Vec<u8>,
}
impl Reply {
    pub fn media_type(&self) -> String {
        self.content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    }
    pub fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.body)
            .map_err(|e| format!("the API answered with invalid JSON: {e}").into())
    }
}

/// A non-success answer from the API. The message is the server's own text.
#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}

/// The server's error text, verbatim: `error.message`, `error` or `message` from JSON, else the body.
pub fn error_message(body: &[u8]) -> String {
    if let Ok(v) = serde_json::from_slice::<Value>(body) {
        for candidate in [&v["error"]["message"], &v["error"], &v["message"]] {
            if let Some(text) = candidate.as_str().filter(|s| !s.is_empty()) {
                return text.to_owned();
            }
        }
    }
    String::from_utf8_lossy(body).trim().to_owned()
}

pub fn loopback(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub fn check_transport(url: &Url) -> Result<()> {
    if url.scheme() == "https" || (url.scheme() == "http" && loopback(url)) {
        return Ok(());
    }
    Err("the spritesmith API base requires HTTPS or a loopback HTTP address".into())
}

#[derive(Clone)]
pub struct ApiBase {
    pub origin: String,
    pub workspace: Option<String>,
    pub local: bool,
    root: String,
}

pub fn workspace_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl ApiBase {
    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let url = Url::parse(raw).map_err(|_| "invalid spritesmith API base URL")?;
        check_transport(&url)?;
        if url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(
                "the spritesmith API base must omit credentials, queries and fragments".into(),
            );
        }
        let path = url.path().trim_end_matches('/');
        let (prefix, scope) = match path.strip_prefix("/api") {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => ("/api", rest),
            _ => ("", path),
        };
        let workspace = if scope.is_empty() {
            None
        } else if let Some(id) = scope.strip_prefix("/orgs/").filter(|id| workspace_id(id)) {
            Some(id.to_owned())
        } else {
            return Err(
                "the spritesmith API base accepts only /api and /orgs/<id> path prefixes".into(),
            );
        };
        let origin = url.origin().ascii_serialization();
        Ok(Self {
            root: format!("{origin}{prefix}"),
            origin,
            workspace,
            local: loopback(&url),
        })
    }
}

pub struct Api {
    base: ApiBase,
    session: Option<Session>,
    client: Client,
    export_only: bool,
}

pub struct AuthReply {
    pub status: u16,
    pub json: Value,
}

impl Api {
    pub fn new(base: ApiBase, session: Option<Session>) -> Result<Self> {
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
        if base.local {
            client = client.no_proxy();
        }
        let client = client.build().map_err(|e| e.without_url())?;
        Ok(Self {
            base,
            session,
            client,
            export_only: false,
        })
    }

    pub fn export_token(
        base: ApiBase,
        token: &str,
        loopback_binding: Option<&str>,
    ) -> Result<Self> {
        if !token.strip_prefix("sse_").is_some_and(|key| {
            key.len() == 43
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }) {
            return Err("SPRITESMITH_EXPORT_TOKEN has an invalid format".into());
        }
        let bound = if let Some(raw) = loopback_binding {
            let binding = ApiBase::parse(raw)?;
            binding.local && binding.workspace.is_none() && base.root() == binding.root()
        } else {
            base.root() == DEFAULT_API
        };
        if !bound {
            return Err("SPRITESMITH_EXPORT_TOKEN is bound to https://api.spritesmith.ai. For a disposable loopback token, set SPRITESMITH_EXPORT_TOKEN_API_BASE to the exact loopback API base".into());
        }
        let mut api = Self::new(
            base,
            Some(Session {
                token: token.to_owned(),
                workspace: None,
            }),
        )?;
        api.export_only = true;
        Ok(api)
    }

    pub fn workspace(&self) -> Option<&str> {
        self.base
            .workspace
            .as_deref()
            .or_else(|| self.session.as_ref()?.workspace.as_deref())
    }

    /// Use a workspace for one invocation regardless of the saved workspace.
    pub fn scoped(mut self, workspace: Option<&str>) -> Self {
        self.base.workspace = workspace.map(str::to_owned);
        if let Some(session) = &mut self.session {
            session.workspace = None;
        }
        self
    }

    pub fn root(&self) -> &str {
        self.base.root()
    }

    /// Local working copies are tied to the sign-in that pulled them.
    pub fn session_fingerprint(&self) -> Option<String> {
        self.session
            .as_ref()
            .map(|session| sha256(session.token.as_bytes()))
    }

    /// `path` starts with `/` and carries its own query string.
    pub fn call(&self, method: Method, path: &str, body: Body) -> Result<Reply> {
        self.call_with_timeout(method, path, body, Duration::from_secs(300))
    }

    pub fn call_with_timeout(
        &self,
        method: Method,
        path: &str,
        body: Body,
        timeout: Duration,
    ) -> Result<Reply> {
        if self.export_only {
            let path = path
                .strip_prefix("/v1/library/sprites/")
                .map(|path| path.split('/').collect::<Vec<_>>());
            let allowed = matches!(path.as_deref(), Some([id, "versions", version, "export"])
                if crate::source::identifier(id) && version.parse::<u64>().is_ok_and(|n| n > 0));
            if method != Method::GET || !allowed || !matches!(body, Body::None) {
                return Err("an export token can only download saved sprite exports".into());
            }
        }
        let library = path == "/v1/library"
            || path.starts_with("/v1/library/")
            || path.starts_with("/v1/library?");
        let scoped = match self.workspace().filter(|_| library) {
            Some(id) => format!("/orgs/{id}{path}"),
            None => path.to_owned(),
        };
        let (status, reply) = self.send(method, &scoped, body, true, timeout, BODY_LIMIT)?;
        if (200..300).contains(&status) {
            return Ok(reply);
        }
        let message = if status == 401 && self.export_only {
            "unauthorized. Check the project's Spritesmith export token".to_owned()
        } else if status == 401 {
            "unauthorized. Run `spritesmith login` to sign in again".to_owned()
        } else {
            let text = self.redact(&error_message(&reply.body));
            if text.is_empty() {
                format!("API returned status {status}")
            } else {
                text
            }
        };
        Err(Box::new(ApiError { status, message }))
    }

    pub fn redact(&self, text: &str) -> String {
        match self.session.as_ref() {
            Some(session) => text.replace(&session.token, "[redacted]"),
            None => text.to_owned(),
        }
    }

    pub fn auth(
        &self,
        method: Method,
        path: &str,
        body: Body,
        bearer: bool,
        timeout: Duration,
    ) -> Result<AuthReply> {
        if self.export_only {
            return Err("an export token can only download saved sprite exports".into());
        }
        let (status, reply) = self.send(method, path, body, bearer, timeout, AUTH_LIMIT)?;
        let json = if (200..300).contains(&status) {
            serde_json::from_slice(&reply.body)
                .map_err(|_| "the sign-in API answered with invalid JSON")?
        } else {
            serde_json::from_slice(&reply.body).unwrap_or(Value::Null)
        };
        Ok(AuthReply { status, json })
    }

    fn send(
        &self,
        method: Method,
        path: &str,
        body: Body,
        bearer: bool,
        timeout: Duration,
        limit: u64,
    ) -> Result<(u16, Reply)> {
        let url = Url::parse(&format!("{}{path}", self.base.root))
            .map_err(|_| "invalid API request URL")?;
        if url.origin().ascii_serialization() != self.base.origin {
            return Err("refusing an API request outside the configured origin".into());
        }
        let mut request = self
            .client
            .request(method, url)
            .timeout(timeout)
            .header(ACCEPT, "*/*");
        match body {
            Body::None => (),
            Body::Json(value) => {
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(serde_json::to_vec(&value)?);
            }
            Body::Multipart(multipart) => {
                let (content_type, data) = multipart.finish();
                request = request.header(CONTENT_TYPE, content_type).body(data);
            }
        }
        if bearer && let Some(session) = &self.session {
            request = request.bearer_auth(&session.token);
        }
        let response = request.send().map_err(|e| e.without_url())?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            return Err(Box::new(ApiError {
                status,
                message: "the API redirected the request. Configure its direct URL".into(),
            }));
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let mut data = Vec::new();
        response
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(|_| "could not read the API response")?;
        if data.len() as u64 > limit {
            return Err("the API response exceeded the size limit".into());
        }
        Ok((
            status,
            Reply {
                content_type,
                body: data,
            },
        ))
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_transport_handles_tls_loopback_and_plaintext_downgrades() {
        for allowed in [
            "https://api.example.invalid",
            "http://localhost:8080",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
        ] {
            assert!(check_transport(&Url::parse(allowed).unwrap()).is_ok());
        }
        for refused in [
            "http://api.example.invalid",
            "http://127.0.0.1.example.invalid",
            "ftp://localhost",
            "http://192.168.1.2",
        ] {
            assert!(check_transport(&Url::parse(refused).unwrap()).is_err());
        }
    }
    #[test]
    fn server_error_text_is_passed_through_verbatim() {
        let compile = "rig.ts:3:7 error TS2304: Cannot find name 'arm'";
        assert_eq!(
            error_message(format!("{{\"error\":{{\"message\":{compile:?}}}}}").as_bytes()),
            compile
        );
        assert_eq!(error_message(b"{\"error\":\"plain\"}"), "plain");
        assert_eq!(error_message(b"{\"message\":\"m\"}"), "m");
        assert_eq!(error_message(b"  raw text\n"), "raw text");
        assert_eq!(error_message(b""), "");
    }
    #[test]
    fn multipart_bodies_carry_text_and_files() {
        let mut m = Multipart::new();
        m.text("parts", "[]");
        m.file("sheet", "a\"b.png", "image/png", b"\x89PNG");
        let (ct, data) = m.finish();
        let text = String::from_utf8_lossy(&data);
        assert!(ct.starts_with("multipart/form-data; boundary=spritesmith-"));
        assert!(text.contains("name=\"parts\"\r\n\r\n[]\r\n"));
        assert!(text.contains("filename=\"a_b.png\""));
        assert!(text.trim_end().ends_with("--"));
    }
}
