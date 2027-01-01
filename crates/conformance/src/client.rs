use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Bytes;
use hyper::{HeaderMap, Request, Uri};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

/// The most read of an answer unless a call sets its own limit.
pub(crate) const MAX_BODY_BYTES: usize = 1 << 20;
/// The most a call may set.
pub(crate) const MAX_BODY_CEILING: usize = 16 << 20;
/// Under the idle limit of common servers, so that a write is not sent as a gateway closes.
const IDLE: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq, Eq)]
pub enum BaseUrlError {
    Invalid,
    UserInfo,
    Path,
}

impl fmt::Display for BaseUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BaseUrlError::Invalid => {
                "the base URL must be http:// or https://, a host, and at most a path"
            }
            BaseUrlError::Path => {
                "the base URL's path must not hold percent-encoding or a `.` or `..` segment"
            }
            BaseUrlError::UserInfo => {
                "the base URL must not hold a user name or password; use --credential"
            }
        })
    }
}

impl StdError for BaseUrlError {}

/// Where the gateway listens, with no trailing slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseUrl {
    /// As given, which is where requests go.
    text: String,
    /// One spelling for one place.
    place: String,
    https: bool,
    loopback: bool,
}

impl BaseUrl {
    pub fn parse(input: &str) -> Result<Self, BaseUrlError> {
        if input.contains(['?', '#']) {
            return Err(BaseUrlError::Invalid);
        }
        let uri: Uri = input.parse().map_err(|_| BaseUrlError::Invalid)?;
        let https = match uri.scheme_str() {
            Some("https") => true,
            Some("http") => false,
            _ => return Err(BaseUrlError::Invalid),
        };
        let authority = uri.authority().ok_or(BaseUrlError::Invalid)?.as_str();
        if authority.contains('@') {
            return Err(BaseUrlError::UserInfo);
        }
        let host = uri.host().filter(|h| !h.is_empty());
        let host = host.ok_or(BaseUrlError::Invalid)?;
        // The URL type takes any port text, and connects to the default port if it is no u16.
        let port = authority.strip_prefix(host).ok_or(BaseUrlError::Invalid)?;
        let port = match port.strip_prefix(':') {
            _ if port.is_empty() => None,
            Some(digits) if digits.bytes().all(|b| b.is_ascii_digit()) => {
                Some(digits.parse::<u16>().map_err(|_| BaseUrlError::Invalid)?)
            }
            _ => return Err(BaseUrlError::Invalid),
        };
        let loopback = host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        let path = uri.path().trim_end_matches('/');
        if path.contains('%') || path.split('/').any(|part| part == "." || part == "..") {
            return Err(BaseUrlError::Path);
        }
        // Compared as text: scheme and host in lower case, an IP literal in its canonical
        // form, one trailing dot and the default port dropped. Names are not resolved, so
        // `localhost` and `127.0.0.1` differ.
        let scheme = if https { "https" } else { "http" };
        let mut place = format!("{scheme}://{}", canonical_host(host)?);
        if let Some(port) = port.filter(|&port| port != if https { 443 } else { 80 }) {
            place = format!("{place}:{port}");
        }
        place.push_str(path);
        Ok(BaseUrl {
            text: format!("{scheme}://{authority}{path}"),
            place,
            https,
            loopback,
        })
    }

    /// Whether the two lead to one listener, however each is spelled.
    pub(crate) fn same_place(&self, other: &BaseUrl) -> bool {
        self.place == other.place
    }

    /// Whether a token sent here crosses a network unencrypted.
    pub(crate) fn exposes_tokens(&self) -> bool {
        !self.https && !self.loopback
    }
}

/// The host in its one spelling.
fn canonical_host(host: &str) -> Result<String, BaseUrlError> {
    if let Some(literal) = host.strip_prefix('[') {
        let literal = literal.strip_suffix(']').ok_or(BaseUrlError::Invalid)?;
        let ip: Ipv6Addr = literal.parse().map_err(|_| BaseUrlError::Invalid)?;
        return Ok(format!("[{ip}]"));
    }
    let name = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if name.is_empty() {
        return Err(BaseUrlError::Invalid);
    }
    Ok(name)
}

/// An HTTP/1.1 client that follows no redirects and reads no proxy settings.
pub(crate) struct HttpClient {
    pooled: Client<HttpsConnector<HttpConnector>, Full<Bytes>>,
    /// Opens a connection for each request.
    unpooled: Client<HttpsConnector<HttpConnector>, Full<Bytes>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
    base: BaseUrl,
    timeout: Duration,
}

