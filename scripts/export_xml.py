#!/usr/bin/env python3
"""Export editable NLE timelines from work/timeline_map.json:
  - output/timeline.fcpxml        (FCPXML 1.13 for DaVinci Resolve & Final Cut Pro)
  - output/timeline_premiere.xml  (FCP7 xmeml v5 for Adobe Premiere Pro)
"""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import Any

from common import OUTPUT_DIR, WORK_DIR, ensure_dirs, load_brand, load_json
from timeline import build_fcpxml, build_xmeml


def export_fcpxml(manifest: dict[str, Any], timeline_map: dict[str, Any], brand: dict[str, Any], out_path: Path) -> None:
    out_path.write_text(build_fcpxml(manifest, timeline_map, brand), encoding="utf-8")


def export_xmeml(manifest: dict[str, Any], timeline_map: dict[str, Any], brand: dict[str, Any], out_path: Path) -> None:
    out_path.write_text(build_xmeml(manifest, timeline_map, brand), encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description="Export FCPXML 1.13 (Resolve/FCP) & FCP7 xmeml (Premiere)")
    parser.add_argument("--fcpxml", default=str(OUTPUT_DIR / "timeline.fcpxml"))
    parser.add_argument("--xmeml", default=str(OUTPUT_DIR / "timeline_premiere.xml"))
    args = parser.parse_args()

    ensure_dirs()
    brand = load_brand()
    manifest = load_json(WORK_DIR / "manifest.json")
    timeline_map = load_json(WORK_DIR / "timeline_map.json")

    export_fcpxml(manifest, timeline_map, brand, Path(args.fcpxml))
    export_xmeml(manifest, timeline_map, brand, Path(args.xmeml))
    print(f"[xml] Wrote FCPXML 1.13  -> {args.fcpxml}")
    print(f"[xml] Wrote FCP7 xmeml   -> {args.xmeml}")


if __name__ == "__main__":
    main()
