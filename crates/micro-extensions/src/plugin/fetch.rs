//! HTTP for plugins that have no network of their own.
//!
//! The Bun host runs without network access. A plugin asks micro to fetch, and micro checks the
//! address against the hosts its manifest named (`network:<host>`), adds the credential of the
//! provider it named (`auth:<provider>`), and follows redirects only to hosts that are allowed.

use base64::Engine as _;
use reqwest::dns::Addrs;
use reqwest::dns::Name;
use reqwest::dns::Resolve;
use reqwest::dns::Resolving;
use reqwest::header::HeaderMap;
use reqwest::header::HeaderName;
use reqwest::header::HeaderValue;
use reqwest::redirect::Policy;
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

const MAX_REDIRECTS: usize = 5;
const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TIMEOUT: Duration = Duration::from_secs(120);

/// What a plugin asked to fetch.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FetchRequest {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// A text body.
    #[serde(default)]
    pub body: Option<String>,
    /// A binary body, base64 encoded.
    #[serde(default, rename = "bodyBase64")]
    pub body_base64: Option<String>,
    /// The provider whose credential goes in the `authorization` header.
    #[serde(default)]
    pub auth: Option<String>,
    #[serde(default, rename = "timeoutMs")]
    pub timeout_ms: Option<u64>,
}

/// What came back.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchReply {
    pub status: u16,
    pub status_text: String,
    pub headers: BTreeMap<String, String>,
    /// The body as text when it is UTF-8.
    pub body: Option<String>,
    /// The body base64 encoded when it is not.
    pub body_base64: Option<String>,
    /// The address the answer came from, after redirects.
    pub url: String,
}

impl FetchReply {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "status": self.status,
            "statusText": self.status_text,
            "headers": self.headers,
            "body": self.body,
            "bodyBase64": self.body_base64,
            "url": self.url,
        })
    }
}

/// Which hosts a plugin may reach.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostPolicy {
    patterns: Vec<String>,
}

