//! Explicit network admission and a SOCKS5 TCP connector.
//!
//! This is an application boundary, not a BitTorrent discovery implementation.
//! Unsupported routes fail before opening a socket and never fall back to direct.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkError {
    InvalidInput(String),
    Denied(String),
    Unavailable(String),
    Proxy(String),
    Io {
        kind: io::ErrorKind,
        raw_os_error: Option<i32>,
    },
}

impl fmt::Display for NetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message)
            | Self::Denied(message)
            | Self::Unavailable(message)
            | Self::Proxy(message) => f.write_str(message),
            Self::Io { kind, raw_os_error } => {
                write!(f, "network I/O {kind:?}, OS {raw_os_error:?}")
            }
        }
    }
}
impl std::error::Error for NetworkError {}
impl From<io::Error> for NetworkError {
    fn from(error: io::Error) -> Self {
        Self::Io {
            kind: error.kind(),
            raw_os_error: error.raw_os_error(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Ip(SocketAddr),
    Host { name: String, port: u16 },
    I2p { destination: String, port: u16 },
}

impl Destination {
    pub fn validate(&self) -> Result<(), NetworkError> {
        match self {
            Self::Ip(address) if address.port() == 0 => {
                Err(NetworkError::InvalidInput("port must be positive".into()))
            }
            Self::Ip(_) => Ok(()),
            Self::Host { name, port } => {
                if *port == 0
                    || name.is_empty()
                    || name.len() > 253
                    || !name.is_ascii()
                    || name.bytes().any(|b| {
                        b.is_ascii_whitespace()
                            || b.is_ascii_control()
                            || matches!(b, b'/' | b'\\' | b'@' | b':' | b'\0')
                    })
                {
                    return Err(NetworkError::InvalidInput(
                        "invalid hostname or port".into(),
                    ));
                }
                Ok(())
            }
            Self::I2p { destination, port } if *port != 0 && !destination.is_empty() => Ok(()),
            Self::I2p { .. } => Err(NetworkError::InvalidInput("invalid I2P endpoint".into())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkPurpose {
    PeerTcp,
    PeerUtp,
    TrackerHttp,
    TrackerHttps,
    TrackerUdp,
    Dht,
    Lsd,
    WebSeedHttp,
    WebSeedHttps,
    AuxiliaryHttp,
    I2pSam,
    SslPeer,
}

impl NetworkPurpose {
    pub fn uses_udp(self) -> bool {
        matches!(
            self,
            Self::PeerUtp | Self::TrackerUdp | Self::Dht | Self::Lsd
        )
    }
    pub fn requires_tls(self) -> bool {
        matches!(
            self,
            Self::TrackerHttps | Self::WebSeedHttps | Self::SslPeer
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyConfig {
    Direct,
    /// Proxy address is already resolved explicitly. Host targets use remote DNS.
    Socks5 {
        address: SocketAddr,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkProfile {
    pub ipv4: bool,
    pub ipv6: bool,
    /// A named-interface requirement is never silently interpreted as an IP bind.
    pub required_interface: Option<String>,
    pub bind_ip: Option<IpAddr>,
    pub proxy: ProxyConfig,
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
    pub allow_local_dns: bool,
}

impl Default for NetworkProfile {
    fn default() -> Self {
        Self {
            ipv4: true,
            ipv6: true,
            required_interface: None,
            bind_ip: None,
            proxy: ProxyConfig::Direct,
            connect_timeout: Duration::from_secs(10),
            io_timeout: Duration::from_secs(10),
            allow_local_dns: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutePlan {
    pub destination: Destination,
    pub proxy: ProxyConfig,
    pub purpose: NetworkPurpose,
}

impl NetworkProfile {
    pub fn plan(
        &self,
        purpose: NetworkPurpose,
        destination: Destination,
    ) -> Result<RoutePlan, NetworkError> {
        destination.validate()?;
        if self.connect_timeout.is_zero() || self.io_timeout.is_zero() {
            return Err(NetworkError::InvalidInput(
                "timeouts must be positive".into(),
            ));
        }
        if !self.ipv4 && !self.ipv6 {
            return Err(NetworkError::Denied("both IP families are disabled".into()));
        }
        if self.required_interface.is_some() || self.bind_ip.is_some() {
            return Err(NetworkError::Unavailable(
                "enforced local binding is not implemented; connection refused without fallback"
                    .into(),
            ));
        }
        if purpose == NetworkPurpose::I2pSam || matches!(destination, Destination::I2p { .. }) {
            return Err(NetworkError::Unavailable(
                "I2P SAM transport is not integrated".into(),
            ));
        }
        if purpose.requires_tls() {
            return Err(NetworkError::Unavailable(
                "TLS transport is not integrated; plaintext fallback forbidden".into(),
            ));
        }
        if purpose.uses_udp() {
            return Err(NetworkError::Unavailable(
                "UDP transport is not integrated; direct fallback forbidden".into(),
            ));
        }
        let endpoint_ip = match &self.proxy {
            ProxyConfig::Direct => match &destination {
                Destination::Ip(address) => Some(address.ip()),
                _ => None,
            },
            ProxyConfig::Socks5 { address } => {
                if address.port() == 0 {
                    return Err(NetworkError::InvalidInput(
                        "proxy port must be positive".into(),
                    ));
                }
                Some(address.ip())
            }
        };
        if endpoint_ip.is_some_and(|ip| if ip.is_ipv4() { !self.ipv4 } else { !self.ipv6 }) {
            return Err(NetworkError::Denied(
                "selected IP family is disabled".into(),
            ));
        }
        if matches!(
            (&self.proxy, &destination),
            (ProxyConfig::Direct, Destination::Host { .. })
        ) && !self.allow_local_dns
        {
            return Err(NetworkError::Denied(
                "local DNS is disabled and no remote DNS proxy was selected".into(),
            ));
        }
        Ok(RoutePlan {
            destination,
            proxy: self.proxy.clone(),
            purpose,
        })
    }

    /// Open a TCP connection only after checking the complete route. No external
    /// connection occurs for an unsupported route or private-source rejection.
    pub fn connect_tcp(
        &self,
        purpose: NetworkPurpose,
        destination: Destination,
    ) -> Result<TcpStream, NetworkError> {
        let plan = self.plan(purpose, destination)?;
        let mut stream = match plan.proxy {
            ProxyConfig::Socks5 { address } => {
                TcpStream::connect_timeout(&address, self.connect_timeout)?
            }
            ProxyConfig::Direct => {
                let addresses: Vec<_> = match &plan.destination {
                    Destination::Ip(address) => vec![*address],
                    Destination::Host { name, port } => {
                        (name.as_str(), *port).to_socket_addrs()?.collect()
                    }
                    Destination::I2p { .. } => unreachable!("plan rejects I2P"),
                };
                let mut last = None;
                let mut stream = None;
                for address in addresses
                    .into_iter()
                    .filter(|a| if a.is_ipv4() { self.ipv4 } else { self.ipv6 })
                {
                    match TcpStream::connect_timeout(&address, self.connect_timeout) {
                        Ok(s) => {
                            stream = Some(s);
                            break;
                        }
                        Err(error) => last = Some(error),
                    }
                }
                stream.ok_or_else(|| {
                    last.map(NetworkError::from).unwrap_or_else(|| {
                        NetworkError::Denied("DNS returned no allowed addresses".into())
                    })
                })?
            }
        };
        stream.set_read_timeout(Some(self.io_timeout))?;
        stream.set_write_timeout(Some(self.io_timeout))?;
        if matches!(plan.proxy, ProxyConfig::Socks5 { .. }) {
            socks5_connect(&mut stream, &plan.destination)?;
        }
        Ok(stream)
    }
}

/// A bounded RFC1928 CONNECT exchange; no authentication fallback is attempted.
/// It is separately testable against deterministic bytes without network claims.
pub fn socks5_connect<S: Read + Write>(
    stream: &mut S,
    destination: &Destination,
) -> Result<(), NetworkError> {
    destination.validate()?;
    if matches!(destination, Destination::I2p { .. }) {
        return Err(NetworkError::Unavailable(
            "I2P is not an ordinary SOCKS5 hostname".into(),
        ));
    }
    stream.write_all(&[5, 1, 0])?;
    let mut method = [0; 2];
    stream.read_exact(&mut method)?;
    if method != [5, 0] {
        return Err(NetworkError::Proxy(
            "SOCKS5 proxy did not accept no-authentication method".into(),
        ));
    }
    let mut request = vec![5, 1, 0];
    let port = match destination {
        Destination::Ip(SocketAddr::V4(address)) => {
            request.push(1);
            request.extend_from_slice(&address.ip().octets());
            address.port()
        }
        Destination::Ip(SocketAddr::V6(address)) => {
            request.push(4);
            request.extend_from_slice(&address.ip().octets());
            address.port()
        }
        Destination::Host { name, port } => {
            request.extend_from_slice(&[3, name.len() as u8]);
            request.extend_from_slice(name.as_bytes());
            *port
        }
        Destination::I2p { .. } => unreachable!(),
    };
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request)?;
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    if header[0] != 5 || header[2] != 0 {
        return Err(NetworkError::Proxy("invalid SOCKS5 reply header".into()));
    }
    if header[1] != 0 {
        return Err(NetworkError::Proxy(format!(
            "SOCKS5 CONNECT rejected with status {}",
            header[1]
        )));
    }
    let bytes = match header[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut len = [0];
            stream.read_exact(&mut len)?;
            if len[0] == 0 {
                return Err(NetworkError::Proxy("empty SOCKS5 bound hostname".into()));
            }
            len[0] as usize
        }
        _ => return Err(NetworkError::Proxy("unknown SOCKS5 address type".into())),
    };
    let mut bound = vec![0; bytes + 2];
    stream.read_exact(&mut bound)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerSource {
    Tracker(String),
    Dht,
    Pex,
    LocalDiscovery,
    Manual,
}

#[derive(Debug, Clone, Default)]
pub struct DiscoveryPolicy {
    pub private: bool,
    pub metainfo_trackers: BTreeSet<String>,
}

impl DiscoveryPolicy {
    pub fn admit_peer(&self, source: &PeerSource) -> Result<(), NetworkError> {
        if !self.private {
            return Ok(());
        }
        match source {
            PeerSource::Tracker(url) if self.metainfo_trackers.contains(url) => Ok(()),
            _ => Err(NetworkError::Denied("private torrent peers must originate from an explicitly authorized torrent tracker".into())),
        }
    }
    pub fn admit_tracker(&self, url: &str, from_global_list: bool) -> Result<(), NetworkError> {
        if url.is_empty() {
            return Err(NetworkError::InvalidInput("empty tracker URL".into()));
        }
        if self.private && (from_global_list || !self.metainfo_trackers.contains(url)) {
            return Err(NetworkError::Denied(
                "private torrent rejects global or unapproved trackers".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Duplex {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn duplex(bytes: &[u8]) -> Duplex {
        Duplex {
            input: Cursor::new(bytes.to_vec()),
            output: Vec::new(),
        }
    }
    #[test]
    fn socks5_hostname_is_sent_to_proxy_without_local_dns() {
        let mut io = duplex(&[5, 0, 5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
        socks5_connect(
            &mut io,
            &Destination::Host {
                name: "tracker.example".into(),
                port: 6881,
            },
        )
        .unwrap();
        assert_eq!(&io.output[..7], &[5, 1, 0, 5, 1, 0, 3]);
        assert_eq!(io.output[7], 15);
        assert_eq!(&io.output[8..23], b"tracker.example");
        assert_eq!(&io.output[23..], &6881u16.to_be_bytes());
    }
    #[test]
    fn authentication_and_status_fail_closed() {
        let target = Destination::Ip("127.0.0.1:80".parse().unwrap());
        let mut auth = duplex(&[5, 2]);
        assert!(matches!(
            socks5_connect(&mut auth, &target),
            Err(NetworkError::Proxy(_))
        ));
        assert_eq!(auth.output, [5, 1, 0]);
        let mut denied = duplex(&[5, 0, 5, 5, 0, 1]);
        assert!(socks5_connect(&mut denied, &target).is_err());
        let mut truncated = duplex(&[5, 0, 5, 0, 0, 4, 0]);
        assert!(matches!(
            socks5_connect(&mut truncated, &target),
            Err(NetworkError::Io { .. })
        ));
    }
    #[test]
    fn unsupported_routes_never_fall_back_to_direct() {
        let target = Destination::Ip("192.0.2.1:6881".parse().unwrap());
        let profile = NetworkProfile {
            proxy: ProxyConfig::Socks5 {
                address: "127.0.0.1:9050".parse().unwrap(),
            },
            ..Default::default()
        };
        for purpose in [
            NetworkPurpose::PeerUtp,
            NetworkPurpose::TrackerUdp,
            NetworkPurpose::Dht,
            NetworkPurpose::Lsd,
            NetworkPurpose::SslPeer,
            NetworkPurpose::I2pSam,
        ] {
            assert!(matches!(
                profile.plan(purpose, target.clone()),
                Err(NetworkError::Unavailable(_))
            ));
        }
        let bound = NetworkProfile {
            required_interface: Some("VPN".into()),
            ..Default::default()
        };
        assert!(matches!(
            bound.connect_tcp(NetworkPurpose::PeerTcp, target),
            Err(NetworkError::Unavailable(_))
        ));
    }
    #[test]
    fn no_local_dns_without_remote_proxy() {
        let target = Destination::Host {
            name: "peer.example".into(),
            port: 6881,
        };
        let profile = NetworkProfile {
            allow_local_dns: false,
            ..Default::default()
        };
        assert!(matches!(
            profile.plan(NetworkPurpose::PeerTcp, target.clone()),
            Err(NetworkError::Denied(_))
        ));
        let proxied = NetworkProfile {
            proxy: ProxyConfig::Socks5 {
                address: "127.0.0.1:9050".parse().unwrap(),
            },
            ..profile
        };
        assert!(proxied.plan(NetworkPurpose::PeerTcp, target).is_ok());
    }
    #[test]
    fn private_source_policy_includes_manual_and_global_entries() {
        let policy = DiscoveryPolicy {
            private: true,
            metainfo_trackers: BTreeSet::from(["https://tracker.example/announce".into()]),
        };
        for source in [
            PeerSource::Manual,
            PeerSource::Dht,
            PeerSource::Pex,
            PeerSource::LocalDiscovery,
            PeerSource::Tracker("https://other.example/announce".into()),
        ] {
            assert!(policy.admit_peer(&source).is_err());
        }
        assert!(
            policy
                .admit_peer(&PeerSource::Tracker(
                    "https://tracker.example/announce".into()
                ))
                .is_ok()
        );
        assert!(
            policy
                .admit_tracker("https://tracker.example/announce", true)
                .is_err()
        );
        assert!(
            policy
                .admit_tracker("https://tracker.example/announce", false)
                .is_ok()
        );
    }
    #[test]
    fn invalid_hosts_and_disabled_families_are_rejected() {
        for host in ["", "user@host", "host/path", "a b", "a\nb", "::1"] {
            assert!(
                Destination::Host {
                    name: host.into(),
                    port: 80
                }
                .validate()
                .is_err()
            );
        }
        let profile = NetworkProfile {
            ipv6: false,
            ..Default::default()
        };
        assert!(
            profile
                .plan(
                    NetworkPurpose::PeerTcp,
                    Destination::Ip("[::1]:6881".parse().unwrap())
                )
                .is_err()
        );
    }
}
