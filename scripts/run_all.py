#!/usr/bin/env python3
"""Run the full post-EDL build pipeline in order:
  audio_enhance -> render_graphics -> assemble -> export_xml -> verify_edit -> thumbnails
"""

from __future__ import annotations

import argparse
import sys

from common import ROOT_DIR, run_cmd


def main() -> None:
    parser = argparse.ArgumentParser(description="Execute full build & verification pipeline from work/edl.json")
    parser.add_argument("--quality", default="looks", choices=["draft", "looks", "delivery", "standard", "high"])
    parser.add_argument("--local-audio", action="store_true", help="Skip ElevenLabs API and use local audio cleanup/SFX")
    parser.add_argument("--also-prores", action="store_true", help="Also render ProRes 4444 .mov for NLE alpha import")
    parser.add_argument("--force-graphics", action="store_true", help="Force re-render all HyperFrames graphics")
    args = parser.parse_args()

    py = sys.executable
    steps: list[tuple[str, list[str]]] = [
        ("audio_enhance", [py, "scripts/audio_enhance.py", *(["--local"] if args.local_audio else [])]),
        (
            "render_graphics",
            [
                py,
                "scripts/render_graphics.py",
                "--quality",
                args.quality,
                *(["--also-prores"] if args.also_prores else []),
                *(["--force"] if args.force_graphics else []),
            ],
        ),
        ("assemble", [py, "scripts/assemble.py"]),
        ("export_xml", [py, "scripts/export_xml.py"]),
        ("verify_edit", [py, "scripts/verify_edit.py"]),
        ("thumbnails", [py, "scripts/thumbnails.py"]),
    ]

    for name, cmd in steps:
        print(f"\n=== STEP: {name} ===")
        run_cmd(cmd, cwd=ROOT_DIR, capture=False)

    print("\n=== ALL PIPELINE STEPS COMPLETE ===")


if __name__ == "__main__":
    main()
