//! Validated, manual configuration. Requested settings are not claims of applied engine controls.
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingKind {
    Boolean,
    Integer { min: u64, max: u64 },
    Choice(&'static [&'static str]),
    Text { max_bytes: usize },
}
#[derive(Clone, Debug)]
pub struct SettingSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub default: &'static str,
    pub kind: SettingKind,
    pub scope: &'static str,
    pub restart_required: bool,
}

pub fn registry() -> Vec<SettingSpec> {
    use SettingKind::*;
    let rows = [
        (
            "colors.running",
            "Avviato",
            "#2E8FDC",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.downloading",
            "In download",
            "#2BA846",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.stopped",
            "Fermato",
            "#7D848E",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.error",
            "Errore",
            "#DD4141",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.checking",
            "In verifica",
            "#E89623",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.seeding",
            "In condivisione",
            "#9268D2",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.completed",
            "Completato",
            "#239FAD",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.metadata",
            "Recupero metadati",
            "#368ACC",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "colors.stalled",
            "In stallo",
            "#CA9F32",
            Text { max_bytes: 7 },
            "ui",
            false,
        ),
        (
            "storage.download_directory",
            "Cartella download scelta manualmente (vuota: profilo/downloads)",
            "",
            Text { max_bytes: 32768 },
            "storage",
            false,
        ),
        (
            "ui.setup_language_applied",
            "Lingua setup applicata",
            "",
            Text { max_bytes: 256 },
            "ui",
            false,
        ),
        (
            "ui.layout",
            "Disposizione interfaccia",
            "",
            Text { max_bytes: 131072 },
            "ui",
            false,
        ),
        (
            "ui.language",
            "Language / Lingua",
            "it",
            Choice(&["it", "en"]),
            "ui",
            false,
        ),
        (
            "ui.theme",
            "Tema",
            "system",
            Choice(&["system", "light", "dark"]),
            "ui",
            false,
        ),
        (
            "ui.refresh_ms",
            "Intervallo aggiornamento (ms)",
            "1000",
            Integer {
                min: 100,
                max: 60_000,
            },
            "ui",
            false,
        ),
        (
            "ui.zoom_percent",
            "Scala interfaccia (%)",
            "100",
            Integer { min: 85, max: 200 },
            "ui",
            false,
        ),
        (
            "ui.hide_ip",
            "Nascondi indirizzo IP nella barra di stato",
            "false",
            Boolean,
            "ui",
            false,
        ),
        (
            "ui.sidebar",
            "Mostra navigazione",
            "true",
            Boolean,
            "ui",
            false,
        ),
        (
            "ui.details",
            "Mostra dettagli",
            "true",
            Boolean,
            "ui",
            false,
        ),
        (
            "transfer.download_mode",
            "Modalità download",
            "unlimited",
            Choice(&["unlimited", "limited", "blocked"]),
            "transfer",
            false,
        ),
        (
            "transfer.download_bps",
            "Limite download (byte/s)",
            "1048576",
            Integer {
                min: 1,
                max: u64::MAX,
            },
            "transfer",
            false,
        ),
        (
            "transfer.upload_mode",
            "Modalità upload",
            "unlimited",
            Choice(&["unlimited", "limited", "blocked"]),
            "transfer",
            false,
        ),
        (
            "transfer.upload_bps",
            "Limite upload (byte/s)",
            "262144",
            Integer {
                min: 1,
                max: u64::MAX,
            },
            "transfer",
            false,
        ),
        (
            "transfer.burst_bytes",
            "Burst payload massimo (byte)",
            "262144",
            Integer {
                min: 1,
                max: 1 << 30,
            },
            "transfer",
            false,
        ),
        (
            "transfer.picker",
            "Strategia pezzi",
            "rarest_first",
            Choice(&["rarest_first", "sequential", "deadline"]),
            "transfer",
            false,
        ),
        (
            "transfer.upload_slots",
            "Slot upload",
            "8",
            Integer { min: 1, max: 65535 },
            "transfer",
            false,
        ),
        (
            "transfer.max_peers",
            "Peer massimi",
            "200",
            Integer {
                min: 1,
                max: 100000,
            },
            "transfer",
            false,
        ),
        (
            "queue.max_downloads",
            "Download attivi massimi",
            "5",
            Integer {
                min: 1,
                max: 100000,
            },
            "queue",
            false,
        ),
        (
            "queue.max_uploads",
            "Upload attivi massimi",
            "10",
            Integer {
                min: 1,
                max: 100000,
            },
            "queue",
            false,
        ),
        (
            "queue.max_messages",
            "Messaggi in coda massimi",
            "1024",
            Integer {
                min: 1,
                max: 1_000_000,
            },
            "queue",
            false,
        ),
        (
            "queue.max_bytes",
            "Byte in coda massimi",
            "16777216",
            Integer {
                min: 1024,
                max: 1 << 40,
            },
            "queue",
            false,
        ),
        (
            "network.listen_port",
            "Porta BitTorrent",
            "56024",
            Integer { min: 1, max: 65535 },
            "network",
            true,
        ),
        (
            "network.bind_address",
            "Indirizzo locale",
            "127.0.0.1",
            Text { max_bytes: 256 },
            "network",
            true,
        ),
        (
            "network.interface",
            "Interfaccia richiesta",
            "",
            Text { max_bytes: 512 },
            "network",
            true,
        ),
        (
            "network.proxy",
            "Endpoint proxy senza credenziali",
            "",
            Text { max_bytes: 1024 },
            "network",
            true,
        ),
        (
            "network.dht",
            "DHT per torrent pubblici",
            "true",
            Boolean,
            "network",
            true,
        ),
        (
            "network.pex",
            "Scambio peer per torrent pubblici",
            "true",
            Boolean,
            "network",
            false,
        ),
        (
            "network.lsd",
            "Discovery LAN per torrent pubblici",
            "false",
            Boolean,
            "network",
            true,
        ),
        (
            "network.upnp",
            "Mappatura UPnP",
            "false",
            Boolean,
            "network",
            true,
        ),
        (
            "network.i2p",
            "Modulo I2P richiesto",
            "false",
            Boolean,
            "network",
            true,
        ),
        (
            "network.ssl_torrents",
            "Modulo torrent SSL richiesto",
            "false",
            Boolean,
            "network",
            true,
        ),
        (
            "tracker.enabled",
            "Tracker integrato richiesto",
            "false",
            Boolean,
            "tracker",
            true,
        ),
        (
            "tracker.port",
            "Porta tracker integrato",
            "56025",
            Integer { min: 1, max: 65535 },
            "tracker",
            true,
        ),
        (
            "stats.aggregate_ms",
            "Campionamento aggregati (ms)",
            "1000",
            Integer {
                min: 100,
                max: 60000,
            },
            "stats",
            false,
        ),
        (
            "stats.trace_duration_seconds",
            "Durata massima trace (s)",
            "300",
            Integer {
                min: 1,
                max: 604800,
            },
            "stats",
            false,
        ),
        (
            "stats.trace_max_bytes",
            "Spazio massimo trace (byte)",
            "67108864",
            Integer {
                min: 1024,
                max: 1 << 40,
            },
            "stats",
            false,
        ),
        (
            "geo.map_style",
            "Cartografia",
            "street",
            Choice(&["street", "offline"]),
            "geo",
            false,
        ),
        (
            "geo.enabled",
            "Vista mappa abilitata",
            "true",
            Boolean,
            "geo",
            false,
        ),
        (
            "geo.dataset_path",
            "Dataset GeoIP locale",
            "",
            Text { max_bytes: 32768 },
            "geo",
            false,
        ),
        (
            "geo.client_public_ip",
            "IP pubblico del client per la posizione locale (facoltativo)",
            "",
            Text { max_bytes: 64 },
            "geo",
            false,
        ),
        (
            "geo.client_auto_ip",
            "Rileva IP pubblico automaticamente per la mappa (api.ipify.org)",
            "true",
            Boolean,
            "geo",
            false,
        ),
        (
            "geo.client_latitude",
            "Latitudine approssimata del client (facoltativa, insieme alla longitudine)",
            "",
            Text { max_bytes: 32 },
            "geo",
            false,
        ),
        (
            "geo.client_longitude",
            "Longitudine approssimata del client (facoltativa, insieme alla latitudine)",
            "",
            Text { max_bytes: 32 },
            "geo",
            false,
        ),
        (
            "geo.cache_entries",
            "Voci cache geografica",
            "10000",
            Integer {
                min: 1,
                max: 1_000_000,
            },
            "geo",
            false,
        ),
        (
            "geo.queue_entries",
            "Lookup geografici in attesa",
            "1024",
            Integer {
                min: 1,
                max: 100000,
            },
            "geo",
            false,
        ),
        (
            "api.enabled",
            "API remota richiesta",
            "false",
            Boolean,
            "api",
            true,
        ),
        (
            "api.port",
            "Porta API",
            "56026",
            Integer { min: 1, max: 65535 },
            "api",
            true,
        ),
        (
            "extensions.python_enabled",
            "Plugin Python opzionali",
            "false",
            Boolean,
            "extensions",
            true,
        ),
        (
            "extensions.python_executable",
            "Interprete Python scelto manualmente",
            "",
            Text { max_bytes: 32768 },
            "extensions",
            true,
        ),
        (
            "extensions.timeout_seconds",
            "Timeout plugin (s)",
            "30",
            Integer { min: 1, max: 600 },
            "extensions",
            false,
        ),
    ];
    rows.into_iter()
        .map(
            |(key, label, default, kind, scope, restart_required)| SettingSpec {
                key,
                label,
                default,
                kind,
                scope,
                restart_required,
            },
        )
        .collect()
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub revision: u64,
    values: BTreeMap<String, String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: 0,
            values: registry()
                .into_iter()
                .map(|s| (s.key.into(), s.default.into()))
                .collect(),
        }
    }
}
impl Settings {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
    pub fn set(&mut self, key: &str, value: &str, expected: Option<u64>) -> Result<(), String> {
        if expected.is_some_and(|r| r != self.revision) {
            return Err("revision_conflict".into());
        }
        let spec = registry()
            .into_iter()
            .find(|s| s.key == key)
            .ok_or_else(|| format!("unknown_setting: {key}"))?;
        match spec.kind {
            SettingKind::Boolean if !matches!(value, "true" | "false") => {
                return Err("expected_boolean".into());
            }
            SettingKind::Integer { min, max } => {
                let n = value
                    .parse::<u64>()
                    .map_err(|_| "expected_unsigned_integer")?;
                if !(min..=max).contains(&n) {
                    return Err(format!("range: {min}..={max}"));
                }
            }
            SettingKind::Choice(choices) if !choices.contains(&value) => {
                return Err(format!("choice: {}", choices.join(",")));
            }
            SettingKind::Text { max_bytes }
                if value.len() > max_bytes
                    || value
                        .chars()
                        .any(|c| c == '\0' || c == '\n' || c == '\r' || c == '\t') =>
            {
                return Err("invalid_text".into());
            }
            _ => {}
        }
        if key.starts_with("colors.")
            && !(value.len() == 7
                && value.starts_with('#')
                && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
        {
            return Err("expected_rgb_hex_color".into());
        }
        if key == "network.bind_address" {
            value
                .parse::<std::net::IpAddr>()
                .map_err(|_| "invalid_ip_address")?;
        }
        if key == "geo.client_public_ip" && !value.is_empty() {
            let address = value
                .parse::<std::net::IpAddr>()
                .map_err(|_| "invalid_public_ip_address")?;
            if !burstpeer_geolocation::is_public_address(address) {
                return Err("expected_public_ip_address".into());
            }
        }
        if matches!(key, "geo.client_latitude" | "geo.client_longitude") && !value.is_empty() {
            let number = value.parse::<f64>().map_err(|_| "invalid_coordinate")?;
            let bound = if key == "geo.client_latitude" {
                90.0
            } else {
                180.0
            };
            if !number.is_finite() || number.abs() > bound {
                return Err("coordinate_out_of_range".into());
            }
        }
        if key == "network.proxy"
            && (value.contains('@') || value.contains('?') || value.contains('#'))
        {
            return Err("proxy_credentials_must_use_secret_store".into());
        }
        if self.values.get(key).is_some_and(|v| v == value) {
            return Ok(());
        }
        let next = self.revision.checked_add(1).ok_or("revision_overflow")?;
        self.values.insert(key.into(), value.into());
        self.revision = next;
        Ok(())
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("BurstPeer-settings\t1\t{}\n", self.revision);
        for (k, v) in &self.values {
            out.push_str(k);
            out.push('\t');
            out.push_str(v);
            out.push('\n');
        }
        out.into_bytes()
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 1024 * 1024 {
            return Err("settings_too_large".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "settings_utf8")?;
        let mut lines = text.lines();
        let header = lines.next().ok_or("settings_header")?;
        let revision = header
            .strip_prefix("BurstPeer-settings\t1\t")
            .ok_or("settings_schema")?
            .parse()
            .map_err(|_| "settings_revision")?;
        let mut result = Self::default();
        let mut seen = std::collections::BTreeSet::new();
        for line in lines {
            let (k, v) = line.split_once('\t').ok_or("settings_row")?;
            if !seen.insert(k) {
                return Err("duplicate_setting".into());
            }
            result.set(k, v, None)?;
        }
        result.revision = revision;
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_roundtrip_and_revision() {
        let mut s = Settings::default();
        s.set("transfer.download_mode", "blocked", Some(0)).unwrap();
        assert!(s.set("transfer.upload_mode", "blocked", Some(0)).is_err());
        assert_eq!(
            Settings::decode(&s.encode())
                .unwrap()
                .get("transfer.download_mode"),
            Some("blocked")
        );
    }
    #[test]
    fn rejects_secret_proxy_invalid_ranges_and_unknown() {
        let mut s = Settings::default();
        for (k, v) in [
            ("network.proxy", "socks5://user:password@host"),
            ("api.port", "0"),
            ("stats.trace_max_bytes", "-1"),
            ("unregistered", "x"),
            ("geo.dataset_path", "bad\npath"),
        ] {
            assert!(s.set(k, v, None).is_err());
        }
    }
    #[test]
    fn ordinary_settings_never_claim_applied() {
        let s = Settings::default();
        assert_eq!(s.get("api.enabled"), Some("false"));
        assert_eq!(s.get("extensions.python_enabled"), Some("false"));
        assert_eq!(s.get("network.upnp"), Some("false"));
    }
    #[test]
    fn state_colors_accept_rgb_and_reject_invalid_or_injected_values() {
        let mut settings = Settings::default();
        settings.set("colors.error", "#12ABef", None).unwrap();
        for value in [
            "red",
            "123456",
            "#12345g",
            "#12345678",
            "#12\n456",
            "#è1234",
        ] {
            assert!(
                settings.set("colors.error", value, None).is_err(),
                "{value}"
            );
        }
        let restored = Settings::decode(&settings.encode()).unwrap();
        assert_eq!(restored.get("colors.error"), Some("#12ABef"));
    }
}
