use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub struct DesktopSnapshot {
    pub session_id: u128,
    pub generation: u64,
    pub revision: u64,
    pub status: String,
    pub torrents: Vec<TorrentRow>,
    pub peers: Vec<PeerRow>,
    pub client_geography: GeoEstimate,
    pub client_ip: Option<String>,
    pub default_download_directory: String,
    pub geo_status: String,
    pub session_fields: Vec<DetailField>,
    pub capabilities: Vec<CapabilityView>,
    pub settings: Vec<SettingView>,
    pub profiles: Vec<String>,
    pub selected_profile: Option<String>,
    pub diagnostics: Vec<String>,
    pub stats_history: Vec<StatsSample>,
}

#[derive(Clone, Debug, Default)]
pub struct TorrentRow {
    pub id: u128,
    pub name: String,
    pub state: String,
    pub total_bytes: u64,
    pub verified_bytes: u64,
    pub selected_bytes: u64,
    pub selected_verified_bytes: u64,
    pub download_bps: Option<u64>,
    pub upload_bps: Option<u64>,
    pub ratio: Option<f64>,
    pub error: Option<String>,
    pub category: String,
    pub tags: Vec<String>,
    pub remove_on_complete: bool,
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
    pub eta_secs: Option<u64>,
    pub fields: Vec<DetailField>,
    pub files: Vec<FileRow>,
    pub pieces: Vec<PieceRow>,
    pub trackers: Vec<TrackerRow>,
}

#[derive(Clone, Debug, Default)]
pub struct FileRow {
    pub id: u64,
    pub path: String,
    pub size_bytes: u64,
    pub verified_bytes: Option<u64>,
    pub selected: bool,
    pub priority: i32,
}

#[derive(Clone, Debug, Default)]
pub struct PieceRow {
    pub index: u32,
    pub size_bytes: u64,
    pub verified: Option<bool>,
    pub availability: Option<u32>,
    pub priority: i32,
}

