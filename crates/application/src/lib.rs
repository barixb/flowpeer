//! Shared application services for desktop, CLI and the explicitly enabled API.
//! The V1 transfer engine and the explicitly offline catalogue share durable IDs.
//! Capabilities distinguish the first V1 milestone from the remaining final scope.
pub mod runtime;
pub mod settings;
mod transfer;
use burstpeer_contracts::*;
use burstpeer_engine::{EngineConfig, LiveEngine, LiveOptions, OfflineEngine};
use burstpeer_protocol_v2::{Limits, parse_metainfo};
use burstpeer_storage::Store;
pub use settings::{SettingKind, SettingSpec, Settings};
pub const PRODUCT_VERSION: &str = "0.1.0-preview.8.1";
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

fn failure(code: ErrorCode, message: impl Into<String>) -> AppError {
    AppError::new(code, message)
}
fn storage_error(value: burstpeer_storage::StorageError) -> AppError {
    use burstpeer_storage::StorageError;
    let code = match value {
        StorageError::Io(error) => return error.into(),
        StorageError::DiskFull { .. } => ErrorCode::DiskFull,
        StorageError::Conflict { .. } => ErrorCode::RevisionConflict,
        StorageError::InvalidInput(_) => ErrorCode::InvalidInput,
        StorageError::UnsafePath(_) => ErrorCode::AccessDenied,
        StorageError::ResourceLimit(_) => ErrorCode::ResourceLimit,
        StorageError::QuotaExceeded { .. } | StorageError::Locked => ErrorCode::InvalidState,
        StorageError::Integrity(_) | StorageError::UnsupportedSchema(_) => {
            ErrorCode::CorruptStorage
        }
    };
    failure(code, "Local application archive operation failed")
}
pub fn next_request_id() -> RequestId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    RequestId(
        epoch ^ ((std::process::id() as u128) << 64) ^ NEXT.fetch_add(1, Ordering::Relaxed) as u128,
    )
}
pub struct Application {
    pub engine: Arc<dyn EnginePort>,
    metadata_engine: Backend,
    pub runtime: runtime::Runtime,
    store: Store,
    pub settings: Settings,
    pub profile_dir: PathBuf,
    pub selected_profile: Option<String>,
    pub diagnostics: Vec<String>,
}
enum Backend {
    Offline(Arc<OfflineEngine>),
    Live(Arc<LiveEngine>),
}
impl Backend {
    fn port(&self) -> Arc<dyn EnginePort> {
        match self {
            Self::Offline(e) => e.clone(),
            Self::Live(e) => e.clone(),
        }
    }
    fn restore(&self, id: TorrentId, source: TorrentSource, dir: PathBuf) -> Result<()> {
        match self {
            Self::Offline(e) => e.restore_entry(id, source, dir),
            Self::Live(e) => e.restore_entry(id, source, dir),
        }
    }
    fn metadata(&self, id: TorrentId) -> Result<Arc<burstpeer_protocol_v2::Metainfo>> {
        match self {
            Self::Offline(e) => e.metadata(id),
            Self::Live(e) => e.metadata(id),
        }
    }
}
impl Application {
    pub fn open(profile_dir: impl AsRef<Path>) -> Result<Self> {
        Self::open_backend(profile_dir.as_ref(), None, false, true)
    }
    /// Explicit catalogue-only mode, used by offline tests and repair tools.
    pub fn open_offline(profile_dir: impl AsRef<Path>) -> Result<Self> {
        Self::open_backend(profile_dir.as_ref(), None, true, false)
    }
    /// Explicit network options permit isolated, reproducible headless tests.
    pub fn open_with_network(profile_dir: impl AsRef<Path>, options: LiveOptions) -> Result<Self> {
        Self::open_backend(profile_dir.as_ref(), Some(options), false, true)
    }
    /// Short-lived CLI inspection/configuration must not restart saved transfers.
    pub fn open_for_command(
        profile_dir: impl AsRef<Path>,
        options: Option<LiveOptions>,
        resume_saved: bool,
    ) -> Result<Self> {
        Self::open_backend(profile_dir.as_ref(), options, false, resume_saved)
    }
    fn open_backend(
        profile_dir: &Path,
        options: Option<LiveOptions>,
        offline: bool,
        resume_saved: bool,
    ) -> Result<Self> {
        let profile_dir = std::path::absolute(profile_dir)?;
        let store = Store::open(profile_dir.join("state")).map_err(storage_error)?;
        let settings = store
            .get("config/settings")
            .map(Settings::decode)
            .transpose()
            .map_err(|_| failure(ErrorCode::CorruptStorage, "Invalid saved configuration"))?
            .unwrap_or_default();
        let metadata_engine = if offline {
            Backend::Offline(Arc::new(OfflineEngine::new(EngineConfig::default())?))
        } else {
            if settings
                .get("network.interface")
                .is_some_and(|s| !s.is_empty())
                || settings.get("network.proxy").is_some_and(|s| !s.is_empty())
            {
                return Err(failure(
                    ErrorCode::UnsupportedCapability,
                    "Requested interface/proxy is not integrated; refusing an unprotected network fallback",
                ));
            }
            let mut options = match options {
                Some(options) => options,
                None => LiveOptions {
                    defer_payload_start: false,
                    listen_addr: Some(std::net::SocketAddr::new(
                        settings
                            .get("network.bind_address")
                            .unwrap_or("127.0.0.1")
                            .parse()
                            .map_err(|_| {
                                failure(ErrorCode::InvalidInput, "Invalid local bind address")
                            })?,
                        settings
                            .get("network.listen_port")
                            .unwrap_or("56024")
                            .parse()
                            .map_err(|_| {
                                failure(ErrorCode::InvalidInput, "Invalid listener port")
                            })?,
                    )),
                    enable_dht: settings.get("network.dht") == Some("true"),
                    enable_trackers: true,
                    enable_lsd: settings.get("network.lsd") == Some("true"),
                },
            };
            options.defer_payload_start |= !resume_saved;
            Backend::Live(Arc::new(LiveEngine::new_with_options(
                EngineConfig::default(),
                &profile_dir,
                options,
            )?))
        };
        let selected_profile = store
            .get("config/selected_profile")
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_owned);
        Self::restore_catalog(&store, &metadata_engine)?;
        let engine = metadata_engine.port();
        let runtime = runtime::Runtime::new(engine.clone(), &profile_dir, &settings)?;
        let mut app = Self {
            runtime,
            metadata_engine,
            engine,
            store,
            settings,
            profile_dir,
            selected_profile,
            diagnostics: vec![if offline {
                "Explicit offline catalogue: no payload transfer.".into()
            } else {
                "V1 development milestone. V2/hybrid transfer and advanced final-scope features remain pending. GUI window launch is not qualified by headless tests.".into()
            }],
        };
        if !offline {
            app.apply_transfer_settings(&app.settings)?;
            app.restore_transfer_state(resume_saved)?;
        }
        Ok(app)
    }
    pub fn snapshot(&self) -> Result<SessionSnapshot> {
        self.engine.snapshot()
    }
    pub fn set_setting(&mut self, key: &str, value: &str, expected: Option<u64>) -> Result<()> {
        self.set_settings(&[(key.into(), value.into())], expected)
    }
    pub fn set_settings(
        &mut self,
        values: &[(String, String)],
        expected: Option<u64>,
    ) -> Result<()> {
        if expected.is_some_and(|r| r != self.settings.revision) {
            return Err(failure(
                ErrorCode::RevisionConflict,
                "Configuration revision conflict",
            ));
        }
        let mut proposed = self.settings.clone();
        for (key, value) in values {
            proposed
                .set(key, value, None)
                .map_err(|e| failure(ErrorCode::InvalidInput, e))?;
        }
        let apply_rates =
            self.is_live() && values.iter().any(|(key, _)| transfer::is_rate_setting(key));
        if apply_rates {
            self.apply_transfer_settings(&proposed)?;
        }
        let mut tx = self.store.begin();
        tx.put("config/settings", proposed.encode())
            .map_err(storage_error)?;
        if let Err(error) = self.store.commit(tx) {
            if apply_rates {
                let _ = self.apply_transfer_settings(&self.settings);
            }
            return Err(storage_error(error));
        }
        self.settings = proposed;
        if values.iter().any(|(key, _)| key.starts_with("geo.")) {
            self.runtime.reload_geo(&self.settings)?;
        }
        Ok(())
    }
    pub fn save_profile(&mut self, name: &str) -> Result<()> {
        validate_profile_name(name)?;
        let mut tx = self.store.begin();
        tx.put(format!("profile/{name}"), self.settings.encode())
            .map_err(storage_error)?;
        self.store.commit(tx).map_err(storage_error)?;
        Ok(())
    }
    pub fn profiles(&self) -> Result<Vec<String>> {
        Ok(self
            .store
            .scan("profile/", None, 1000, None)
            .map_err(storage_error)?
            .records
            .into_iter()
            .map(|r| r.key[8..].into())
            .collect())
    }
    pub fn activate_profile(&mut self, name: &str) -> Result<()> {
        validate_profile_name(name)?;
        let bytes = self
            .store
            .get(&format!("profile/{name}"))
            .ok_or_else(|| failure(ErrorCode::NotFound, "Profile does not exist"))?;
        let mut settings = Settings::decode(bytes)
            .map_err(|_| failure(ErrorCode::CorruptStorage, "Profile configuration invalid"))?;
        settings.revision =
            self.settings.revision.checked_add(1).ok_or_else(|| {
                failure(ErrorCode::ResourceLimit, "Configuration revision exhausted")
            })?;
        let mut tx = self.store.begin();
        tx.put("config/settings", settings.encode())
            .map_err(storage_error)?;
        tx.put("config/selected_profile", name.as_bytes())
            .map_err(storage_error)?;
        if self.is_live() {
            self.apply_transfer_settings(&settings)?;
        }
        if let Err(error) = self.store.commit(tx) {
            if self.is_live() {
                let _ = self.apply_transfer_settings(&self.settings);
            }
            return Err(storage_error(error));
        }
        self.settings = settings;
        self.runtime.reload_geo(&self.settings)?;
        self.selected_profile = Some(name.into());
        Ok(())
    }
    pub fn add_file(
        &mut self,
        path: &Path,
        download_dir: Option<PathBuf>,
    ) -> Result<OperationSnapshot> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(Limits::default().max_bytes as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > Limits::default().max_bytes {
            return Err(failure(
                ErrorCode::ResourceLimit,
                "Torrent metadata exceeds byte limit",
            ));
        }
        self.add_source(TorrentSource::Bytes(bytes), download_dir)
    }
    pub fn preview_magnet(&self, uri: &str) -> Result<(Vec<u8>, Vec<std::net::SocketAddr>)> {
        burstpeer_protocol_v2::parse_magnet(uri)
            .map_err(|_| failure(ErrorCode::InvalidInput, "Magnet non valido"))?;
        match &self.metadata_engine {
            Backend::Live(engine) => engine.preview_magnet(uri),
            _ => Err(failure(ErrorCode::UnsupportedCapability, "Magnet offline")),
        }
    }
    pub fn add_reviewed_bytes(
        &mut self,
        bytes: Vec<u8>,
        destination: PathBuf,
    ) -> Result<OperationSnapshot> {
        self.add_source(TorrentSource::Bytes(bytes), Some(destination))
    }
    pub fn torrent_labels(&self, id: TorrentId) -> (String, Vec<String>, bool) {
        let key = format!("labels/{id}");
        let raw = self
            .store
            .get(&key)
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("");
        let mut lines = raw.lines();
        let remove = lines.next() == Some("remove");
        let category = lines.next().unwrap_or("").to_owned();
        (category, lines.map(str::to_owned).collect(), remove)
    }
    pub fn set_torrent_labels(
        &mut self,
        id: TorrentId,
        category: &str,
        tags: &[String],
        remove: bool,
    ) -> Result<()> {
        if !self.snapshot()?.torrents.iter().any(|t| t.id == id) {
            return Err(failure(ErrorCode::NotFound, "Torrent assente"));
        }
        if category.len() > 256
            || tags.len() > 64
            || category.contains(['\n', '\r'])
            || tags
                .iter()
                .any(|v| v.len() > 256 || v.contains(['\n', '\r']))
        {
            return Err(failure(
                ErrorCode::InvalidInput,
                "Categoria o tag non validi",
            ));
        }
        self.save_transfer_record(
            &format!("labels/{id}"),
            format!(
                "{}\n{}\n{}",
                if remove { "remove" } else { "keep" },
                category.trim(),
                tags.join("\n")
            )
            .as_bytes(),
        )
    }
    pub fn add_magnet(
        &mut self,
        magnet: &str,
        download_dir: Option<PathBuf>,
    ) -> Result<OperationSnapshot> {
        // The metadata-fetch capability remains blocked; recording a magnet is not a successful fetch.
        burstpeer_protocol_v2::parse_magnet(magnet)
            .map_err(|_| failure(ErrorCode::InvalidInput, "Invalid magnet URI"))?;
        self.add_source(TorrentSource::Magnet(magnet.into()), download_dir)
    }
    fn add_source(
        &mut self,
        source: TorrentSource,
        download_dir: Option<PathBuf>,
    ) -> Result<OperationSnapshot> {
        let hashes = match &source {
            TorrentSource::Bytes(bytes) => {
                let m = parse_metainfo(bytes, Limits::default())
                    .map_err(|e| failure(ErrorCode::InvalidInput, e.to_string()))?;
                hashes(m.info_hash_v1, m.info_hash_v2)?
            }
            TorrentSource::Magnet(uri) => {
                let m = burstpeer_protocol_v2::parse_magnet(uri)
                    .map_err(|e| failure(ErrorCode::InvalidInput, e.to_string()))?;
                hashes(m.info_hash_v1, m.info_hash_v2)?
            }
            _ => {
                return Err(failure(
                    ErrorCode::InvalidInput,
                    "Unsupported persistent source",
                ));
            }
        };
        let snapshot = self.engine.snapshot()?;
        let existing = snapshot
            .torrents
            .iter()
            .find(|t| t.hashes.is_some_and(|h| h.shares_alias(hashes)));
        let mut id_bytes = [0; 16];
        if let Some(h) = hashes.v1() {
            id_bytes.copy_from_slice(&h.0[..16]);
        } else if let Some(h) = hashes.v2() {
            id_bytes.copy_from_slice(&h.0[..16]);
        }
        let expected_id = existing
            .map(|t| t.id)
            .unwrap_or(TorrentId(u128::from_be_bytes(id_bytes)));
        let key = format!("torrent/{expected_id}");
        let previous = self.store.get(&key).map(decode_catalog).transpose()?;
        if let (Some((_, saved)), Some(chosen)) = (&previous, &download_dir) {
            if saved != chosen {
                return Err(failure(
                    ErrorCode::InvalidInput,
                    "Torrent already present in another destination; remove it from the list before importing into a different folder. Existing files are never moved automatically.",
                ));
            }
        }
        let destination = previous
            .as_ref()
            .map(|(_, p)| p.clone())
            .or(download_dir)
            .or_else(|| {
                self.settings
                    .get("storage.download_directory")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| self.profile_dir.join("downloads"));
        // A duplicate magnet must never discard already verified metadata bytes.
        let persistent_source = match (&source, &previous) {
            (TorrentSource::Magnet(_), Some((old @ TorrentSource::Bytes(_), _))) => old.clone(),
            _ => source.clone(),
        };
        let entry = encode_catalog(&persistent_source, &destination)?;
        // Preflight bounds BEFORE changing the engine; put may reject an oversized record.
        let mut tx = self.store.begin();
        tx.put(&key, entry).map_err(storage_error)?;
        let envelope = CommandEnvelope::new(
            next_request_id(),
            Command::AddTorrent {
                source: source.clone(),
                download_dir: destination.clone(),
                start: false,
            },
        )?;
        let result = self.execute_and_wait(envelope, Duration::from_secs(10))?;
        let torrent_id = result
            .torrent_id
            .ok_or_else(|| failure(ErrorCode::Internal, "Import produced no torrent identity"))?;
        if torrent_id != expected_id {
            return Err(failure(
                ErrorCode::Integrity,
                "Backend import identity differs from catalog identity",
            ));
        }
        if self.store.commit(tx).is_err() {
            // Catalog changes are metadata-only, so rollback never removes payload files.
            if existing.is_none() {
                let _ = self.execute(
                    Command::Remove {
                        torrent_id,
                        delete_data: false,
                    },
                    CommandOrigin::Internal,
                );
            }
            return Err(failure(
                ErrorCode::CorruptStorage,
                "Import could not be saved; previous durable catalog was preserved",
            ));
        }
        Ok(result)
    }
    pub fn execute(
        &mut self,
        command: Command,
        origin: CommandOrigin,
    ) -> Result<OperationSnapshot> {
        if let Command::Remove {
            torrent_id,
            delete_data: false,
        } = command
        {
            // Durable removal before backend removal prevents resurrection after a crash.
            let mut tx = self.store.begin();
            tx.remove(&format!("torrent/{torrent_id}"))
                .map_err(storage_error)?;
            for prefix in ["intent/", "limits/", "peers/", "selection/", "labels/"] {
                tx.remove(&format!("{prefix}{torrent_id}"))
                    .map_err(storage_error)?;
            }
            self.store.commit(tx).map_err(storage_error)?;
        }
        if let Command::Stop { torrent_id } = command {
            self.save_transfer_record(&format!("intent/{torrent_id}"), b"stopped")?;
        }
        let saved_command = command.clone();
        let mut envelope = CommandEnvelope::new(next_request_id(), command)?;
        envelope.origin = origin;
        let result = self.execute_and_wait(envelope, Duration::from_secs(30))?;
        if self.is_live() {
            self.persist_transfer_command(&saved_command)?;
        }
        Ok(result)
    }
    pub fn execute_and_wait(
        &self,
        envelope: CommandEnvelope,
        timeout: Duration,
    ) -> Result<OperationSnapshot> {
        let receipt = self.engine.submit(envelope)?;
        let operation_id = match receipt {
            CommandReceipt::Accepted { operation_id }
            | CommandReceipt::Completed { operation_id, .. } => operation_id,
        };
        let start = Instant::now();
        loop {
            let state = self.engine.operation(operation_id)?;
            match &state.state {
                OperationState::Succeeded => return Ok(state),
                OperationState::Failed(e) => return Err(e.clone()),
                OperationState::Cancelled => {
                    return Err(failure(ErrorCode::Cancelled, "Operation cancelled"));
                }
                _ => {}
            }
            if start.elapsed() >= timeout {
                return Err(failure(
                    ErrorCode::Timeout,
                    format!("Operation {operation_id} still pending; query status before retrying"),
                ));
            }
            // These events are already reflected in snapshots; consuming prevents a reliable event queue stall.
            let _ = self.engine.poll_events(64)?;
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn restore_catalog(store: &Store, engine: &Backend) -> Result<()> {
        let mut after = None;
        loop {
            let page = store
                .scan("torrent/", after.as_deref(), 1000, None)
                .map_err(storage_error)?;
            for record in page.records {
                let (source, download_dir) = decode_catalog(&record.value)?;
                let id_text = record
                    .key
                    .strip_prefix("torrent/")
                    .ok_or_else(|| failure(ErrorCode::CorruptStorage, "Catalog key invalid"))?;
                if id_text.len() != 32 {
                    return Err(failure(
                        ErrorCode::CorruptStorage,
                        "Catalog identifier invalid",
                    ));
                }
                let id = TorrentId(u128::from_str_radix(id_text, 16).map_err(|_| {
                    failure(ErrorCode::CorruptStorage, "Catalog identifier invalid")
                })?);
                engine.restore(id, source, download_dir)?;
            }
            after = page.next_after;
            if after.is_none() {
                break;
            }
        }
        Ok(())
    }
    pub fn metadata_for(
        &self,
        id: TorrentId,
    ) -> Result<Option<Arc<burstpeer_protocol_v2::Metainfo>>> {
        match self.metadata_engine.metadata(id) {
            Ok(metadata) => Ok(Some(metadata)),
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::MetadataMissing) => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
    pub fn backup(&self, destination: &Path) -> Result<()> {
        self.store.backup_to(destination).map_err(storage_error)
    }
    pub fn shutdown(&self) -> Result<()> {
        self.runtime.shutdown()?;
        self.engine.shutdown(Duration::from_secs(5))
    }
    pub fn information(&self) -> BTreeMap<&'static str, String> {
        BTreeMap::from([
            ("product", "flowpeer".into()),
            ("version", PRODUCT_VERSION.into()),
            (
                "release_status",
                if self.is_live() {
                    "V1 development milestone; final release qualification pending".into()
                } else {
                    "BLOCKED: explicit offline catalogue".into()
                },
            ),
            ("configuration_revision", self.settings.revision.to_string()),
            ("store_revision", self.store.revision().to_string()),
        ])
    }
}
fn validate_profile_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 80
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
    {
        return Err(failure(
            ErrorCode::InvalidInput,
            "Profile name must use letters, numbers, spaces, - or _",
        ));
    }
    Ok(())
}
fn hashes(v1: Option<[u8; 20]>, v2: Option<[u8; 32]>) -> Result<TorrentHashes> {
    match (v1, v2) {
        (Some(a), Some(b)) => Ok(TorrentHashes::Hybrid {
            v1: Hash20(a),
            v2: Hash32(b),
        }),
        (Some(a), None) => Ok(TorrentHashes::V1(Hash20(a))),
        (None, Some(b)) => Ok(TorrentHashes::V2(Hash32(b))),
        _ => Err(failure(ErrorCode::InvalidInput, "Torrent identity missing")),
    }
}
fn encode_catalog(source: &TorrentSource, destination: &Path) -> Result<Vec<u8>> {
    let path = destination
        .to_str()
        .ok_or_else(|| {
            failure(
                ErrorCode::InvalidInput,
                "Download path is not valid Unicode",
            )
        })?
        .as_bytes();
    let (tag, data) = match source {
        TorrentSource::Bytes(bytes) => (0u8, bytes.as_slice()),
        TorrentSource::Magnet(s) => (1, s.as_bytes()),
        _ => {
            return Err(failure(
                ErrorCode::InvalidInput,
                "Unsupported persistent source",
            ));
        }
    };
    let mut out = b"BPCAT01".to_vec();
    out.push(tag);
    out.extend_from_slice(&(path.len() as u32).to_le_bytes());
    out.extend_from_slice(path);
    out.extend_from_slice(data);
    Ok(out)
}
fn decode_catalog(bytes: &[u8]) -> Result<(TorrentSource, PathBuf)> {
    if bytes.len() < 12 || &bytes[..7] != b"BPCAT01" {
        return Err(failure(ErrorCode::CorruptStorage, "Catalog schema invalid"));
    }
    let len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let end = 12usize
        .checked_add(len)
        .filter(|n| *n <= bytes.len())
        .ok_or_else(|| failure(ErrorCode::CorruptStorage, "Catalog path length invalid"))?;
    let path = std::str::from_utf8(&bytes[12..end])
        .map_err(|_| failure(ErrorCode::CorruptStorage, "Catalog path encoding invalid"))?;
    let source = match bytes[7] {
        0 => TorrentSource::Bytes(bytes[end..].to_vec()),
        1 => TorrentSource::Magnet(
            std::str::from_utf8(&bytes[end..])
                .map_err(|_| failure(ErrorCode::CorruptStorage, "Catalog magnet invalid"))?
                .into(),
        ),
        _ => {
            return Err(failure(
                ErrorCode::CorruptStorage,
                "Catalog source unsupported",
            ));
        }
    };
    Ok((source, PathBuf::from(path)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_rejects_truncation_and_preserves_binary() {
        let raw = TorrentSource::Bytes(vec![0, 255, 1]);
        let encoded = encode_catalog(&raw, Path::new("downloads")).unwrap();
        assert_eq!(decode_catalog(&encoded).unwrap().0, raw);
        for len in 0..12 {
            assert!(decode_catalog(&encoded[..len]).is_err());
        }
    }
    #[test]
    fn profile_name_never_becomes_a_storage_path() {
        for name in ["../escape", "x/y", "x:y", "", "\0"] {
            assert!(validate_profile_name(name).is_err());
        }
        assert!(validate_profile_name("Casa 1").is_ok());
    }
}