impl HttpClient {
    pub(crate) fn new(base: BaseUrl, timeout: Duration) -> Result<Self, String> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let builder = HttpsConnectorBuilder::new();
        let builder = if base.https {
            builder
                .with_provider_and_native_roots(provider.clone())
                // The error itself quotes the paths in SSL_CERT_FILE and SSL_CERT_DIR.
                .map_err(|_| {
                    "could not load any root certificate; check SSL_CERT_FILE and SSL_CERT_DIR \
                     if they are set"
                })?
        } else {
            let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()
                .map_err(|e| format!("could not set up TLS: {e}"))?
                .with_root_certificates(rustls::RootCertStore::empty())
                .with_no_client_auth();
            builder.with_tls_config(tls)
        };
        let connector = builder.https_or_http().enable_http1().build();
        let pooled = Client::builder(TokioExecutor::new())
            .pool_idle_timeout(IDLE)
            .build(connector.clone());
        let unpooled = Client::builder(TokioExecutor::new())
            .pool_max_idle_per_host(0)
            .build(connector);
        Ok(HttpClient {
            pooled,
            unpooled,
            provider,
            base,
            timeout,
        })
    }

    pub(crate) fn random(&self, bytes: &mut [u8]) -> bool {
        self.provider.secure_random.fill(bytes).is_ok()
    }

    /// How long one request may take.
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    pub(crate) fn exposes_tokens(&self) -> bool {
        self.base.exposes_tokens()
    }

    /// Sends one request to `path` under the base URL, and reads at most `limit` bytes of the
    /// answer. The error names no host. `own_connection` opens a connection for this request.
    pub(crate) async fn send(
        &self,
        request: hyper::http::request::Builder,
        path: &str,
        body: Vec<u8>,
        limit: usize,
        own_connection: bool,
    ) -> Result<(u16, HeaderMap, Vec<u8>), String> {
        if !path.starts_with('/') {
            return Err("the test asked for a path that does not start with `/`".into());
        }
        let request: Request<Full<Bytes>> = request
            .uri(format!("{}{path}", self.base.text))
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| "the test built a request that cannot be sent".to_owned())?;
        let exchange = async {
            let client = if own_connection {
                &self.unpooled
            } else {
                &self.pooled
            };
            let response = client.request(request).await.map_err(|e| {
                let stage = if e.is_connect() {
                    "could not connect to the gateway"
                } else {
                    "the request to the gateway failed"
                };
                format!("{stage}{}", cause(&e))
            })?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let body = Limited::new(response.into_body(), limit)
                .collect()
                .await
                .map_err(|e| {
                    if e.is::<LengthLimitError>() {
                        format!("the response body is over {limit} bytes")
                    } else {
                        "the response body could not be read".to_owned()
                    }
                })?;
            Ok((status, headers, body.to_bytes().to_vec()))
        };
        match tokio::time::timeout(self.timeout, exchange).await {
            Ok(result) => result,
            Err(_) => Err(format!(
                "no complete answer within {} s",
                self.timeout.as_secs_f64()
            )),
        }
    }
}

