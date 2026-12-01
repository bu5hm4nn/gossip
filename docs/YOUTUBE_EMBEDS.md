# Inline YouTube playback in Gossip

## Prior art (2026-11-28)

- [Ferrite](https://github.com/OlaProeis/Ferrite/blob/master/docs/technical/markdown/video-embeds.md) already embeds YouTube in a scrolling egui Markdown preview. Its [renderer](https://github.com/OlaProeis/Ferrite/blob/master/src/markdown/video_render.rs) places a Wry child view over an egui slot. It hides the player when partly clipped or covered by egui UI, rather than resizing the iframe. A thumbnail remains underneath. Ferrite documents a relay page for YouTube Error 153; we did not reproduce this on macOS.
- [egui `EmbeddedView`](https://github.com/emilk/egui/pull/8854) reports the full and visible rectangles to the host, and [a follow-up](https://github.com/emilk/egui/pull/8945) synchronizes egui's Metal frames with native view movement. These are not in Gossip's pinned eframe 0.31.1. The host still owns native clipping.
- [Rerun's `egui_webview`](https://github.com/rerun-io/egui_crates/tree/main/crates/egui_webview) renders offscreen CEF into egui textures. It gets egui clipping and layering but adds a Chromium runtime. [ytmini](https://github.com/dennissoftman/ytmini) renders with libmpv, but resolves YouTube streams rather than using the official player. Neither is the starting point for Gossip.

## Shared player on Apple Silicon macOS

`egui-webview/` owns the inline widget and native lifecycle. Gossip owns media
policy, visibility, and Play intent. One `WKWebView` plays both YouTube embeds
and direct videos; see [Installation](INSTALLATION.md#video-playback) for
other platforms and the optional legacy direct-video backend.

YouTube thumbnails load as eligible cards enter view when Gossip is online and
Fetch Media is enabled. Direct messages keep ordinary YouTube links. Playback
starts only after clicking a fully visible card. When a player scrolls out of
view, the webview is parked off-screen, paused, and captured before being hidden
or reused. The card remembers its position and shows a snapshot of the native
controls. Click Resume to play again. YouTube may resume near a keyframe because
its [`start` parameter](https://developers.google.com/youtube/player_parameters#start)
uses whole seconds. Leaving the feed unloads playback.

Run `cargo test -p egui-webview` for offline tests or `cargo run -p egui-webview-demo`
for a feed containing an MP4 and a YouTube embed. Gossip routes wheel and trackpad
events over the player to the feed; the demo exposes this as **Scroll feed over video**.

Unlike Ferrite's relay, start with the direct embed request and the `Referer` header based on Gossip's macOS bundle identifier. This follows [YouTube's documented macOS approach](https://developers.google.com/youtube/terms/required-minimum-functionality). A native webview is not an egui texture. If fully visible only is too limiting, investigate a clipping AppKit container before upgrading eframe or adding CEF.

### Automated native lifecycle test

On an unlocked Apple Silicon desktop running macOS 12 or newer:

```sh
cargo run --locked -p egui-webview --features native-e2e --bin egui-webview-e2e
```

This test exercises the standalone `YouTubePlayer`, not Gossip's shared `FeedPlayer`. It opens one temporary window and closes it with a nonzero exit on failure. It uses a local, muted HTML media fixture in real `WKWebView` child views. It checks duplicate slots, scroll clipping and independent visibility, restore at the same position without resuming playback, native resize, hidden-view eviction and paused recreation at a saved nonzero position, and closing one slot without closing the other. No network, screen recording, or Accessibility permission is needed. This checks native view and media state, not screen pixels or live YouTube. Use the demo for the live provider and physical wheel/trackpad smoke tests below.

### Frozen controls pixel test

On an unlocked macOS desktop with Screen Recording permission, run the shared
player against live media. The test captures only its own window and saves the
paused live player and frozen card as PNGs for comparison. It checks the video
area and bottom controls separately; the centered Resume label is excluded.

```sh
captures=$(mktemp -d)
cargo build --locked -p egui-webview --features native-e2e,shared-player --bin egui-webview-e2e
EGUI_CAPTURE_OUTPUT="$captures/youtube" ./target/debug/egui-webview-e2e --capture-controls
EGUI_CAPTURE_OUTPUT="$captures/mp4" EGUI_LOCAL_MP4=/path/to/fixture.mp4 \
  ./target/debug/egui-webview-e2e --capture-controls
```

Add `--scroll-out` after `--capture-controls` (with a fresh output directory) to
scroll the original post out of view before switching and then scroll back to
inspect its frozen card. For MP4, use `--scroll-while-playing` instead. This
moves the real pointer out of the player, posts a mouse-moved event (which may
require Accessibility permission), and verifies with window captures that the
controls auto-hid during playback before scrolling. Use a
static-image clip at least 12 seconds long so the pixel comparison measures the
controls rather than changes in the video. Set `EGUI_YOUTUBE_URL` to test a
different embed. The test requires network access for the second post.

### Native smoke test (manual)

1. Start the demo and confirm the thumbnails load but no player loads automatically. With the slot fully on screen, click the thumbnail once and confirm the video starts without pressing Play again. Repeat in the packaged Gossip app to verify the `Referer` works without Error 153. Check the player's **Watch on YouTube** action and the thumbnail context menu fallback for a video that blocks embeds.
2. Let the MP4 controls hide, then scroll the player out of view. Audio should stop. Scroll back: the frozen card should show native controls, and clicking Resume should continue near the previous position. Try wheel and trackpad input with **Scroll feed over video** off and on.
3. Switch between the MP4 and YouTube cards and check that the demo's native-view count stays at one. Open **Test menu**, toggle **Show feed**, and resize or zoom the window. Verify the native view never covers egui controls or gets out of sync with its slot.
