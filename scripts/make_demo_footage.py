#!/usr/bin/env python3
"""Generate realistic synthetic dual-track draft footage (cam_demo.mp4 + screen_demo.mp4)
to test the ENTIRE pipeline end-to-end — specifically including:
  - 0.0–3.5s:  Intro talking-head hook (with speech audio)
  - 3.5–5.5s:  DEAD_AIR pause (screen static + silent -> should be CUT)
  - 5.5–9.0s:  Screencast explanation (with speech audio)
  - 9.0–12.5s: SILENT_ACTION screen demo (silent mic, BUT animated typing/code bar moving on screen -> MUST BE PROTECTED / SPEED-RAMPED!)
  - 12.5–16.0s: Talking-head wrap-up (with speech audio)
"""

from __future__ import annotations

from common import INPUT_DIR, WORK_DIR, ensure_dirs, run_cmd, save_json


def main() -> None:
    ensure_dirs()
    cam_out = INPUT_DIR / "cam_demo.mp4"
    screen_out = INPUT_DIR / "screen_demo.mp4"

    # Build a synthetic speech-like voice cadence track with EXACT silence windows:
    # Speech: 0.2..3.4s, 5.6..8.9s, 12.6..15.8s
    # Dead air (static screen): 3.5..5.5s
    # Silent action (moving screen): 9.0..12.5s
    audio_expr = (
        "aevalsrc="
        "'(between(t,0.2,3.4)+between(t,5.6,8.9)+between(t,12.6,15.8))"
        "*(0.28*sin(2*PI*175*t)+0.16*sin(2*PI*350*t)+0.08*sin(2*PI*525*t))"
        "*(0.65+0.35*sin(2*PI*4.5*t))'"
        ":s=48000:d=16:c=stereo"
    )

    # Talking-head camera clip (warm studio look + subtle animated speaker badge)
    cam_vf = (
        "drawbox=x=0:y=0:w=1920:h=1080:color=#162032:t=fill,"
        "drawbox=x=760:y=220:w=400:h=400:color=#38BDF8@0.22:t=fill,"
        "drawbox=x=810:y=270:w=300:h=300:color=#E2E8F0:t=fill,"
        "drawbox=x=660:y=650:w=600:h=430:color=#1E293B:t=fill,"
        "drawtext=text='TALKING HEAD CAM  |  t=%{pts\\:hms}':x=60:y=60:fontsize=38:fontcolor=#F8FAFC,"
        "drawtext=text='(Creator Camera A-Roll)':x=710:y=720:fontsize=42:fontcolor=#38BDF8"
    )
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=#0F172A:s=1920x1080:r=30:d=16",
            "-f",
            "lavfi",
            "-i",
            audio_expr,
            "-vf",
            cam_vf,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
            str(cam_out),
        ]
    )

    # Screen recording clip:
    # - 0..9s: Static IDE window (so 3.5..5.5s silence is true DEAD_AIR!)
    # - 9.0..12.5s: Big animated terminal/code progress + scrolling highlight block (so 9.0..12.5s silence is SILENT_ACTION!)
    # - 12.5..16s: Static IDE finished state
    screen_vf = (
        "drawbox=x=0:y=0:w=1920:h=1080:color=#0B1020:t=fill,"
        "drawbox=x=60:y=60:w=1800:h=960:color=#111827:t=fill,"
        "drawbox=x=60:y=60:w=1800:h=64:color=#1F2937:t=fill,"
        "drawtext=text='IDE / SCREEN CAPTURE  —  agent_pipeline.py':x=100:y=78:fontsize=28:fontcolor=#94A3B8,"
        "drawtext=text='$ uv run python scripts/assemble.py':x=120:y=190:fontsize=36:fontcolor=#34D399,"
        # Animated typing / execution progress block strictly during SILENT_ACTION (t in [9.0, 12.5])
        "drawbox=x='120+min(1200,max(0,(t-9.0)*340))':y=320:w=360:h=160:color=#38BDF8:t=fill:enable='between(t,9.0,12.5)',"
        "drawbox=x=120:y=540:w='min(1560,max(40,(t-9.0)*440))':h=90:color=#A78BFA:t=fill:enable='between(t,9.0,12.5)',"
        "drawtext=text='[LIVE SCREEN ACTION - TYPING & RUNNING CODE SILENTLY]':x=140:y=700:fontsize=40:fontcolor=#F59E0B:enable='between(t,9.0,12.5)',"
        "drawtext=text='BUILD COMPLETE - 0 ERRORS':x=120:y=560:fontsize=44:fontcolor=#34D399:enable='gte(t,12.5)'"
    )
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=#0B1020:s=1920x1080:r=30:d=16",
            "-vf",
            screen_vf,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
            "-an",
            str(screen_out),
        ]
    )

    # Also write a realistic matching demo word-level transcript JSON for testing captions + payoff anchoring
    demo_transcript = {
        "text": "Hey everyone, today I will show you how our AI pipeline edits screencasts automatically. Watch this terminal build run live without losing silent frames. Boom, it rendered cleanly with graphics and broadcast audio.",
        "words": [
            {"text": "Hey", "start": 0.25, "end": 0.50, "speaker_id": "S0", "type": "word"},
            {"text": "everyone,", "start": 0.52, "end": 0.95, "speaker_id": "S0", "type": "word"},
            {"text": "today", "start": 0.98, "end": 1.30, "speaker_id": "S0", "type": "word"},
            {"text": "our", "start": 1.35, "end": 1.55, "speaker_id": "S0", "type": "word"},
            {"text": "AI", "start": 1.58, "end": 1.85, "speaker_id": "S0", "type": "word"},
            {"text": "pipeline", "start": 1.88, "end": 2.35, "speaker_id": "S0", "type": "word"},
            {"text": "edits", "start": 2.38, "end": 2.75, "speaker_id": "S0", "type": "word"},
            {"text": "screencasts.", "start": 2.78, "end": 3.35, "speaker_id": "S0", "type": "word"},
            {"text": "Watch", "start": 5.65, "end": 6.00, "speaker_id": "S0", "type": "word"},
            {"text": "this", "start": 6.02, "end": 6.25, "speaker_id": "S0", "type": "word"},
            {"text": "terminal", "start": 6.28, "end": 6.80, "speaker_id": "S0", "type": "word"},
            {"text": "build", "start": 6.85, "end": 7.20, "speaker_id": "S0", "type": "word"},
            {"text": "run", "start": 7.25, "end": 7.55, "speaker_id": "S0", "type": "word"},
            {"text": "without", "start": 7.60, "end": 8.05, "speaker_id": "S0", "type": "word"},
            {"text": "dropping", "start": 8.08, "end": 8.48, "speaker_id": "S0", "type": "word"},
            {"text": "frames.", "start": 8.50, "end": 8.88, "speaker_id": "S0", "type": "word"},
            {"text": "Boom,", "start": 12.65, "end": 13.05, "speaker_id": "S0", "type": "word"},
            {"text": "rendered", "start": 13.10, "end": 13.60, "speaker_id": "S0", "type": "word"},
            {"text": "cleanly", "start": 13.65, "end": 14.15, "speaker_id": "S0", "type": "word"},
            {"text": "with", "start": 14.20, "end": 14.45, "speaker_id": "S0", "type": "word"},
            {"text": "HyperFrames", "start": 14.48, "end": 15.10, "speaker_id": "S0", "type": "word"},
            {"text": "audio.", "start": 15.15, "end": 15.75, "speaker_id": "S0", "type": "word"},
        ],
    }
    save_json(WORK_DIR / "demo_transcript.json", demo_transcript)
    print(f"[demo] Created {cam_out}")
    print(f"[demo] Created {screen_out}")
    print(f"[demo] Created {WORK_DIR / 'demo_transcript.json'}")


if __name__ == "__main__":
    main()