impl HostPolicy {
    /// Patterns are an exact host (`api.github.com`) or a wildcard for its subdomains
    /// (`*.github.com`, which does not match `github.com` itself).
    pub fn new(patterns: impl IntoIterator<Item = String>) -> HostPolicy {
        HostPolicy {
            patterns: patterns
                .into_iter()
                .map(|pattern| pattern.trim().to_ascii_lowercase())
                .filter(|pattern| !pattern.is_empty())
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn allows(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.patterns
            .iter()
            .any(|pattern| match pattern.strip_prefix("*.") {
                Some(suffix) => {
                    host.len() > suffix.len() + 1 && host.ends_with(&format!(".{suffix}"))
                }
                None => *pattern == host,
            })
    }

    /// Whether the pattern list names this exact host, a wildcard not counting.
    fn names_exactly(&self, host: &str) -> bool {
        self.patterns.iter().any(|pattern| pattern == host)
    }
}

/// Where a credential comes from.
pub trait Credentials: Send + Sync {
    /// The bearer value for a provider, or why there is none.
    fn bearer(&self, provider: &str) -> BoxFuture<'_, Result<String, String>>;
}

pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Makes the requests.
pub struct Fetcher {
    /// Client for public hosts: rejects any DNS resolution to non-public IPs (SSRF / DNS rebinding).
    public_client: reqwest::Client,
    /// Client for explicitly named local/loopback hosts permitted by `HostPolicy::names_exactly`.
    local_client: reqwest::Client,
}

impl Default for Fetcher {
    fn default() -> Self {
        Fetcher::new()
    }
}

impl Fetcher {
    pub fn new() -> Fetcher {
        let user_agent = concat!("micro-plugin/", env!("CARGO_PKG_VERSION"));
        Fetcher {
            public_client: reqwest::Client::builder()
                .redirect(Policy::none())
                .user_agent(user_agent)
                .dns_resolver(Arc::new(SafeDnsResolver))
                .build()
                .expect("an HTTP client with a custom DNS resolver builds"),
            local_client: reqwest::Client::builder()
                .redirect(Policy::none())
                .user_agent(user_agent)
                .build()
                .expect("an HTTP client with no extra configuration builds"),
        }
    }

    /// Fetch what a plugin asked for, within what its manifest allows.
    pub async fn fetch(
        &self,
        request: &FetchRequest,
        policy: &HostPolicy,
        allowed_auth: &[String],
        credentials: &dyn Credentials,
    ) -> Result<FetchReply, String> {
        let mut url = checked_url(&request.url, policy)?;
        let mut method = match request.method.as_deref() {
            Some(name) => Method::from_bytes(name.to_ascii_uppercase().as_bytes())
                .map_err(|_| format!("`{name}` is not an HTTP method"))?,
            None => Method::GET,
        };
        let mut body = request_body(request)?;
        let timeout = request
            .timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_TIMEOUT)
            .min(MAX_TIMEOUT);

        let mut headers = custom_headers(&request.headers)?;
        let mut bearer = None;
        if let Some(provider) = request.auth.as_deref() {
            if !allowed_auth.iter().any(|allowed| allowed == provider) {
                return Err(format!("capability 'auth:{provider}' not granted"));
            }
            bearer = Some(credentials.bearer(provider).await?);
        }
        let first_host = url.host_str().unwrap_or_default().to_string();

        for hop in 0..=MAX_REDIRECTS {
            let mut hop_headers = headers.clone();
            // A credential goes only to the host it was first sent to.
            if let Some(token) = bearer.as_deref().filter(|_| {
                url.host_str()
                    .unwrap_or_default()
                    .eq_ignore_ascii_case(&first_host)
            }) {
                let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                    .map_err(|_| "the credential is not a valid header value".to_string())?;
                value.set_sensitive(true);
                hop_headers.insert(reqwest::header::AUTHORIZATION, value);
            }
            let hop_host = url
                .host_str()
                .unwrap_or_default()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_ascii_lowercase();
            let client = if is_local(&hop_host) {
                &self.local_client
            } else {
                &self.public_client
            };
            let mut builder = client
                .request(method.clone(), url.clone())
                .headers(hop_headers)
                .timeout(timeout);
            if let Some(bytes) = body.clone() {
                builder = builder.body(bytes);
            }
            let response = builder.send().await.map_err(|error| error.to_string())?;
            let status = response.status();

            if status.is_redirection() {
                let Some(location) = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                else {
                    return reply(response, url).await;
                };
                if hop == MAX_REDIRECTS {
                    return Err("too many redirects".to_string());
                }
                let next = url
                    .join(location)
                    .map_err(|_| format!("`{location}` is not a valid redirect"))?;
                url = checked_url(next.as_str(), policy)
                    .map_err(|error| format!("a redirect was refused: {error}"))?;
                if matches!(status.as_u16(), 301..=303) && method != Method::HEAD {
                    method = Method::GET;
                    body = None;
                    headers.remove(reqwest::header::CONTENT_TYPE);
                    headers.remove(reqwest::header::CONTENT_LENGTH);
                }
                continue;
            }
            return reply(response, url).await;
        }
        Err("too many redirects".to_string())
    }
}

fn request_body(request: &FetchRequest) -> Result<Option<Vec<u8>>, String> {
    if let Some(encoded) = request.body_base64.as_deref() {
        return base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map(Some)
            .map_err(|_| "bodyBase64 is not valid base64".to_string());
    }
    Ok(request.body.clone().map(String::into_bytes))
}

fn custom_headers(given: &BTreeMap<String, String>) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    for (name, value) in given {
        let lowered = name.to_ascii_lowercase();
        // The credential is micro's to add, and the rest describe the connection.
        if matches!(
            lowered.as_str(),
            "authorization" | "host" | "cookie" | "proxy-authorization" | "connection" | "upgrade"
        ) {
            return Err(format!("the `{name}` header cannot be set by a plugin"));
        }
        headers.insert(
            HeaderName::from_bytes(lowered.as_bytes())
                .map_err(|_| format!("`{name}` is not a header name"))?,
            HeaderValue::from_str(value).map_err(|_| format!("`{name}` has an invalid value"))?,
        );
    }
    Ok(headers)
}

