use super::*;

pub(super) const STATE_COLORS: &[(&str, &str, &str, &str)] = &[
    ("colors.running", "Avviato", "Running", "#2E8FDC"),
    (
        "colors.downloading",
        "In download",
        "Downloading",
        "#2BA846",
    ),
    ("colors.stopped", "Fermato", "Stopped", "#7D848E"),
    ("colors.error", "Errore", "Error", "#DD4141"),
    ("colors.checking", "In verifica", "Checking", "#E89623"),
    ("colors.seeding", "In condivisione", "Seeding", "#9268D2"),
    ("colors.completed", "Completato", "Completed", "#239FAD"),
    (
        "colors.metadata",
        "Recupero metadati",
        "Fetching metadata",
        "#368ACC",
    ),
    ("colors.stalled", "In stallo", "Stalled", "#CA9F32"),
];

pub(super) fn parse_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ])
}
fn state_key(t: &TorrentRow) -> &'static str {
    let s = t.state.to_ascii_lowercase();
    if t.error.is_some() || s.contains("error") {
        "colors.error"
    } else if s.contains("checking") {
        "colors.checking"
    } else if s.contains("stopped") || s.contains("paused") {
        "colors.stopped"
    } else if s.contains("seeding") {
        "colors.seeding"
    } else if t.selected_bytes > 0 && t.selected_verified_bytes >= t.selected_bytes {
        "colors.completed"
    } else if s.contains("metadata") {
        "colors.metadata"
    } else if s.contains("stalled") {
        "colors.stalled"
    } else if s.contains("downloading") {
        "colors.downloading"
    } else {
        "colors.running"
    }
}
impl Desktop {
    pub(super) fn configured_state_color(&self, state: &str) -> Option<Color32> {
        self.snapshot
            .settings
            .iter()
            .find(|s| s.key == format!("colors.{state}"))
            .and_then(|s| parse_color(&s.requested_value))
            .map(|rgb| Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
    }
    pub(super) fn torrent_display_color(&self, ui: &egui::Ui, t: &TorrentRow) -> Color32 {
        let key = state_key(t);
        if let Some(rgb) = self
            .snapshot
            .settings
            .iter()
            .find(|s| s.key == key)
            .and_then(|s| parse_color(&s.requested_value))
        {
            return Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        }
        let rgb = parse_color(STATE_COLORS.iter().find(|r| r.0 == key).unwrap().3).unwrap();
        let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        if ui.visuals().dark_mode {
            c.gamma_multiply(1.3)
        } else {
            c.gamma_multiply(0.82)
        }
    }
}
