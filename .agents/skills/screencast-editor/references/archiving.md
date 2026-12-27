# Archiving a finished project

Create `work/archives/<slug>.json` from the actual approved versions. Use a short lowercase, hyphenated slug and the recording date. The example assumes separate build folders for the main edit and one Short. Use only paths that belong to this project. Paths are relative to the studio root unless absolute.

```json
{
  "title": "Product walkthrough",
  "recorded": "2026-12-24",
  "manifest": "work/demo/manifest.json",
  "final": {
    "video": "output/demo/final_v4.mp4",
    "edit": "work/demo/v4",
    "cover": "output/demo/thumbnail.png",
    "captions": "output/demo/final_v4.srt",
    "description": "Watch how we compare two workflows."
  },
  "shorts": [
    {
      "slug": "first-look",
      "video": "output/shorts/final_look_v2.mp4",
      "edit": "work/look/v2",
      "cover": "output/shorts/look_v2_cover.png",
      "captions": "output/shorts/look_v2.srt"
    }
  ],
  "files": {
    "03-footage/audio/audio_clean.wav": "work/demo/audio_clean.wav",
    "04-assets/brand.json": "brand.json",
    "04-assets/graphics/demo": "graphics/demo",
    "05-edit/transcripts/words.json": "work/demo/words.json",
    "05-edit/transcripts/takes_packed.md": "work/demo/takes_packed.md"
  },
  "drafts": ["output/demo/final_v3.mp4"],
  "publishing": "Approved. Posting dates and links pending.",
  "notes": "Add remaining ideas, QC caveats and any media that needs relinking."
}
```

- For a standard build, use `output/final.mp4` and `work` as the edit folder. The source manifest defaults to `work/manifest.json`. Confirm the original recordings, audio and timestamps match the project, especially in a shared workspace. Copy actual source files even when input paths are symlinks.
- Each edit defaults to `edl.json`, `timeline_map.json` and `qc/qc_report.json` inside its edit folder. Use `edl`, `map` and `qc` to override individual paths for versioned builds. For `final_X.mp4`, the sibling exports default to `timeline_X.fcpxml` and `timeline_X_premiere.xml`. Override with `fcpxml` and `premiere`. Check the EDL and XML versions manually. The script verifies the map and report paths and probes video duration.
- List Shorts in publishing order. Omit absent optional fields such as `shorts`, `cover`, `captions` or `description`. Flag any missing deliverables. Label generated captions or copy as drafts in the index. Record only known publication URLs.
- The `files` mapping goes from archive destination to source file or selected folder. Include project graphics with fonts, local scripts and image dependencies, logos, screenshots, transcript, clean audio and custom build sources as available. Explicitly map external media outside the studio. Keep caches, credentials, unrelated projects and the shared review database out. List previous renders under `output/` in `drafts` to include their path-matched Nitpick comments.
- Run the dry run and archive commands from Step 6. The script stages independent copies, rewrites local media links in the XML and edit metadata, checks SHA-256 hashes, and refuses an existing destination. Preserve prior archives when revising an approved project. Use a new versioned slug with `--config <path>` if needed.
- Inspect `project.md`, the publishing folders and `05-edit`. From the archive root, `shasum -a 256 -c 05-edit/checksums.sha256` rechecks the initial contents. XML links are absolute within the project. After moving it, relink in the NLE. Keep the archive private and share only the requested deliverables.
