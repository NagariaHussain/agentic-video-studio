---
name: hyperframes-graphics
description: Author and render deterministic HyperFrames motion graphics for screencasts, including Framework-style title slides, acronym expansions, clean UI proof zooms, narrated diagrams, interludes, URL cards, and transparent overlays.
---

# HyperFrames Motion Graphics Skill

Use this skill (alongside the globally installed official `hyperframes` and `hyperframes-cli` skills) to create or customize intros, explainers, diagrams, UI proof shots, and transparent overlays.

## Build With Hussain graphics language

Default to the “What’s New in Frappe Framework” style for screencast graphics unless the brief specifies another treatment. Keep thumbnail styling separate.

- **Canvas.** Default to `data-theme="dark"` on screencast graphics even when the screen app is light. Use flat charcoal (`--surface-base`), near-white type (`--ink-gray-9`), and generous empty space. Skip gradients, glows, textures, grids, checkers, decorative badges, and pills. (Only use a light canvas when a brief explicitly requests one.)
- **Type and copy.** Center one short line in InterVar 700. At 1920×1080 start at 128px, 1.05 line height, and −0.035em tracking. Shorten long titles before shrinking below 96px. Omit kickers, redundant subtitles, em dashes, and invented timing or status details.
- **Feature titles.** Wipe the panel in from the left over 0.55s. Start the words at 0.2s with a critically damped spring and 0.05s stagger. Draw a slightly tilted marker behind the key phrase from left to right over 0.45s. Hold, retract the stroke, then wipe back left. Keep the area outside the panel transparent over footage.
- **Acronym expansions.** When the speaker introduces technical shorthand (e.g., `OOM`), reveal the bold acronym centered with the accent marker behind it, then smoothly expand the letters inline into the full phrase (`Out Of Memory`) keeping subtle accent pills/markers behind the initials (`O`, `O`, `M`), hold `≥ 1.2s`, and wipe out cleanly.
- **Clean UI proof shots & site scrolls.** When the speaker cites a concrete proof/metric (e.g., GitHub stars) or names a landing page while on talking head:
  - Capture a clean retina (`2×` device scale factor) dark-mode screenshot of the live page with no browser clutter.
  - For a metric/badge proof, smoothly ease-zoom into the exact region with a single crisp accent ring/highlight around the target stat (e.g., `⭐ Star 112k`).
  - For a website reference, frame the clean capture inside minimal dark window chrome and animate a smooth eased vertical scroll over `4–6s`.
- **Color and links.** Use a single meaningful accent, usually Frappe violet (`--surface-violet-6`). For a product URL, show the plain address and mark only the product name using its verified logo color. In `sketch.frappe.io`, use Sketch’s `#4F4FE4` behind `sketch` and leave `.frappe.io` unmarked. Check text contrast over the stroke.
- **Interludes.** Pair a short phrase with one animated Lucide icon on the left. For “Grab a coffee”, fill the cup and let the steam rise. Keep the rest of the frame still.
- **Narrated diagrams.** Use muted gray surfaces and thin connecting lines. Preserve the viewer’s point of reference as the explanation develops. Time each node, branch, or highlight to its exact spoken cue and keep the diagram visible through the final example before wiping out.

### References and reuse

The original title and diagram are in `~/video_production/graphics/compositions/title-feature-highlighter.html` and `diagram-ff-shadow-dom.html`. See `~/video_production/graphics/TEMPLATES.md` for variations.

This repo has offline examples in `graphics/astra/` and `graphics/t3code/`. Adapt `slide.html` and replace `<!-- SCENE -->` with a scene fragment such as `sketch.html`, `coffee.html`, or `variants.html`, following `render.py`. Supply the assembled HTML as `html_path` in the EDL. Keep the reference files intact and retime every new scene to the current narration.

Check the rendered entry, settled frame, and exit over the actual footage. Play the sequence at normal speed to catch mistimed highlights, clipped text, or a diagram that disappears before the speaker finishes.

## Core Conventions
- **Frappe UI Design System (Offline):** `scripts/render_graphics.py` and `scripts/thumbnails.py` automatically copy `graphics/vendor/frappe-tokens.css` and `graphics/vendor/fonts/` (`Inter.var.woff2`, `Inter-Italic.var.woff2` from `frappe/frappe-ui`) into every composition folder. Always load `<link rel="stylesheet" href="./frappe-tokens.css" />` and use semantic CSS variables (`--surface-base`, `--surface-gray-1`, `--ink-gray-9`, `--ink-gray-6`, `--outline-gray-2`, `--surface-blue-2`, `--ink-blue-8`, `--radius-*`, `--shadow-*`) and `'InterVar'` (`420` regular, `600` semibold, `700` bold).
- **Deterministic timelines only:** Never use `Date.now()`, `Math.random()`, or CSS transitions that depend on wall-clock time. Drive all animation via a paused GSAP timeline registered on `window.__timelines["main"] = tl; tl.seek(0);`.
- **Offline GSAP:** Reference `./gsap.min.js` (copied automatically from `graphics/vendor/gsap.min.js` by `scripts/render_graphics.py`).
- **Private Chrome Cache:** Always ensure `HYPERFRAMES_CACHE_DIR=/tmp/hf-cache-$(id -u)` with `0700` permissions (handled automatically by `scripts/render_graphics.py` and `npm run browser:ensure`).
- **Motion Polish Rules:**
  - Never use linear easing — prefer `expo.out`, `power4.out`, `power3.out`.
  - Hold the final state for ≥ 1.0s before exit.
  - Anchor overlays using `start = payoff_word_time - reveal_sec` so the graphic lands right on the spoken word.

## Transparent Alpha Overlays
- Set `html, body, #root { background: transparent; }`.
- Render via `scripts/render_graphics.py` (which uses `--format webm` for FFmpeg compositing and optional `--also-prores` for `--format mov` ProRes 4444 NLE import).
- **FFmpeg Alpha Trap:** When compositing VP9 WebM overlays manually, you MUST pass `-c:v libvpx-vp9` **before** `-i overlay.webm`, or FFmpeg drops the alpha channel!

## Custom Bespoke Explainers
For a custom architecture diagram, chart, or animated code walkthrough, write a standalone HyperFrames `index.html` under `work/graphics/<name>/index.html` and reference it in `work/edl.json` via `"html_path": "work/graphics/<name>/index.html"`.
