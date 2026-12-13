//! Offline world outlines from Natural Earth 1:110m; no network or IP lookups.
//! See assets/NATURAL_EARTH.md for provenance and the source blob digests.
use crate::model::MapViewport;
use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke};
use std::{collections::BTreeMap, sync::OnceLock};

const LAND: &str = include_str!("../assets/world_land_centidegrees.txt");
const ANCHORS: &str = include_str!("../assets/country_label_anchors.csv");
type Ring = Vec<(f64, f64)>;

fn rings() -> &'static [Ring] {
    static RINGS: OnceLock<Vec<Ring>> = OnceLock::new();
    RINGS.get_or_init(|| {
        let mut rings = Vec::new();
        let mut ring = Vec::new();
        for line in LAND.lines() {
            if line.starts_with('#') {
                continue;
            }
            if line.trim().is_empty() {
                if ring.len() > 1 {
                    rings.push(std::mem::take(&mut ring));
                }
                continue;
            }
            if let Some((lon, lat)) = line.split_once(',') {
                if let (Ok(lon), Ok(lat)) = (lon.parse::<i32>(), lat.parse::<i32>()) {
                    if (-18000..=18000).contains(&lon) && (-9000..=9000).contains(&lat) {
                        ring.push((lon as f64 / 100.0, lat as f64 / 100.0));
                    }
                }
            }
        }
        if ring.len() > 1 {
            rings.push(ring);
        }
        rings
    })
}

/// Paint recognizable world coastlines in the same projection as peer markers.
/// The caller paints the ocean/background and graticule first. This operation
/// clips to the map rect and never joins polygons across the antimeridian.
pub(crate) fn paint(painter: &Painter, rect: Rect, viewport: MapViewport) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let stroke = Stroke::new(1.15_f32, Color32::from_rgb(112, 158, 177));
    for ring in rings() {
        for segment in ring.windows(2) {
            if (segment[1].0 - segment[0].0).abs() > 180.0 {
                continue;
            }
            let project = |(lon, lat): (f64, f64)| {
                viewport
                    .project(lat, lon, rect.width() as f64, rect.height() as f64)
                    .map(|(x, y)| Pos2::new(rect.left() + x as f32, rect.top() + y as f32))
            };
            if let (Some(a), Some(b)) = (project(segment[0]), project(segment[1])) {
                painter.line_segment([a, b], stroke);
            }
        }
    }
}

/// Return (latitude, longitude) of a cartographic COUNTRY LABEL anchor.
/// This represents a country for country-only GeoIP records; it MUST NOT be
/// described as the peer's city, location precision, or actual coordinates.
/// Small territories absent at 1:110m deliberately return None.
pub(crate) fn country_anchor(code: &str) -> Option<(f64, f64)> {
    if code.len() != 2 || !code.bytes().all(|v| v.is_ascii_uppercase()) {
        return None;
    }
    static LOCATIONS: OnceLock<BTreeMap<&'static str, (f64, f64)>> = OnceLock::new();
    LOCATIONS
        .get_or_init(|| {
            let mut locations = BTreeMap::new();
            for line in ANCHORS.lines().filter(|line| !line.starts_with('#')) {
                let mut fields = line.split(',');
                if let (Some(code), Some(lon), Some(lat)) =
                    (fields.next(), fields.next(), fields.next())
                {
                    if let (Ok(lon), Ok(lat)) = (lon.parse::<f64>(), lat.parse::<f64>()) {
                        locations.insert(code, (lat, lon));
                    }
                }
            }
            locations
        })
        .get(code)
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_world_asset_has_expected_geometry_and_bounds() {
        assert_eq!(rings().len(), 128);
        assert_eq!(rings().iter().map(Vec::len).sum::<usize>(), 5143);
        assert!(
            rings()
                .iter()
                .flatten()
                .any(|(lon, lat)| *lon < -170.0 && *lat > 60.0)
        );
        assert!(rings().iter().flatten().any(|(_, lat)| *lat < -80.0));
        assert!(
            rings().iter().flatten().all(|(lon, lat)| {
                (-180.0..=180.0).contains(lon) && (-90.0..=90.0).contains(lat)
            })
        );
    }

    #[test]
    fn country_anchor_is_coarse_and_unknown_never_gets_a_fake_position() {
        let (lat, lon) = country_anchor("IT").unwrap();
        assert!((35.0..=48.0).contains(&lat) && (6.0..=19.0).contains(&lon));
        assert!(country_anchor("ZZ").is_none());
        assert!(country_anchor("it").is_none());
        assert!(country_anchor("127.0.0.1").is_none());
    }
}
