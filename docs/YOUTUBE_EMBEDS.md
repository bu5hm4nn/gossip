# Inline YouTube playback in Gossip

## Prior art (2026-11-28)

- [Ferrite](https://github.com/OlaProeis/Ferrite/blob/master/docs/technical/markdown/video-embeds.md) already embeds YouTube in a scrolling egui Markdown preview. Its [renderer](https://github.com/OlaProeis/Ferrite/blob/master/src/markdown/video_render.rs) places a Wry child view over an egui slot. It hides the player when partly clipped or covered by egui UI, rather than resizing the iframe. A thumbnail remains underneath. Ferrite documents a relay page for YouTube Error 153; we did not reproduce this on macOS.
- [egui `EmbeddedView`](https://github.com/emilk/egui/pull/8854) reports the full and visible rectangles to the host, and [a follow-up](https://github.com/emilk/egui/pull/8945) synchronizes egui's Metal frames with native view movement. These are not in Gossip's pinned eframe 0.31.1. The host still owns native clipping.
- [Rerun's `egui_webview`](https://github.com/rerun-io/egui_crates/tree/main/crates/egui_webview) renders offscreen CEF into egui textures. It gets egui clipping and layering but adds a Chromium runtime. [ytmini](https://github.com/dennissoftman/ytmini) renders with libmpv, but resolves YouTube streams rather than using the official player. Neither is the starting point for Gossip.

## macOS spike

`egui-youtube/` is a standalone workspace crate, patterned after the sibling `../egui-video` library. It owns the widget and native lifecycle; Gossip owns the privacy policy and where the widget is used. Run `cargo test -p egui-youtube` for offline parser and egui layout tests, or `cargo run -p egui-youtube-demo` for the minimal scrollable app. The demo has two occurrences of the same URL, a menu, and a page toggle for end-to-end checks. Thumbnails load as cards come into view. The webview is not created until you click a card.

Run `cargo run -p gossip` on Apple Silicon macOS. The widget is built automatically for `aarch64-apple-darwin`; other targets keep normal YouTube links. It does not change direct media playback via `egui-video`. Each activated link occurrence has its own player, including copies of the same video in different reposts. Only the thumbnail and metadata are shared by video ID. The widget fetches YouTube's oEmbed JSON and its thumbnail in the background when the card enters view, keyed by the canonical video ID. Gossip only enables these cards when Fetch Media is enabled and the app is online. Direct messages keep the normal link instead of fetching a preview. Clicking a fully visible thumbnail loads the player and requests playback in the same rectangle. Autoplay is only requested for that initial click, not when the player returns after scrolling. There are no separate load or browser links in the feed; the player's **Watch on YouTube** action can open the same video's canonical URL, and the thumbnail context menu offers a browser fallback. The in-memory cache also exposes the title, author and dimensions through `YouTubePlayer::metadata`; it never uses the returned iframe HTML.

Narrow, clipped, or covered slots fall back to the egui thumbnail in the same rectangle. [YouTube's thumbnail docs](https://developers.google.com/youtube/v3/docs/thumbnails) note that images can have different dimensions. Gossip scales the thumbnail to cover the slot and center-crops the overflow instead of stretching it. The thumbnail carries a centered YouTube play mark. On macOS 12 and later media is explicitly paused before the webview is suspended and hidden. When the player returns, it keeps its position but waits for Play. At most two hidden webviews are kept, ordered by when they were last visible. Older hidden webviews are dropped. Each opened card remembers its last sampled position in memory and starts a fresh, paused player near that position when it comes back. The position is sampled about once a second while visible and again when hidden, when possible. YouTube's [`start` parameter](https://developers.google.com/youtube/player_parameters#start) uses whole seconds and may seek to a nearby keyframe. Positions are per note occurrence and are cleared on unload or when leaving the feed. On earlier macOS versions, all hidden webviews are unloaded rather than suspended. Closing the player or leaving the feed unloads it.

Gossip always routes wheel and trackpad events over the player to the feed. For other hosts, `YouTubePlayer::set_scroll_passthrough(true)` opts into this behavior; the demo exposes it as **Scroll feed over video**. Clicks still go to YouTube.

Unlike Ferrite's relay, start with the direct embed request and the `Referer` header based on Gossip's macOS bundle identifier. This follows [YouTube's documented macOS approach](https://developers.google.com/youtube/terms/required-minimum-functionality). A native webview is not an egui texture. If fully visible only is too limiting, investigate a clipping AppKit container before upgrading eframe or adding CEF.

### Automated native lifecycle test

On an unlocked Apple Silicon desktop running macOS 12 or newer:

```sh
cargo run --locked -p egui-youtube --features native-e2e --bin egui-youtube-e2e
```

The test opens one temporary window and closes it with a nonzero exit on failure. It uses a local, muted HTML media fixture in real `WKWebView` child views. It checks duplicate slots, scroll clipping and independent visibility, restore at the same position without resuming playback, native resize, hidden-view eviction and paused recreation at a saved nonzero position, and closing one slot without closing the other. No network, screen recording, or Accessibility permission is needed. This checks native view and media state, not screen pixels or live YouTube. Use the demo for the live provider and physical wheel/trackpad smoke tests below.

### Native smoke test (manual)

1. Start the demo and confirm the thumbnails load but no player loads automatically. With the slot fully on screen, click the thumbnail once and confirm the video starts without pressing Play again. Repeat in the packaged Gossip app to verify the `Referer` works without Error 153. Check the player's **Watch on YouTube** action and the thumbnail context menu fallback for a video that blocks embeds.
2. Scroll until the player is partly clipped. The visible part of its rectangle should show the thumbnail and no audio should play. Scroll entirely past it, then back: the native player should return without another click, paused at its prior playback position on macOS 12 or later. Try wheel and trackpad input over the player with **Scroll feed over video** off and on. The feed should scroll over the player only when that option is on.
3. Load the other copy of the same URL. Both occurrences should retain their own playback state; closing either one must not close the other. Open **Test menu**, toggle **Show feed**, and resize or zoom the window. Verify the native view never covers egui controls or gets out of sync with its slot.
