//! Optional in-process HTTP tracker. No listener is opened by constructing state.
//! Source IP is authoritative; client-supplied IP overrides are ignored.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TorrentKey {
    V1([u8; 20]),
    V2([u8; 32]),
}

#[derive(Clone)]
pub struct TrackerConfig {
    pub bind: SocketAddr,
    pub allow_non_loopback: bool,
    pub max_torrents: usize,
    pub max_peers_per_torrent: usize,
    pub max_total_peers: usize,
    pub max_numwant: usize,
    pub announce_interval: Duration,
    pub peer_ttl: Duration,
    /// Empty allows public registration unless private_only is true.
    pub allowed_torrents: BTreeSet<TorrentKey>,
    pub private_only: bool,
    /// Optional access token; intentionally omitted from Debug and all responses.
    pub passkey: Option<Vec<u8>>,
}

impl fmt::Debug for TrackerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackerConfig")
            .field("bind", &self.bind)
            .field("private_only", &self.private_only)
            .field("passkey", &self.passkey.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

impl Default for TrackerConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
            max_torrents: 1024,
            max_peers_per_torrent: 1024,
            max_total_peers: 65_536,
            max_numwant: 200,
            announce_interval: Duration::from_secs(1800),
            peer_ttl: Duration::from_secs(5400),
            allowed_torrents: BTreeSet::new(),
            private_only: false,
            passkey: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackerError {
    Invalid(&'static str),
    Unauthorized,
    ResourceLimit(&'static str),
    Unsupported(&'static str),
}
impl fmt::Display for TrackerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(s) => write!(f, "invalid {s}"),
            Self::Unauthorized => f.write_str("tracker authorization failed"),
            Self::ResourceLimit(s) => write!(f, "tracker resource limit: {s}"),
            Self::Unsupported(s) => write!(f, "unsupported {s}"),
        }
    }
}
impl std::error::Error for TrackerError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnounceEvent {
    None,
    Started,
    Completed,
    Stopped,
}
#[derive(Clone, Debug)]
pub struct Announce {
    pub torrent: TorrentKey,
    pub peer_id: [u8; 20],
    pub endpoint: SocketAddr,
    pub downloaded: u64,
    pub uploaded: u64,
    pub left: u64,
    pub event: AnnounceEvent,
    pub numwant: usize,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scrape {
    pub complete: u64,
    pub incomplete: u64,
    pub downloaded: u64,
}
#[derive(Clone, Debug)]
pub struct AnnounceReply {
    pub interval: Duration,
    pub counts: Scrape,
    pub peers: Vec<SocketAddr>,
}

struct Peer {
    left: u64,
    last_seen: Duration,
    completed: bool,
}
#[derive(Default)]
struct Swarm {
    peers: BTreeMap<([u8; 20], SocketAddr), Peer>,
    completed: u64,
}

pub struct Tracker {
    config: TrackerConfig,
    swarms: BTreeMap<TorrentKey, Swarm>,
}

impl Tracker {
    pub fn new(config: TrackerConfig) -> Result<Self, TrackerError> {
        if config.max_torrents == 0
            || config.max_peers_per_torrent == 0
            || config.max_total_peers == 0
            || config.max_numwant == 0
            || config.announce_interval.is_zero()
            || config.peer_ttl < config.announce_interval
            || config
                .passkey
                .as_ref()
                .is_some_and(|p| p.is_empty() || p.len() > 1024)
            || config.allowed_torrents.len() > config.max_torrents
        {
            return Err(TrackerError::Invalid("tracker configuration"));
        }
        if config.private_only && config.passkey.is_none() {
            return Err(TrackerError::Invalid("private tracker requires passkey"));
        }
        Ok(Self {
            config,
            swarms: BTreeMap::new(),
        })
    }
    pub fn config(&self) -> &TrackerConfig {
        &self.config
    }
    fn authorize(&self, key: TorrentKey) -> Result<(), TrackerError> {
        if (self.config.private_only || !self.config.allowed_torrents.is_empty())
            && !self.config.allowed_torrents.contains(&key)
        {
            return Err(TrackerError::Unauthorized);
        }
        Ok(())
    }
    pub fn expire(&mut self, now: Duration) {
        let ttl = self.config.peer_ttl;
        for swarm in self.swarms.values_mut() {
            swarm
                .peers
                .retain(|_, peer| now.saturating_sub(peer.last_seen) < ttl);
        }
        // Empty public swarms expire to free the torrent budget. Counts are
        // session observations, not a durable global download census.
        self.swarms.retain(|key, swarm| {
            !swarm.peers.is_empty() || self.config.allowed_torrents.contains(key)
        });
    }
    pub fn announce(
        &mut self,
        request: Announce,
        now: Duration,
    ) -> Result<AnnounceReply, TrackerError> {
        self.authorize(request.torrent)?;
        if request.endpoint.port() == 0
            || request.endpoint.ip().is_unspecified()
            || request.endpoint.ip().is_multicast()
        {
            return Err(TrackerError::Invalid("peer endpoint"));
        }
        self.expire(now);
        if !self.swarms.contains_key(&request.torrent)
            && self.swarms.len() >= self.config.max_torrents
        {
            return Err(TrackerError::ResourceLimit("torrent count"));
        }
        let total: usize = self.swarms.values().map(|s| s.peers.len()).sum();
        let key = (request.peer_id, request.endpoint);
        if request.event == AnnounceEvent::Stopped {
            if let Some(swarm) = self.swarms.get_mut(&request.torrent) {
                swarm.peers.remove(&key);
            }
        } else {
            let swarm = self.swarms.entry(request.torrent).or_default();
            if !swarm.peers.contains_key(&key)
                && (swarm.peers.len() >= self.config.max_peers_per_torrent
                    || total >= self.config.max_total_peers)
            {
                return Err(TrackerError::ResourceLimit("peer count"));
            }
            let was_completed = swarm.peers.get(&key).is_some_and(|p| p.completed);
            let completed =
                was_completed || (request.event == AnnounceEvent::Completed && request.left == 0);
            if completed && !was_completed {
                swarm.completed = swarm.completed.saturating_add(1);
            }
            swarm.peers.insert(
                key,
                Peer {
                    left: request.left,
                    last_seen: now,
                    completed,
                },
            );
        }
        let swarm = self.swarms.get(&request.torrent);
        let counts = swarm.map(counts).unwrap_or_default();
        let peers = swarm
            .map(|s| {
                s.peers
                    .keys()
                    .filter(|(id, endpoint)| {
                        *id != request.peer_id || *endpoint != request.endpoint
                    })
                    .map(|(_, endpoint)| *endpoint)
                    .take(request.numwant.min(self.config.max_numwant))
                    .collect()
            })
            .unwrap_or_default();
        Ok(AnnounceReply {
            interval: self.config.announce_interval,
            counts,
            peers,
        })
    }
    pub fn scrape(
        &mut self,
        keys: &[TorrentKey],
        now: Duration,
    ) -> Result<Vec<(TorrentKey, Scrape)>, TrackerError> {
        if keys.len() > 64 {
            return Err(TrackerError::ResourceLimit("scrape hash count"));
        }
        self.expire(now);
        let mut result = Vec::new();
        for key in keys {
            self.authorize(*key)?;
            result.push((*key, self.swarms.get(key).map(counts).unwrap_or_default()));
        }
        Ok(result)
    }
    pub fn peer_count(&self) -> usize {
        self.swarms.values().map(|s| s.peers.len()).sum()
    }
}

fn counts(swarm: &Swarm) -> Scrape {
    let complete = swarm.peers.values().filter(|p| p.left == 0).count() as u64;
    Scrape {
        complete,
        incomplete: swarm.peers.len() as u64 - complete,
        downloaded: swarm.completed,
    }
}

fn percent(input: &[u8]) -> Result<Vec<u8>, TrackerError> {
    fn digit(b: u8) -> Result<u8, TrackerError> {
        match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            b'A'..=b'F' => Ok(b - b'A' + 10),
            _ => Err(TrackerError::Invalid("percent escape")),
        }
    }
    let mut output = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'%' => {
                if i + 2 >= input.len() {
                    return Err(TrackerError::Invalid("percent escape"));
                }
                output.push(digit(input[i + 1])? * 16 + digit(input[i + 2])?);
                i += 3;
            }
            b'+' => {
                output.push(b' ');
                i += 1;
            }
            c => {
                output.push(c);
                i += 1;
            }
        }
    }
    Ok(output)
}
type Query = BTreeMap<Vec<u8>, Vec<Vec<u8>>>;
fn query(input: &[u8]) -> Result<Query, TrackerError> {
    if input.len() > 16 * 1024 {
        return Err(TrackerError::ResourceLimit("query length"));
    }
    let mut result: Query = BTreeMap::new();
    for (index, field) in input.split(|b| *b == b'&').enumerate() {
        if index >= 128 {
            return Err(TrackerError::ResourceLimit("query fields"));
        }
        let separator = field
            .iter()
            .position(|b| *b == b'=')
            .ok_or(TrackerError::Invalid("query field"))?;
        let key = percent(&field[..separator])?;
        let value = percent(&field[separator + 1..])?;
        let values = result.entry(key.clone()).or_default();
        if !values.is_empty() && key != b"info_hash" {
            return Err(TrackerError::Invalid("duplicate query field"));
        }
        values.push(value);
    }
    Ok(result)
}
fn one<'a>(query: &'a Query, key: &[u8]) -> Result<&'a [u8], TrackerError> {
    let values = query
        .get(key)
        .ok_or(TrackerError::Invalid("missing announce field"))?;
    if values.len() != 1 {
        return Err(TrackerError::Invalid("duplicate announce field"));
    }
    Ok(&values[0])
}
fn number(bytes: &[u8]) -> Result<u64, TrackerError> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(TrackerError::Invalid("numeric announce field"));
    }
    std::str::from_utf8(bytes)
        .unwrap()
        .parse()
        .map_err(|_| TrackerError::Invalid("numeric overflow"))
}
fn authenticated(config: &TrackerConfig, query: &Query) -> bool {
    let Some(expected) = &config.passkey else {
        return true;
    };
    let Some(values) = query.get(b"passkey".as_slice()) else {
        return false;
    };
    let Some(provided) = values.first() else {
        return false;
    };
    if provided.len() != expected.len() {
        return false;
    }
    expected
        .iter()
        .zip(provided)
        .fold(0u8, |different, (a, b)| different | (a ^ b))
        == 0
}
fn v1_key(bytes: &[u8]) -> Result<TorrentKey, TrackerError> {
    Ok(TorrentKey::V1(bytes.try_into().map_err(|_|TrackerError::Unsupported("HTTP tracker wire requires a 20-byte v1 info_hash; v2 full identities are not truncated"))?))
}