#[derive(Clone, Debug, Default)]
pub struct TrackerRow {
    pub url_redacted: String,
    pub tier: u32,
    pub status: String,
    pub next_announce: Option<String>,
    pub seeds_reported: Option<u64>,
    pub leechers_reported: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct DetailField {
    pub name: String,
    pub value: Option<String>,
    pub unit: String,
    pub quality: String,
    pub source: String,
    pub absence_reason: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CapabilityView {
    pub name: String,
    pub supported: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct SettingView {
    pub key: String,
    pub label: String,
    pub description: String,
    pub requested_value: String,
    pub effective_value: Option<String>,
    pub allowed: String,
    pub read_only: bool,
    pub choices: Vec<String>,
    pub integer_range: Option<(u64, u64)>,
    pub boolean: bool,
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct StatsSample {
    pub elapsed_ms: u64,
    pub download_bps: Option<u64>,
    pub upload_bps: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct PeerRow {
    pub connection_id: u128,
    pub torrent_ids: Vec<u128>,
    pub endpoint: String,
    pub transport: String,
    pub client: String,
    pub download_bps: Option<u64>,
    pub upload_bps: Option<u64>,
    pub fields: Vec<DetailField>,
    pub geography: GeoEstimate,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum GeoEstimate {
    #[default]
    Pending,
    Unavailable {
        reason: String,
    },
    Country {
        code: String,
        name: String,
        source: String,
        dataset_revision: String,
    },
    Coordinates {
        country: String,
        region: Option<String>,
        city: Option<String>,
        latitude: f64,
        longitude: f64,
        level: String,
        accuracy_radius_km: Option<f64>,
        source: String,
        dataset_revision: String,
    },
}

impl GeoEstimate {
    pub fn country(&self) -> Option<&str> {
        match self {
            Self::Country { code, .. } => Some(code),
            Self::Coordinates { country, .. } => Some(country),
            _ => None,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Pending => "Lookup pending".into(),
            Self::Unavailable { reason } => format!("Unavailable: {reason}"),
            Self::Country {
                name,
                source,
                dataset_revision,
                ..
            } => format!("{name} · country only · {source} {dataset_revision}"),
            Self::Coordinates {
                country,
                city,
                level,
                source,
                dataset_revision,
                ..
            } => format!(
                "{} · {country} · {level} · {source} {dataset_revision}",
                city.as_deref().unwrap_or("Approximate IP area")
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DesktopAction {
    SetSettings {
        values: Vec<(String, String)>,
    },
    SaveLayout {
        value: String,
    },
    OpenDestination {
        torrent_id: u128,
    },
    SetFilesSelected {
        torrent_id: u128,
        file_ids: Vec<u64>,
        selected: bool,
    },
    ImportReviewed {
        source: String,
        destination: String,
        selected_files: Vec<u64>,
        remove_on_complete: bool,
    },
    SetLabels {
        torrent_id: u128,
        category: String,
        tags: Vec<String>,
    },
    Restart {
        torrent_id: u128,
    },
    Reannounce {
        torrent_id: u128,
    },
    SelectTorrent {
        torrent_id: u128,
    },
    AddTorrentFile {
        path: String,
        destination: Option<String>,
    },
    AddMagnet {
        uri: String,
        destination: Option<String>,
    },
    Start {
        torrent_id: u128,
    },
    Stop {
        torrent_id: u128,
    },
    Remove {
        torrent_id: u128,
        delete_data: bool,
    },
    Recheck {
        torrent_id: u128,
    },
    SetParameter {
        key: String,
        value: String,
        torrent_id: Option<u128>,
    },
    SetProfile {
        name: String,
    },
    SetFileSelected {
        torrent_id: u128,
        file_id: u64,
        selected: bool,
    },
    SetFilePriority {
        torrent_id: u128,
        file_id: u64,
        priority: i32,
    },
    SetPiecePriority {
        torrent_id: u128,
        piece_index: u32,
        priority: i32,
    },
    AddPeer {
        torrent_id: u128,
        endpoint: String,
    },
    DisconnectPeer {
        connection_id: u128,
    },
    StartTrace {
        torrent_id: Option<u128>,
        duration_secs: u64,
        max_bytes: u64,
    },
    StopTrace {
        torrent_id: Option<u128>,
    },
    Search {
        query: String,
    },
    SetDetailSubscription {
        view: String,
        open: bool,
    },
    Shutdown,
}

#[derive(Clone, Debug, Default)]
pub struct ImportPreview {
    pub name: String,
    pub files: Vec<FileRow>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrafficFilter {
    #[default]
    All,
    Downloading,
    Uploading,
}

#[derive(Clone, Debug, Default)]
pub struct PeerFilter {
    pub torrent_id: Option<u128>,
    pub country: String,
    pub transport: String,
    pub traffic: TrafficFilter,
}

impl PeerFilter {
    pub fn matches(&self, peer: &PeerRow) -> bool {
        self.torrent_id
            .is_none_or(|id| peer.torrent_ids.contains(&id))
            && (self.country.is_empty()
                || peer
                    .geography
                    .country()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&self.country)))
            && (self.transport.is_empty() || peer.transport.eq_ignore_ascii_case(&self.transport))
            && match self.traffic {
                TrafficFilter::All => true,
                TrafficFilter::Downloading => peer.download_bps.is_some_and(|v| v > 0),
                TrafficFilter::Uploading => peer.upload_bps.is_some_and(|v| v > 0),
            }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MapViewport {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Default for MapViewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

pub fn mercator_y(lat: f64) -> f64 {
    lat.clamp(-85.05112878, 85.05112878)
        .to_radians()
        .tan()
        .asinh()
        / std::f64::consts::TAU
}

impl MapViewport {
    pub fn zoom_at(&mut self, factor: f64, x: f64, y: f64, width: f64, height: f64) {
        let old = self.zoom;
        self.zoom_by(factor);
        let ratio = self.zoom / old;
        self.pan_x = (x / width - 0.5) * (1.0 - ratio) + self.pan_x * ratio;
        self.pan_y = (y / height - 0.5) * (1.0 - ratio) + self.pan_y * ratio;
    }

    pub fn project(&self, lat: f64, lon: f64, width: f64, height: f64) -> Option<(f64, f64)> {
        if !lat.is_finite()
            || !lon.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
        {
            return None;
        }
        let zoom = if self.zoom.is_finite() {
            self.zoom.clamp(1.0, 524288.0)
        } else {
            1.0
        };
        let pan_x = if self.pan_x.is_finite() {
            self.pan_x.clamp(-self.zoom, self.zoom)
        } else {
            0.0
        };
        let pan_y = if self.pan_y.is_finite() {
            self.pan_y.clamp(-self.zoom, self.zoom)
        } else {
            0.0
        };
        Some((
            width * 0.5 + lon / 360.0 * width * zoom + pan_x * width,
            height * 0.5 - mercator_y(lat) * width * zoom + pan_y * height,
        ))
    }

    pub fn zoom_by(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 {
            self.zoom = (self.zoom * factor).clamp(1.0, 524288.0);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MapCluster {
    pub x: f64,
    pub y: f64,
    pub connection_ids: Vec<u128>,
    pub endpoint_count: usize,
    pub unique_ip_count: usize,
    pub download_bps: Option<u64>,
    pub upload_bps: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct MapModel {
    pub filtered_connections: usize,
    pub coordinate_connections: usize,
    pub country_only_connections: usize,
    pub unavailable_connections: usize,
    pub pending_connections: usize,
    pub outside_view_connections: usize,
    pub clusters: Vec<MapCluster>,
}

/// All counting derives from one snapshot. Country-only estimates never become city points.
pub fn build_map(
    peers: &[PeerRow],
    filter: &PeerFilter,
    viewport: MapViewport,
    width: f64,
    height: f64,
    cell_px: f64,
) -> MapModel {
    struct Bucket {
        x: f64,
        y: f64,
        ids: Vec<u128>,
        endpoints: BTreeSet<String>,
        ips: BTreeSet<std::net::IpAddr>,
        down: Option<u64>,
        up: Option<u64>,
    }
    let mut model = MapModel::default();
    let mut buckets: BTreeMap<(i64, i64), Bucket> = BTreeMap::new();
    let cell = if cell_px.is_finite() {
        cell_px.clamp(8.0, 256.0)
    } else {
        36.0
    };
    // Duplicate IDs are a source-snapshot fault: never count the same connection twice.
    let mut seen = BTreeSet::new();
    for peer in peers.iter().filter(|p| filter.matches(p)) {
        if !seen.insert(peer.connection_id) {
            continue;
        }
        model.filtered_connections += 1;
        match &peer.geography {
            GeoEstimate::Pending => model.pending_connections += 1,
            GeoEstimate::Unavailable { .. } => model.unavailable_connections += 1,
            GeoEstimate::Country { .. } => model.country_only_connections += 1,
            GeoEstimate::Coordinates {
                latitude,
                longitude,
                ..
            } => {
                let Some((x, y)) = viewport.project(*latitude, *longitude, width, height) else {
                    model.unavailable_connections += 1;
                    continue;
                };
                model.coordinate_connections += 1;
                if x < 0.0 || x > width || y < 0.0 || y > height {
                    model.outside_view_connections += 1;
                    continue;
                }
                let bucket = buckets
                    .entry(((x / cell).floor() as i64, (y / cell).floor() as i64))
                    .or_insert_with(|| Bucket {
                        x: 0.0,
                        y: 0.0,
                        ids: Vec::new(),
                        endpoints: BTreeSet::new(),
                        ips: BTreeSet::new(),
                        down: Some(0),
                        up: Some(0),
                    });
                bucket.x += x;
                bucket.y += y;
                bucket.ids.push(peer.connection_id);
                bucket.endpoints.insert(peer.endpoint.clone());
                if let Ok(endpoint) = peer.endpoint.parse::<std::net::SocketAddr>() {
                    bucket.ips.insert(endpoint.ip().to_canonical());
                }
                bucket.down = bucket
                    .down
                    .zip(peer.download_bps)
                    .map(|(a, b)| a.saturating_add(b));
                bucket.up = bucket
                    .up
                    .zip(peer.upload_bps)
                    .map(|(a, b)| a.saturating_add(b));
            }
        }
    }
    model.clusters = buckets
        .into_values()
        .map(|b| MapCluster {
            x: b.x / b.ids.len() as f64,
            y: b.y / b.ids.len() as f64,
            connection_ids: b.ids,
            endpoint_count: b.endpoints.len(),
            unique_ip_count: b.ips.len(),
            download_bps: b.down,
            upload_bps: b.up,
        })
        .collect();
    model
}

pub fn format_bytes(value: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut scaled = value as f64;
    let mut unit = 0;
    while scaled >= 1024.0 && unit < units.len() - 1 {
        scaled /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value} B")
    } else {
        format!("{scaled:.2} {}", units[unit])
    }
}

pub fn progress(verified: u64, total: u64) -> Option<f32> {
    if total == 0 {
        None
    } else {
        Some((verified as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geographic_zoom_keeps_the_cursor_location_fixed_at_street_scale() {
        let mut viewport = MapViewport::default();
        let (w, h) = (1024.0, 600.0);
        let (x, y) = viewport.project(45.46, 9.19, w, h).unwrap();
        for _ in 0..15 {
            viewport.zoom_at(2.0, x, y, w, h);
        }
        let point = viewport.project(45.46, 9.19, w, h).unwrap();
        assert!((point.0 - x).abs() < 0.001 && (point.1 - y).abs() < 0.001);
        assert_eq!(viewport.zoom, 32768.0);
        assert!(viewport.project(85.0, 0.0, w, h).unwrap().1.is_finite());
    }

    fn located(id: u128) -> PeerRow {
        PeerRow {
            connection_id: id,
            endpoint: format!("203.0.113.1:{}", 5000 + id),
            geography: GeoEstimate::Coordinates {
                country: "IT".into(),
                region: None,
                city: None,
                latitude: 0.0,
                longitude: 0.0,
                level: "region".into(),
                accuracy_radius_km: None,
                source: "fixture".into(),
                dataset_revision: "1".into(),
            },
            download_bps: Some(100),
            ..PeerRow::default()
        }
    }

    #[test]
    fn zero_coordinates_are_valid_and_country_only_has_no_point() {
        let peers = vec![
            located(1),
            PeerRow {
                connection_id: 2,
                geography: GeoEstimate::Country {
                    code: "IT".into(),
                    name: "Italy".into(),
                    source: "fixture".into(),
                    dataset_revision: "1".into(),
                },
                ..PeerRow::default()
            },
        ];
        let map = build_map(
            &peers,
            &PeerFilter::default(),
            MapViewport::default(),
            800.0,
            400.0,
            36.0,
        );
        assert_eq!(map.coordinate_connections, 1);
        assert_eq!(map.country_only_connections, 1);
        assert_eq!(map.clusters[0].x, 400.0);
        assert_eq!(map.clusters[0].y, 200.0);
    }

    #[test]
    fn counts_reconcile_duplicate_ip_is_not_duplicate_connection() {
        let mut p = vec![located(1), located(2), located(2)];
        p.push(PeerRow {
            connection_id: 3,
            ..PeerRow::default()
        });
        p.push(PeerRow {
            connection_id: 4,
            geography: GeoEstimate::Unavailable {
                reason: "I2P".into(),
            },
            ..PeerRow::default()
        });
        let m = build_map(
            &p,
            &PeerFilter::default(),
            MapViewport::default(),
            800.0,
            400.0,
            36.0,
        );
        assert_eq!(m.filtered_connections, 4);
        assert_eq!(
            m.coordinate_connections
                + m.country_only_connections
                + m.unavailable_connections
                + m.pending_connections,
            m.filtered_connections
        );
        assert_eq!(m.clusters[0].connection_ids.len(), 2);
        assert_eq!(m.clusters[0].endpoint_count, 2);
        assert_eq!(m.clusters[0].unique_ip_count, 1);
        assert_eq!(m.clusters[0].download_bps, Some(200));
    }

    #[test]
    fn invalid_coordinates_never_render_as_zero_or_overflow() {
        let mut p = located(1);
        if let GeoEstimate::Coordinates { latitude, .. } = &mut p.geography {
            *latitude = f64::NAN;
        }
        let m = build_map(
            &[p],
            &PeerFilter::default(),
            MapViewport::default(),
            800.0,
            400.0,
            36.0,
        );
        assert_eq!(m.unavailable_connections, 1);
        assert!(m.clusters.is_empty());
        assert!(
            MapViewport::default()
                .project(0.0, 181.0, 800.0, 400.0)
                .is_none()
        );
    }

    #[test]
    fn live_snapshot_removal_and_filters_do_not_retain_old_peers() {
        let mut p = located(1);
        p.torrent_ids = vec![7];
        p.transport = "TCP".into();
        let f = PeerFilter {
            torrent_id: Some(7),
            country: "it".into(),
            transport: "tcp".into(),
            traffic: TrafficFilter::Downloading,
        };
        assert!(f.matches(&p));
        assert_eq!(
            build_map(&[p], &f, MapViewport::default(), 800.0, 400.0, 36.0).filtered_connections,
            1
        );
        assert_eq!(
            build_map(&[], &f, MapViewport::default(), 800.0, 400.0, 36.0).filtered_connections,
            0
        );
    }

    #[test]
    fn formatting_and_progress_are_bounded() {
        assert_eq!(format_bytes(1024), "1.00 KiB");
        assert_eq!(progress(5, 0), None);
        assert_eq!(progress(u64::MAX, 1), Some(1.0));
        assert!(format_bytes(u64::MAX).contains("EiB"));
    }

    #[test]
    fn ten_thousand_connections_cluster_without_losing_counts() {
        let peers: Vec<_> = (1..=10_000).map(located).collect();
        let m = build_map(
            &peers,
            &PeerFilter::default(),
            MapViewport::default(),
            1000.0,
            500.0,
            36.0,
        );
        assert_eq!(m.filtered_connections, 10_000);
        assert_eq!(
            m.clusters
                .iter()
                .map(|c| c.connection_ids.len())
                .sum::<usize>(),
            10_000
        );
    }
}
