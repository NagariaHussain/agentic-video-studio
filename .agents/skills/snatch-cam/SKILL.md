---
name: snatch-cam
description: Read and edit takes recorded with Snatch Cam - which window was in front and where, clicks, scrolling, transcript, good and bad attempts, synced files. Use when cropping, zooming, blurring or cutting a Snatch Cam screen recording in DaVinci Resolve or another editor, or when a folder holds take.json.
---

<!-- Made by `snatch skill install`. Run that again after updating Snatch Cam; changes made here are replaced. -->

# Editing Snatch Cam takes

A take is a folder. Every file in it starts at the same instant, so second 12.5 is the same moment in all of them, and in
the transcript and the activity below. The movies and WAVs also carry the same start timecode.

| File | What |
|---|---|
| `SCREEN.mov`, `AREA.mov`, `SAFARI.mov`… | a display, an area of one, or a single window |
| `TALKING HEAD.mov`, `CAMERA 2.mov`… | cameras |
| `MIC.wav`, `SYSTEM.wav` | sound, also embedded in the movies it was assigned to |
| `take.json` | sources, markers, rating, problems |
| `transcript.json`, `summary.md`, `segments.json` | words with times; title and summary; good, alt, chatter and silence |
| `activity.jsonl`, `pointer.csv` | what was on the screen. Ask for it as below: don't read these whole |

## Asking what was on the screen

```sh
snatch activity 7 --from 0:40 --to 1:10               # take 7 of the current project
snatch activity 7 --from 0:40 --to 1:10 --transcript  # with what was said in between
snatch activity "/path/to/take folder" --movie AREA   # any take folder; positions in another movie
```

Over MCP the same is `get_activity`. If `snatch` is not on the PATH, it is
`/Applications/Snatch Cam.app/Contents/MacOS/snatch`.

```
0:42.1–1:10.4  focus Code "server.ts" [0, 80, 1920, 2400] | also Slack [1900, 200, 1200, 1800] 40% covered; edges of Finder
0:44.0  click 812,440  Code
0:51.2–0:53.0  scroll at 900,1200  Code
```

Work in short ranges, a minute or two around the cut. Start with the transcript or segments to choose the moments, then
ask for the activity there.

## Using it

- **Crop to a window:** positions are pixels of the movie, from its top left. For `[x, y, w, h]` in a W×H movie, hide
  `x` on the left, `y` at the top, `W-x-w` on the right and `H-y-h` at the bottom. Change the crop where the line changes.
- **Private things:** look at everything after `also` (`as before` means the same list as the line above; `edges of`
  names windows that are mostly hidden). A crop to the focused window removes what is beside it, but an
  always-on-top window can still be over it.
- **Zoom:** the click is where the attention is. Begin just before it; keep the window's edges inside the picture.
- **Cuts:** not during a drag, a scroll or while windows are `moving`. Long stretches with no events and no speech can go.
- **"Click here", "this one":** use `--transcript` and take the click nearest to the words.

## What it doesn't know

- What is inside a window: a panel, a line of code, a web address. Look at one frame for that.
- Notifications, menus and tooltips, and which way a scroll went. Typing is never recorded.
- `focus` is the front ordinary window. Before a crop goes into an edit, check one frame of it.
- Takes without `activity.jsonl` were recorded by an older version, without a screen, or with it switched off.
