//! Network access for the model's disposable Chromium tab.
//! Resolve each host once and pin the checked addresses in the actual connector.
use anyhow::{Context, Result, ensure};
use reqwest::{Client, Method, Url};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

fn http_url(value: &str) -> Result<Url> {
    ensure!(value.len() <= 4096, "The web address is too long");
    let url = Url::parse(value.trim()).context("Enter a complete HTTP or HTTPS URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host().is_some(),
        "Use an HTTP or HTTPS URL with a hostname"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Web addresses must omit credentials"
    );
    Ok(url)
}

pub(crate) fn url(value: &str) -> Result<Url> {
    Policy::default().page(value)
}

fn public_destination(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let name = host.trim_end_matches('.').trim_matches(['[', ']']);
    url.port().is_none()
        && if let Ok(ip) = name.parse::<IpAddr>() {
            public_ip(ip)
        } else {
            name.contains('.')
                && ![
                    "local",
                    "localhost",
                    "internal",
                    "lan",
                    "home.arpa",
                    "onion"
                ]
                .iter()
                .any(|suffix| name == *suffix || name.ends_with(&format!(".{suffix}")))
        }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    PublicOnly,
    Allowlist,
    Blocklist,
    AllowAll,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::PublicOnly => "Public only",
            Self::Allowlist => "Allowlist",
            Self::Blocklist => "Blocklist",
            Self::AllowAll => "Allow all",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Site {
    host: String,
    origin: Option<(String, u16)>,
}

impl Site {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if let Ok(ip) = value.parse::<IpAddr>() {
            return Ok(Self { host: ip.to_canonical().to_string(), origin: None });
        }
        let full_origin = value.contains("://");
        let address = if full_origin { value.to_owned() } else { format!("http://{value}") };
        let page = http_url(&address)?;
        ensure!(page.path() == "/" && page.query().is_none() && page.fragment().is_none()
            && !value.contains('*') && (full_origin || !value.contains(':') || value.starts_with('[') && value.ends_with(']')),
            "Enter an exact hostname or an HTTP(S) origin such as http://intranet:8080");
        let host = site_host(page.host_str().unwrap_or_default());
        let origin = full_origin.then(|| (page.scheme().to_owned(), page.port_or_known_default().unwrap()));
        Ok(Self { host, origin })
    }

    pub fn label(&self) -> String {
        let Some((scheme, port)) = &self.origin else { return self.host.clone(); };
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("{scheme}://{host}:{port}")
    }

    fn matches(&self, host: &str, page: &Url) -> bool {
        self.host == host && self.origin.as_ref().is_none_or(|(scheme, port)| {
            scheme == page.scheme() && Some(*port) == page.port_or_known_default()
        })
    }
}

impl TryFrom<String> for Site {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> { Self::parse(&value) }
}

impl From<Site> for String {
    fn from(site: Site) -> Self { site.label() }
}

fn site_host(host: &str) -> String {
    let host = host.trim_end_matches('.').trim_matches(['[', ']']);
    host.parse::<IpAddr>().map_or_else(|_| host.to_ascii_lowercase(), |ip| ip.to_canonical().to_string())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Policy {
    pub mode: Mode,
    pub allowlist: Vec<Site>,
    pub blocklist: Vec<Site>,
    #[serde(skip)]
    public_task: bool,
}

impl Policy {
    pub fn for_chat(state: &crate::state::State, chat: u64) -> Self {
        let mut policy = state.preferences.web_access.clone();
        policy.public_task = state.bobbins.runs.contains_key(&chat);
        policy
    }

    pub fn page(&self, value: &str) -> Result<Url> {
        let page = http_url(value)?;
        ensure!(!self.public_task || public_destination(&page), "This Bobbin has access to public pages only.");
        let host = site_host(page.host_str().unwrap_or_default());
        let allowed = match self.mode {
            Mode::PublicOnly => public_destination(&page),
            Mode::Allowlist => self.allowlist.iter().any(|site| site.matches(&host, &page)),
            Mode::Blocklist => !self.blocklist.iter().any(|site| site.matches(&host, &page)),
            Mode::AllowAll => true,
        };
        ensure!(allowed, "Built-in browser access denied by {}. Review Settings › Computer use › Built-in browser.", self.mode.label());
        if let Ok(ip) = host.parse::<IpAddr>() {
            self.check_ip(&page, ip)?;
        }
        Ok(page)
    }

    fn check_ip(&self, page: &Url, ip: IpAddr) -> Result<()> {
        let address_ok = if self.mode == Mode::PublicOnly || self.public_task { public_ip(ip) } else { web_ip(ip.to_canonical()) };
        ensure!(address_ok, "The web address resolves to an unavailable destination under {}. Review Settings › Computer use › Built-in browser.", self.mode.label());
        ensure!(self.mode != Mode::Blocklist || !self.blocklist.iter().any(|site| {
            site.matches(&ip.to_canonical().to_string(), page)
        }), "A resolved address matches the built-in browser blocklist. Review Settings › Computer use › Built-in browser.");
        Ok(())
    }

    async fn resolve(&self, page: &Url) -> Result<Vec<SocketAddr>> {
        let host = page.host_str().context("The URL has no host")?.trim_matches(['[', ']']);
        let port = page.port_or_known_default().context("The URL has no web port")?;
        let addresses: Vec<_> = tokio::net::lookup_host((host, port)).await?.collect();
        ensure!(!addresses.is_empty(), "The site has no network address");
        for address in &addresses { self.check_ip(page, address.ip())?; }
        Ok(addresses)
    }
}

fn web_ip(ip: IpAddr) -> bool {
    public_ip(ip) || match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private()
            || matches!(ip.octets(), [100, 64..=127, ..]) && ip.octets() != [100, 100, 100, 200],
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local()
            && ip.segments() != [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254],
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_ipv4(ip),
        IpAddr::V6(ip) => {
            let [first, second, third, ..] = ip.segments();
            // Only globally allocated unicast. Exclude protocol assignments and
            // transition addresses that can embed an internal IPv4 address.
            (0x2000..0x4000).contains(&first)
                && first != 0x2002
                && !(first == 0x2001 && (second <= 0x1ff || second == 0xdb8))
                && !(first == 0x3fff && second < 0x1000)
                && !(first == 0x2620 && second == 0x004f && third == 0x8000)
        }
    }
}

