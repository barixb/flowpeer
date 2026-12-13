//! Durable V1 run intent and actual rate-control application.
use super::*;

pub(super) fn is_rate_setting(key: &str) -> bool {
    matches!(
        key,
        "transfer.download_mode"
            | "transfer.download_bps"
            | "transfer.upload_mode"
            | "transfer.upload_bps"
    )
}
fn requested_rate(settings: &Settings, direction: &str) -> Result<RateLimit> {
    match settings.get(&format!("transfer.{direction}_mode")) {
        Some("blocked") => Ok(RateLimit::Blocked),
        Some("limited") => {
            let rate = settings
                .get(&format!("transfer.{direction}_bps"))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            // librqbit's first V1 integration has a one-second burst per
            // direction. The advanced independent burst is not applied.
            RateLimit::limited(rate, rate)
        }
        _ => Ok(RateLimit::Unlimited),
    }
}
impl Application {
    pub fn is_live(&self) -> bool {
        matches!(self.metadata_engine, Backend::Live(_))
    }
    pub fn listen_addr(&self) -> Option<std::net::SocketAddr> {
        match &self.metadata_engine {
            Backend::Live(e) => e.listen_addr(),
            _ => None,
        }
    }
    pub fn file_selection(&self, id: TorrentId) -> Result<Vec<bool>> {
        match &self.metadata_engine {
            Backend::Live(engine) => engine.file_selection(id),
            Backend::Offline(engine) => Ok(engine
                .metadata(id)?
                .files
                .iter()
                .map(|f| !f.padding)
                .collect()),
        }
    }
    pub fn file_progress(&self, id: TorrentId) -> Result<Vec<Option<u64>>> {
        match &self.metadata_engine {
            Backend::Live(engine) => engine.file_progress(id),
            Backend::Offline(engine) => Ok(vec![None; engine.metadata(id)?.files.len()]),
        }
    }
    /// Only settings actually applied to the live V1 engine are reported effective.
    pub fn effective_setting(&self, key: &str) -> Option<String> {
        if self.is_live()
            && matches!(
                key,
                "transfer.download_mode"
                    | "transfer.download_bps"
                    | "transfer.upload_mode"
                    | "transfer.upload_bps"
            )
        {
            self.settings.get(key).map(str::to_owned)
        } else {
            None
        }
    }
    pub(super) fn apply_transfer_settings(&self, settings: &Settings) -> Result<()> {
        self.execute_and_wait(
            CommandEnvelope::new(
                next_request_id(),
                Command::SetRateLimits {
                    scope: Scope::Session,
                    download: requested_rate(settings, "download")?,
                    upload: requested_rate(settings, "upload")?,
                },
            )?,
            Duration::from_secs(10),
        )?;
        Ok(())
    }
    pub(super) fn save_transfer_record(&mut self, key: &str, value: &[u8]) -> Result<()> {
        let mut tx = self.store.begin();
        tx.put(key, value).map_err(storage_error)?;
        self.store.commit(tx).map_err(storage_error)?;
        Ok(())
    }
    pub(super) fn persist_transfer_command(&mut self, command: &Command) -> Result<()> {
        match command {
            Command::SetFileSelection { torrent_id, .. } => {
                let selection = self.file_selection(*torrent_id)?;
                let bytes: Vec<u8> = selection
                    .iter()
                    .map(|selected| if *selected { b'1' } else { b'0' })
                    .collect();
                // Persist resolved magnet metadata in the same commit, so the file
                // indices remain meaningful when restoring before discovery starts.
                let metadata = self.metadata_engine.metadata(*torrent_id)?;
                let destination = self
                    .snapshot()?
                    .torrents
                    .into_iter()
                    .find(|t| t.id == *torrent_id)
                    .ok_or_else(|| failure(ErrorCode::NotFound, "Torrent not found"))?
                    .download_dir;
                let catalog =
                    encode_catalog(&TorrentSource::Bytes(metadata.raw.clone()), &destination)?;
                let mut tx = self.store.begin();
                tx.put(format!("selection/{torrent_id}"), bytes)
                    .map_err(storage_error)?;
                tx.put(format!("torrent/{torrent_id}"), catalog)
                    .map_err(storage_error)?;
                self.store.commit(tx).map_err(storage_error)?;
            }
            Command::Start { torrent_id } => {
                if let Err(error) =
                    self.save_transfer_record(&format!("intent/{torrent_id}"), b"running")
                {
                    let _ = self.execute_and_wait(
                        CommandEnvelope::new(
                            next_request_id(),
                            Command::Stop {
                                torrent_id: *torrent_id,
                            },
                        )?,
                        Duration::from_secs(10),
                    );
                    return Err(error);
                }
            }
            Command::SetRateLimits {
                scope: Scope::Torrent(id),
                download,
                upload,
            } => {
                self.save_transfer_record(
                    &format!("limits/{id}"),
                    format!("{} {}", encode_rate(*download), encode_rate(*upload)).as_bytes(),
                )?;
            }
            Command::AddPeer {
                torrent_id,
                endpoint: PeerEndpoint::Ip(endpoint),
            } => {
                let key = format!("peers/{torrent_id}");
                let mut peers = decode_peers(self.store.get(&key).unwrap_or_default())?;
                if !peers.contains(endpoint) {
                    if peers.len() >= 256 {
                        return Err(failure(
                            ErrorCode::ResourceLimit,
                            "At most 256 saved manual peers per torrent",
                        ));
                    }
                    peers.push(*endpoint);
                }
                self.save_transfer_record(
                    &key,
                    peers
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("\n")
                        .as_bytes(),
                )?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn restore_transfer_state(&mut self, resume_saved: bool) -> Result<()> {
        let ids = self
            .snapshot()?
            .torrents
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>();
        for id in ids {
            if let Some(raw) = self.store.get(&format!("selection/{id}")) {
                let metadata = self.metadata_engine.metadata(id)?;
                if raw.len() != metadata.files.len()
                    || raw.iter().any(|b| !matches!(b, b'0' | b'1'))
                {
                    return Err(failure(
                        ErrorCode::CorruptStorage,
                        "Saved file selection schema",
                    ));
                }
                let revision = self
                    .snapshot()?
                    .torrents
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.metadata_revision)
                    .ok_or_else(|| {
                        failure(
                            ErrorCode::MetadataMissing,
                            "Saved selection requires resolved metadata",
                        )
                    })?;
                let files = raw
                    .iter()
                    .enumerate()
                    .map(|(index, byte)| FileSelection {
                        index: index as u32,
                        selected: *byte == b'1',
                        priority: if *byte == b'1' {
                            Priority::Normal
                        } else {
                            Priority::Skip
                        },
                    })
                    .collect();
                self.execute_and_wait(
                    CommandEnvelope::new(
                        next_request_id(),
                        Command::SetFileSelection {
                            torrent_id: id,
                            metadata_revision: revision,
                            files,
                        },
                    )?,
                    Duration::from_secs(10),
                )?;
            }
            if let Some(raw) = self.store.get(&format!("limits/{id}")) {
                let text = std::str::from_utf8(raw)
                    .map_err(|_| failure(ErrorCode::CorruptStorage, "Saved limits encoding"))?;
                let parts = text.split_whitespace().collect::<Vec<_>>();
                if parts.len() != 2 {
                    return Err(failure(ErrorCode::CorruptStorage, "Saved limits schema"));
                }
                self.execute_and_wait(
                    CommandEnvelope::new(
                        next_request_id(),
                        Command::SetRateLimits {
                            scope: Scope::Torrent(id),
                            download: decode_rate(parts[0])?,
                            upload: decode_rate(parts[1])?,
                        },
                    )?,
                    Duration::from_secs(10),
                )?;
            }
            let peers = decode_peers(self.store.get(&format!("peers/{id}")).unwrap_or_default())?;
            for endpoint in peers {
                self.execute_and_wait(
                    CommandEnvelope::new(
                        next_request_id(),
                        Command::AddPeer {
                            torrent_id: id,
                            endpoint: PeerEndpoint::Ip(endpoint),
                        },
                    )?,
                    Duration::from_secs(10),
                )?;
            }
            if resume_saved
                && self.store.get(&format!("intent/{id}")) == Some(b"running".as_slice())
            {
                if let Err(error) = self.execute_and_wait(
                    CommandEnvelope::new(next_request_id(), Command::Start { torrent_id: id })?,
                    Duration::from_secs(30),
                ) {
                    self.diagnostics.push(format!("Resume {id}: {error}"));
                }
            }
        }
        Ok(())
    }
}
fn encode_rate(rate: RateLimit) -> String {
    match rate {
        RateLimit::Unlimited => "unlimited".into(),
        RateLimit::Blocked => "blocked".into(),
        RateLimit::Limited {
            bytes_per_second,
            burst_bytes,
        } => format!("{}:{}", bytes_per_second, burst_bytes),
    }
}
fn decode_rate(text: &str) -> Result<RateLimit> {
    match text {
        "unlimited" => Ok(RateLimit::Unlimited),
        "blocked" => Ok(RateLimit::Blocked),
        _ => {
            let (rate, burst) = text
                .split_once(':')
                .ok_or_else(|| failure(ErrorCode::CorruptStorage, "Saved rate schema"))?;
            RateLimit::limited(
                rate.parse()
                    .map_err(|_| failure(ErrorCode::CorruptStorage, "Saved rate"))?,
                burst
                    .parse()
                    .map_err(|_| failure(ErrorCode::CorruptStorage, "Saved burst"))?,
            )
        }
    }
}
fn decode_peers(raw: &[u8]) -> Result<Vec<std::net::SocketAddr>> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| failure(ErrorCode::CorruptStorage, "Saved peer encoding"))?;
    if text.lines().count() > 256 {
        return Err(failure(ErrorCode::CorruptStorage, "Saved peer count"));
    }
    text.lines()
        .map(|s| {
            s.parse()
                .map_err(|_| failure(ErrorCode::CorruptStorage, "Saved peer endpoint"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn different_direction_rates_use_their_real_one_second_bursts() {
        let mut settings = Settings::default();
        settings
            .set("transfer.download_bps", "524288", None)
            .unwrap();
        settings
            .set("transfer.upload_bps", "1048576", None)
            .unwrap();
        settings
            .set("transfer.download_mode", "limited", None)
            .unwrap();
        settings
            .set("transfer.upload_mode", "limited", None)
            .unwrap();
        assert_eq!(
            requested_rate(&settings, "download").unwrap(),
            RateLimit::limited(524288, 524288).unwrap()
        );
        assert_eq!(
            requested_rate(&settings, "upload").unwrap(),
            RateLimit::limited(1048576, 1048576).unwrap()
        );
        assert!(!is_rate_setting("transfer.burst_bytes"));
    }
}
