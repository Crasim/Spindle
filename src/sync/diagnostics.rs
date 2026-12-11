//! On-demand checks of the same addresses, TCP listener and identity handshake used by sync.
use super::adapter::{Place, SyncState};
use super::peer::{self, Me};
use super::routes::{self, VpnStatus};
use super::space::Identity;
use futures_util::{StreamExt, stream};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

// Prefer the most informative response when a name has multiple addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Stage {
    Dns,
    SelfAddress,
    Tcp,
    Unreachable,
    Timeout,
    Refused,
    WrongPeer,
    Handshake,
}

#[derive(Debug)]
pub(super) struct Failure {
    pub stage: Stage,
    pub detail: String,
}

impl Failure {
    pub fn new(stage: Stage, detail: impl Into<String>) -> Self {
        Self {
            stage,
            detail: detail.into(),
        }
    }

    pub fn tcp(socket: SocketAddr, e: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        let stage = match e.kind() {
            ConnectionRefused => Stage::Refused,
            NetworkUnreachable | HostUnreachable => Stage::Unreachable,
            TimedOut => Stage::Timeout,
            _ => Stage::Tcp,
        };
        Self::new(stage, format!("TCP to {socket} failed ({e})"))
    }
}

#[derive(Default)]
pub(crate) struct Report {
    pub findings: Vec<String>,
    pub details: String,
    #[cfg(not(target_os = "android"))]
    pub saved_to: Option<std::path::PathBuf>,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\n\n{}", self.findings.join("\n"), self.details)
    }
}

// Capture only connection settings. Large chats, projects and transport cursors stay off
// the UI thread's copy path.
pub(crate) struct Check {
    identity: Identity,
    enabled: bool,
    paused: bool,
    blocked: BTreeSet<String>,
    links: Vec<Place>,
    dns: String,
    activity: Vec<String>,
    last_round: String,
}

struct Target {
    name: String,
    device: Option<String>,
    routes: Vec<String>,
    results: Vec<Option<Result<String, Failure>>>,
}

impl Target {
    fn new(name: String, device: Option<String>, addrs: &str) -> Self {
        let routes = routes::candidates(addrs, device.is_some());
        let results = routes.iter().map(|_| None).collect();
        Self {
            name,
            device,
            routes,
            results,
        }
    }

    fn finding(&self, networks: &[if_addrs::Interface], vpn: VpnStatus) -> String {
        for (addr, result) in self.routes.iter().zip(&self.results) {
            if let Some(Ok(connected)) = result {
                return format!(
                    "{} answered via {addr} ({connected}). Spindle verified its identity.",
                    self.name
                );
            }
        }
        let stage = self
            .results
            .iter()
            .flatten()
            .filter_map(|r| r.as_ref().err())
            .map(|e| e.stage)
            .max();
        let mut why = match stage {
            None if self.routes.is_empty() => "No address is known. Open Spindle on both devices on the same LAN, or add the peer’s VPN hostname and listening port under Network and servers.",
            None => "No check finished within the time budget. Run Check connection again.",
            Some(Stage::WrongPeer | Stage::SelfAddress) => "An address points to the wrong device. Check the hostname and port on the intended peer in Settings › Sync.",
            Some(Stage::Handshake) => "TCP connected, but Spindle authentication failed. Check that the port belongs to Spindle and that both devices are active members of the same sync space. See the reply in Technical details.",
            Some(Stage::Refused) => "A TCP connection was refused. Open Spindle on the peer and compare its current listening port with the address in Technical details.",
            Some(Stage::Dns) => "The hostname could not be resolved. Check its spelling and the peer’s current IP. A .local name usually works only on the same LAN.",
            Some(Stage::Unreachable) => "The operating system reported an unreachable destination. Check the active Wi-Fi or VPN route to the peer.",
            Some(Stage::Timeout) => "TCP received no answer. Check that the peer is awake and Spindle is open, then check the peer’s inbound firewall rule for its listening port.",
            Some(Stage::Tcp) => "The TCP connection failed. Check the network error in Technical details.",
        }.to_owned();
        if self
            .routes
            .iter()
            .any(|a| a.split(':').next().is_some_and(|h| h.ends_with(".ts.net")))
        {
            why.push(' ');
            why.push_str(match vpn {
                VpnStatus::Stopped => "Tailscale reports it is stopped here. Connect it and retry.",
                VpnStatus::SignedOut => "Tailscale requires sign-in or device approval here. Complete it and retry.",
                VpnStatus::CliMissing | VpnStatus::Unknown => "Spindle could not verify local Tailscale status. Check that both devices are connected to the same tailnet and that MagicDNS resolves the peer.",
                VpnStatus::Running => "Local Tailscale is running. Check the other peer’s tailnet connection, MagicDNS and access to its Spindle port.",
            });
        } else if !matches!(
            stage,
            Some(Stage::Handshake | Stage::Refused | Stage::WrongPeer)
        ) && self
            .routes
            .iter()
            .filter_map(|a| a.parse::<SocketAddr>().ok())
            .any(|a| off_lan(a.ip(), networks))
        {
            why.push_str(" A saved private address is outside this device’s local subnets. Use the same LAN or check that both VPN clients are connected and route the peer’s subnet.");
        } else if !matches!(
            stage,
            None | Some(Stage::Handshake | Stage::Refused | Stage::WrongPeer | Stage::SelfAddress)
        ) {
            why.push_str(" On guest Wi-Fi, check client isolation. For a VPN, check the tunnel on both devices and its rules for the peer’s address and TCP port.");
        }
        format!("{} — {why}", self.name)
    }
}

