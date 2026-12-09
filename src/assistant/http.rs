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

impl Default for Ureq {
    fn default() -> Self {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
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
/// `FOLIO_ASSISTANT_URL`, but only at `http://127.0.0.1`, so the key never goes anywhere else.
pub fn api_url() -> String {
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("FOLIO_ASSISTANT_URL")
        && url.starts_with("http://127.0.0.1:")
    {
        return url;
    }
    API_URL.to_string()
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
}
