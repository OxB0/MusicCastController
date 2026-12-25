//! Finding receivers, without needing Apple's Bonjour service.

use mdns_sd::{ServiceDaemon, ServiceEvent};
use serde::Serialize;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AirplayReceiver {
    /// The receiver's hardware address, stable across renames and new IPs.
    pub id: String,
    pub name: String,
    pub model: String,
    pub address: IpAddr,
    pub port: u16,
    pub needs_auth_setup: bool,
    /// Why this app cannot stream to it, if it cannot.
    pub unsupported: Option<String>,
}

/// Watch for AirPlay receivers until the returned daemon is dropped.
pub fn browse_airplay(on_found: impl Fn(AirplayReceiver) + Send + 'static) -> anyhow::Result<ServiceDaemon> {
    let daemon = ServiceDaemon::new()?;
    let events = daemon.browse("_raop._tcp.local.")?;
    std::thread::Builder::new().name("airplay-discovery".into()).spawn(move || {
        while let Ok(event) = events.recv() {
            let ServiceEvent::ServiceResolved(service) = event else { continue };
            let instance = mdns_sd::instance_name_unescaped(&service.fullname);
            let Some((id, name)) = instance.split_once('@') else { continue };
            let Some(address) = service.get_addresses_v4().into_iter().next() else { continue };
            let text = |key: &str| service.get_property_val_str(key).unwrap_or_default().to_string();
            let encryption = text("et");
            let accepts = |kind: &str| encryption.is_empty() || encryption.split(',').any(|e| e.trim() == kind);
            let unsupported = if text("pw") == "true" {
                Some("Needs a password".to_string())
            } else if !accepts("0") && !accepts("1") {
                Some("Only plays from Apple devices".to_string())
            } else {
                None
            };
            on_found(AirplayReceiver {
                id: id.to_string(),
                name: name.to_string(),
                model: text("am"),
                address: IpAddr::V4(address),
                port: service.port,
                needs_auth_setup: !encryption.is_empty() && accepts("4"),
                unsupported,
            });
        }
    })?;
    Ok(daemon)
}

/// Watch for MusicCast devices, reporting each address once per sweep.
pub async fn browse_musiccast(on_found: Arc<dyn Fn(IpAddr, String) + Send + Sync>) {
    let http = match reqwest::Client::builder().timeout(Duration::from_secs(4)).no_proxy().build() {
        Ok(http) => http,
        Err(error) => return log::error!("discovery: {error}"),
    };
    let mut rejected: HashSet<String> = HashSet::new();
    for sweep in 0u32.. {
        for location in ssdp_sweep().await {
            if rejected.contains(&location) {
                continue;
            }
            let Some(address) = reqwest::Url::parse(&location)
                .ok()
                .and_then(|url| url.host_str().and_then(|h| h.parse::<IpAddr>().ok()))
            else {
                continue;
            };
            let Ok(reply) = http.get(&location).send().await else { continue };
            let Ok(text) = reply.text().await else { continue };
            if text.contains("yxcControlURL") {
                on_found(address, location);
            } else {
                rejected.insert(location);
            }
        }
        tokio::time::sleep(Duration::from_secs(if sweep < 3 { 3 } else { 45 })).await;
    }
}

/// Ask every network this computer is on for media players.
async fn ssdp_sweep() -> HashSet<String> {
    const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
    const QUERY: &[u8] = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
    let mut tasks = tokio::task::JoinSet::new();
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        let IpAddr::V4(ip) = interface.ip() else { continue };
        if ip.is_loopback() {
            continue;
        }
        let socket = || -> std::io::Result<tokio::net::UdpSocket> {
            let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            socket.set_multicast_if_v4(&ip)?;
            socket.set_multicast_ttl_v4(4)?;
            socket.set_nonblocking(true)?;
            socket.bind(&SocketAddr::V4(SocketAddrV4::new(ip, 0)).into())?;
            tokio::net::UdpSocket::from_std(socket.into())
        };
        let Ok(socket) = socket() else { continue };
        tasks.spawn(async move {
            let mut found = Vec::new();
            let mut buffer = [0u8; 2048];
            for _ in 0..2 {
                let _ = socket.send_to(QUERY, (GROUP, 1900)).await;
                let until = tokio::time::Instant::now() + Duration::from_millis(1700);
                while let Ok(received) = tokio::time::timeout_at(until, socket.recv_from(&mut buffer)).await {
                    match received {
                        Ok((n, _)) => found.extend(location(&buffer[..n])),
                        Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                    }
                }
            }
            found
        });
    }
    tasks.join_all().await.into_iter().flatten().collect()
}

fn location(reply: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(reply);
    let (_, value) = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("location"))?;
    Some(value.trim().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_location_header() {
        let reply = b"HTTP/1.1 200 OK\r\nST: x\r\nLOCATION: http://10.0.0.5:49154/desc.xml\r\n\r\n";
        assert_eq!(super::location(reply).as_deref(), Some("http://10.0.0.5:49154/desc.xml"));
        assert_eq!(super::location(b"HTTP/1.1 200 OK\r\n\r\n"), None);
    }
}