async fn reply(response: reqwest::Response, url: Url) -> Result<FetchReply, String> {
    let status = response.status();
    let mut headers = BTreeMap::new();
    for (name, value) in response.headers() {
        if let Ok(text) = value.to_str() {
            headers
                .entry(name.as_str().to_string())
                .and_modify(|joined: &mut String| {
                    joined.push_str(", ");
                    joined.push_str(text);
                })
                .or_insert_with(|| text.to_string());
        }
    }
    if response
        .content_length()
        .is_some_and(|length| length as usize > MAX_BODY_BYTES)
    {
        return Err(format!(
            "the response is larger than {MAX_BODY_BYTES} bytes"
        ));
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    if bytes.len() > MAX_BODY_BYTES {
        return Err(format!(
            "the response is larger than {MAX_BODY_BYTES} bytes"
        ));
    }
    let (body, body_base64) = match String::from_utf8(bytes.to_vec()) {
        Ok(text) => (Some(text), None),
        Err(_) => (
            None,
            Some(base64::engine::general_purpose::STANDARD.encode(&bytes)),
        ),
    };
    Ok(FetchReply {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or_default().to_string(),
        headers,
        body,
        body_base64,
        url: url.to_string(),
    })
}

/// A URL a plugin may reach: https, or http for a loopback host that is named exactly; on a host
/// the policy allows; and not an address that only exists on this machine's own network unless the
/// manifest names that address exactly.
pub fn checked_url(raw: &str, policy: &HostPolicy) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| format!("`{raw}` is not a URL"))?;
    let host = url
        .host_str()
        .ok_or_else(|| format!("`{raw}` has no host"))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if !url.username().is_empty() || url.password().is_some() {
        return Err("a URL with a user name or password is not allowed".to_string());
    }
    if !policy.allows(&host) {
        return Err(format!("capability 'network:{host}' not granted"));
    }
    let local = is_local(&host);
    if local && !policy.names_exactly(&host) {
        return Err(format!(
            "`{host}` is an address on this machine's own network; name it exactly in network: to reach it"
        ));
    }
    match url.scheme() {
        "https" => Ok(url),
        "http" if local => Ok(url),
        other => Err(format!("`{other}` is not allowed; use https")),
    }
}

fn is_local(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => is_non_public_ip(ip),
        Err(_) => false,
    }
}

/// Whether an IP address is loopback, private (RFC1918), link-local, CGNAT, unique-local IPv6,
/// IPv4-mapped non-public IPv6, unspecified, broadcast, multicast, or documentation.
pub(crate) fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(address) => {
            address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                || address.is_unspecified()
                || address.is_broadcast()
                || address.is_multicast()
                || address.is_documentation()
                || (address.octets()[0] == 100 && (64..128).contains(&address.octets()[1]))
        }
        IpAddr::V6(address) => {
            if let Some(mapped) = address.to_ipv4_mapped() {
                return is_non_public_ip(IpAddr::V4(mapped));
            }
            address.is_loopback()
                || address.is_unspecified()
                || address.is_multicast()
                || (address.segments()[0] & 0xfe00) == 0xfc00
                || (address.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn filter_public_addrs(
    host: &str,
    addrs: Vec<SocketAddr>,
) -> Result<Vec<SocketAddr>, std::io::Error> {
    if addrs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no DNS records found for `{host}`"),
        ));
    }
    for addr in &addrs {
        if is_non_public_ip(addr.ip()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "`{host}` resolved to non-public address {} (blocked to prevent SSRF)",
                    addr.ip()
                ),
            ));
        }
    }
    Ok(addrs)
}

/// DNS resolver that rejects any hostname resolving to a non-public IP address.
struct SafeDnsResolver;

