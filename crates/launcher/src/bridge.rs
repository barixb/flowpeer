use burstpeer_application::{Application, settings};
use burstpeer_contracts::*;
use burstpeer_desktop::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct Backend {
    app: Application,
    selected: Option<TorrentId>,
    subscriptions: BTreeSet<String>,
    leases: BTreeMap<String, burstpeer_observability::DetailLeaseId>,
    preview: Option<(String, burstpeer_protocol_v2::Metainfo)>,
    preview_peers: Vec<std::net::SocketAddr>,
}
impl Backend {
    pub fn new(app: Application) -> Self {
        Self {
            app,
            selected: None,
            subscriptions: BTreeSet::new(),
            leases: BTreeMap::new(),
            preview: None,
            preview_peers: Vec::new(),
        }
    }
}
fn field(
    name: &str,
    value: Option<String>,
    unit: &str,
    quality: &str,
    source: &str,
    absence: Option<String>,
) -> DetailField {
    DetailField {
        name: name.into(),
        value,
        unit: unit.into(),
        quality: quality.into(),
        source: source.into(),
        absence_reason: absence,
    }
}
fn present_rate(value: &Presence<u64>) -> Option<u64> {
    value.value().copied()
}
fn capability_active(session: &SessionSnapshot, name: &str) -> bool {
    session.capabilities.iter().any(|c| {
        c.name == name
            && matches!(
                c.state,
                CapabilityState::Available | CapabilityState::Experimental
            )
    })
}
fn rate_field(name: &str, value: &Presence<u64>) -> DetailField {
    field(
        name,
        value.value().map(u64::to_string),
        "byte/s",
        if value.value().is_some() {
            "measured"
        } else {
            "unknown"
        },
        "transfer backend",
        match value {
            Presence::Absent(reason) => Some(format!("{reason:?}")),
            Presence::Present(_) => None,
        },
    )
}
impl DesktopBackend for Backend {
    fn snapshot(&mut self) -> std::result::Result<DesktopSnapshot, String> {
        let mut session = self.app.snapshot().map_err(|e| e.to_string())?;
        let completed: Vec<_> = session
            .torrents
            .iter()
            .filter(|t| {
                t.selected_bytes > 0 && t.selected_complete() && self.app.torrent_labels(t.id).2
            })
            .map(|t| t.id)
            .collect();
        let removed = !completed.is_empty();
        for torrent_id in completed {
            self.app
                .execute(
                    Command::Remove {
                        torrent_id,
                        delete_data: false,
                    },
                    CommandOrigin::Desktop,
                )
                .map_err(|e| e.to_string())?;
        }
        if removed {
            session = self.app.snapshot().map_err(|e| e.to_string())?;
        }
        let transfers = capability_active(&session, "torrent.download");
        for lease in self.leases.values() {
            let _ = self.app.runtime.renew_detail(*lease);
        }
        let mut torrents = Vec::with_capacity(session.torrents.len());
        for torrent in &session.torrents {
            let mut fields = vec![
                field(
                    "Torrent ID",
                    Some(torrent.id.to_string()),
                    "",
                    "exact",
                    "application",
                    None,
                ),
                rate_field("Payload download rate", &torrent.download_rate),
                rate_field("Payload upload rate", &torrent.upload_rate),
                field(
                    "Payload verified",
                    transfers.then(|| torrent.verified_bytes.to_string()),
                    "byte",
                    "exact",
                    "transfer backend: verified piece bytes",
                    (!transfers).then(|| "Payload verification unavailable".into()),
                ),
                field(
                    "Download directory",
                    Some(torrent.download_dir.display().to_string()),
                    "",
                    "exact",
                    "application",
                    None,
                ),
                field(
                    "Payload received this session",
                    transfers.then(|| torrent.downloaded_bytes.to_string()),
                    "byte",
                    "measured",
                    "transfer backend",
                    (!transfers).then(|| "Payload counter unavailable".into()),
                ),
                field(
                    "Payload uploaded this session",
                    transfers.then(|| torrent.uploaded_bytes.to_string()),
                    "byte",
                    "measured",
                    "transfer backend",
                    (!transfers).then(|| "Payload counter unavailable".into()),
                ),
            ];
            if let Some(hashes) = torrent.hashes {
                if let Some(hash) = hashes.v1() {
                    fields.push(field(
                        "v1 info hash",
                        Some(hash.to_string()),
                        "",
                        "exact",
                        "metadata bytes",
                        None,
                    ));
                }
                if let Some(hash) = hashes.v2() {
                    fields.push(field(
                        "v2 info hash",
                        Some(hash.to_string()),
                        "",
                        "exact",
                        "metadata bytes",
                        None,
                    ));
                }
            }
            let (category, tags, remove_on_complete) = self.app.torrent_labels(torrent.id);
            let mut row = TorrentRow {
                category,
                tags,
                remove_on_complete,
                peers: Some(torrent.connected_peers as u64),
                eta_secs: torrent.download_rate.value().filter(|v| **v > 0).map(|v| {
                    torrent
                        .selected_bytes
                        .saturating_sub(torrent.selected_verified_bytes)
                        .div_ceil(*v)
                }),
                id: torrent.id.0,
                name: torrent.name.clone(),
                state: format!("{:?} / {:?}", torrent.lifecycle, torrent.activity),
                total_bytes: torrent.total_bytes,
                verified_bytes: torrent.verified_bytes,
                selected_bytes: torrent.selected_bytes,
                selected_verified_bytes: torrent.selected_verified_bytes,
                download_bps: present_rate(&torrent.download_rate),
                upload_bps: present_rate(&torrent.upload_rate),
                ratio: (transfers && torrent.downloaded_bytes > 0)
                    .then(|| torrent.uploaded_bytes as f64 / torrent.downloaded_bytes as f64),
                error: torrent.error.as_ref().map(ToString::to_string),
                fields,
                ..Default::default()
            };
            // Metadata inspection is on-demand for a selected torrent, never for the table as a whole.
            if (self.selected == Some(torrent.id) || self.subscriptions.contains("map"))
                && !self.subscriptions.is_empty()
            {
                if let Some(metadata) = self
                    .app
                    .metadata_for(torrent.id)
                    .map_err(|e| e.to_string())?
                {
                    let selection = self
                        .app
                        .file_selection(torrent.id)
                        .map_err(|e| e.to_string())?;
                    let progress = self
                        .app
                        .file_progress(torrent.id)
                        .map_err(|e| e.to_string())?;
                    row.files = metadata
                        .files
                        .iter()
                        .enumerate()
                        .take(2000)
                        .map(|(i, f)| FileRow {
                            id: i as u64,
                            path: f.path.join("/"),
                            size_bytes: f.length,
                            verified_bytes: progress.get(i).copied().flatten(),
                            selected: selection.get(i).copied().unwrap_or(false),
                            priority: 0,
                        })
                        .collect();
                    row.fields.extend([
                        field(
                            "Private",
                            Some(if metadata.private { "Yes" } else { "No" }.into()),
                            "",
                            "exact",
                            "metadata",
                            None,
                        ),
                        field(
                            "Pieces",
                            Some(format!(
                                "{} × {}",
                                metadata.logical_length.div_ceil(metadata.piece_length),
                                format_bytes(metadata.piece_length)
                            )),
                            "",
                            "exact",
                            "metadata",
                            None,
                        ),
                    ]);
                    if let Ok(root) =
                        burstpeer_protocol_v2::bencode::parse(&metadata.raw, Default::default())
                    {
                        for (key, label) in [
                            (b"created by".as_slice(), "Created by"),
                            (b"comment".as_slice(), "Comment"),
                        ] {
                            if let Some(value) = root
                                .get(key)
                                .and_then(|v| v.bytes())
                                .and_then(|v| std::str::from_utf8(v).ok())
                            {
                                row.fields.push(field(
                                    label,
                                    Some(value.chars().take(4096).collect()),
                                    "",
                                    "reported",
                                    "metadata",
                                    None,
                                ));
                            }
                        }
                        if let Some(value) = root
                            .get(b"creation date")
                            .and_then(|v| v.integer())
                            .and_then(metadata_date)
                        {
                            row.fields.push(field(
                                "Created on",
                                Some(value),
                                "",
                                "reported",
                                "metadata",
                                None,
                            ));
                        }
                    }
                    let count = metadata.logical_length.div_ceil(metadata.piece_length);
                    row.pieces = (0..count.min(2000))
                        .map(|i| PieceRow {
                            index: i as u32,
                            size_bytes: metadata.piece_length.min(
                                metadata
                                    .logical_length
                                    .saturating_sub(i * metadata.piece_length),
                            ),
                            verified: (transfers && torrent.full_seed()).then_some(true),
                            availability: None,
                            priority: 0,
                        })
                        .collect();
                    row.trackers = metadata
                        .tracker_tiers
                        .iter()
                        .enumerate()
                        .flat_map(|(tier, urls)| {
                            urls.iter().map(move |url| TrackerRow {
                                url_redacted: redact_tracker(url),
                                tier: tier as u32,
                                status: "Announce state not exposed by adapter".into(),
                                ..Default::default()
                            })
                        })
                        .collect();
                    if metadata.files.len() > 2000 || count > 2000 {
                        row.fields.push(field(
                            "Details paging",
                            Some("First 2000 rows; full paged query not implemented".into()),
                            "",
                            "exact",
                            "desktop adapter",
                            None,
                        ));
                    }
                }
            }
            torrents.push(row);
        }
        let peers = session
            .peers
            .iter()
            .map(|p| PeerRow {
                connection_id: p.connection_id.0,
                torrent_ids: vec![p.torrent_id.0],
                endpoint: match &p.endpoint {
                    PeerEndpoint::Ip(ip) => ip.to_string(),
                    PeerEndpoint::I2p(_) => "I2P endpoint".into(),
                },
                transport: format!("{:?}", p.transport),
                client: p.client.value().cloned().unwrap_or_default(),
                download_bps: present_rate(&p.download_rate),
                upload_bps: present_rate(&p.upload_rate),
                fields: vec![
                    field(
                        "Endpoint",
                        Some(match &p.endpoint {
                            PeerEndpoint::Ip(ip) => ip.to_string(),
                            PeerEndpoint::I2p(_) => "I2P".into(),
                        }),
                        "",
                        "observed",
                        "transfer backend",
                        None,
                    ),
                    field(
                        "Client",
                        p.client.value().cloned(),
                        "",
                        "reported by peer",
                        "transfer backend",
                        Some("Not reported by the peer".into()),
                    ),
                    field(
                        "Discovery",
                        Some(format!("{:?}", p.source)),
                        "",
                        "observed",
                        "transfer backend",
                        None,
                    ),
                    field(
                        "Transport",
                        Some(format!("{:?}", p.transport)),
                        "",
                        "observed",
                        "transfer backend",
                        None,
                    ),
                    field(
                        "Payload downloaded",
                        Some(p.downloaded_bytes.to_string()),
                        "byte",
                        "measured",
                        "transfer backend",
                        None,
                    ),
                    field(
                        "Payload uploaded",
                        Some(p.uploaded_bytes.to_string()),
                        "byte",
                        "measured",
                        "transfer backend",
                        None,
                    ),
                    rate_field("Download", &p.download_rate),
                    rate_field("Upload", &p.upload_rate),
                    field(
                        "We choke peer",
                        p.am_choking.value().map(ToString::to_string),
                        "",
                        "observed",
                        "transfer backend",
                        Some("Not exposed by this engine adapter".into()),
                    ),
                    field(
                        "Peer chokes us",
                        p.peer_choking.value().map(ToString::to_string),
                        "",
                        "observed",
                        "transfer backend",
                        Some("Not exposed by this engine adapter".into()),
                    ),
                    field(
                        "We are interested",
                        p.am_interested.value().map(ToString::to_string),
                        "",
                        "observed",
                        "transfer backend",
                        Some("Not exposed by this engine adapter".into()),
                    ),
                    field(
                        "Peer interested",
                        p.peer_interested.value().map(ToString::to_string),
                        "",
                        "observed",
                        "transfer backend",
                        Some("Not exposed by this engine adapter".into()),
                    ),
                    field(
                        "Pending requests",
                        p.pending_requests.value().map(ToString::to_string),
                        "",
                        "observed",
                        "transfer backend",
                        Some("Not exposed by this engine adapter".into()),
                    ),
                    field(
                        "Queued bytes",
                        p.queued_bytes.value().map(ToString::to_string),
                        "byte",
                        "observed",
                        "transfer backend",
                        Some("Not exposed by this engine adapter".into()),
                    ),
                ],
                geography: match self.app.runtime.location(p.connection_id) {
                    Ok(Some(located))
                        if located.session_id == session.id
                            && located.session_generation == session.generation =>
                    {
                        geo_view(&located.location)
                    }
                    _ => GeoEstimate::Pending,
                },
            })
            .collect();
        let specs = settings::registry();
        let settings = specs
            .into_iter()
            .map(|s| {
                let effective = self.app.effective_setting(s.key);
                SettingView {
                choices: match s.kind { settings::SettingKind::Choice(values) => values.iter().map(|v|(*v).into()).collect(), _ => Vec::new() },
                integer_range: match s.kind { settings::SettingKind::Integer { min, max } => Some((min,max)), _ => None },
                boolean: matches!(s.kind, settings::SettingKind::Boolean),
                key: s.key.into(),
                label: s.label.into(),
                description: if s.key=="transfer.burst_bytes" {
                    "La preview V1 usa un burst di un secondo al rate configurato. Questo valore avanzato è conservato ma non applicato.".into()
                } else {format!(
                    "Scope: {}; restart requested: {}. Saving changes the requested configuration.",
                    s.scope, s.restart_required
                )},
                requested_value: self.app.settings.get(s.key).unwrap_or_default().into(),
                effective_value: effective.clone(),
                allowed: format!("{:?}", s.kind),
                read_only: false,
                unavailable_reason: effective.is_none().then(|| "Applied engine value unavailable; requested setting only".into()),
            }})
            .collect();
        let aggregates = self.app.runtime.aggregates().map_err(|e| e.to_string())?;
        let first = aggregates.first().map(|s| s.captured_at.0).unwrap_or(0);
        let stats_history = aggregates
            .iter()
            .map(|s| StatsSample {
                elapsed_ms: s.captured_at.0.saturating_sub(first),
                download_bps: s.download_rate.value().copied(),
                upload_bps: s.upload_rate.value().copied(),
            })
            .collect();
        let mut diagnostics = self.app.diagnostics.clone();
        diagnostics.extend(self.app.runtime.diagnostics().map_err(|e| e.to_string())?);
        Ok(DesktopSnapshot {
            session_id: session.id.0,
            generation: session.generation,
            revision: session.revision.0,
            status: if transfers {
                "V1 preview — transfer backend active; see capabilities for limits".into()
            } else {
                "Catalog only — payload transfer unavailable".into()
            },
            torrents,
            peers,
            session_fields: self
                .app
                .information()
                .into_iter()
                .map(|(k, v)| field(k, Some(v), "", "exact", "application", None))
                .collect(),
            capabilities: session
                .capabilities
                .iter()
                .map(|c| CapabilityView {
                    name: c.name.clone(),
                    supported: matches!(
                        c.state,
                        CapabilityState::Available | CapabilityState::Experimental
                    ),
                    reason: format!("{:?}: {}", c.state, c.limitations.join("; ")),
                })
                .collect(),
            settings,
            profiles: self.app.profiles().map_err(|e| e.to_string())?,
            selected_profile: self.app.selected_profile.clone(),
            diagnostics,
            stats_history,
            client_geography: client_geography(&self.app),
            client_ip: self
                .app
                .runtime
                .client_ip()
                .ok()
                .flatten()
                .map(|ip| ip.to_string()),
            default_download_directory: self
                .app
                .settings
                .get("storage.download_directory")
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| self.app.profile_dir.join("downloads").display().to_string()),
            geo_status: self.app.runtime.geo_status().map_err(|e| e.to_string())?,
        })
    }
    fn preview(&mut self, source: &str) -> std::result::Result<ImportPreview, String> {
        self.preview = None;
        self.preview_peers.clear();
        let (bytes, peers) = if source.starts_with("magnet:") {
            self.app.preview_magnet(source).map_err(|e| e.to_string())?
        } else {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(source)
                .map_err(|e| e.to_string())?
                .take(burstpeer_protocol_v2::Limits::default().max_bytes as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            (bytes, Vec::new())
        };
        self.preview_peers = peers;
        let metadata = burstpeer_protocol_v2::parse_metainfo(&bytes, Default::default())
            .map_err(|e| e.to_string())?;
        let result = ImportPreview {
            name: metadata.name.clone(),
            files: metadata
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.padding)
                .map(|(i, f)| FileRow {
                    id: i as u64,
                    path: f.path.join("/"),
                    size_bytes: f.length,
                    selected: true,
                    ..Default::default()
                })
                .collect(),
        };
        self.preview = Some((source.into(), metadata));
        Ok(result)
    }
    fn execute(&mut self, action: DesktopAction) -> std::result::Result<String, String> {
        let command=match action{
            DesktopAction::SetSettings{values}=>{self.app.set_settings(&values,None).map_err(|e|e.to_string())?;return Ok("Impostazioni salvate / Settings saved".into());},
            DesktopAction::SaveLayout{value}=>{self.app.set_setting("ui.layout",&value,None).map_err(|e|e.to_string())?;return Ok(String::new());},
            DesktopAction::OpenDestination{torrent_id}=>{
                let path=self.app.snapshot().map_err(|e|e.to_string())?.torrents.iter().find(|t|t.id.0==torrent_id).map(|t|t.download_dir.clone()).ok_or("Torrent non trovato")?;
                burstpeer_desktop::open_directory(&path)?;return Ok("Cartella aperta".into());
            },
            DesktopAction::SetFilesSelected{torrent_id,file_ids,selected}=>{
                let id=TorrentId(torrent_id);
                let revision=self.app.snapshot().map_err(|e|e.to_string())?.torrents.iter().find(|t|t.id==id).and_then(|t|t.metadata_revision).ok_or("Metadati non disponibili")?;
                Command::SetFileSelection{torrent_id:id,metadata_revision:revision,files:file_ids.into_iter().map(|index|Ok(FileSelection{index:u32::try_from(index).map_err(|_|"Indice fuori intervallo")?,selected,priority:if selected{Priority::Normal}else{Priority::Skip}})).collect::<std::result::Result<Vec<_>,String>>()?}
            },
            DesktopAction::ImportReviewed { source, destination, selected_files, remove_on_complete } => {
                let proposed = std::path::PathBuf::from(&destination);
                if proposed == self.app.profile_dir.join("downloads") { std::fs::create_dir_all(&proposed).map_err(|e|e.to_string())?; }
                let directory = import_directory(Some(destination))?;
                let (preview_source, metadata) = self.preview.as_ref().ok_or("Carica prima l'anteprima dei file")?;
                if *preview_source != source { return Err("Anteprima non corrispondente al torrent scelto".into()); }
                if selected_files.is_empty() || selected_files.iter().any(|i| *i as usize >= metadata.files.len() || metadata.files[*i as usize].padding) { return Err("Seleziona almeno un file valido".into()); }
                if self.app.snapshot().map_err(|e|e.to_string())?.torrents.iter().any(|t|t.hashes.is_some_and(|h|
                    h.v1().map(|h|h.0).zip(metadata.info_hash_v1).is_some_and(|(a,b)|a==b) || h.v2().map(|h|h.0).zip(metadata.info_hash_v2).is_some_and(|(a,b)|a==b))) {
                    return Err("Torrent già nella lista: selezionalo nei trasferimenti".into());
                }
                let bytes = metadata.raw.clone();
                let count = metadata.files.len();
                let op = self.app.add_reviewed_bytes(bytes, directory).map_err(|e|e.to_string())?;
                let id = op.torrent_id.ok_or("Identità torrent assente")?;
                self.selected = Some(id);
                let revision = self.app.snapshot().map_err(|e|e.to_string())?.torrents.iter().find(|t|t.id==id).and_then(|t|t.metadata_revision).ok_or("Metadati assenti")?;
                self.app.execute(Command::SetFileSelection { torrent_id:id, metadata_revision:revision, files:(0..count).map(|i| {
                    let selected = selected_files.contains(&(i as u64));
                    FileSelection { index:i as u32, selected, priority:if selected {Priority::Normal} else {Priority::Skip} }
                }).collect() },CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                for endpoint in self.preview_peers.iter().copied().take(256) {
                    self.app.execute(Command::AddPeer { torrent_id:id, endpoint:PeerEndpoint::Ip(endpoint) },CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                }
                let (category, tags, _) = self.app.torrent_labels(id);
                self.app.set_torrent_labels(id,&category,&tags,remove_on_complete).map_err(|e|e.to_string())?;
                self.app.execute(Command::Start { torrent_id:id },CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                return Ok("Torrent aggiunto: download dei file selezionati avviato".into());
            },
            DesktopAction::SetLabels { torrent_id, category, tags } => {
                let id=TorrentId(torrent_id); let remove=self.app.torrent_labels(id).2;
                self.app.set_torrent_labels(id,&category,&tags,remove).map_err(|e|e.to_string())?;
                return Ok("Categoria e tag salvati".into());
            },
            DesktopAction::Restart { torrent_id } => {
                let id=TorrentId(torrent_id);
                self.app.execute(Command::Stop { torrent_id:id },CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                self.app.execute(Command::Start { torrent_id:id },CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                return Ok("Torrent riavviato".into());
            },
            DesktopAction::Reannounce { torrent_id } => Command::Reannounce { torrent_id:TorrentId(torrent_id) },
            DesktopAction::AddTorrentFile{path,destination}=>{
                let directory = import_directory(destination)?;
                let op=self.app.add_file(std::path::Path::new(&path),Some(directory)).map_err(|e|e.to_string())?;
                let id = op.torrent_id.ok_or("Importazione senza identificativo torrent")?;
                self.selected=Some(id);
                self.app.execute(Command::Start{torrent_id:id},CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                return Ok("Torrent aggiunto nella cartella scelta; avvio richiesto. Lo stato mostra l'esito del motore.".into());
            },
            DesktopAction::AddMagnet{uri,destination}=>{
                let directory = import_directory(destination)?;
                let op=self.app.add_magnet(&uri,Some(directory)).map_err(|e|e.to_string())?;
                let id = op.torrent_id.ok_or("Importazione senza identificativo torrent")?;
                self.selected=Some(id);
                self.app.execute(Command::Start{torrent_id:id},CommandOrigin::Desktop).map_err(|e|e.to_string())?;
                return Ok("Magnet aggiunto nella cartella scelta; recupero metadati e avvio richiesti.".into());
            },
            DesktopAction::SetFileSelected{torrent_id,file_id,selected}=>{
                let id = TorrentId(torrent_id);
                let revision = self.app.snapshot().map_err(|e|e.to_string())?.torrents.iter()
                    .find(|torrent| torrent.id == id).and_then(|torrent| torrent.metadata_revision)
                    .ok_or("File metadata unavailable")?;
                Command::SetFileSelection { torrent_id: id, metadata_revision: revision,
                    files: vec![FileSelection { index: u32::try_from(file_id).map_err(|_|"File index out of range")?, selected,
                        priority: if selected { Priority::Normal } else { Priority::Skip } }] }
            },
            DesktopAction::Start{torrent_id}=>Command::Start{torrent_id:TorrentId(torrent_id)},
            DesktopAction::Stop{torrent_id}=>Command::Stop{torrent_id:TorrentId(torrent_id)},
            DesktopAction::Recheck{torrent_id}=>Command::Recheck{torrent_id:TorrentId(torrent_id)},
            DesktopAction::Remove{torrent_id,delete_data}=>Command::Remove{torrent_id:TorrentId(torrent_id),delete_data},
            DesktopAction::SetParameter{key,value,torrent_id:None}=>{self.app.set_setting(&key,&value,None).map_err(|e|e.to_string())?;return Ok(match self.app.effective_setting(&key){Some(effective)=>format!("Setting saved and applied: {key} = {effective}"),None=>"Requested setting saved; applied engine value unavailable.".into()});},
            DesktopAction::SetProfile{name}=>{self.app.activate_profile(&name).map_err(|e|e.to_string())?;return Ok("Requested profile activated.".into());},
            DesktopAction::AddPeer{torrent_id,endpoint}=>Command::AddPeer{torrent_id:TorrentId(torrent_id),endpoint:PeerEndpoint::Ip(endpoint.parse().map_err(|_|"Expected IP:port; no implicit DNS resolution")?)},
            DesktopAction::DisconnectPeer{connection_id}=>Command::DisconnectPeer{connection_id:ConnectionId(connection_id)},
            DesktopAction::SetDetailSubscription{view,open}=>{if open{if !self.subscriptions.contains(&view){let lease=self.app.runtime.open_detail(Scope::Session).map_err(|e|e.to_string())?;self.leases.insert(view.clone(),lease);self.subscriptions.insert(view);}}else{self.subscriptions.remove(&view);if let Some(lease)=self.leases.remove(&view){self.app.runtime.close_detail(lease).map_err(|e|e.to_string())?;}}self.app.runtime.set_geo_active(self.subscriptions.iter().any(|view|view.eq_ignore_ascii_case("map") || view.ends_with("/2"))).map_err(|e|e.to_string())?;return Ok("Detail subscription updated.".into());},
            DesktopAction::StartTrace{torrent_id,duration_secs,max_bytes}=>{let scope=torrent_id.map(|id|Scope::Torrent(TorrentId(id))).unwrap_or(Scope::Session);let status=self.app.runtime.start_trace(TraceRequest{scope,duration:std::time::Duration::from_secs(duration_secs),max_bytes,metric_names:Vec::new()}).map_err(|e|e.to_string())?;return Ok(format!("Local trace {} started; duration/space limited",status.id));},
            DesktopAction::StopTrace{torrent_id}=>{let count=self.app.runtime.stop_traces(torrent_id.map(|id|Scope::Torrent(TorrentId(id))).unwrap_or(Scope::Session)).map_err(|e|e.to_string())?;return Ok(format!("Stopped {count} local trace(s)"));},
            DesktopAction::SelectTorrent{torrent_id}=>{self.selected=Some(TorrentId(torrent_id));return Ok("Torrent selected.".into());},
            DesktopAction::Shutdown=>{self.app.shutdown().map_err(|e|e.to_string())?;return Ok("Engine worker stopped.".into());},
            _=>return Err("unsupported_capability: this control is not integrated with a qualified transfer engine".into()),
        };
        let op = self
            .app
            .execute(command, CommandOrigin::Desktop)
            .map_err(|e| e.to_string())?;
        Ok(format!("Operation {}: {:?}", op.id, op.state))
    }
}
fn client_geography(app: &Application) -> GeoEstimate {
    let latitude = app.settings.get("geo.client_latitude").unwrap_or("");
    let longitude = app.settings.get("geo.client_longitude").unwrap_or("");
    if !latitude.is_empty() || !longitude.is_empty() {
        if let (Ok(latitude), Ok(longitude)) = (latitude.parse::<f64>(), longitude.parse::<f64>()) {
            if latitude.is_finite()
                && longitude.is_finite()
                && (-90.0..=90.0).contains(&latitude)
                && (-180.0..=180.0).contains(&longitude)
            {
                return GeoEstimate::Coordinates {
                    country: String::new(),
                    region: None,
                    city: None,
                    latitude,
                    longitude,
                    level: "Riferimento approssimato impostato dall'utente".into(),
                    accuracy_radius_km: None,
                    source: "user-supplied approximate reference".into(),
                    dataset_revision: "manual".into(),
                };
            }
        }
        return GeoEstimate::Unavailable {reason:"Imposta entrambe le coordinate valide del client, oppure lascia entrambi i campi vuoti".into()};
    }
    match app.runtime.client_location() {
        Ok(location) => geo_view(&location),
        Err(error) => GeoEstimate::Unavailable {
            reason: error.to_string(),
        },
    }
}
fn metadata_date(seconds: i128) -> Option<String> {
    if !(0..=253402300799).contains(&seconds) {
        return None;
    }
    let seconds = seconds as i64;
    let z = seconds / 86400 + 719468;
    let era = z / 146097;
    let day = z - era * 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let doy = day - (365 * year + year / 4 - year / 100);
    let month = (5 * doy + 2) / 153;
    let d = doy - (153 * month + 2) / 5 + 1;
    let m = month + if month < 10 { 3 } else { -9 };
    let y = year + era * 400 + i64::from(m <= 2);
    Some(format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        seconds % 86400 / 3600,
        seconds % 3600 / 60
    ))
}
fn import_directory(value: Option<String>) -> std::result::Result<std::path::PathBuf, String> {
    let value = value
        .filter(|v| !v.trim().is_empty())
        .ok_or("Seleziona la cartella di destinazione prima di aggiungere il torrent")?;
    let directory = std::path::PathBuf::from(value);
    if !directory.is_absolute() || !directory.is_dir() {
        return Err(
            "La destinazione deve essere una cartella esistente selezionata tramite Esplora file"
                .into(),
        );
    }
    Ok(directory)
}
fn redact_tracker(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return "<tracker URL redacted>".into();
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    format!("{scheme}://{host}/<redacted>")
}
fn geo_view(value: &Presence<GeoLocation>) -> GeoEstimate {
    match value {
        Presence::Absent(reason) => GeoEstimate::Unavailable {
            reason: format!("{reason:?}"),
        },
        Presence::Present(location) => match &location.coordinates {
            Presence::Present(coordinates) => GeoEstimate::Coordinates {
                country: location.country_code.value().cloned().unwrap_or_default(),
                region: location.region.value().cloned(),
                city: location.city.value().cloned(),
                latitude: coordinates.latitude,
                longitude: coordinates.longitude,
                level: format!("{:?}", location.level),
                accuracy_radius_km: location.accuracy_radius_km.value().map(|v| *v as f64),
                source: location.source.clone(),
                dataset_revision: location.dataset_revision.clone(),
            },
            _ => match location.country_code.value() {
                Some(country) => GeoEstimate::Country {
                    code: country.clone(),
                    name: country.clone(),
                    source: location.source.clone(),
                    dataset_revision: location.dataset_revision.clone(),
                },
                None => GeoEstimate::Unavailable {
                    reason: "No coordinates or country in local dataset".into(),
                },
            },
        },
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_settings_and_layout_are_durable_and_invalid_groups_are_atomic() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "burstpeer-layout-store-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut backend = Backend::new(Application::open_offline(&root).unwrap());
        backend
            .execute(DesktopAction::SaveLayout {
                value: r#"{"widths":[420],"tab":2}"#.into(),
            })
            .unwrap();
        let before = backend.app.settings.get("ui.language").unwrap().to_owned();
        assert!(
            backend
                .execute(DesktopAction::SetSettings {
                    values: vec![
                        ("ui.language".into(), "en".into()),
                        ("ui.zoom_percent".into(), "0".into())
                    ]
                })
                .is_err()
        );
        assert_eq!(
            backend.app.settings.get("ui.language"),
            Some(before.as_str())
        );
        backend
            .execute(DesktopAction::SetSettings {
                values: vec![
                    ("ui.language".into(), "en".into()),
                    ("ui.theme".into(), "dark".into()),
                    ("colors.error".into(), "#123456".into()),
                ],
            })
            .unwrap();
        backend.app.shutdown().unwrap();
        drop(backend);
        let app = Application::open_offline(&root).unwrap();
        assert_eq!(app.settings.get("ui.language"), Some("en"));
        assert_eq!(app.settings.get("ui.theme"), Some("dark"));
        assert_eq!(app.settings.get("colors.error"), Some("#123456"));
        assert_eq!(
            app.settings.get("ui.layout"),
            Some(r#"{"widths":[420],"tab":2}"#)
        );
        app.shutdown().unwrap();
        drop(app);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "Run with run_desktop_review.py and its synthetic localhost metadata peer"]
    fn independent_magnet_preview_import_and_reannounce() {
        use std::{
            fs, thread,
            time::{Duration, Instant},
        };
        let root = std::path::PathBuf::from(
            std::env::var_os("BURSTPEER_DESKTOP_TEST_ROOT").expect("fixture root"),
        );
        let source = std::env::var("BURSTPEER_DESKTOP_TEST_MAGNET").expect("fixture magnet");
        let mut options = burstpeer_engine::LiveOptions::isolated();
        options.listen_addr = None;
        options.enable_trackers = true;
        let mut backend =
            Backend::new(Application::open_with_network(root.join("profile"), options).unwrap());
        let preview = backend.preview(&source).unwrap();
        assert_eq!(preview.files.len(), 1);
        assert!(backend.app.snapshot().unwrap().torrents.is_empty());
        assert!(!root.join("payload/payload.bin").exists());
        fs::write(root.join("preview-ready"), b"metadata only").unwrap();
        let wait = |file: &str| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !root.join(file).exists() {
                assert!(Instant::now() < deadline, "gate {file}");
                thread::sleep(Duration::from_millis(25));
            }
        };
        wait("allow-import");
        fs::create_dir_all(root.join("payload")).unwrap();
        backend
            .execute(DesktopAction::SetSettings {
                values: vec![
                    ("transfer.download_bps".into(), "524288".into()),
                    ("transfer.download_mode".into(), "limited".into()),
                ],
            })
            .unwrap();
        backend
            .execute(DesktopAction::ImportReviewed {
                source,
                destination: root.join("payload").to_string_lossy().into(),
                selected_files: vec![0],
                remove_on_complete: false,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut stop_start_checked = false;
        let id = loop {
            let snapshot = backend.app.snapshot().unwrap();
            let torrent = &snapshot.torrents[0];
            assert!(torrent.error.is_none(), "{:?}", torrent.error);
            if !stop_start_checked && torrent.verified_bytes > 0 && !torrent.full_seed() {
                let id = torrent.id;
                backend
                    .execute(DesktopAction::Stop { torrent_id: id.0 })
                    .unwrap();
                let stopped = backend.app.snapshot().unwrap();
                let torrent = &stopped.torrents[0];
                assert_eq!(torrent.intent, RunIntent::Stopped);
                assert_eq!(torrent.download_rate, Presence::Present(0));
                let bytes = torrent.downloaded_bytes;
                thread::sleep(Duration::from_millis(200));
                assert_eq!(
                    backend.app.snapshot().unwrap().torrents[0].downloaded_bytes,
                    bytes
                );
                backend
                    .execute(DesktopAction::Start { torrent_id: id.0 })
                    .unwrap();
                backend
                    .execute(DesktopAction::SetSettings {
                        values: vec![("transfer.download_mode".into(), "unlimited".into())],
                    })
                    .unwrap();
                fs::write(
                    root.join("desktop-stop-start"),
                    format!("Stopped after {bytes} bytes; counter stable; resumed"),
                )
                .unwrap();
                stop_start_checked = true;
                continue;
            }
            if torrent.full_seed() {
                break torrent.id;
            }
            assert!(Instant::now() < deadline, "download stalled");
            thread::sleep(Duration::from_millis(25));
        };
        assert!(
            stop_start_checked,
            "The fixture must exercise stop and start before completing"
        );
        fs::write(root.join("download-complete"), b"verified").unwrap();
        wait("allow-reannounce");
        backend
            .execute(DesktopAction::Reannounce { torrent_id: id.0 })
            .unwrap();
        fs::write(
            root.join("reannounce-requested"),
            b"tracker stream restarted",
        )
        .unwrap();
        wait("reannounce-observed");
        backend
            .execute(DesktopAction::Restart { torrent_id: id.0 })
            .unwrap();
        backend
            .execute(DesktopAction::Stop { torrent_id: id.0 })
            .unwrap();
        backend
            .execute(DesktopAction::Recheck { torrent_id: id.0 })
            .unwrap();
        assert!(backend.app.snapshot().unwrap().torrents[0].full_seed());
        backend.app.shutdown().unwrap();
    }

    #[test]
    fn reviewed_import_is_side_effect_free_until_confirmation_and_labels_survive_restart() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "burstpeer-review-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("selection.torrent");
        let mut bytes=b"d4:infod5:filesld6:lengthi5e4:pathl5:a.bineed6:lengthi6e4:pathl5:b.bineee4:name6:bundle12:piece lengthi16384e6:pieces20:".to_vec();
        bytes.extend_from_slice(&[0_u8; 20]);
        bytes.extend_from_slice(b"ee");
        fs::write(&file, &bytes).unwrap();
        let profile = root.join("profile");
        let mut options = burstpeer_engine::LiveOptions::isolated();
        options.listen_addr = None;
        let mut backend =
            Backend::new(Application::open_with_network(&profile, options.clone()).unwrap());
        let source = file.to_string_lossy().to_string();
        let preview = backend.preview(&source).unwrap();
        assert_eq!(preview.files.len(), 2);
        assert!(backend.app.snapshot().unwrap().torrents.is_empty());
        assert!(
            !profile.join("downloads").exists(),
            "Preview must not create payload storage"
        );
        // The confirmation uses immutable reviewed metadata, even if the source changes.
        fs::write(&file, b"corrupt replacement").unwrap();
        backend
            .execute(DesktopAction::ImportReviewed {
                source,
                destination: root.to_string_lossy().into(),
                selected_files: vec![1],
                remove_on_complete: false,
            })
            .unwrap();
        let snapshot = backend.app.snapshot().unwrap();
        let id = snapshot.torrents[0].id;
        assert_eq!(snapshot.torrents[0].selected_bytes, 6);
        assert_eq!(backend.app.file_selection(id).unwrap(), vec![false, true]);
        backend
            .execute(DesktopAction::SetLabels {
                torrent_id: id.0,
                category: "Linux".into(),
                tags: vec!["Work".into(), "ISO".into()],
            })
            .unwrap();
        backend
            .execute(DesktopAction::Stop { torrent_id: id.0 })
            .unwrap();
        backend
            .app
            .set_setting("transfer.download_bps", "524288", None)
            .unwrap();
        backend
            .app
            .set_setting("transfer.download_mode", "limited", None)
            .unwrap();
        backend
            .app
            .set_setting("transfer.upload_bps", "1048576", None)
            .unwrap();
        backend
            .app
            .set_setting("transfer.upload_mode", "limited", None)
            .unwrap();
        backend.app.shutdown().unwrap();
        drop(backend);
        let mut backend = Backend::new(Application::open_with_network(&profile, options).unwrap());
        let row = backend.snapshot().unwrap().torrents.remove(0);
        assert_eq!(row.category, "Linux");
        assert_eq!(row.tags, vec!["Work", "ISO"]);
        assert_eq!(
            backend.app.snapshot().unwrap().torrents[0]
                .download_limit
                .effective,
            RateLimit::limited(524288, 524288).unwrap()
        );
        assert_eq!(
            backend.app.snapshot().unwrap().torrents[0]
                .upload_limit
                .effective,
            RateLimit::limited(1048576, 1048576).unwrap()
        );
        backend
            .execute(DesktopAction::Remove {
                torrent_id: id.0,
                delete_data: false,
            })
            .unwrap();
        assert_eq!(
            backend.app.torrent_labels(id),
            (String::new(), Vec::new(), false)
        );
        backend.app.shutdown().unwrap();
        drop(backend);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completion_removes_only_the_torrent_and_keeps_verified_payload() {
        use std::{
            fs, thread,
            time::{Duration, Instant, SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "burstpeer-complete-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../research/backend-qualification/fixtures");
        fs::copy(fixtures.join("payload.bin"), root.join("payload.bin")).unwrap();
        let mut options = burstpeer_engine::LiveOptions::isolated();
        options.listen_addr = None;
        let mut backend =
            Backend::new(Application::open_with_network(root.join("profile"), options).unwrap());
        let source = fixtures.join("v1.torrent").to_string_lossy().to_string();
        backend.preview(&source).unwrap();
        backend
            .execute(DesktopAction::ImportReviewed {
                source,
                destination: root.to_string_lossy().into(),
                selected_files: vec![0],
                remove_on_complete: true,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !backend.snapshot().unwrap().torrents.is_empty() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(
            fs::read(root.join("payload.bin")).unwrap(),
            fs::read(fixtures.join("payload.bin")).unwrap()
        );
        assert!(fixtures.join("v1.torrent").exists());
        backend.app.shutdown().unwrap();
        drop(backend);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn import_requires_explicit_existing_destination_without_mutation() {
        assert!(import_directory(None).is_err());
        assert!(import_directory(Some("".into())).is_err());
        assert!(import_directory(Some("relative/downloads".into())).is_err());
        let directory = std::env::temp_dir();
        assert_eq!(
            import_directory(Some(directory.to_string_lossy().into())).unwrap(),
            directory
        );
    }
    #[test]
    fn desktop_import_uses_selected_folder_and_automatically_starts_real_seed() {
        use std::{
            fs,
            path::PathBuf,
            thread,
            time::{Duration, Instant},
        };
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "burstpeer-v2-import-{}-{unique}",
            std::process::id()
        ));
        let chosen = root.join("selected-downloads");
        fs::create_dir_all(&chosen).unwrap();
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../research/backend-qualification/fixtures");
        fs::copy(fixture.join("payload.bin"), chosen.join("payload.bin")).unwrap();
        let mut options = burstpeer_engine::LiveOptions::isolated();
        options.listen_addr = None;
        let app = Application::open_with_network(root.join("profile"), options).unwrap();
        let mut backend = Backend::new(app);
        backend
            .execute(DesktopAction::AddTorrentFile {
                path: fixture.join("v1.torrent").to_string_lossy().into(),
                destination: Some(chosen.to_string_lossy().into()),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = backend.app.snapshot().unwrap();
            let torrent = &snapshot.torrents[0];
            assert_eq!(torrent.download_dir, chosen);
            assert!(torrent.error.is_none(), "{:?}", torrent.error);
            if torrent.verified_bytes == 8 * 1024 * 1024 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Automatic import start did not verify existing payload"
            );
            thread::sleep(Duration::from_millis(20));
        }
        backend.app.shutdown().unwrap();
        drop(backend);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn file_selection_reaches_engine_and_survives_application_restart() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "burstpeer-selection-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let torrent_file = root.join("selection.torrent");
        let mut metadata = b"d4:infod5:filesld6:lengthi5e4:pathl5:a.bineed6:lengthi6e4:pathl5:b.bineee4:name6:bundle12:piece lengthi16384e6:pieces20:".to_vec();
        metadata.extend_from_slice(&[0_u8; 20]);
        metadata.extend_from_slice(b"ee");
        fs::write(&torrent_file, metadata).unwrap();
        let profile = root.join("profile");
        let mut options = burstpeer_engine::LiveOptions::isolated();
        options.listen_addr = None;
        let mut app = Application::open_with_network(&profile, options.clone()).unwrap();
        let id = app
            .add_file(&torrent_file, Some(root.join("downloads")))
            .unwrap()
            .torrent_id
            .unwrap();
        let mut backend = Backend::new(app);
        backend
            .execute(DesktopAction::SelectTorrent { torrent_id: id.0 })
            .unwrap();
        backend
            .execute(DesktopAction::SetDetailSubscription {
                view: "torrent/files".into(),
                open: true,
            })
            .unwrap();
        assert!(backend.snapshot().unwrap().torrents[0].files[0].selected);
        backend
            .execute(DesktopAction::SetFileSelected {
                torrent_id: id.0,
                file_id: 0,
                selected: false,
            })
            .unwrap();
        assert_eq!(backend.app.file_selection(id).unwrap(), vec![false, true]);
        assert_eq!(
            backend.app.snapshot().unwrap().torrents[0].selected_bytes,
            6
        );
        assert!(!backend.snapshot().unwrap().torrents[0].files[0].selected);
        assert!(
            backend
                .execute(DesktopAction::SetFileSelected {
                    torrent_id: id.0,
                    file_id: 999,
                    selected: true
                })
                .is_err()
        );
        backend
            .execute(DesktopAction::SetFilesSelected {
                torrent_id: id.0,
                file_ids: vec![0, 1],
                selected: false,
            })
            .unwrap();
        assert_eq!(backend.app.file_selection(id).unwrap(), vec![false, false]);
        backend
            .execute(DesktopAction::SetFilesSelected {
                torrent_id: id.0,
                file_ids: vec![1],
                selected: true,
            })
            .unwrap();
        assert_eq!(backend.app.file_selection(id).unwrap(), vec![false, true]);
        backend.app.set_setting("ui.language", "en", None).unwrap();
        backend.app.set_setting("ui.theme", "light", None).unwrap();
        backend
            .app
            .set_setting("ui.zoom_percent", "125", None)
            .unwrap();
        backend.app.shutdown().unwrap();
        drop(backend);
        let app = Application::open_with_network(&profile, options).unwrap();
        assert_eq!(app.file_selection(id).unwrap(), vec![false, true]);
        assert_eq!(app.snapshot().unwrap().torrents[0].selected_bytes, 6);
        assert_eq!(app.settings.get("ui.language"), Some("en"));
        assert_eq!(app.settings.get("ui.theme"), Some("light"));
        assert_eq!(app.settings.get("ui.zoom_percent"), Some("125"));
        app.shutdown().unwrap();
        drop(app);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn tracker_secret_paths_queries_and_userinfo_are_redacted() {
        let r = redact_tracker(
            "https://user:password@tracker.test/private-passkey/announce?token=secret",
        );
        assert_eq!(r, "https://tracker.test/<redacted>");
        assert!(!r.contains("secret"));
    }
}