pub fn handle_http(
    tracker: &mut Tracker,
    request: &[u8],
    remote: SocketAddr,
    now: Duration,
) -> Vec<u8> {
    let response = (|| -> Result<Vec<u8>, TrackerError> {
        if request.len() > 16 * 1024 {
            return Err(TrackerError::ResourceLimit("HTTP header size"));
        }
        let line = request
            .split(|b| *b == b'\n')
            .next()
            .ok_or(TrackerError::Invalid("HTTP request"))?;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let fields: Vec<_> = line.split(|b| *b == b' ').collect();
        if fields.len() != 3
            || fields[0] != b"GET"
            || ![b"HTTP/1.0".as_slice(), b"HTTP/1.1".as_slice()].contains(&fields[2])
        {
            return Err(TrackerError::Invalid("HTTP request line"));
        }
        let split = fields[1]
            .iter()
            .position(|b| *b == b'?')
            .ok_or(TrackerError::Invalid("tracker query"))?;
        let path = &fields[1][..split];
        let params = query(&fields[1][split + 1..])?;
        if !authenticated(&tracker.config, &params) {
            return Err(TrackerError::Unauthorized);
        }
        if path == b"/announce" {
            let torrent = v1_key(one(&params, b"info_hash")?)?;
            let peer_id = one(&params, b"peer_id")?
                .try_into()
                .map_err(|_| TrackerError::Invalid("peer_id length"))?;
            let port = u16::try_from(number(one(&params, b"port")?)?)
                .map_err(|_| TrackerError::Invalid("peer port"))?;
            let downloaded = number(one(&params, b"downloaded")?)?;
            let uploaded = number(one(&params, b"uploaded")?)?;
            let left = number(one(&params, b"left")?)?;
            let event = match params
                .get(b"event".as_slice())
                .and_then(|v| v.first())
                .map(Vec::as_slice)
            {
                None | Some(b"") => AnnounceEvent::None,
                Some(b"started") => AnnounceEvent::Started,
                Some(b"completed") => AnnounceEvent::Completed,
                Some(b"stopped") => AnnounceEvent::Stopped,
                _ => return Err(TrackerError::Invalid("announce event")),
            };
            let numwant = match params.get(b"numwant".as_slice()).and_then(|v| v.first()) {
                None => 50,
                Some(n) if n == b"-1" => 50,
                Some(n) => usize::try_from(number(n)?).unwrap_or(usize::MAX),
            };
            let compact = match params.get(b"compact".as_slice()).and_then(|v| v.first()) {
                None => false,
                Some(v) if v == b"1" => true,
                Some(v) if v == b"0" => false,
                _ => return Err(TrackerError::Invalid("compact flag")),
            };
            let reply = tracker.announce(
                Announce {
                    torrent,
                    peer_id,
                    endpoint: SocketAddr::new(remote.ip(), port),
                    downloaded,
                    uploaded,
                    left,
                    event,
                    numwant,
                },
                now,
            )?;
            Ok(encode_announce(&reply, compact))
        } else if path == b"/scrape" {
            let hashes = params
                .get(b"info_hash".as_slice())
                .ok_or(TrackerError::Invalid("scrape requires explicit hashes"))?;
            let keys = hashes
                .iter()
                .map(|h| v1_key(h))
                .collect::<Result<Vec<_>, _>>()?;
            let result = tracker.scrape(&keys, now)?;
            Ok(encode_scrape(&result))
        } else {
            Err(TrackerError::Invalid("tracker endpoint"))
        }
    })();
    let body = response.unwrap_or_else(|error| {
        let mut body = Vec::new();
        body.push(b'd');
        bstr(&mut body, b"failure reason");
        bstr(&mut body, error.to_string().as_bytes());
        body.push(b'e');
        body
    });
    let mut response=format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-bittorrent\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",body.len()).into_bytes();
    response.extend_from_slice(&body);
    response
}

