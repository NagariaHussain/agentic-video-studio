#!/usr/bin/env python3
"""Export editable NLE timelines from work/edl.json:
  - output/timeline.fcpxml        (FCPXML 1.13 for DaVinci Resolve & Final Cut Pro)
  - output/timeline_premiere.xml  (FCP7 xmeml v5 for Adobe Premiere Pro)
"""

from __future__ import annotations

import argparse
from pathlib import Path
from urllib.parse import quote
from xml.dom import minidom
from xml.etree import ElementTree as ET

from common import OUTPUT_DIR, WORK_DIR, ensure_dirs, load_brand, load_json


def file_uri(path: str) -> str:
    return "file://" + quote(str(Path(path).resolve()))


def frames(sec: float, fps: int) -> int:
    return int(round(sec * fps))


def rational(sec: float, fps: int) -> str:
    return f"{frames(sec, fps)}/{fps}s"


def pretty_xml(elem: ET.Element, doctype: str | None = None) -> str:
    raw = ET.tostring(elem, encoding="utf-8")
    parsed = minidom.parseString(raw)
    body = parsed.toprettyxml(indent="  ", encoding="utf-8").decode("utf-8")
    if doctype:
        lines = body.splitlines()
        return "\n".join([lines[0], doctype, *lines[1:]]) + "\n"
    return body


def export_fcpxml(manifest: dict, timeline_map: dict, brand: dict, out_path: Path) -> None:
    fps = int(brand["canvas"]["fps"])
    w = int(brand["canvas"]["width"])
    h = int(brand["canvas"]["height"])

    fcpxml = ET.Element("fcpxml", version="1.13")
    resources = ET.SubElement(fcpxml, "resources")
    ET.SubElement(
        resources,
        "format",
        id="r1",
        name=f"FFVideoFormat{h}p{fps}",
        frameDuration=f"1/{fps}s",
        width=str(w),
        height=str(h),
    )

    asset_ids: dict[str, str] = {}
    asset_counter = 2

    def register_asset(path: str, name: str, duration: float, has_audio: bool = True) -> str:
        nonlocal asset_counter
        if path in asset_ids:
            return asset_ids[path]
        aid = f"r{asset_counter}"
        asset_counter += 1
        asset_ids[path] = aid
        a = ET.SubElement(
            resources,
            "asset",
            id=aid,
            name=name,
            start="0s",
            duration=rational(duration, fps),
            hasVideo="1",
            hasAudio="1" if has_audio else "0",
            format="r1",
        )
        ET.SubElement(a, "media-rep", kind="original-media", src=file_uri(path))
        return aid

    cam_id = register_asset(manifest["cam"]["path"], manifest["cam"]["filename"], manifest["cam"]["duration"], True)
    screen_id = (
        register_asset(manifest["screen"]["path"], manifest["screen"]["filename"], manifest["screen"]["duration"], False)
        if manifest.get("screen")
        else cam_id
    )

    library = ET.SubElement(fcpxml, "library")
    event = ET.SubElement(library, "event", name="Agentic Edit")
    project = ET.SubElement(event, "project", name="Screencast Rough Cut")
    seq = ET.SubElement(
        project,
        "sequence",
        format="r1",
        duration=rational(timeline_map["expected_duration"], fps),
        tcStart="0s",
        tcFormat="NDF",
    )
    spine = ET.SubElement(seq, "spine")

    for entry in timeline_map["entries"]:
        kind = entry["kind"]
        dur = float(entry["duration"])
        out_st = float(entry["output_start"])
        if kind in ("intro", "insert") and entry.get("graphic_path"):
            gid = register_asset(entry["graphic_path"], Path(entry["graphic_path"]).name, dur, False)
            ET.SubElement(
                spine,
                "asset-clip",
                ref=gid,
                offset=rational(out_st, fps),
                name=entry["id"],
                start="0s",
                duration=rational(dur, fps),
            )
        elif kind == "cut":
            src_st = float(entry["source_start"])
            src_dur = float(entry["source_end"]) - src_st
            layout = entry.get("layout", "source")
            base_ref = screen_id if layout in ("screen_only", "pip", "split") else cam_id
            clip = ET.SubElement(
                spine,
                "asset-clip",
                ref=base_ref,
                offset=rational(out_st, fps),
                name=f"{entry['id']} ({layout})",
                start=rational(src_st, fps),
                duration=rational(src_dur, fps),
            )
            # Attach talking-head clip on lane +1 when layout is pip/split so editor can tweak PiP in NLE
            if layout in ("pip", "split") and cam_id != base_ref:
                ET.SubElement(
                    clip,
                    "asset-clip",
                    ref=cam_id,
                    lane="1",
                    offset=rational(src_st, fps),
                    name=f"{entry['id']}_cam",
                    start=rational(src_st, fps),
                    duration=rational(src_dur, fps),
                )

    # Note overlays as lane +2 clips anchored to spine start
    for ov in timeline_map.get("overlays", []):
        ov_path = ov.get("prores_path") or ov["path"]
        oid = register_asset(ov_path, Path(ov_path).name, float(ov["duration"]), False)
        if len(spine) > 0:
            ET.SubElement(
                spine[0],
                "asset-clip",
                ref=oid,
                lane="2",
                offset=rational(float(ov["start_sec"]), fps),
                name=ov["id"],
                start="0s",
                duration=rational(float(ov["duration"]), fps),
            )

    out_path.write_text(pretty_xml(fcpxml, "<!DOCTYPE fcpxml>"), encoding="utf-8")