fn off_lan(ip: IpAddr, interfaces: &[if_addrs::Interface]) -> bool {
    let IpAddr::V4(ip) = ip else { return false };
    if !ip.is_private() {
        return false;
    }
    let mut has_lan = false;
    for iface in interfaces {
        if let if_addrs::IfAddr::V4(addr) = &iface.addr {
            if addr.ip.is_loopback() {
                continue;
            }
            has_lan = true;
            let mask = u32::from(addr.netmask);
            if u32::from(ip) & mask == u32::from(addr.ip) & mask {
                return false;
            }
        }
    }
    has_lan
}

/// Only a router's WAN IPv4 is relevant here. An overlay or interface IP alone says
/// nothing about how many routers translate the user's traffic.
pub(crate) fn wan_advice(input: &str) -> &'static str {
    let Ok(ip) = input.trim().parse::<Ipv4Addr>() else {
        return "Enter the Internet/WAN IPv4 address shown by your router.";
    };
    if ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]) {
        "Your router reports ISP shared address space (100.64.0.0/10). This is consistent with carrier-grade NAT. For off-site sync, use a shared VPN or reachable IPv6, or ask your ISP for a public IPv4 address."
    } else if ip.is_private() {
        "Your router reports a private WAN IPv4 address. Another router or your ISP may be translating traffic upstream. Check the upstream router’s WAN address. A shared VPN or reachable IPv6 can avoid both IPv4 NAT layers."
    } else if ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || ip.octets()[0] == 0
        || ip.octets()[0] >= 224
        || matches!(ip.octets(), [198, 18 | 19, _, _])
    {
        "This is a special-use IPv4 address. Check the Internet/WAN field on the router."
    } else {
        "This WAN address is outside the private and ISP shared ranges. Compare it with the public IPv4 reported by your ISP. A match still leaves the inbound firewall and the peer’s listening port to check."
    }
}

impl Check {
    pub(crate) fn new(s: &SyncState) -> Self {
        Self {
            identity: s.identity.clone(),
            enabled: s.switches.peers,
            paused: s.paused,
            blocked: s
                .device_rules
                .keys()
                .filter(|id| s.source_paused(id))
                .cloned()
                .collect(),
            links: s.links.iter().map(|l| l.place.clone()).collect(),
            dns: s.peer_dns.clone(),
            last_round: {
                let mut last = s
                    .status
                    .error
                    .clone()
                    .or_else(|| {
                        s.status
                            .last_ok
                            .map(|t| format!("Last synced {}", crate::automation::local_time(t)))
                    })
                    .unwrap_or_else(|| "No successful sync recorded yet.".into());
                if !s.status.waiting.is_empty() {
                    last.push_str(&format!("\nWaiting for {}", s.status.waiting.join(", ")));
                }
                last
            },
            activity: s.activity.iter().rev().take(8).cloned().collect(),
        }
    }

