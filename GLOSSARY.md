# Domain Glossary

Shared domain terms and module names used across Nitpick (`review-app/`) and the video editing pipeline (`scripts/`).

- **Review Store** (`review-app/src/review_store.rs`): Deep module owning Nitpick's SQLite review database (`work/review.db`), schema migrations, legacy JSON import, timeline/transcript sidecar loading, canonical comment enrichment, attachment paths, and agent review prompt generation. Shared by both the desktop UI and the MCP server.
- **Playback Session** (`review-app/src/playback.rs`): Deep module owning Nitpick's playback state machine — speed stepping, J/K/L shuttling, end-of-video/replay transitions, deferred saved-position clamping, throttled position persistence, frame-surface diffing, and first-frame load timeout.
- **Media Backend** (`review-app/src/playback.rs`): Port at the OS video decoder seam satisfied by `AvFoundationBackend` in production and `FakeMediaBackend` in unit tests. Hides macOS `CVPixelBuffer` handles behind opaque `VideoFrame` values.
- **Platform Adapter** (`review-app/src/platform.rs`): Narrow macOS AppKit adapter for clipboard image inspection/export and reduced-motion accessibility checks, decoupled from video playback.
- **EDL (Edit Decision List)** (`work/edl.json`): Declarative cut, intro, insert, overlay, and SFX specification authored from a packed transcript and silent-action strips.
- **Timeline Module** (`scripts/timeline.py`): Deep in-process module owning canonical EDL normalization/IDs, pre- and post-render Visual-Activity Silence Guard checks, speed-adjusted timeline resolution, word-to-output projection, overlay word-anchoring, ASS caption generation, and speed-aware FCPXML 1.13 / Premiere FCP7 xmeml serialization.
- **Visual-Activity Silence Guard**: Verification rule protecting `[SILENT_ACTION]` screen-demo intervals from being dropped below coverage thresholds without explicit opt-out in `edl.allow_drop_silent_actions`.
