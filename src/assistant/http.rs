//! The HTTP call to the Claude API, behind a small trait so tests can play back scripted replies.

use std::fmt;
use std::time::Duration;

pub const API_URL: &str = "https://api.anthropic.com/v1/messages";

/// One POST request. It holds the API key in a header, so it never shows in `Debug` output.
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| *name).collect();
        f.debug_struct("HttpRequest")
            .field("url", &self.url)
            .field("headers", &names)
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends a request and waits for the whole response. `Err` means no response came: the network
/// failed or a timeout passed. An HTTP error status is an `Ok` response.
pub trait Transport: Send + Sync {
    fn post(&self, request: &HttpRequest) -> Result<HttpResponse, String>;
}

/// The real client: ureq with Windows' own TLS and certificate store.
pub struct Ureq {
    agent: ureq::Agent,
}

/// The longest wait for an answer. Claude may think for minutes on a large request.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(600);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SEND_TIMEOUT: Duration = Duration::from_secs(60);
/// The largest answer read: answers are text and well under this.
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

impl Ureq {
    /// A client for requests to `url`. It follows no redirect, since a redirect would carry the
    /// key's header to another address, and it refuses plain HTTP unless `url` is the local test
    /// server's.
    pub fn for_url(url: &str) -> Self {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .max_redirects(0)
            .https_only(url.starts_with("https://"))
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_send_body(Some(SEND_TIMEOUT))
            .timeout_recv_response(Some(ANSWER_TIMEOUT))
            .timeout_recv_body(Some(ANSWER_TIMEOUT))
            .build()
            .new_agent();
        Self { agent }
    }
}

impl Transport for Ureq {
    fn post(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let mut call = self.agent.post(&request.url);
        for (name, value) in &request.headers {
            call = call.header(*name, value);
        }
        // ureq's errors name the problem and the host, never the headers.
        let mut response = call.send(&request.body[..]).map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        Ok(HttpResponse { status, body })
    }
}

/// Where requests go. A debug build can be pointed at a local test server with
/// `FOLIO_ASSISTANT_URL`, but only at `http://127.0.0.1:<port>`, so the key never goes anywhere
/// else.
pub fn api_url() -> String {
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("FOLIO_ASSISTANT_URL")
        && is_local(&url)
    {
        return url;
    }
    API_URL.to_string()
}

/// True for `http://127.0.0.1:<port>`, alone or followed by a path. Anything else, such as a
/// user name (`http://127.0.0.1:1@other.host/`), could send the request to another host.
#[cfg(any(debug_assertions, test))]
fn is_local(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    let (port, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && !path.contains(['@', '?', '#', '\\'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_shows_header_values() {
        let request = HttpRequest {
            url: API_URL.into(),
            headers: vec![("x-api-key", "sk-ant-SECRET".into())],
            body: b"{}".to_vec(),
        };
        let shown = format!("{request:?}");
        assert!(shown.contains("x-api-key") && !shown.contains("SECRET"), "{shown}");
    }

    #[test]
    fn only_a_plain_local_address_may_replace_the_api() {
        let cases = [
            ("http://127.0.0.1:8080/v1/messages", true),
            ("http://127.0.0.1:8080", true),
            ("http://127.0.0.1:1@evil.example:8080/v1/messages", false),
            ("http://127.0.0.1:8080@evil.example/v1/messages", false),
            ("http://user@127.0.0.1:8080/v1/messages", false),
            ("http://127.0.0.1.evil.example:8080/", false),
            ("http://127.0.0.1:/v1/messages", false),
            ("http://127.0.0.1:80x/v1/messages", false),
            ("http://127.0.0.1:8080?x@evil.example", false),
            ("https://evil.example/v1/messages", false),
            ("http://localhost:8080/v1/messages", false),
        ];
        for (url, allowed) in cases {
            assert_eq!(is_local(url), allowed, "{url}");
        }
    }

    #[test]
    fn the_client_follows_no_redirects_and_uses_only_https_for_the_api() {
        let real = Ureq::for_url(API_URL);
        assert_eq!(real.agent.config().max_redirects(), 0);
        assert!(real.agent.config().https_only());
        let local = Ureq::for_url("http://127.0.0.1:8080/v1/messages");
        assert_eq!(local.agent.config().max_redirects(), 0);
        assert!(!local.agent.config().https_only());
    }
}