/// A short cause that is the same on every run. Raw TLS messages can name the host.
fn cause(error: &(dyn StdError + 'static)) -> String {
    let mut next = Some(error);
    while let Some(current) = next {
        if let Some(mut io) = current.downcast_ref::<io::Error>() {
            // The connector wraps the TLS layer's error in a second `io::Error`.
            while let Some(inner) = io.get_ref().and_then(|e| e.downcast_ref::<io::Error>()) {
                io = inner;
            }
            let tls = io.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>());
            return match tls {
                Some(rustls::Error::InvalidCertificate(_)) => {
                    ": the certificate was not accepted".to_owned()
                }
                Some(_) => ": the TLS handshake failed".to_owned(),
                None if io.kind() == io::ErrorKind::Other => String::new(),
                None => format!(": {}", io.kind()),
            };
        }
        next = current.source();
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn accepts_a_host_and_an_optional_path() {
        let url = BaseUrl::parse("https://gateway.invalid:8443/api/").unwrap();
        assert_eq!(url.text, "https://gateway.invalid:8443/api");
        assert!(!url.exposes_tokens());
    }

    #[test]
    fn one_place_spelled_two_ways_is_one_place() {
        let parse = |input| BaseUrl::parse(input).unwrap();
        for (one, other) in [
            ("https://gateway.invalid", "https://Gateway.Invalid:443/"),
            (
                "http://gateway.invalid/api",
                "HTTP://GATEWAY.invalid:080/api/",
            ),
            ("http://[::1]:8080", "http://[::1]:08080"),
            ("http://[::1]", "http://[0:0:0:0:0:0:0:1]"),
            ("https://gateway.invalid", "https://gateway.invalid."),
        ] {
            assert!(parse(one).same_place(&parse(other)), "{other}");
        }
        for (one, other) in [
            ("https://gateway.invalid", "https://gateway.invalid:80"),
            ("https://gateway.invalid", "http://gateway.invalid"),
            ("https://gateway.invalid/api", "https://gateway.invalid/API"),
            // Two names need not be one listener.
            ("http://localhost", "http://127.0.0.1"),
        ] {
            assert!(!parse(one).same_place(&parse(other)), "{other}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_request_goes_to_the_host_as_typed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut read = [0u8; 1024];
            let length = stream.read(&mut read).unwrap();
            let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
            stream.write_all(answer).unwrap();
            String::from_utf8_lossy(&read[..length]).into_owned()
        });
        let base = BaseUrl::parse(&format!("http://LocalHost.:{port}/")).unwrap();
        let client = HttpClient::new(base, Duration::from_secs(30)).unwrap();
        let sent = client.send(Request::builder(), "/v0/published", Vec::new(), 1024, false);
        assert_eq!(sent.await.unwrap().0, 200);
        let request = served.join().unwrap();
        let host = format!("\r\nhost: LocalHost.:{port}\r\n");
        assert!(request.contains(&host), "{request}");
    }

    /// A client of a server that answers one request on each connection and leaves it open, so
    /// that a second request on it gets no answer.
    fn answers_once_a_connection() -> HttpClient {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut open = Vec::new();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0u8; 1024]).unwrap();
                let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
                stream.write_all(answer).unwrap();
                open.push(stream);
            }
        });
        let base = BaseUrl::parse(&url).unwrap();
        HttpClient::new(base, Duration::from_secs(5)).unwrap()
    }

    async fn get(client: &HttpClient, own_connection: bool) -> Result<u16, String> {
        let request = Request::builder();
        let sent = client.send(request, "/", Vec::new(), 1024, own_connection);
        sent.await.map(|answer| answer.0)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_connection_left_idle_is_not_used_again() {
        let client = answers_once_a_connection();
        assert_eq!(get(&client, false).await, Ok(200));
        std::thread::sleep(IDLE + Duration::from_millis(200));
        assert_eq!(get(&client, false).await, Ok(200));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_request_that_asks_for_its_own_connection_gets_one() {
        let client = answers_once_a_connection();
        assert_eq!(get(&client, false).await, Ok(200));
        assert_eq!(get(&client, true).await, Ok(200));
        assert_eq!(get(&client, true).await, Ok(200));
    }

    #[test]
    fn refuses_a_path_with_a_second_spelling() {
        for bad in [
            "https://gateway.invalid/a/./b",
            "https://gateway.invalid/a/../b",
            "https://gateway.invalid/..",
            "https://gateway.invalid/%61pi",
        ] {
            assert_eq!(
                BaseUrl::parse(bad).unwrap_err(),
                BaseUrlError::Path,
                "{bad}"
            );
        }
        assert!(BaseUrl::parse("https://gateway.invalid/v1.2/...").is_ok());
    }

    #[test]
    fn knows_when_a_token_would_cross_the_network_in_the_clear() {
        for local in ["http://127.0.0.1:1", "http://[::1]:1", "http://localhost"] {
            assert!(!BaseUrl::parse(local).unwrap().exposes_tokens(), "{local}");
        }
        for remote in ["http://10.0.0.1", "http://localhost.invalid"] {
            assert!(BaseUrl::parse(remote).unwrap().exposes_tokens(), "{remote}");
        }
    }

    #[test]
    fn refuses_a_port_that_would_be_replaced_by_the_default() {
        for bad in [
            "https://x:65536",
            "https://x:99999/api",
            "http://[::1]:70000",
            "http://127.0.0.1:",
            "http://x:+80",
            "http://x:8o",
        ] {
            assert_eq!(
                BaseUrl::parse(bad).unwrap_err(),
                BaseUrlError::Invalid,
                "{bad}"
            );
        }
        for good in ["https://x:65535", "http://[::1]:80", "http://[::1]"] {
            assert!(BaseUrl::parse(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn refuses_what_it_cannot_use() {
        for bad in [
            "gateway.invalid",
            "ftp://x",
            "http://x?a=1",
            "http://x#f",
            "",
        ] {
            assert_eq!(BaseUrl::parse(bad).unwrap_err(), BaseUrlError::Invalid);
        }
        assert_eq!(
            BaseUrl::parse("https://user:pw@gateway.invalid").unwrap_err(),
            BaseUrlError::UserInfo
        );
    }
}