def export_xmeml(manifest: dict, timeline_map: dict, brand: dict, out_path: Path) -> None:
    fps = int(brand["canvas"]["fps"])
    w = int(brand["canvas"]["width"])
    h = int(brand["canvas"]["height"])

    xmeml = ET.Element("xmeml", version="5")
    seq = ET.SubElement(xmeml, "sequence")
    ET.SubElement(seq, "name").text = "Screencast Rough Cut"
    ET.SubElement(seq, "duration").text = str(frames(timeline_map["expected_duration"], fps))
    rate = ET.SubElement(seq, "rate")
    ET.SubElement(rate, "timebase").text = str(fps)
    ET.SubElement(rate, "ntsc").text = "FALSE"

    media = ET.SubElement(seq, "media")
    video = ET.SubElement(media, "video")
    fmt = ET.SubElement(video, "format")
    sc = ET.SubElement(fmt, "samplecharacteristics")
    ET.SubElement(sc, "width").text = str(w)
    ET.SubElement(sc, "height").text = str(h)

    v1 = ET.SubElement(video, "track")
    v2 = ET.SubElement(video, "track")

    cam_path = manifest["cam"]["path"]
    screen_path = manifest["screen"]["path"] if manifest.get("screen") else cam_path

    def add_clip(track: ET.Element, name: str, path: str, start_f: int, end_f: int, in_f: int, out_f: int, idx: int) -> None:
        ci = ET.SubElement(track, "clipitem", id=f"clipitem-{idx}")
        ET.SubElement(ci, "name").text = name
        ET.SubElement(ci, "start").text = str(start_f)
        ET.SubElement(ci, "end").text = str(end_f)
        ET.SubElement(ci, "in").text = str(in_f)
        ET.SubElement(ci, "out").text = str(out_f)
        f_el = ET.SubElement(ci, "file", id=f"file-{abs(hash(path)) % 100000}")
        ET.SubElement(f_el, "name").text = Path(path).name
        ET.SubElement(f_el, "pathurl").text = file_uri(path)

    clip_idx = 1
    for entry in timeline_map["entries"]:
        st_f = frames(float(entry["output_start"]), fps)
        en_f = frames(float(entry["output_end"]), fps)
        if entry["kind"] == "cut":
            in_f = frames(float(entry["source_start"]), fps)
            out_f = frames(float(entry["source_end"]), fps)
            layout = entry.get("layout", "source")
            src = screen_path if layout in ("screen_only", "pip", "split") else cam_path
            add_clip(v1, f"{entry['id']} ({layout})", src, st_f, en_f, in_f, out_f, clip_idx)
            clip_idx += 1
            if layout in ("pip", "split") and screen_path != cam_path:
                add_clip(v2, f"{entry['id']}_cam", cam_path, st_f, en_f, in_f, out_f, clip_idx)
                clip_idx += 1
        elif entry.get("graphic_path"):
            add_clip(v1, entry["id"], entry["graphic_path"], st_f, en_f, 0, en_f - st_f, clip_idx)
            clip_idx += 1

    out_path.write_text(pretty_xml(xmeml, "<!DOCTYPE xmeml>"), encoding="utf-8")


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
