---
name: yt-chapters
description: Generate accurate, paste-ready YouTube chapters in Build With Hussain's HH:MM:SS format from a final rendered video's timeline map and synchronized output transcript. Use whenever producing YouTube chapters or description timestamps for any long-form video.
---

# YouTube Chapters Skill (Build With Hussain)

Use this skill to generate clean, timestamp-verified YouTube chapters for any rendered long-form video.

## Non-Negotiable Formatting Rules

1. **Always use zero-padded `HH:MM:SS Title` format** (e.g., `00:00:00`, `00:04:13`, `01:07:13`) — **even for videos under 1 hour**.
2. **First chapter must be `00:00:00`.**
3. **YouTube technical requirements:**
   - Strictly ascending timestamps, all within the final video duration.
   - At least 3 chapters; every chapter at least 10 seconds long (aim for ~45s–3m per chapter on typical 10–30 min tutorials so navigation stays scannable).
   - No leading bullets, numbering, markdown, or emojis — output plain `HH:MM:SS Title` lines ready to paste directly into a YouTube description.
4. **Never use raw source timestamps.** Always compute chapter starts from the **final rendered video's** `timeline_map_vN.json` + synchronized `words_output.json` (or final `.srt` / `ffprobe` verified render).

## Title Style (Build With Hussain Voice)

Match the channel's concise, concrete tutorial style:

- **Short and scannable** (~3–8 words): name the actual feature, concept, or demo beat rather than vague labels (*"Setup: permissions, TUI & models"*, *"Live demo: a bug in Frappe LMS"*, *"Outro"*).
- **Use `Topic: detail` or `A & B` sparingly** when clarifying what happens in a demo (*"Agent demo: expense claim from a bill photo"*, *"Settings: LLM provider, vision model & access"*).
- **No hype, no emojis, no invented claims** — stay faithful to what Hussain actually demonstrates and says in that segment.
- **Sentence case** (capitalizing proper nouns & product names like `Frappe`, `ERPNext`, `T3 Code`, `Tailscale`, `WireGuard`, `GitHub`, `VPS`, `POS`, `PR`, `CI`).

### Reference Examples (From Channel)

```text
00:00:00 New series: Frappe app tutorials & reviews
00:00:45 Ask Alyf: an AI chatbot inside ERPNext
00:01:05 GitHub repo & install (Frappe Cloud Marketplace)
00:01:50 Settings: LLM provider, vision model & access
00:03:41 Generate code with AI (server script demo)
00:07:12 Ask mode vs agent mode
00:11:05 My take: where Ask Alyf fits
00:12:36 Outro: suggest the next app
```

## Generation & Verification Workflow

1. **Identify the exact final render** (e.g. `output/<project>/final_vN.mp4`) and its matching `timeline_map_vN.json` and output transcript (`words_output.json` or `.srt`).
2. **Map major narrative beats** (topic shifts, new demos, graphic title cards, setup phases, takeaways, outro) to the exact `output_start` second where the beat begins—anchoring to the **first spoken word of the introducing sentence** or the **start of a section title wipe**, never mid-sentence or after the beat has already started.
3. **Round cleanly to whole seconds** (`floor` to the second where the sentence/title starts, or `0–1s` earlier if a clean visual cut precedes the first syllable, so clicking the chapter never clips the opening word).
4. **Verify every timestamp against the final MP4:**
   - Confirm `00:00:00` first, strictly ascending, all `< video duration`, every gap `>= 10s`.
   - Confirm the spoken words / caption cue at each timestamp match the chapter title.
   - Sample key chapter timestamps from the final MP4 if any visual transition timing is uncertain.
5. **Save & present:** Write plain-text chapters to `output/<project>/youtube_chapters.txt` (alongside the final MP4) and print the copy-pasteable block in the reply.
