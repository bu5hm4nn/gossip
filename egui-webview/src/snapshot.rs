//! Optional AppKit snapshot support for the feed demo and native experiment.

use super::*;
use block2::RcBlock;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_foundation::NSDictionary;

pub(super) type Snapshot = Result<Vec<u8>, &'static str>;

pub(super) fn capture(view: &WebView, ctx: &Context) -> mpsc::Receiver<Snapshot> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let completion = RcBlock::new(move |image: *mut NSImage, _| {
        // SAFETY: WebKit supplies a borrowed image valid during the callback.
        let png = unsafe { image.as_ref() }
            .and_then(NSImage::TIFFRepresentation)
            .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
            .and_then(|rep| {
                // SAFETY: PNG accepts default (empty) encoding properties.
                unsafe {
                    rep.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                }
            })
            .map(|png| png.to_vec())
            .ok_or("WebKit did not return a usable snapshot");
        let _ = tx.send(png);
        ctx.request_repaint();
    });
    // SAFETY: Called from the AppKit main thread; WebKit retains the completion block.
    unsafe {
        view.webview()
            .takeSnapshotWithConfiguration_completionHandler(None, &completion);
    }
    rx
}

/// Copy the video frame without controls at preview resolution. If WebKit
/// protects the video from canvas reads, fall back to a native snapshot.
#[cfg(feature = "shared-player")]
pub(super) struct VideoFrame {
    canvas: Option<mpsc::Receiver<String>>,
    native: Option<mpsc::Receiver<Snapshot>>,
    prefer_native: bool,
}

#[cfg(feature = "shared-player")]
impl VideoFrame {
    pub(super) fn start(view: &WebView, ctx: &Context) -> Self {
        let canvas = Self::canvas(view, ctx);
        let native = canvas.is_none().then(|| capture(view, ctx));
        Self {
            canvas,
            native,
            prefer_native: false,
        }
    }

    /// On an explicit switch capture the entire paused player, including any
    /// controls WebKit paints, rather than just the underlying video frame.
    pub(super) fn start_player(view: &WebView, ctx: &Context) -> Self {
        Self {
            canvas: None,
            native: Some(capture(view, ctx)),
            prefer_native: true,
        }
    }

    fn canvas(view: &WebView, ctx: &Context) -> Option<mpsc::Receiver<String>> {
        const SCRIPT: &str = r#"(() => {
            const video = document.querySelector('video');
            if (!video || video.readyState < 2 || !video.videoWidth) return null;
            try {
                const canvas = document.createElement('canvas');
                const scale = Math.min(1, 480 / Math.max(video.videoWidth, video.videoHeight));
                canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
                canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
                canvas.getContext('2d').drawImage(video, 0, 0, canvas.width, canvas.height);
                return canvas.toDataURL('image/jpeg', 0.75);
            } catch (_) { return null; }
        })()"#;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        view.evaluate_script_with_callback(SCRIPT, move |json| {
            let _ = tx.send(json);
            repaint.request_repaint();
        })
        .ok()?;
        Some(rx)
    }

    /// `None` means pending; `Some(None)` means no usable frame. Do not
    /// start a native snapshot after the view was hidden or moved.
    pub(super) fn poll(
        &mut self,
        visible_view: Option<&WebView>,
        ctx: &Context,
    ) -> Option<Option<image::RgbaImage>> {
        if let Some(rx) = &self.canvas {
            let image = match rx.try_recv() {
                Ok(json) => decode_canvas(&json),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            self.canvas = None;
            if image.is_some() || self.prefer_native {
                return Some(image);
            }
            self.native = visible_view.map(|view| capture(view, ctx));
        }
        let Some(native) = &self.native else {
            return Some(None);
        };
        let image = match native.try_recv() {
            Ok(result) => decode(result).filter(usable),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        self.native = None;
        if image.is_some() || !self.prefer_native {
            return Some(image);
        }
        self.canvas = visible_view.and_then(|view| Self::canvas(view, ctx));
        if self.canvas.is_some() {
            None
        } else {
            Some(None)
        }
    }
}

#[cfg(feature = "shared-player")]
fn decode_canvas(json: &str) -> Option<image::RgbaImage> {
    use base64::Engine as _;
    let url: String = serde_json::from_str(json).ok()?;
    let encoded = url.strip_prefix("data:image/jpeg;base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
        .ok()
        .map(|image| image.to_rgba8())
        .filter(usable)
}

#[cfg(feature = "shared-player")]
fn usable(image: &image::RgbaImage) -> bool {
    let (lit, samples) = interior_coverage(image);
    lit * 20 > samples
}

pub(super) fn decode(result: Snapshot) -> Option<image::RgbaImage> {
    image::load_from_memory_with_format(&result.ok()?, image::ImageFormat::Png)
        .ok()
        .map(|image| image.to_rgba8())
}

pub(super) fn interior_coverage(image: &image::RgbaImage) -> (usize, usize) {
    let (w, h) = image.dimensions();
    let mut lit = 0;
    let mut samples = 0;
    for y in (h / 4..3 * h / 4).step_by(4) {
        for x in (w / 4..3 * w / 4).step_by(4) {
            samples += 1;
            if image.get_pixel(x, y).0[..3]
                .iter()
                .any(|&channel| channel > 16)
            {
                lit += 1;
            }
        }
    }
    (lit, samples)
}

pub(super) fn texture(ctx: &Context, image: &image::RgbaImage) -> egui::TextureHandle {
    let pixels = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    ctx.load_texture("frozen webview", pixels, egui::TextureOptions::LINEAR)
}
