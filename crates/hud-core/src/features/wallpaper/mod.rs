//! How bright the desktop wallpaper is, so the dashboard's music glow can suit what shows through
//! the see-through window (a glowing light over a dark desktop, rich colour over a bright one).
//!
//! The brightness is the mean perceptual lightness of the wallpaper: per pixel, sRGB is made linear,
//! weighted to relative luminance Y (Rec. 709), turned into CIE L*, and L* / 100 is averaged over a
//! thumbnail of at most 64 px. 0 is black, 1 is white, an even half-white half-black image is 0.5.

use super::{Feature, Stop};
use crate::api::{blocking, AppState};
use crate::runtime::stopped;
use async_trait::async_trait;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};
use tokio::task::JoinHandle;

/// The last wallpaper brightness found, shared with `/api/state` (`None` = unknown).
pub type Luma = Arc<RwLock<Option<f64>>>;

/// How often the wallpaper is looked up again.
pub const REFRESH: Duration = Duration::from_secs(60);

const MAX_SIDE: u32 = 64;

/// Mean perceptual lightness (L* / 100, 0..1) of a PNG or JPEG; `None` when it does not decode.
pub fn luma_of_image(bytes: &[u8]) -> Option<f64> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        img.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let n = rgb.pixels().len();
    if n == 0 {
        return None;
    }
    let sum: f64 = rgb
        .pixels()
        .map(|p| {
            let [r, g, b] = p.0.map(linear);
            lightness(0.2126 * r + 0.7152 * g + 0.0722 * b)
        })
        .sum();
    Some((sum / n as f64).clamp(0.0, 1.0))
}

