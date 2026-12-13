//! Background sampling independent of desktop refresh and bounded local GeoIP work.
use crate::Settings;
use burstpeer_contracts::*;
use burstpeer_geolocation::*;
use burstpeer_observability::*;
use burstpeer_storage::SafeRoot;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct State {
    hub: TelemetryHub,
    traces: TraceManager,
    locations: HashMap<ConnectionId, LocatedPeer>,
    geo_active: bool,
    last_error: Option<String>,
    geo_config: GeoConfiguration,
    geo_version: u64,
    detected_client_ip: Option<IpAddr>,
    client_status: String,
    profile_root: PathBuf,
    _trace_root: SafeRoot,
}

#[derive(Clone)]
struct GeoConfiguration {
    provider: Arc<dyn GeoProvider>,
    enabled: bool,
    client_ip: Option<IpAddr>,
    auto_ip: bool,
    queue_capacity: usize,
    status: String,
}

fn geo_configuration(settings: &Settings, profile_root: &Path) -> Result<GeoConfiguration> {
    let configured = settings.get("geo.dataset_path").unwrap_or("");
    let dataset = if configured.is_empty() {
        let bundled = std::env::current_exe().ok().and_then(|path| {
            path.parent()
                .map(|p| p.join("assets/geo/dbip-country-lite.csv"))
        });
        profile_root
            .parent()
            .map(|p| p.join("assets/geo/dbip-country-lite.csv"))
            .filter(|path| path.is_file())
            .or_else(|| bundled.filter(|path| path.is_file()))
    } else {
        Some(PathBuf::from(configured))
    };
    let (provider, status): (Arc<dyn GeoProvider>, String) = if let Some(dataset) = dataset {
        let loaded = (|| {
            let file = File::open(&dataset)?;
            if file.metadata()?.len() > 64 * 1024 * 1024 {
                return Err(AppError::new(
                    ErrorCode::ResourceLimit,
                    "GeoIP CSV exceeds 64 MiB",
                ));
            }
            let mut reader = BufReader::new(file);
            let revision = dataset
                .file_name()
                .and_then(|p| p.to_str())
                .unwrap_or("local-dataset")
                .to_owned();
            let provider: Arc<dyn GeoProvider> = if reader.fill_buf()?.starts_with(b"cidr,")
                || reader.fill_buf()?.starts_with(b"\xef\xbb\xbfcidr,")
            {
                Arc::new(CachingGeoProvider::new(
                    CsvGeoProvider::from_reader(reader, revision, 1_000_000)?,
                    number(settings, "geo.cache_entries", 10000) as usize,
                )?)
            } else {
                Arc::new(CachingGeoProvider::new(
                    DbIpCountryProvider::from_reader(reader, revision, 1_000_000)?,
                    number(settings, "geo.cache_entries", 10000) as usize,
                )?)
            };
            Ok::<_, AppError>(provider)
        })();
        match loaded {
            Ok(provider) => {
                let status = format!("Local GeoIP dataset loaded: {}; approximate positions only", provider.dataset_revision());
                (provider, status)
            },
            Err(_) => (Arc::new(MissingGeoProvider), "GeoIP dataset unavailable or invalid; choose a valid local dataset in Settings > Map".into()),
        }
    } else {
        (Arc::new(MissingGeoProvider), "GeoIP dataset missing; install DB-IP Country Lite CSV or choose a local dataset in Settings > Map".into())
    };
    let client_ip = settings
        .get("geo.client_public_ip")
        .filter(|p| !p.trim().is_empty())
        .map(|p| parse_public_ip(p.as_bytes()))
        .transpose()?;
    Ok(GeoConfiguration {
        provider,
        enabled: settings.get("geo.enabled") == Some("true"),
        client_ip,
        auto_ip: settings.get("geo.client_auto_ip") == Some("true"),
        queue_capacity: number(settings, "geo.queue_entries", 1024) as usize,
        status,
    })
}

fn parse_public_ip(bytes: &[u8]) -> Result<IpAddr> {
    if bytes.len() > 64 {
        return Err(error("Public-IP response exceeds limit"));
    }
    let address: IpAddr = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .ok_or_else(|| error("Public-IP service did not return an IP address"))?;
    if !is_public_address(address) {
        return Err(error("Public-IP service returned a non-public address"));
    }
    Ok(address)
}