fn bstr(output: &mut Vec<u8>, bytes: &[u8]) {
    output.extend_from_slice(bytes.len().to_string().as_bytes());
    output.push(b':');
    output.extend_from_slice(bytes);
}
fn bint(output: &mut Vec<u8>, n: u64) {
    output.push(b'i');
    output.extend_from_slice(n.to_string().as_bytes());
    output.push(b'e');
}
pub fn encode_announce(reply: &AnnounceReply, compact: bool) -> Vec<u8> {
    let mut output = vec![b'd'];
    bstr(&mut output, b"complete");
    bint(&mut output, reply.counts.complete);
    bstr(&mut output, b"incomplete");
    bint(&mut output, reply.counts.incomplete);
    bstr(&mut output, b"interval");
    bint(&mut output, reply.interval.as_secs().max(1));
    bstr(&mut output, b"peers");
    if compact {
        let mut ipv4 = Vec::new();
        let mut ipv6 = Vec::new();
        for peer in &reply.peers {
            match peer.ip() {
                IpAddr::V4(ip) => {
                    ipv4.extend_from_slice(&ip.octets());
                    ipv4.extend_from_slice(&peer.port().to_be_bytes());
                }
                IpAddr::V6(ip) => {
                    ipv6.extend_from_slice(&ip.octets());
                    ipv6.extend_from_slice(&peer.port().to_be_bytes());
                }
            }
        }
        bstr(&mut output, &ipv4);
        bstr(&mut output, b"peers6");
        bstr(&mut output, &ipv6);
    } else {
        output.push(b'l');
        for peer in &reply.peers {
            output.push(b'd');
            bstr(&mut output, b"ip");
            bstr(&mut output, peer.ip().to_string().as_bytes());
            bstr(&mut output, b"port");
            bint(&mut output, u64::from(peer.port()));
            output.push(b'e');
        }
        output.push(b'e');
    }
    output.push(b'e');
    output
}
pub fn encode_scrape(rows: &[(TorrentKey, Scrape)]) -> Vec<u8> {
    let mut sorted: Vec<_> = rows.iter().collect();
    sorted.sort_by_key(|(key, _)| *key);
    sorted.dedup_by_key(|(key, _)| *key);
    let mut output = vec![b'd'];
    bstr(&mut output, b"files");
    output.push(b'd');
    for (key, counts) in sorted {
        match key {
            TorrentKey::V1(hash) => bstr(&mut output, hash),
            TorrentKey::V2(hash) => bstr(&mut output, hash),
        };
        output.push(b'd');
        bstr(&mut output, b"complete");
        bint(&mut output, counts.complete);
        bstr(&mut output, b"downloaded");
        bint(&mut output, counts.downloaded);
        bstr(&mut output, b"incomplete");
        bint(&mut output, counts.incomplete);
        output.push(b'e');
    }
    output.extend_from_slice(b"ee");
    output
}

