//! Interactive OSM tiles only; seven-day disk cache, no prefetch or peer IPs.
use crate::model::MapViewport;
use eframe::egui::{self, Color32, Pos2, Rect, TextureHandle, Vec2};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant, SystemTime},
};

type Key = (u32, u32, u32);
type TileResult = (Key, Result<egui::ColorImage, String>);

#[derive(Default)]
pub(crate) struct MapTiles {
    worker: Option<(mpsc::SyncSender<Key>, mpsc::Receiver<TileResult>)>,
    visible: Arc<Mutex<BTreeSet<Key>>>,
    textures: BTreeMap<Key, (TextureHandle, u64)>,
    pending: BTreeMap<Key, Instant>,
    failed: BTreeMap<Key, Instant>,
    frame: u64,
    pub error: Option<String>,
}

impl MapTiles {
    fn start(&mut self, ctx: &egui::Context) {
        if self.worker.is_some() || cfg!(test) {
            return;
        }
        let (sender, jobs) = mpsc::sync_channel::<Key>(64);
        let (results, receiver) = mpsc::sync_channel(64);
        let visible = self.visible.clone();
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("burstpeer-map-tiles".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                let Ok(client) = reqwest::Client::builder()
                    .user_agent("flowpeer/0.1.0 desktop map")
                    .timeout(Duration::from_secs(8))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                else {
                    return;
                };
                let cache = std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("flowpeer/map-cache");
                let _ = std::fs::create_dir_all(&cache);
                while let Ok(key) = jobs.recv() {
                    if !visible.lock().is_ok_and(|set| set.contains(&key)) {
                        continue;
                    }
                    let result = runtime.block_on(load(&client, &cache, key));
                    if results.send((key, result)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                runtime.shutdown_timeout(Duration::from_millis(100));
            });
        if started.is_ok() {
            self.worker = Some((sender, receiver));
        }
    }

    pub fn paint(&mut self, ui: &egui::Ui, rect: Rect, view: MapViewport) {
        self.start(ui.ctx());
        self.frame += 1;
        if let Some((_, receiver)) = &self.worker {
            while let Ok((key, result)) = receiver.try_recv() {
                self.pending.remove(&key);
                match result {
                    Ok(image) => {
                        self.error = None;
                        self.textures.insert(
                            key,
                            (
                                ui.ctx().load_texture(
                                    format!("map/{key:?}"),
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ),
                                self.frame,
                            ),
                        );
                    }
                    Err(error) => {
                        self.error = Some(error);
                        self.failed.insert(key, Instant::now());
                    }
                }
            }
        }
        self.pending
            .retain(|_, t| t.elapsed() < Duration::from_secs(12));
        self.failed
            .retain(|_, t| t.elapsed() < Duration::from_secs(60));
        let world = rect.width() as f64 * view.zoom;
        let z = (world / 256.0).log2().floor().clamp(0.0, 19.0) as u32;
        let n = 1_u32 << z;
        let side = world / n as f64;
        let left = rect.center().x as f64 - world / 2.0 + view.pan_x * rect.width() as f64;
        let top = rect.center().y as f64 - world / 2.0 + view.pan_y * rect.height() as f64;
        let x0 = ((rect.left() as f64 - left) / side).floor().max(0.0) as u32;
        let y0 = ((rect.top() as f64 - top) / side).floor().max(0.0) as u32;
        let x1 = ((rect.right() as f64 - left) / side)
            .ceil()
            .max(0.0)
            .min(n as f64) as u32;
        let y1 = ((rect.bottom() as f64 - top) / side)
            .ceil()
            .max(0.0)
            .min(n as f64) as u32;
        let keys: BTreeSet<_> = (x0.min(n)..x1)
            .flat_map(|x| (y0.min(n)..y1).map(move |y| (z, x, y)))
            .collect();
        if let Ok(mut visible) = self.visible.lock() {
            *visible = keys.clone();
        }
        let painter = ui.painter().with_clip_rect(rect);
        for key @ (_, x, y) in keys {
            let tile_rect = Rect::from_min_size(
                Pos2::new(
                    (left + x as f64 * side) as f32,
                    (top + y as f64 * side) as f32,
                ),
                Vec2::splat(side as f32),
            );
            if let Some((texture, frame)) = self.textures.get_mut(&key) {
                *frame = self.frame;
                painter.image(
                    texture.id(),
                    tile_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    if ui.visuals().dark_mode {
                        Color32::from_gray(180)
                    } else {
                        Color32::WHITE
                    },
                );
            } else if !self.pending.contains_key(&key) && !self.failed.contains_key(&key) {
                if let Some((sender, _)) = &self.worker {
                    if sender.try_send(key).is_ok() {
                        self.pending.insert(key, Instant::now());
                    }
                }
            }
        }
        while self.textures.len() > 160 {
            let oldest = self
                .textures
                .iter()
                .min_by_key(|(_, (_, f))| *f)
                .map(|(key, _)| *key);
            if let Some(key) = oldest {
                self.textures.remove(&key);
            }
        }
    }
}

async fn load(
    client: &reqwest::Client,
    cache: &std::path::Path,
    (z, x, y): Key,
) -> Result<egui::ColorImage, String> {
    let path = cache.join(format!("{z}-{x}-{y}.png"));
    let stamp = path.with_extension("stamp");
    let fresh = std::fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < Duration::from_secs(7 * 86400));
    let cached = std::fs::read(&path).ok().filter(|b| b.len() <= 1024 * 1024);
    let bytes = if fresh && cached.is_some() {
        cached.unwrap_or_default()
    } else {
        let mut request = client.get(format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png"));
        if cached.is_some() {
            if let Ok(etag) = std::fs::read_to_string(path.with_extension("etag")) {
                request = request.header(reqwest::header::IF_NONE_MATCH, etag);
            }
            if let Ok(modified) = std::fs::read_to_string(path.with_extension("modified")) {
                request = request.header(reqwest::header::IF_MODIFIED_SINCE, modified);
            }
        }
        let response = request.send().await;
        match response {
            Ok(response)
                if response.status() == reqwest::StatusCode::NOT_MODIFIED && cached.is_some() =>
            {
                let _ = std::fs::write(&stamp, []);
                cached.unwrap_or_default()
            }
            Ok(response) if response.status().is_success() => {
                let etag = response
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let modified = response
                    .headers()
                    .get(reqwest::header::LAST_MODIFIED)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let mut response = response;
                let mut bytes = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| "Cartografia non disponibile")?
                {
                    if bytes.len() + chunk.len() > 1024 * 1024 {
                        return Err("Tessera mappa troppo grande".into());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                decode(&bytes)?;
                if std::fs::write(&path, &bytes).is_ok() {
                    let _ = std::fs::write(&stamp, []);
                    if let Some(etag) = etag {
                        let _ = std::fs::write(path.with_extension("etag"), etag);
                    }
                    if let Some(modified) = modified {
                        let _ = std::fs::write(path.with_extension("modified"), modified);
                    }
                }
                bytes
            }
            _ => cached
                .ok_or("Cartografia online non disponibile; visualizzazione dei confini offline")?,
        }
    };
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    use image::ImageDecoder;
    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|_| "Tessera PNG non valida")?;
    if decoder.dimensions() != (256, 256) {
        return Err("Dimensioni tessera non valide".into());
    }
    let image = image::DynamicImage::from_decoder(decoder)
        .map_err(|_| "Tessera PNG non valida")?
        .into_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [256, 256],
        image.as_raw(),
    ))
}