/// Give an isolated WebView its native HTTPS connection while enforcing the same
/// public-address boundary as headless reads. Dropping the guard closes all tunnels.
#[cfg(windows)]
#[derive(Debug)]
pub struct PanelProxy {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

#[cfg(windows)]
impl PartialEq for PanelProxy {
    fn eq(&self, other: &Self) -> bool { self.port == other.port }
}

#[cfg(windows)]
impl Drop for PanelProxy {
    fn drop(&mut self) { self.stop(); }
}

#[cfg(windows)]
impl PanelProxy {
    pub fn stop(&self) {
        self.task.abort();
    }

    pub fn start() -> Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    incoming = listener.accept(), if connections.len() < 48 => {
                        let Ok((stream, _)) = incoming else { break };
                        connections.spawn(async move {
                            let _ = tokio::time::timeout(Duration::from_secs(60), public_tunnel(stream)).await;
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Ok(Self { port, task })
    }
}

#[cfg(windows)]
async fn public_tunnel(mut browser: tokio::net::TcpStream) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // Chromium's proxy CONNECT headers precede the browser's TLS handshake.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        ensure!(head.len() < 8192, "Proxy header too large");
        head.push(browser.read_u8().await?);
    }
    let line = std::str::from_utf8(&head)?.lines().next().context("Missing CONNECT")?;
    let authority = line.strip_prefix("CONNECT ").and_then(|rest| rest.split_once(' '))
        .map(|(host, _)| host).context("Only HTTPS tunnels are available")?;
    let host = authority.strip_suffix(":443").context("Only HTTPS port 443 is available")?;
    ensure!(!host.contains(['/', '?', '#', '@', '\\']), "Invalid tunnel destination");
    let page = url(&format!("https://{host}/"))?;
    let addresses = Policy::default().resolve(&page).await?;
    let mut remote = tokio::net::TcpStream::connect(&addresses[..]).await?;
    browser.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
    tokio::io::copy_bidirectional(&mut browser, &mut remote).await?;
    Ok(())
}

fn public_ipv4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

pub(crate) struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub bytes: Vec<u8>,
}

pub(crate) struct Network {
    policy: Policy,
    clients: HashMap<String, Client>,
}

impl Network {
    pub fn new(policy: Policy) -> Self {
        Self { policy, clients: HashMap::new() }
    }

