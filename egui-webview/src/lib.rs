//! YouTube embeds for egui. The native player is available on Apple Silicon macOS.

use url::Url;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod player;
#[cfg(all(feature = "native-e2e", target_os = "macos", target_arch = "aarch64"))]
#[doc(hidden)]
pub use player::run_native_e2e;
#[cfg(all(
    feature = "shared-player",
    target_os = "macos",
    target_arch = "aarch64"
))]
pub use player::shared_player;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use player::YouTubePlayer;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod preview;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use preview::YouTubeMetadata;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod scroll;

/// Parse only known YouTube URL forms. Never navigate the webview to note content.
pub fn video_id(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let path = url.path();
    let id = match url.host_str()? {
        "youtu.be" => path.strip_prefix('/')?.to_owned(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" => match path {
            "/watch" => url
                .query_pairs()
                .find(|(key, _)| key == "v")?
                .1
                .into_owned(),
            _ => path
                .strip_prefix("/shorts/")
                .or_else(|| path.strip_prefix("/embed/"))?
                .to_owned(),
        },
        _ => return None,
    };
    is_video_id(&id).then_some(id)
}

fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_youtube_links() {
        for link in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=12",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=ignored",
            "https://youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
        ] {
            assert_eq!(
                video_id(&Url::parse(link).unwrap()).as_deref(),
                Some("dQw4w9WgXcQ")
            );
        }
    }

    #[test]
    fn rejects_other_hosts_and_malformed_links() {
        for link in [
            "https://youtube.com.example.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com@example.com/watch?v=dQw4w9WgXcQ",
            "https://user@youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com:8080/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch/extra?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?v=dQw4w9WgXc%2F",
            "https://youtu.be/short",
        ] {
            assert_eq!(video_id(&Url::parse(link).unwrap()), None, "{link}");
        }
    }
}
