<p align="center">
  <img src="assets/nitpick.svg" width="144" alt="Nitpick logo">
</p>

<h1 align="center">Nitpick</h1>

<p align="center">
  A native macOS app to review video cuts.<br>
  Put notes on the timeline, then give them to your editor or your AI agent.
</p>

![Nitpick with a note selected and its region shown on the video](docs/review.png)

## What it does

- **Notes at a time or a range.** Add a note at the playhead, or select a range on the timeline.
- **Regions.** Draw a box on the frame to show what the note is about.
- **Images.** Attach an image file, or paste a screenshot.
- **Tags.** Each note has one tag: Cut / Trim, Layout, Audio, Pacing, Keep More, or Note.
- **Transcript.** Read the words next to the video, filter them, and add a note from a line.
- **Tabs and library.** Open many cuts at the same time. Nitpick keeps your position in each one.
- **Agent access.** An AI agent can read your notes, apply them, and mark them as done.

Nitpick has a dark theme and a light theme. It keeps all data on your Mac.

![Nitpick in the light theme with the transcript open](docs/transcript.png)

## Install

You need:

- A Mac with Apple silicon. Nitpick was tested on macOS 27.
- Rust 1.85 or later.
- The Xcode Command Line Tools. To install them, run `xcode-select --install`.

Run these commands:

```bash
git clone https://github.com/NagariaHussain/agentic-video-studio.git
cd agentic-video-studio
./scripts/install_app.sh
```

The script builds the app and puts `Nitpick.app` in `/Applications`. To use a different folder, add its path to the last command.

The app stores the path of this repository. If you move the repository, run the script again. Also run it after you change the code.

The app is signed for your Mac only. To use it on a different Mac, build it there.

## Review a video

1. Open Nitpick. It shows the last video that you reviewed.
2. Press `⌘T` to open a different video, such as an MP4 or MOV file.
3. Go to the moment that needs a change.
4. Press `C` and type your note.
5. Select a tag.
6. Press `Enter` to save the note.
7. When you finish, click **Copy Notes**.

You can also open a video from the terminal:

```bash
./scripts/review.sh path/to/video.mp4
```

If Nitpick is open, the video opens in a new tab.

### What Copy Notes gives you

Nitpick copies all open notes as text. The text starts with the paths of the video and the database. This is an example of the notes:

```text
1. [00:12.2 - 00:17.8] (c02, graphic_card, src 00:13.8) [Cut / Trim] The title card stays too long. Cut it to about three seconds.
2. [01:12.4] (c05, pip, src 01:23.4) [Layout] The camera covers the end of the code. Move it to the bottom right.
   - Region box: x=2.8% y=66.2% w=17.0% h=29.5% (1920x1080: x=54 y=715 w=326 h=319)
```

The part in parentheses shows the clip, its layout, and the time in the source recording. It shows only when the video has a [timeline map](#timeline-and-transcript-files).

## Connect an AI agent

Nitpick includes an MCP server. With it, an agent can work with your notes directly.

For Claude Code, run this command in the repository folder:

```bash
claude mcp add nitpick -- /Applications/Nitpick.app/Contents/MacOS/Nitpick mcp --root "$PWD"
```

For other agents, add this server to the MCP settings:

```json
{
  "mcpServers": {
    "nitpick": {
      "command": "/Applications/Nitpick.app/Contents/MacOS/Nitpick",
      "args": ["mcp", "--root", "/path/to/agentic-video-studio"]
    }
  }
}
```

| Tool | Use |
| --- | --- |
| `list_videos` | List the videos and the number of notes in each one |
| `get_comments` | Read the notes of a video. The default is open notes only |
| `get_review_prompt` | Get the same text as **Copy Notes** |
| `add_comment` | Add a note |
| `resolve_comments` | Mark notes as done, or open them again |
| `delete_comment` | Delete a note permanently |
| `open_video` | Open a video in Nitpick |

If the app is open, it shows the changes that an agent makes.

## Keyboard shortcuts

Press `?` in the app to see the main shortcuts.

| Playback | |
| --- | --- |
| `Space` | Play, pause, or replay |
| `J` `K` `L` | Play in reverse, stop, play forward |
| `,` `.` | Go back or forward one frame |
| `←` `→` | Go back or forward 2 seconds. Add `Shift` for 10 seconds |
| `-` `=` | Decrease or increase the speed |
| `0` | Go to the start |

If a video file does not support reverse playback, `J` goes back 5 seconds.

| Notes | |
| --- | --- |
| `C` | Add a note at the playhead |
| `Enter` / `Shift` `Enter` | Save the note / start a new line |
| `I` `O` | Set the start or the end of a range |
| `Shift`-drag on the timeline | Select a range |
| `A`, then drag on the video | Draw a region |
| `Option`-drag on the video | Draw a region |
| `⌘V` | Paste an image |
| `⌘Z` | Restore the note that you deleted |

| Window | |
| --- | --- |
| `⌘T` / `⌘W` | Open a video / close the tab |
| `⌘1` to `⌘9` | Go to a tab |
| `F` | Turn full screen on or off |
| `⌘\` | Show or hide the sidebar |
| `⌘⇧C` | Copy the open notes |
| `⌘⇧D` | Change the theme |

## Where the data is

All paths are in the repository folder.

| Path | Contents |
| --- | --- |
| `work/review.db` | Videos, notes, and playback positions, in a SQLite database |
| `work/review_attachments/` | Images that you attach to notes |

### Timeline and transcript files

These files are optional. The video editing scripts in this repository can make them. For a video at `output/<project>/final_v2.mp4`, Nitpick reads:

- `work/<project>/timeline_map_v2.json` or `work/<project>/timeline_map.json`. This file adds the colored clip strip and the clip details. Its `output_video` value must be the path of the video.
- `work/<project>/words_output.json`. This file adds the transcript.

For `output/final.mp4`, the two files are directly in `work/`.

## Development

Nitpick uses Rust, [GPUI](https://www.gpui.rs) for the interface, and AVFoundation for playback.

| File | Purpose |
| --- | --- |
| `src/main.rs` | Window, layout, and actions |
| `src/avplayer_bridge.m`, `src/player.rs` | Video playback and preview frames |
| `src/db.rs` | SQLite storage |
| `src/mcp.rs` | MCP server |
| `src/model.rs` | Note format, timeline maps, and transcripts |
| `src/theme.rs`, `src/icons.rs`, `src/text_input.rs` | Colors, icons, and the text field |

To run a test copy, use the `--dev` option. The test copy uses a separate database in `/tmp`, so your notes do not change.

```bash
cargo run --release --manifest-path review-app/Cargo.toml -- --dev path/to/video.mp4
```

The Cargo package and its binary still have the name `studio-review`. The installer gives the app the name Nitpick.

### Logo

- `assets/nitpick.svg` is the full logo.
- `assets/nitpick-mark.svg` is the mark in one color, without a background.
- `assets/icon.png` and `assets/mark.png` are made from `nitpick.svg`. If you change the logo, make them again.