pub struct TrackerServer {
    local_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<io::Result<()>>>,
}
impl TrackerServer {
    /// Explicit invocation only. Defaults bind to loopback; an exposed address
    /// requires the allow_non_loopback flag selected by the user.
    pub fn start(config: TrackerConfig) -> io::Result<Self> {
        if !config.bind.ip().is_loopback() && !config.allow_non_loopback {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "tracker non-loopback binding requires explicit configuration",
            ));
        }
        let tracker = Tracker::new(config.clone())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let listener = TcpListener::bind(config.bind)?;
        listener.set_nonblocking(true)?;
        let local_addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::clone(&stop);
        let tracker = Arc::new(Mutex::new(tracker));
        let worker = thread::Builder::new()
            .name("burstpeer-tracker".into())
            .spawn(move || {
                let start = Instant::now();
                let mut last_expire = Instant::now();
                while !shutdown.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, remote)) => {
                            let _ = serve(&mut stream, remote, &tracker, start.elapsed());
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25))
                        }
                        Err(error) => return Err(error),
                    }
                    if last_expire.elapsed() >= Duration::from_secs(30) {
                        tracker
                            .lock()
                            .map_err(|_| io::Error::other("tracker state poisoned"))?
                            .expire(start.elapsed());
                        last_expire = Instant::now();
                    }
                }
                Ok(())
            })?;
        Ok(Self {
            local_addr,
            stop,
            worker: Some(worker),
        })
    }
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
    pub fn shutdown(&mut self, timeout: Duration) -> io::Result<()> {
        self.stop.store(true, Ordering::Release);
        let start = Instant::now();
        while self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            if start.elapsed() >= timeout {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "tracker worker shutdown timed out",
                ));
            }
            thread::sleep(Duration::from_millis(5));
        }
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| io::Error::other("tracker worker panicked"))??;
        }
        Ok(())
    }
}
impl Drop for TrackerServer {
    fn drop(&mut self) {
        let _ = self.shutdown(Duration::from_secs(4));
    }
}
fn serve(
    stream: &mut TcpStream,
    remote: SocketAddr,
    tracker: &Mutex<Tracker>,
    now: Duration,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(2) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "tracker header deadline",
            ));
        }
        let n = stream.read(&mut buffer)?;
        if n == 0 {
            return Ok(());
        }
        request.extend_from_slice(&buffer[..n]);
        if request.len() > 16 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "tracker headers too large",
            ));
        }
        if request.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let response = handle_http(
        &mut *tracker
            .lock()
            .map_err(|_| io::Error::other("tracker state poisoned"))?,
        &request,
        remote,
        now,
    );
    stream.write_all(&response)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn announce(id: u8, left: u64, event: AnnounceEvent) -> Announce {
        Announce {
            torrent: TorrentKey::V1([1; 20]),
            peer_id: [id; 20],
            endpoint: format!("127.0.0.1:{}", 6000 + id as u16).parse().unwrap(),
            downloaded: 0,
            uploaded: 0,
            left,
            event,
            numwant: 10,
        }
    }
    #[test]
    fn tracker_counts_completions_once_expires_peers_and_enforces_capacity() {
        let config = TrackerConfig {
            max_total_peers: 2,
            ..Default::default()
        };
        let ttl = config.peer_ttl;
        let mut tracker = Tracker::new(config).unwrap();
        tracker
            .announce(announce(1, 100, AnnounceEvent::Started), Duration::ZERO)
            .unwrap();
        let reply = tracker
            .announce(announce(2, 0, AnnounceEvent::Completed), Duration::ZERO)
            .unwrap();
        assert_eq!(
            reply.counts,
            Scrape {
                complete: 1,
                incomplete: 1,
                downloaded: 1
            }
        );
        let reply = tracker
            .announce(
                announce(2, 0, AnnounceEvent::Completed),
                Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(reply.counts.downloaded, 1);
        assert_eq!(reply.peers.len(), 1);
        assert!(
            tracker
                .announce(
                    announce(3, 10, AnnounceEvent::Started),
                    Duration::from_secs(1)
                )
                .is_err()
        );
        tracker.expire(ttl + Duration::from_secs(2));
        assert_eq!(tracker.peer_count(), 0);
    }
    #[test]
    fn private_tracker_requires_both_passkey_and_allowed_full_identity() {
        let config = TrackerConfig {
            private_only: true,
            passkey: Some(b"not-a-real-credential".to_vec()),
            allowed_torrents: BTreeSet::from([TorrentKey::V1([2; 20])]),
            ..Default::default()
        };
        let mut tracker = Tracker::new(config).unwrap();
        assert_eq!(
            tracker
                .announce(announce(1, 10, AnnounceEvent::Started), Duration::ZERO)
                .unwrap_err(),
            TrackerError::Unauthorized
        );
        let response = handle_http(
            &mut tracker,
            b"GET /announce?info_hash=bad HTTP/1.1\r\n\r\n",
            "127.0.0.1:5000".parse().unwrap(),
            Duration::ZERO,
        );
        let response = String::from_utf8_lossy(&response);
        assert!(response.contains("failure reason"));
        assert!(!response.contains("not-a-real-credential"));
        assert!(!format!("{:?}", tracker.config()).contains("not-a-real-credential"));
    }
}
