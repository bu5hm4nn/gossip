use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::mpsc;
use std::time::Duration;

use egui::{ColorImage, Context, TextureHandle};
use reqwest::blocking::Client;
use serde::Deserialize;
use url::Url;

const CACHE_CAPACITY: usize = 12;
const MAX_METADATA_BYTES: usize = 64 * 1024;
const MAX_THUMBNAIL_BYTES: usize = 1024 * 1024;

/// YouTube's oEmbed metadata. Provider HTML is deliberately ignored.
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct YouTubeMetadata {
    pub title: String,
    pub author_name: Option<String>,
    pub author_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub thumbnail_width: Option<u32>,
    pub thumbnail_height: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub(crate) struct Preview {
    pub metadata: YouTubeMetadata,
    pub texture: Option<TextureHandle>,
}

type DownloadedPreview = Option<(YouTubeMetadata, Option<ColorImage>)>;

#[derive(Default)]
pub(crate) struct Previews {
    cache: VecDeque<(String, Option<Preview>)>,
    queued: VecDeque<String>,
    in_flight: Option<(String, mpsc::Receiver<DownloadedPreview>)>,
}

impl Previews {
    pub fn begin_pass(&mut self) {
        // Only start requests for cards seen on the current pass. An in-flight
        // request may finish and populate the cache after its card scrolls away.
        self.queued.clear();
    }

    pub fn get(&self, video: &str) -> Option<&Preview> {
        self.cache.iter().find(|(id, _)| id == video)?.1.as_ref()
    }

    pub fn request(&mut self, video: &str) {
        if self.cache.iter().any(|(id, _)| id == video)
            || self.in_flight.as_ref().is_some_and(|(id, _)| id == video)
            || self.queued.iter().any(|id| id == video)
        {
            return;
        }
        if self.queued.len() >= CACHE_CAPACITY {
            self.queued.pop_front();
        }
        self.queued.push_back(video.to_owned());
    }

    pub fn update(&mut self, ctx: &Context) {
        if let Some((id, rx)) = self.in_flight.take() {
            match rx.try_recv() {
                Ok(result) => {
                    let preview = result.map(|(metadata, thumbnail)| Preview {
                        metadata,
                        texture: thumbnail.map(|image| {
                            ctx.load_texture(format!("youtube-{id}"), image, Default::default())
                        }),
                    });
                    self.insert(id, preview);
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.in_flight = Some((id, rx));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.insert(id, None),
            }
        }

        let Some(video) = self.queued.pop_front() else {
            return;
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let id = video.clone();
        let ctx = ctx.clone();
        let worker = std::thread::Builder::new()
            .name("youtube-preview".into())
            .spawn(move || {
                let _ = tx.send(download_preview(&id));
                ctx.request_repaint();
            });
        match worker {
            Ok(_) => self.in_flight = Some((video, rx)),
            Err(err) => {
                tracing::warn!(%err, "Could not start YouTube preview worker");
                self.insert(video, None);
            }
        }
    }

    fn insert(&mut self, id: String, preview: Option<Preview>) {
        if self.cache.len() >= CACHE_CAPACITY {
            self.cache.pop_front();
        }
        self.cache.push_back((id, preview));
    }
}

fn oembed_url(id: &str) -> Url {
    let mut endpoint = Url::parse("https://www.youtube.com/oembed").unwrap();
    endpoint
        .query_pairs_mut()
        .append_pair("url", &format!("https://www.youtube.com/watch?v={id}"))
        .append_pair("format", "json");
    endpoint
}

fn allowed_thumbnail_url(url: &str) -> Option<Url> {
    let url = Url::parse(url).ok()?;
    (url.scheme() == "https"
        && matches!(url.host_str()?, "i.ytimg.com" | "img.youtube.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn download_preview(id: &str) -> DownloadedPreview {
    // No auth, cookies, raw note URL, or redirects. Only request the canonical video ID.
    let client = Client::builder()
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let body = get_limited(&client, oembed_url(id), MAX_METADATA_BYTES)?;
    let metadata: YouTubeMetadata = serde_json::from_slice(&body).ok()?;
    let thumbnail = metadata
        .thumbnail_url
        .as_deref()
        .and_then(allowed_thumbnail_url)
        .and_then(|url| get_limited(&client, url, MAX_THUMBNAIL_BYTES))
        .and_then(|body| decode_thumbnail(&body));
    Some((metadata, thumbnail))
}

fn get_limited(client: &Client, url: Url, limit: usize) -> Option<Vec<u8>> {
    let response = client.get(url).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    read_limited(response, limit).ok()
}

fn read_limited(input: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    input.take(limit as u64 + 1).read_to_end(&mut body)?;
    if body.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "YouTube preview response too large",
        ));
    }
    Ok(body)
}

fn decode_thumbnail(body: &[u8]) -> Option<ColorImage> {
    let mut reader = image::ImageReader::new(io::Cursor::new(body))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        &rgba,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_slots_share_a_preview_request() {
        let mut previews = Previews::default();
        previews.request("dQw4w9WgXcQ");
        previews.request("dQw4w9WgXcQ");
        previews.request("abcdefghijk");
        assert_eq!(previews.queued.len(), 2);
        assert_eq!(previews.queued.front().unwrap(), "dQw4w9WgXcQ");
    }

    #[test]
    fn metadata_ignores_html_and_retains_display_fields() {
        let body = br#"{"title":"Example","author_name":"Example author","author_url":"https://www.youtube.com/@example","html":"<iframe></iframe>","width":356,"height":200,"thumbnail_url":"https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg","thumbnail_width":480,"thumbnail_height":360}"#;
        let metadata: YouTubeMetadata = serde_json::from_slice(body).unwrap();
        assert_eq!(metadata.title, "Example");
        assert_eq!(metadata.author_name.as_deref(), Some("Example author"));
        assert_eq!(metadata.thumbnail_width, Some(480));
        assert!(allowed_thumbnail_url(metadata.thumbnail_url.as_deref().unwrap()).is_some());
    }

    #[test]
    fn fetch_targets_are_restricted_and_size_is_bounded() {
        let url = oembed_url("dQw4w9WgXcQ");
        assert_eq!(url.host_str(), Some("www.youtube.com"));
        assert_eq!(url.path(), "/oembed");
        assert!(url
            .query_pairs()
            .any(|(key, value)| key == "url"
                && value == "https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        for untrusted in [
            "http://i.ytimg.com/thumb.jpg",
            "https://i.ytimg.com.example.org/thumb.jpg",
            "https://i.ytimg.com@localhost/thumb.jpg",
            "https://i.ytimg.com:8080/thumb.jpg",
        ] {
            assert!(allowed_thumbnail_url(untrusted).is_none());
        }
        assert!(read_limited(&b"abcd"[..], 3).is_err());
        assert_eq!(read_limited(&b"abcd"[..], 4).unwrap(), b"abcd");
    }
}