    pub(crate) fn run(self) -> Report {
        let mut report = Report::default();
        let members = match super::live::devices_for(&self.identity) {
            Ok(members) => members,
            Err(e) => {
                report.findings.push("Spindle could not read the local device list. Check that the workspace is accessible, then retry.".into());
                report.details = format!("{e:#}");
                return report;
            }
        };
        let me = Me {
            identity: self.identity,
            members: members
                .iter()
                .filter(|(id, _, _, removed)| !removed && !self.blocked.contains(id))
                .map(|m| m.0.clone())
                .collect(),
            port: peer::port().unwrap_or(0),
        };
        let heard = peer::discovered();
        let mut details = vec![
            format!(
                "Spindle {} · {} ({})",
                crate::version(),
                me.identity.device.name,
                peer::short(&me.identity.device.id)
            ),
            self.last_round,
        ];
        let mut targets = Vec::new();
        if self.paused {
            report
                .findings
                .push("Sync is paused on this device. Choose Resume in Settings › Sync.".into());
        } else if !self.enabled {
            report.findings.push("Peer sync is off. Enable Sync with devices on this network in Sync defaults to use LAN and VPN connections.".into());
        } else if me.port == 0 {
            report.findings.push("The local peer listener has not started. Choose Sync now and check the activity log for a bind error.".into());
        } else if !peer::HEARS.load(std::sync::atomic::Ordering::Relaxed) {
            report.findings.push(format!("Local discovery is not listening on UDP {}. Spindle retries automatically. You can also add the peer’s hostname under Network and servers.", peer::BEACON_PORT));
        }
        for (id, name, local, removed) in &members {
            details.push(format!(
                "Device {name} ({}){}",
                peer::short(id),
                if *removed {
                    " · removed"
                } else if *local {
                    " · this device"
                } else {
                    ""
                }
            ));
            if *local || *removed {
                continue;
            }
            if self.blocked.contains(id) {
                report.findings.push(format!("{name} — receiving from this device is paused. Open Devices › Manage to resume."));
                continue;
            }
            let observed = heard.iter().find(|(d, _)| d == id).map_or("", |(_, a)| a);
            let saved = self
                .links
                .iter()
                .filter_map(|link| match link {
                    Place::Peer {
                        device: Some(d),
                        addr,
                    } if d == id => Some(addr.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(",");
            targets.push(Target::new(
                name.clone(),
                Some(id.clone()),
                &routes::merge(observed, &saved),
            ));
        }
        for link in &self.links {
            match link {
                Place::Peer { device: None, addr } => {
                    targets.push(Target::new("Manually added peer".into(), None, addr))
                }
                Place::Hosted { url } => details.push(format!("Configured sync server: {url}")),
                Place::Folder { path } => {
                    details.push(format!("Configured sync folder: {}", path.display()))
                }
                _ => {}
            }
        }
        if !self.paused && self.enabled {
            if targets.is_empty() && self.blocked.is_empty() {
                report.findings.push(
                    "There are no other active peers to check. Use Add a device to pair one."
                        .into(),
                );
            }
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt.block_on(async {
                    routes::refresh_for_check().await;
                    inspect_targets(&me, &mut targets).await;
                }),
                Err(e) => report
                    .findings
                    .push(format!("Could not start the connection check: {e}")),
            }
            let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
            let vpn = routes::vpn_status();
            details.push(format!(
                "Tailscale on this device: {}",
                match vpn {
                    VpnStatus::Running => "running",
                    VpnStatus::SignedOut => "sign-in or approval required",
                    VpnStatus::Stopped => "stopped",
                    VpnStatus::CliMissing => "CLI unavailable",
                    VpnStatus::Unknown => "status unavailable",
                }
            ));
            for i in &interfaces {
                if !i.is_loopback() {
                    details.push(format!("Interface {} · {}", i.name, i.ip()));
                }
            }
            details.push(tunnel_evidence(&interfaces));
            #[cfg(target_os = "android")]
            if let Ok(network) = android_network() {
                details.push(network);
            }
            if me.port != 0 {
                details.push(format!(
                    "Local TCP listener {} · advertised addresses {}",
                    me.port,
                    routes::local_endpoints(me.port, &self.dns)
                ));
            }
            details.push(format!(
                "Recently observed peers: {}",
                if heard.is_empty() {
                    "none".into()
                } else {
                    heard
                        .iter()
                        .map(|(d, a)| format!("{} at {a}", peer::short(d)))
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ));
            for target in targets {
                report.findings.push(target.finding(&interfaces, vpn));
                for (addr, result) in target.routes.iter().zip(target.results) {
                    let outcome = match result {
                        Some(Ok(s)) => format!("authenticated {s}"),
                        Some(Err(e)) => e.detail,
                        None => "check budget expired before result".into(),
                    };
                    details.push(format!("{} · {addr} · {outcome}", target.name));
                }
            }
        }
        #[cfg(windows)]
        details.push(super::live::firewall_report());
        details.push("Recent connections".into());
        details.extend(peer::events());
        details.extend(self.activity);
        report.details = details.join("\n");
        report
    }
}

fn tunnel_evidence(interfaces: &[if_addrs::Interface]) -> String {
    let adapters: BTreeSet<&str> = interfaces
        .iter()
        .filter(|i| {
            let name = i.name.to_ascii_lowercase();
            !i.is_loopback()
                && (["wireguard", "openvpn", "tailscale", "zerotier", "vpn"]
                    .iter()
                    .any(|s| name.contains(s))
                    || ["wg", "tun", "utun", "tap"].iter().any(|p| {
                        name.strip_prefix(p)
                            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    }))
        })
        .map(|i| i.name.as_str())
        .collect();
    if adapters.is_empty() {
        "No VPN adapter was identifiable by name. For a custom tunnel, check its status and routed subnets in the VPN client.".into()
    } else {
        format!(
            "Visible VPN adapters: {}. Check the VPN client for peer availability and allowed routes.",
            adapters.into_iter().collect::<Vec<_>>().join(", ")
        )
    }
}

#[cfg(target_os = "android")]
fn android_network() -> jni::errors::Result<String> {
    crate::android::java(|env, activity| {
        let name = env.new_string("connectivity")?;
        let manager = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&name).into()],
            )?
            .l()?;
        let network = env
            .call_method(&manager, "getActiveNetwork", "()Landroid/net/Network;", &[])?
            .l()?;
        if network.is_null() {
            return Ok("Android reports no active network for Spindle.".into());
        }
        let caps = env
            .call_method(
                manager,
                "getNetworkCapabilities",
                "(Landroid/net/Network;)Landroid/net/NetworkCapabilities;",
                &[(&network).into()],
            )?
            .l()?;
        if caps.is_null() {
            return Ok("Android network capabilities are unavailable.".into());
        }
        let mut labels = Vec::new();
        // Android NetworkCapabilities.TRANSPORT_* constants.
        for (transport, label) in [(0, "cellular"), (1, "Wi-Fi"), (3, "Ethernet"), (4, "VPN")] {
            if env
                .call_method(&caps, "hasTransport", "(I)Z", &[transport.into()])?
                .z()?
            {
                labels.push(label);
            }
        }
        let vpn = if labels.contains(&"VPN") {
            "VPN active for Spindle"
        } else {
            "no VPN on Spindle’s active network"
        };
        Ok(format!(
            "Android network: {} · {vpn}",
            if labels.is_empty() {
                "other".into()
            } else {
                labels.join(", ")
            }
        ))
    })
}