    pub async fn read(
        &mut self,
        address: &str,
        method: &str,
        accept: Option<&str>,
        max_bytes: usize,
    ) -> Result<Response> {
        let url = self.policy.page(address)?;
        ensure!(
            matches!(method, "GET" | "HEAD"),
            "Built-in browsing uses GET and HEAD"
        );
        let host = url.host_str().context("The URL has no host")?;
        let origin = url.origin().ascii_serialization();
        let client = if let Some(client) = self.clients.get(&origin) {
            client
        } else {
            ensure!(self.clients.len() < 32, "The page reaches too many hosts");
            let mut builder = Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(5))
                .user_agent("Mozilla/5.0 (compatible; SpindleBrowser/1.0)");
            if host.trim_matches(['[', ']']).parse::<IpAddr>().is_err() {
                let addresses = self.policy.resolve(&url).await?;
                builder = builder.resolve_to_addrs(host, &addresses);
            }
            self.clients
                .entry(origin)
                .or_insert(builder.build()?)
        };
        let mut request = client
            .request(Method::from_bytes(method.as_bytes())?, url.clone())
            .header("accept-encoding", "identity");
        if let Some(accept) = accept {
            request = request.header("accept", accept);
        }
        let mut response = request.send().await?;
        let status = response.status();
        let headers = response
            .headers()
            .iter()
            .filter(|(name, _)| {
                matches!(
                    name.as_str(),
                    "content-type"
                        | "content-encoding"
                        | "content-language"
                        | "location"
                        | "access-control-allow-origin"
                        | "access-control-expose-headers"
                        | "cross-origin-resource-policy"
                        | "content-security-policy"
                        | "content-security-policy-report-only"
                        | "x-content-type-options"
                )
            })
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.to_string(), value.to_owned()))
            })
            .collect();
        let mut bytes = Vec::new();
        if !status.is_redirection() && method == "GET" {
            ensure!(
                response
                    .content_length()
                    .is_none_or(|length| length <= max_bytes as u64),
                "The web response is too large"
            );
            while let Some(chunk) = response.chunk().await? {
                ensure!(
                    bytes.len() + chunk.len() <= max_bytes,
                    "The web response is too large"
                );
                bytes.extend_from_slice(&chunk);
            }
        }
        Ok(Response {
            status: status.as_u16(),
            headers,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_public_links_and_rejects_internal_and_privileged_urls() {
        for value in [
            "file:///C:/data.txt",
            "http://localhost/",
            "http://test.local/",
            "http://2130706433/",
            "http://192.168.0.1/",
            "http://169.254.169.254/",
            "http://100.100.100.200/",
            "https://[::ffff:127.0.0.1]/",
            "https://[2002:7f00:1::]/",
            "https://user:secret@example.com/",
            "https://example.com:444/",
        ] {
            assert!(url(value).is_err(), "{value}");
        }
        assert!(url("https://example.com/links?q=test#section").is_ok());
        assert!(public_ip("2606:4700::1111".parse().unwrap()));
    }

    #[test]
    fn internal_rules_match_exact_hosts_and_origins() {
        let mut policy = Policy {
            mode: Mode::Allowlist,
            allowlist: vec![Site::parse("http://intranet.local:8080").unwrap(), Site::parse("files").unwrap()],
            ..Default::default()
        };
        assert!(policy.page("http://INTRANET.LOCAL.:8080/docs").is_ok());
        assert!(policy.page("https://files/reports").is_ok());
        for denied in ["https://intranet.local:8080", "http://intranet.local:8081",
            "http://sub.intranet.local:8080", "http://intranet.local.attacker.test:8080", "https://example.com"]
        {
            assert!(policy.page(denied).is_err(), "{denied}");
        }
        assert_eq!(serde_json::from_value::<Policy>(serde_json::to_value(&policy).unwrap()).unwrap(), policy);
        for invalid in ["intranet:8080", "https://intranet.local/a", "*.example.com",
            "http://user:secret@intranet.local", "http://intranet.local/?key=secret"]
        {
            assert!(Site::parse(invalid).is_err(), "{invalid}");
        }
        policy.mode = Mode::AllowAll;
        for allowed in ["http://localhost:8080", "https://192.168.10.1", "http://100.101.10.1", "http://[fd00::2]"] {
            assert!(policy.page(allowed).is_ok(), "{allowed}");
        }
        for denied in ["file:///tmp/demo", "http://user:secret@intranet.local",
            "http://169.254.169.254", "http://100.100.100.200", "http://[fd00:ec2::254]",
            "http://[::ffff:169.254.169.254]"]
        {
            assert!(policy.page(denied).is_err(), "{denied}");
        }
    }

    #[tokio::test]
    async fn network_reads_an_allowed_internal_service_and_rechecks_every_origin() -> Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let address = format!("http://localhost:{port}");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await?;
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 8192);
                request.push(socket.read_u8().await?);
            }
            assert!(request.starts_with(b"GET /start "));
            socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/private\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            Ok::<_, anyhow::Error>(())
        });
        let start = format!("{address}/start");
        assert!(Network::new(Policy::default()).read(&start, "GET", None, 1024).await.is_err());
        let blocklist = Policy { mode: Mode::Blocklist,
            blocklist: vec![Site::parse("127.0.0.1")?, Site::parse("::1")?], ..Default::default() };
        assert!(Network::new(blocklist).read(&start, "GET", None, 1024).await.is_err(),
            "the local server should be inaccessible via DNS aliases");
        let allowlist = Policy { mode: Mode::Allowlist, allowlist: vec![Site::parse(&address)?], ..Default::default() };
        let mut net = Network::new(allowlist);
        assert!(net.read(&start, "POST", None, 1024).await.is_err());
        let response = net.read(&start, "GET", None, 1024).await?;
        assert_eq!(response.status, 302);
        let location = response.headers.iter().find(|(name, _)| name == "location").unwrap();
        assert!(net.read(&location.1, "GET", None, 1024).await.is_err());
        assert!(net.read(&format!("http://localhost:{}/start", port ^ 1), "GET", None, 1024).await.is_err());
        server.await??;
        Ok(())
    }
}
