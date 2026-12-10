//! The HTTP layer: one authenticated call against the API, with the token confined to https or loopback.
use crate::{Result, token::Credential};
use reqwest::{
    Method, Url,
    blocking::Client,
    header::{ACCEPT, CONTENT_TYPE, LOCATION},
};
use serde_json::Value;
use std::{io::Read, net::IpAddr, time::Duration};

pub const DEFAULT_API: &str = "https://api.spritesmith.ai";
const BODY_LIMIT: u64 = 256 << 20;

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

pub fn check_transport(url: &Url) -> Result<()> {
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    if url.scheme() == "https"
        || (url.scheme() == "http"
            && (host.eq_ignore_ascii_case("localhost")
                || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())))
    {
        return Ok(());
    }
    Err("refusing to send the spritesmith API token over plaintext to a remote host; configure an https:// API or unset SPRITESMITH_API_TOKEN".into())
}

pub struct Api {
    base: String,
    credential: Credential,
    client: Client,
}

impl Api {
    pub fn new(base: &str, credential: Credential) -> Result<Self> {
        let url = Url::parse(base).map_err(|e| format!("invalid API base {base:?}: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("API base {base:?} must be an http(s) URL").into());
        }
        if !credential.value.is_empty() {
            check_transport(&url)?;
        }
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            credential,
            client,
        })
    }

    /// `path` starts with `/` and carries its own query string.
    pub fn call(&self, method: Method, path: &str, body: Body) -> Result<Reply> {
        let (content_type, bytes) = match body {
            Body::None => (String::new(), Vec::new()),
            Body::Json(v) => ("application/json".to_owned(), serde_json::to_vec(&v)?),
            Body::Multipart(m) => m.finish(),
        };
        let mut url = Url::parse(&format!("{}{path}", self.base))?;
        let origin = url.host_str().unwrap_or("").to_owned();
        let (mut method, mut send_body) = (method, !bytes.is_empty());
        for hop in 0..=10 {
            if !self.credential.value.is_empty() {
                check_transport(&url)?;
                if url.host_str() != Some(origin.as_str()) {
                    return Err(
                        "refusing to redirect the spritesmith API token to another host".into(),
                    );
                }
            }
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .timeout(Duration::from_secs(300))
                .header(ACCEPT, "*/*");
            if send_body {
                request = request
                    .header(CONTENT_TYPE, content_type.as_str())
                    .body(bytes.clone());
            }
            if !self.credential.value.is_empty() {
                request = request.bearer_auth(&self.credential.value);
            }
            let response = request.send().map_err(|e| e.without_url())?;
            let status = response.status();
            if matches!(status.as_u16(), 301..=303 | 307 | 308)
                && let Some(location) = response.headers().get(LOCATION)
            {
                if hop == 10 {
                    return Err("stopped after 10 redirects".into());
                }
                url = url.join(location.to_str()?)?;
                if matches!(status.as_u16(), 301..=303) {
                    method = Method::GET;
                    send_body = false;
                }
                continue;
            }
            let content_type = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            let mut data = Vec::new();
            response.take(BODY_LIMIT + 1).read_to_end(&mut data)?;
            if data.len() as u64 > BODY_LIMIT {
                return Err("the API answer is larger than 256 MiB".into());
            }
            if status.is_success() {
                return Ok(Reply {
                    content_type,
                    body: data,
                });
            }
            return Err(Box::new(ApiError {
                status: status.as_u16(),
                message: self.failure_message(status.as_u16(), &data),
            }));
        }
        unreachable!()
    }

    fn failure_message(&self, status: u16, data: &[u8]) -> String {
        if status == 401 {
            return if self.credential.value.is_empty() {
                format!(
                    "unauthorized: the API requires a spritesmith API token and none is configured.\n  Create a Clerk API key for your spritesmith account, then export {}=<token>\n  or write the token to {} and run: chmod 600 {}",
                    crate::token::ENV,
                    crate::token::hint(),
                    crate::token::hint()
                )
            } else {
                format!(
                    "unauthorized: the API rejected the spritesmith API token from {}.\n  It may have been revoked or expired. Replace it and try again.",
                    self.credential.source
                )
            };
        }
        let message = error_message(data);
        if message.is_empty() {
            format!("API returned status {status}")
        } else {
            message
        }
    }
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