/// Only this own-address discovery reaches an external service. No torrent,
/// peer endpoint, payload or GeoIP lookup is transmitted.
fn detect_public_ip() -> Result<IpAddr> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| error("Cannot initialize public-IP discovery"))?;
    let result = runtime.block_on(async {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none()).user_agent("flowpeer/0.2 own-address discovery")
            .build().map_err(|_| error("Cannot initialize HTTPS public-IP discovery"))?;
        let mut response = client.get("https://api.ipify.org").send().await
            .map_err(|_| error("Automatic public-IP discovery unavailable; enter a public IP or approximate coordinates in Settings > Map"))?
            .error_for_status().map_err(|_| error("Public-IP service returned an error"))?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| error("Public-IP response could not be read"))? {
            if bytes.len() + chunk.len() > 64 { return Err(error("Public-IP response exceeds limit")); }
            bytes.extend_from_slice(&chunk);
        }
        parse_public_ip(&bytes)
    });
    // Platform DNS may use a blocking OS resolver. Do not let runtime teardown
    // extend application shutdown indefinitely after the HTTP timeout.
    runtime.shutdown_timeout(Duration::from_millis(100));
    result
}
pub struct Runtime {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
fn error(message: &str) -> AppError {
    AppError::new(ErrorCode::Internal, message)
}
fn number(settings: &Settings, key: &str, default: u64) -> u64 {
    settings
        .get(key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}
impl Runtime {
    pub fn new(engine: Arc<dyn EnginePort>, root: &Path, settings: &Settings) -> Result<Self> {
        let trace_root = SafeRoot::create(root.join("traces"))
            .map_err(|_| error("Trace root could not be authorized"))?;
        let traces = TraceManager::new(TraceConfig {
            directory: trace_root.path().to_path_buf(),
            max_total_bytes: number(settings, "stats.trace_max_bytes", 64 * 1024 * 1024),
            max_active: 16,
            retention: Duration::from_secs(86400),
            max_metrics_per_snapshot: 4096,
        })?;
        let hub = TelemetryHub::new(TelemetryConfig::default())?;
        let geo_config = geo_configuration(settings, root)?;
        let mut geo = AsyncGeoWorker::new(geo_config.provider.clone(), geo_config.queue_capacity)?;
        let interval = Duration::from_millis(number(settings, "stats.aggregate_ms", 1000));
        let state = Arc::new(Mutex::new(State {
            hub,
            traces,
            locations: HashMap::new(),
            geo_active: false,
            last_error: None,
            geo_config,
            geo_version: 0,
            detected_client_ip: None,
            client_status: "Public-IP detection waits until the map is open".into(),
            profile_root: root.to_path_buf(),
            _trace_root: trace_root,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_state = state.clone();
        let thread_stop = stop.clone();
        let worker = thread::Builder::new()
            .name("burstpeer-observability".into())
            .spawn(move || {
                let mut pending = HashMap::<ConnectionId, Instant>::new();
                let mut geo_version = 0;
                let (detector_tx, detector_rx) = mpsc::channel();
                let mut detector: Option<JoinHandle<()>> = None;
                let mut last_detection: Option<Instant> = None;
                while !thread_stop.load(Ordering::Acquire) {
                    let now = Instant::now();
                    let cycle = (|| {
                        let (version, configuration) = {
                            let state = thread_state.lock().map_err(|_| error("Runtime state lock failed"))?;
                            (state.geo_version, state.geo_config.clone())
                        };
                        if version != geo_version {
                            geo = AsyncGeoWorker::new(configuration.provider.clone(), configuration.queue_capacity)?;
                            geo_version = version;
                            pending.clear();
                            last_detection = None;
                        }
                        if let Ok((version, detected)) = detector_rx.try_recv() {
                            if let Some(thread) = detector.take() { let _ = thread.join(); }
                            let mut state = thread_state.lock().map_err(|_| error("Runtime state lock failed"))?;
                            if version == state.geo_version {
                                match detected {
                                    Ok(ip) => {
                                        state.detected_client_ip = Some(ip);
                                        state.client_status = "Own public IP detected via HTTPS api.ipify.org; location is resolved locally".into();
                                    }
                                    Err(message) => state.client_status = message,
                                }
                            }
                        }
                        let mut snapshot = engine.snapshot()?;
                        snapshot
                            .metrics
                            .extend(system_resource_samples(snapshot.captured_at));
                        let replies = geo.drain(1024)?;
                        for reply in &replies {
                            pending.remove(&reply.request.connection_id);
                        }
                        let mut state = thread_state
                            .lock()
                            .map_err(|_| error("Runtime state lock failed"))?;
                        state.hub.capture(&snapshot, now)?;
                        state.traces.record_snapshot(&snapshot, now)?;
                        if geo_version == state.geo_version {
                            apply_geo_replies(&snapshot, &mut state.locations, replies);
                        }
                        let connected: std::collections::HashSet<_> =
                            snapshot.peers.iter().map(|p| p.connection_id).collect();
                        pending.retain(|id, start| {
                            now.saturating_duration_since(*start) < Duration::from_secs(5)
                                && connected.contains(id)
                        });
                        {
                            if state.geo_config.auto_ip && state.geo_config.client_ip.is_none() && detector.is_none()
                                && last_detection.is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(600)) {
                                let sender = detector_tx.clone();
                                let version = state.geo_version;
                                state.client_status = "Detecting own public IP via HTTPS api.ipify.org".into();
                                detector = Some(thread::Builder::new().name("burstpeer-own-ip".into()).spawn(move || {
                                    let _ = sender.send((version, detect_public_ip().map_err(|e| e.message)));
                                })?);
                                last_detection = Some(now);
                            }
                            for peer in &snapshot.peers {
                                if state.geo_config.enabled && state.geo_active && !state.locations.contains_key(&peer.connection_id)
                                    && !pending.contains_key(&peer.connection_id)
                                    && geo
                                        .try_request(GeoRequest::from_peer(&snapshot, peer))
                                        .is_ok()
                                {
                                    pending.insert(peer.connection_id, now);
                                }
                            }
                        }
                        Ok::<(), AppError>(())
                    })();
                    if let (Err(e), Ok(mut state)) = (cycle, thread_state.lock()) {
                        state.last_error = Some(e.code.as_str().into());
                    }
                    thread::park_timeout(interval);
                }
                if let Some(thread) = detector { let _ = thread.join(); }
                if let Ok(mut state) = thread_state.lock() {
                    let _ = state.traces.stop_all(Instant::now());
                }
                // geo owns only finite local providers; dropping it joins its bounded worker.
            })?;
        Ok(Self {
            state,
            stop,
            worker: Mutex::new(Some(worker)),
        })
    }
    pub fn aggregates(&self) -> Result<Vec<AggregateSample>> {
        Ok(self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .hub
            .aggregates()
            .iter()
            .cloned()
            .collect())
    }
    pub fn location(&self, id: ConnectionId) -> Result<Option<LocatedPeer>> {
        Ok(self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .locations
            .get(&id)
            .cloned())
    }
    /// Settings are saved by the application before this bounded local reload.
    /// No public-IP request is made until the map is opened.
    pub fn reload_geo(&self, settings: &Settings) -> Result<()> {
        let root = self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .profile_root
            .clone();
        let configuration = geo_configuration(settings, &root)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?;
        state.geo_config = configuration;
        state.geo_version = state.geo_version.saturating_add(1);
        state.locations.clear();
        state.detected_client_ip = None;
        state.client_status = "Public-IP detection waits until the map is open".into();
        drop(state);
        if let Some(worker) = self
            .worker
            .lock()
            .map_err(|_| error("Runtime worker lock failed"))?
            .as_ref()
        {
            worker.thread().unpark();
        }
        Ok(())
    }
    pub fn client_ip(&self) -> Result<Option<IpAddr>> {
        let state = self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?;
        Ok(state.geo_config.client_ip.or(state.detected_client_ip))
    }
    pub fn client_location(&self) -> Result<Presence<GeoLocation>> {
        let (provider, address, enabled) = {
            let state = self
                .state
                .lock()
                .map_err(|_| error("Runtime state lock failed"))?;
            (
                state.geo_config.provider.clone(),
                state.geo_config.client_ip.or(state.detected_client_ip),
                state.geo_config.enabled,
            )
        };
        if !enabled {
            return Ok(Presence::Absent(AbsenceReason::NotCollected));
        }
        let Some(address) = address else {
            return Ok(Presence::Absent(AbsenceReason::Pending));
        };
        provider.lookup(address)
    }
    pub fn geo_status(&self) -> Result<String> {
        let state = self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?;
        if !state.geo_config.enabled {
            return Ok("GeoIP map disabled in settings".into());
        }
        Ok(format!(
            "{} · {}",
            state.geo_config.status, state.client_status
        ))
    }
    pub fn diagnostics(&self) -> Result<Vec<String>> {
        Ok(self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .last_error
            .iter()
            .cloned()
            .collect())
    }
    pub fn set_geo_active(&self, active: bool) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .geo_active = active;
        Ok(())
    }
    pub fn open_detail(&self, scope: Scope) -> Result<DetailLeaseId> {
        self.state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .hub
            .open_detail(scope, Duration::from_secs(15), Instant::now())
    }
    pub fn renew_detail(&self, id: DetailLeaseId) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .hub
            .renew_detail(id, Duration::from_secs(15), Instant::now())
    }
    pub fn close_detail(&self, id: DetailLeaseId) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .hub
            .close_detail(id);
        Ok(())
    }
    pub fn start_trace(&self, request: TraceRequest) -> Result<TraceStatus> {
        self.state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?
            .traces
            .start(request, Instant::now())
    }
    pub fn stop_traces(&self, scope: Scope) -> Result<usize> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| error("Runtime state lock failed"))?;
        let statuses = state.traces.statuses();
        let mut count = 0;
        for trace in statuses {
            if trace.scope == scope && trace.state == TraceState::Recording {
                state.traces.stop(trace.id, Instant::now())?;
                count += 1;
            }
        }
        Ok(count)
    }
    pub fn shutdown(&self) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self
            .worker
            .lock()
            .map_err(|_| error("Runtime worker lock failed"))?
            .take()
        {
            worker.thread().unpark();
            worker
                .join()
                .map_err(|_| error("Runtime worker panicked"))?;
        }
        Ok(())
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ip_parser_accepts_only_bounded_public_addresses() {
        for value in ["8.8.8.8\n", "2001:4860:4860::8888"] {
            assert!(parse_public_ip(value.as_bytes()).is_ok());
        }
        for value in [
            "127.0.0.1",
            "192.168.1.1",
            "<html>bad</html>",
            "::1",
            "2001:db8::1",
        ] {
            assert!(parse_public_ip(value.as_bytes()).is_err());
        }
        assert!(parse_public_ip(&[b'1'; 65]).is_err());
    }

    #[test]
    fn local_geo_configuration_reloads_without_any_external_lookup() {
        let root = std::env::temp_dir().join(format!(
            "burstpeer-geo-reload-{}-{}",
            std::process::id(),
            UtcMillis::now().unwrap().0
        ));
        std::fs::create_dir_all(&root).unwrap();
        let dataset = root.join("country-fixture.csv");
        std::fs::write(&dataset, "8.8.8.0,8.8.8.255,US\n").unwrap();
        let mut settings = Settings::default();
        settings.set("geo.client_auto_ip", "false", None).unwrap();
        settings
            .set("geo.client_public_ip", "8.8.8.8", None)
            .unwrap();
        settings
            .set("geo.dataset_path", dataset.to_str().unwrap(), None)
            .unwrap();
        let engine: Arc<dyn EnginePort> =
            Arc::new(burstpeer_engine::OfflineEngine::new(Default::default()).unwrap());
        let runtime = Runtime::new(engine.clone(), &root, &settings).unwrap();
        let Presence::Present(first) = runtime.client_location().unwrap() else {
            panic!("expected local fixture")
        };
        assert_eq!(first.country_code, Presence::Present("US".into()));
        std::fs::write(&dataset, "8.8.8.0,8.8.8.255,DE\n").unwrap();
        runtime.reload_geo(&settings).unwrap();
        let Presence::Present(second) = runtime.client_location().unwrap() else {
            panic!("expected reloaded local fixture")
        };
        assert_eq!(second.country_code, Presence::Present("DE".into()));
        assert!(
            runtime
                .geo_status()
                .unwrap()
                .contains("country-fixture.csv")
        );
        runtime.shutdown().unwrap();
        engine.shutdown(Duration::from_secs(2)).unwrap();
    }
}
