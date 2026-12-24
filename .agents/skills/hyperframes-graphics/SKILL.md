---
name: hyperframes-graphics
description: Author and render deterministic HTML/CSS/GSAP motion graphics (intros, full-screen explainer cards, and transparent alpha lower-thirds) using HeyGen HyperFrames v0.10+.
---

# HyperFrames Motion Graphics Skill

Use this skill (alongside the globally installed official `hyperframes` and `hyperframes-cli` skills) to create or customize intros, explainers, diagrams, and transparent overlays.

## Core Conventions
- **Frappe UI Design System (Offline):** `scripts/render_graphics.py` and `scripts/thumbnails.py` automatically copy `graphics/vendor/frappe-tokens.css` and `graphics/vendor/fonts/` (`Inter.var.woff2`, `Inter-Italic.var.woff2` from `frappe/frappe-ui`) into every composition folder. Always load `<link rel="stylesheet" href="./frappe-tokens.css" />` and use semantic CSS variables (`--surface-base`, `--surface-gray-1`, `--ink-gray-9`, `--ink-gray-6`, `--outline-gray-2`, `--surface-blue-2`, `--ink-blue-8`, `--radius-*`, `--shadow-*`) and `'InterVar'` (`420` regular, `600` semibold, `700` bold). Toggle light/dark via `brand.json`'s `"theme": "light" | "dark"`.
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