async fn inspect_targets(me: &Me, targets: &mut [Target]) {
    let local = super::pair::local_ips();
    // Round robin so a peer with many stale DNS aliases cannot monopolize the report.
    let mut jobs = Vec::new();
    for route in 0..targets.iter().map(|t| t.routes.len()).max().unwrap_or(0) {
        for (index, t) in targets.iter().enumerate() {
            if let Some(addr) = t.routes.get(route) {
                jobs.push((index, route, t.device.clone(), addr.clone()));
            }
        }
    }
    let mut probes = stream::iter(jobs)
        .map(|(index, route, id, addr)| {
            let local = &local;
            async move {
                let result = peer::connect_candidate(me, &addr, id.as_deref(), local)
                    .await
                    .map(|c| {
                        let id = peer::short(&c.device);
                        c.endpoint()
                            .map_or_else(|| id.clone(), |socket| format!("{id} at {socket}"))
                    });
                (index, route, result)
            }
        })
        .buffer_unordered(6);
    let end = tokio::time::Instant::now() + Duration::from_secs(25);
    while let Ok(Some((index, route, result))) = tokio::time::timeout_at(end, probes.next()).await {
        targets[index].results[route] = Some(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::space::{Space, tests::join};

    #[test]
    fn wan_helper_recognizes_the_exact_shared_range_and_private_wan() {
        for ip in ["100.64.0.0", "100.127.255.255"] {
            assert!(wan_advice(ip).contains("consistent with carrier-grade NAT"));
        }
        for ip in ["100.63.255.255", "100.128.0.0", "8.8.8.8"] {
            assert!(wan_advice(ip).contains("outside the private"));
        }
        assert!(wan_advice("192.168.0.4").contains("upstream"));
        assert!(wan_advice("not an address").contains("Enter"));
        assert!(wan_advice("127.0.0.1").contains("special-use"));
    }

    #[test]
    fn vpn_diagnosis_distinguishes_stopped_from_unobservable() {
        let mut t = Target::new("Desktop".into(), None, "desktop.example.ts.net:47613");
        t.results[0] = Some(Err(Failure::new(Stage::Dns, "lookup failed")));
        assert!(t.finding(&[], VpnStatus::Stopped).contains("stopped here"));
        assert!(
            t.finding(&[], VpnStatus::Unknown)
                .contains("could not verify")
        );
        t.results[0] = Some(Ok("paired device".into()));
        assert!(!t.finding(&[], VpnStatus::Stopped).contains("stopped"));
    }

    #[test]
    fn private_routes_are_compared_using_interface_masks() {
        let lan = if_addrs::Interface {
            name: "Wi-Fi".into(),
            index: None,
            #[cfg(windows)]
            adapter_name: "test".into(),
            addr: if_addrs::IfAddr::V4(if_addrs::Ifv4Addr {
                ip: Ipv4Addr::new(192, 168, 16, 2),
                netmask: Ipv4Addr::new(255, 255, 240, 0),
                prefixlen: 20,
                broadcast: None,
            }),
        };
        assert!(!off_lan(
            "192.168.31.9".parse().unwrap(),
            std::slice::from_ref(&lan)
        ));
        assert!(off_lan(
            "192.168.32.1".parse().unwrap(),
            std::slice::from_ref(&lan)
        ));
        assert!(!off_lan("100.80.2.3".parse().unwrap(), &[lan]));
        assert!(!off_lan("192.168.32.1".parse().unwrap(), &[]));
    }

    #[tokio::test]
    async fn check_probes_exact_routes_and_distinguishes_refusal_wrong_peer_and_self() {
        let dir = tempfile::tempdir().unwrap();
        let host = Space::create("Host", None).unwrap();
        let guest = join(&host, "Guest", true);
        let stranger = join(&host, "Another device", true);
        let members = vec![host.id.device.id.clone(), guest.id.device.id.clone()];
        let (addr, server) = peer::loopback(&host.id, dir.path(), members.clone())
            .await
            .unwrap();
        let me = Me {
            identity: guest.id,
            members,
            port: 0,
        };
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let empty = closed.local_addr().unwrap().to_string();
        drop(closed);
        let mut targets = [
            Target::new(
                "Host".into(),
                Some(host.id.device.id.clone()),
                &format!("{empty},{addr}"),
            ),
            Target::new("Stale".into(), Some(stranger.id.device.id), &addr),
        ];
        inspect_targets(&me, &mut targets).await;
        assert_eq!(
            targets[0].results[0]
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap_err()
                .stage,
            Stage::Refused
        );
        assert!(
            targets[0]
                .finding(&[], VpnStatus::Unknown)
                .contains("verified")
        );
        assert_eq!(
            targets[1].results[0]
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap_err()
                .stage,
            Stage::WrongPeer
        );
        let me = Me {
            port: addr.parse::<SocketAddr>().unwrap().port(),
            ..me
        };
        let result = peer::connect_candidate(&me, &addr, None, &[]).await;
        assert_eq!(result.err().unwrap().stage, Stage::SelfAddress);
        server.abort();
    }
}