impl Resolve for SafeDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let safe = filter_public_addrs(&host, resolved)?;
            let addrs: Addrs = Box::new(safe.into_iter());
            Ok(addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::AsyncReadExt;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    fn policy(patterns: &[&str]) -> HostPolicy {
        HostPolicy::new(patterns.iter().map(|pattern| pattern.to_string()))
    }

    struct Fixed(&'static str);

    impl Credentials for Fixed {
        fn bearer(&self, _provider: &str) -> BoxFuture<'_, Result<String, String>> {
            Box::pin(async move { Ok(self.0.to_string()) })
        }
    }

    #[test]
    fn a_wildcard_matches_subdomains_but_not_the_bare_domain() {
        let policy = policy(&["*.github.com", "api.example.com"]);
        assert!(policy.allows("api.github.com"));
        assert!(policy.allows("a.b.github.com"));
        assert!(!policy.allows("github.com"));
        assert!(!policy.allows("evilgithub.com"));
        assert!(policy.allows("API.EXAMPLE.COM"));
        assert!(!policy.allows("example.com"));
    }

    #[test]
    fn urls_outside_the_manifest_or_off_https_are_refused() {
        let policy = policy(&["api.github.com"]);
        assert!(checked_url("https://api.github.com/repos", &policy).is_ok());
        assert!(checked_url("http://api.github.com/repos", &policy).is_err());
        assert!(checked_url("https://evil.example/", &policy).is_err());
        assert!(checked_url("https://user:pw@api.github.com/", &policy).is_err());
        assert!(checked_url("file:///etc/passwd", &policy).is_err());
        assert!(checked_url("not a url", &policy).is_err());
    }

    #[test]
    fn this_machines_own_network_needs_to_be_named_exactly() {
        assert!(checked_url("http://localhost:8080/", &policy(&["*.localhost"])).is_err());
        assert!(checked_url("http://localhost:8080/", &policy(&["localhost"])).is_ok());
        assert!(checked_url("http://127.0.0.1:1/", &policy(&["127.0.0.1"])).is_ok());
        assert!(checked_url("https://192.168.1.5/", &policy(&["192.168.1.5"])).is_ok());
        assert!(checked_url("https://169.254.169.254/", &policy(&["*.254"])).is_err());
        assert!(checked_url("http://[::1]:9/", &policy(&["::1"])).is_ok());
    }

    /// A server that answers each connection with the next canned response and records requests.
    async fn serve(responses: Vec<String>) -> (u16, Arc<tokio::sync::Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        tokio::spawn(async move {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut buffer = vec![0u8; 8192];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                recorded
                    .lock()
                    .await
                    .push(String::from_utf8_lossy(&buffer[..read]).into_owned());
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (port, seen)
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn a_credential_is_added_and_the_body_comes_back() {
        let (port, seen) = serve(vec![ok("hello")]).await;
        let reply = Fetcher::new()
            .fetch(
                &FetchRequest {
                    url: format!("http://127.0.0.1:{port}/thing"),
                    auth: Some("github".into()),
                    headers: [("x-trace".to_string(), "1".to_string())].into(),
                    ..Default::default()
                },
                &policy(&["127.0.0.1"]),
                &["github".to_string()],
                &Fixed("tok"),
            )
            .await
            .unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body.as_deref(), Some("hello"));
        let request = seen.lock().await[0].to_ascii_lowercase();
        assert!(request.contains("authorization: bearer tok"), "{request}");
        assert!(request.contains("x-trace: 1"), "{request}");
    }

    #[tokio::test]
    async fn a_credential_for_a_provider_the_manifest_did_not_name_is_refused() {
        let error = Fetcher::new()
            .fetch(
                &FetchRequest {
                    url: "http://127.0.0.1:9/".into(),
                    auth: Some("linear".into()),
                    ..Default::default()
                },
                &policy(&["127.0.0.1"]),
                &["github".to_string()],
                &Fixed("tok"),
            )
            .await
            .unwrap_err();
        assert!(error.contains("auth:linear"), "{error}");
    }

    #[tokio::test]
    async fn a_plugin_cannot_set_the_authorization_header_itself() {
        let error = Fetcher::new()
            .fetch(
                &FetchRequest {
                    url: "http://127.0.0.1:9/".into(),
                    headers: [("Authorization".to_string(), "Bearer x".to_string())].into(),
                    ..Default::default()
                },
                &policy(&["127.0.0.1"]),
                &[],
                &Fixed("tok"),
            )
            .await
            .unwrap_err();
        assert!(error.contains("cannot be set"), "{error}");
    }

    #[tokio::test]
    async fn a_redirect_to_a_host_that_is_not_allowed_is_refused() {
        let (port, _) = serve(vec![
            "HTTP/1.1 302 Found\r\nlocation: https://evil.example/steal\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                .to_string(),
        ])
        .await;
        let error = Fetcher::new()
            .fetch(
                &FetchRequest {
                    url: format!("http://127.0.0.1:{port}/"),
                    auth: Some("github".into()),
                    ..Default::default()
                },
                &policy(&["127.0.0.1"]),
                &["github".to_string()],
                &Fixed("tok"),
            )
            .await
            .unwrap_err();
        assert!(error.contains("redirect was refused"), "{error}");
    }

    #[tokio::test]
    async fn an_allowed_redirect_is_followed_without_the_credential_leaving_its_host() {
        let (port_b, seen_b) = serve(vec![ok("landed")]).await;
        let (port_a, seen_a) = serve(vec![format!(
            "HTTP/1.1 302 Found\r\nlocation: http://localhost:{port_b}/next\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        )])
        .await;
        let reply = Fetcher::new()
            .fetch(
                &FetchRequest {
                    url: format!("http://127.0.0.1:{port_a}/"),
                    auth: Some("github".into()),
                    ..Default::default()
                },
                &policy(&["127.0.0.1", "localhost"]),
                &["github".to_string()],
                &Fixed("tok"),
            )
            .await
            .unwrap();
        assert_eq!(reply.body.as_deref(), Some("landed"));
        assert!(reply.url.contains("/next"));
        assert!(seen_a.lock().await[0]
            .to_ascii_lowercase()
            .contains("authorization"));
        assert!(!seen_b.lock().await[0]
            .to_ascii_lowercase()
            .contains("authorization"));
    }

    #[tokio::test]
    async fn a_binary_body_comes_back_base64_encoded() {
        let body = vec![0xff, 0xfe, 0x00];
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend(&body);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0u8; 1024];
            let _ = stream.read(&mut buffer).await;
            let _ = stream.write_all(&response).await;
        });
        let reply = Fetcher::new()
            .fetch(
                &FetchRequest {
                    url: format!("http://127.0.0.1:{port}/"),
                    ..Default::default()
                },
                &policy(&["127.0.0.1"]),
                &[],
                &Fixed(""),
            )
            .await
            .unwrap();
        assert!(reply.body.is_none());
        assert_eq!(reply.body_base64.as_deref(), Some("//4A"));
    }

    #[test]
    fn post_dns_filter_rejects_non_public_and_ipv4_mapped_addresses() {
        let blocked = [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::ffff:100.64.0.1",
        ];
        for raw in blocked {
            let ip: IpAddr = raw.parse().unwrap();
            assert!(is_non_public_ip(ip), "{raw} should be blocked");
            let addr = SocketAddr::new(ip, 443);
            assert!(
                filter_public_addrs("evil.example", vec![addr]).is_err(),
                "{raw} should be rejected after DNS resolution"
            );
        }

        // Mixed public + private response must also be rejected.
        let mixed = vec![
            SocketAddr::new("93.184.216.34".parse().unwrap(), 443),
            SocketAddr::new("127.0.0.1".parse().unwrap(), 443),
        ];
        assert!(filter_public_addrs("rebind.example", mixed).is_err());

        // Public IPv4 and IPv6 addresses pass.
        let public = vec![
            SocketAddr::new("93.184.216.34".parse().unwrap(), 443),
            SocketAddr::new("2606:2800:220:1:248:1893:25c8:1946".parse().unwrap(), 443),
        ];
        assert_eq!(
            filter_public_addrs("example.com", public.clone()).unwrap(),
            public
        );
    }

    #[test]
    fn ipv4_mapped_ipv6_literal_requires_exact_policy_match() {
        assert!(checked_url("https://[::ffff:127.0.0.1]/", &policy(&["*"])).is_err());
        assert!(checked_url("https://[::ffff:169.254.169.254]/", &policy(&["*.254"])).is_err());
    }
}
