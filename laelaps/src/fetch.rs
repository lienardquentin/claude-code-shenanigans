//! The only way out of the machine: HTTP GETs to hosts on the allow list, redirects checked hop by hop.

use std::fmt;
use std::io::Read;
use std::time::Duration;

use url::Url;

const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = concat!("Laelaps/", env!("CARGO_PKG_VERSION"));

pub struct Fetcher {
    agent: ureq::Agent,
    max_bytes: u64,
}

pub struct Fetched {
    pub final_url: String,
    pub status: u16,
    pub content_type: Option<String>,
    /// The body, unread. Reading past the byte limit fails rather than truncating.
    pub body: Box<dyn Read + Send>,
}

#[derive(Debug)]
pub enum FetchError {
    BadUrl(String),
    NotAllowed(String),
    TooManyRedirects,
    Http(ureq::Error),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FetchError::BadUrl(why) => write!(f, "bad URL: {why}"),
            FetchError::NotAllowed(host) => write!(f, "{host} is not on the allow list"),
            FetchError::TooManyRedirects => write!(f, "more than {MAX_REDIRECTS} redirects"),
            FetchError::Http(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for FetchError {}

impl Fetcher {
    pub fn new(max_bytes: u64) -> Fetcher {
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Fetcher { agent, max_bytes }
    }

    /// GETs `url`, following up to five redirects, each of which must also land on an allowed host.
    pub fn get(&self, url: &str, allowed: &[String]) -> Result<Fetched, FetchError> {
        let mut current = check(url, allowed)?;
        for _ in 0..=MAX_REDIRECTS {
            let resp = self.agent.get(current.as_str()).call().map_err(FetchError::Http)?;
            let location = resp.headers().get("location").and_then(|v| v.to_str().ok());
            if let (true, Some(location)) = (resp.status().is_redirection(), location) {
                let next = current.join(location).map_err(|e| FetchError::BadUrl(format!("{location}: {e}")))?;
                current = check(next.as_str(), allowed)?;
                continue;
            }
            let status = resp.status().as_u16();
            let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_owned);
            let body = resp.into_body().into_with_config().limit(self.max_bytes).reader();
            return Ok(Fetched { final_url: current.to_string(), status, content_type, body: Box::new(body) });
        }
        Err(FetchError::TooManyRedirects)
    }
}

/// Parses `url` and answers it if it is http(s), carries no credentials, and its host is allowed.
pub fn check(url: &str, allowed: &[String]) -> Result<Url, FetchError> {
    let parsed = Url::parse(url).map_err(|e| FetchError::BadUrl(format!("{url}: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(FetchError::BadUrl(format!("{url}: only http and https are fetched")));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(FetchError::BadUrl(format!("{url}: credentials in a URL are refused")));
    }
    let host = parsed.host_str().ok_or_else(|| FetchError::BadUrl(format!("{url}: no host")))?.to_ascii_lowercase();
    if !host_allowed(&host, allowed) {
        return Err(FetchError::NotAllowed(host));
    }
    Ok(parsed)
}

/// A host is allowed if it is on the list or is a subdomain of a listed host.
pub fn host_allowed(host: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|a| host == a || host.strip_suffix(a.as_str()).is_some_and(|rest| rest.ends_with('.')))
}