/// sRGB channel (0..255) to linear light (0..1).
fn linear(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Relative luminance Y (0..1) to CIE L* / 100.
fn lightness(y: f64) -> f64 {
    let l = if y > 216.0 / 24389.0 {
        116.0 * y.cbrt() - 16.0
    } else {
        y * 24389.0 / 27.0
    };
    l / 100.0
}

/// Keeps [`Luma`] up to date: each [`Refresher::tick`] resolves the wallpaper again and decodes it
/// only when the path or its modification time changed. Failures leave `None` and are logged once per kind.
pub struct Refresher {
    resolve: Box<dyn Fn() -> Option<PathBuf> + Send>,
    luma: Luma,
    log: Box<dyn Fn(&str) + Send>,
    seen: Option<(PathBuf, Option<SystemTime>)>,
    logged: HashSet<&'static str>,
    /// How many times an image was decoded (for tests).
    pub decodes: usize,
}

impl Refresher {
    pub fn new(
        resolve: impl Fn() -> Option<PathBuf> + Send + 'static,
        luma: Luma,
        log: impl Fn(&str) + Send + 'static,
    ) -> Self {
        Refresher {
            resolve: Box::new(resolve),
            luma,
            log: Box::new(log),
            seen: None,
            logged: HashSet::new(),
            decodes: 0,
        }
    }

    /// One look at the wallpaper (blocking: file reads and decoding).
    pub fn tick(&mut self) {
        let Some(path) = (self.resolve)() else {
            return self.fail("no wallpaper image found");
        };
        let mtime = match std::fs::metadata(&path) {
            Ok(m) => m.modified().ok(),
            Err(_) => return self.fail("wallpaper image unreadable"),
        };
        let now = Some((path, mtime));
        if now == self.seen {
            return;
        }
        let bytes = match std::fs::read(&now.as_ref().expect("set above").0) {
            Ok(b) => b,
            Err(_) => return self.fail("wallpaper image unreadable"),
        };
        self.seen = now;
        self.decodes += 1;
        match luma_of_image(&bytes) {
            Some(l) => self.set(Some(l)),
            None => {
                self.set(None);
                self.note("wallpaper image does not decode");
            }
        }
    }

    fn fail(&mut self, kind: &'static str) {
        self.seen = None;
        self.set(None);
        self.note(kind);
    }

    fn note(&mut self, kind: &'static str) {
        if self.logged.insert(kind) {
            (self.log)(&format!("wallpaper brightness: {kind}"));
        }
    }

    fn set(&self, v: Option<f64>) {
        *self.luma.write().unwrap_or_else(|e| e.into_inner()) = v;
    }
}

/// How bright the wallpaper is, for the glass; looked up again every minute (decoded only when it changed).
pub struct Wallpaper {
    pub home: PathBuf,
}

#[async_trait]
impl Feature for Wallpaper {
    fn start(&self, core: &Arc<AppState>, stop: &Stop) -> Vec<JoinHandle<()>> {
        let (home, log, stop) = (self.home.clone(), core.paths.hud_log.clone(), stop.clone());
        let mut refresher = Refresher::new(move || crate::platform::wallpaper(&home), core.wallpaper.clone(), move |line| crate::logs::append_capped(&log, line));
        vec![tokio::spawn(async move {
            loop {
                let ticked = blocking(move || {
                    refresher.tick();
                    refresher
                });
                match ticked.await {
                    Some(r) => refresher = r,
                    None => break,
                }
                tokio::select! {
                    _ = stopped(stop.clone()) => break,
                    _ = tokio::time::sleep(REFRESH) => {}
                }
            }
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, ImageFormat, Rgb};
    use std::io::Cursor;
    use std::sync::Mutex;

    fn encode(img: &ImageBuffer<Rgb<u8>, Vec<u8>>, f: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, f).unwrap();
        out.into_inner()
    }
    fn solid(w: u32, h: u32, v: u8) -> ImageBuffer<Rgb<u8>, Vec<u8>> {
        ImageBuffer::from_pixel(w, h, Rgb([v, v, v]))
    }

    #[test]
    fn white_is_one_black_is_zero() {
        let w = luma_of_image(&encode(&solid(8, 8, 255), ImageFormat::Png)).unwrap();
        let b = luma_of_image(&encode(&solid(8, 8, 0), ImageFormat::Png)).unwrap();
        assert!((w - 1.0).abs() < 1e-6, "{w}");
        assert!(b.abs() < 1e-6, "{b}");
    }

    #[test]
    fn half_white_half_black_is_half() {
        let img = ImageBuffer::from_fn(64, 64, |x, _| Rgb(if x < 32 { [255; 3] } else { [0; 3] }));
        let l = luma_of_image(&encode(&img, ImageFormat::Png)).unwrap();
        assert!((l - 0.5).abs() < 1e-6, "{l}");
    }

    #[test]
    fn mid_grey_jpeg_is_perceptual_middle_and_big_images_shrink() {
        // sRGB 119 is L* 50; a big JPEG goes through the thumbnail path
        let l = luma_of_image(&encode(&solid(400, 300, 119), ImageFormat::Jpeg)).unwrap();
        assert!((l - 0.50).abs() < 0.01, "{l}");
    }

    #[test]
    fn colour_uses_rec709_weights() {
        let g = luma_of_image(&encode(
            &ImageBuffer::from_pixel(4, 4, Rgb([0, 255, 0])),
            ImageFormat::Png,
        ))
        .unwrap();
        let b = luma_of_image(&encode(
            &ImageBuffer::from_pixel(4, 4, Rgb([0, 0, 255])),
            ImageFormat::Png,
        ))
        .unwrap();
        // L* of Y = 0.7152 and Y = 0.0722
        assert!((g - 0.8774).abs() < 0.002, "{g}");
        assert!((b - 0.3230).abs() < 0.002, "{b}");
    }

    #[test]
    fn junk_is_none() {
        assert_eq!(luma_of_image(b"not an image"), None);
        assert_eq!(luma_of_image(&[]), None);
    }

    #[test]
    fn refresher_decodes_only_on_change_and_logs_failures_once() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.png"), dir.path().join("b.png"));
        std::fs::write(&a, encode(&solid(4, 4, 255), ImageFormat::Png)).unwrap();
        std::fs::write(&b, b"broken").unwrap();
        let pick: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(Some(a.clone())));
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let luma: Luma = Arc::default();
        let (p, l) = (pick.clone(), lines.clone());
        let mut r = Refresher::new(
            move || p.lock().unwrap().clone(),
            luma.clone(),
            move |s| l.lock().unwrap().push(s.to_string()),
        );

        r.tick();
        assert_eq!(*luma.read().unwrap(), Some(1.0));
        r.tick();
        assert_eq!(r.decodes, 1, "same path, same mtime: no second decode");

        // a new file at the same path (modification time moves on)
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&a, encode(&solid(4, 4, 0), ImageFormat::Png)).unwrap();
        let later = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&a)
            .unwrap()
            .set_modified(later)
            .unwrap();
        r.tick();
        assert_eq!(r.decodes, 2);
        assert_eq!(*luma.read().unwrap(), Some(0.0));

        *pick.lock().unwrap() = Some(b.clone());
        r.tick();
        r.tick();
        assert_eq!(*luma.read().unwrap(), None);
        *pick.lock().unwrap() = None;
        r.tick();
        r.tick();
        *pick.lock().unwrap() = Some(dir.path().join("missing.png"));
        r.tick();
        r.tick();
        assert_eq!(*luma.read().unwrap(), None);
        let lines = lines.lock().unwrap().clone();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(
            lines
                .iter()
                .all(|l| !l.contains(dir.path().to_str().unwrap())),
            "kinds only, no paths: {lines:?}"
        );
    }
}
