#!/usr/bin/env python3
"""Deep in-process EDL & Timeline domain module.

Single source of truth for:
  - Canonical EDL normalization and IDs (shared by audio_enhance, render_graphics, assemble)
  - Visual-Activity Silence Guard interval verification (pre-render & post-render)
  - Speed-adjusted timeline sequencing, word-to-output projection, overlay anchoring, SFX scheduling
  - ASS caption generation and speed-aware FCPXML 1.13 / Premiere FCP7 xmeml serialization

Zero subprocess, network, or filesystem side effects: all functions operate purely in-process.
"""

from __future__ import annotations

import hashlib
from pathlib import Path
from typing import Any
from urllib.parse import quote
from xml.dom import minidom
from xml.etree import ElementTree as ET


def canonical_cut_id(cut: dict[str, Any], index_1based: int) -> str:
    cid = cut.get("id")
    return str(cid) if cid not in (None, "") else f"cut_{index_1based:02d}"


def canonical_insert_id(ins: dict[str, Any], index_1based: int) -> str:
    iid = ins.get("id")
    return str(iid) if iid not in (None, "") else f"insert_{index_1based:02d}"


def canonical_overlay_id(ov: dict[str, Any], index_1based: int) -> str:
    oid = ov.get("id")
    return str(oid) if oid not in (None, "") else f"overlay_{index_1based:02d}"


def expected_cut_duration(start: float, end: float, speed: float = 1.0) -> float:
    src_dur = float(end) - float(start)
    spd = float(speed)
    if src_dur <= 0.0:
        raise ValueError(f"Cut end ({end}) must be greater than start ({start})")
    if spd <= 0.0:
        raise ValueError(f"Cut speed ({speed}) must be positive")
    return round(src_dur / spd, 4)


def normalize_edl(edl: dict[str, Any]) -> dict[str, Any]:
    """Normalize an EDL dict with canonical IDs and validated cut speeds/durations."""
    intro_raw = edl.get("intro")
    intro = None
    if intro_raw:
        intro = {
            **intro_raw,
            "id": "intro",
            "template": intro_raw.get("template", "intro"),
            "duration": float(intro_raw.get("duration", 4.0)),
            "props": dict(intro_raw.get("props") or {}),
        }

    cuts: list[dict[str, Any]] = []
    for idx, cut in enumerate(edl.get("cuts", []), 1):
        start = float(cut["start"])
        end = float(cut["end"])
        speed = float(cut.get("speed", 1.0))
        expected_cut_duration(start, end, speed)
        cuts.append(
            {
                **cut,
                "id": canonical_cut_id(cut, idx),
                "start": start,
                "end": end,
                "speed": speed,
                "layout": str(cut.get("layout", "source")),
                "beat": str(cut.get("beat", "")),
            }
        )

    inserts: list[dict[str, Any]] = []
    for idx, ins in enumerate(edl.get("inserts", []), 1):
        inserts.append(
            {
                **ins,
                "id": canonical_insert_id(ins, idx),
                "after_cut_id": str(ins.get("after_cut_id", "")),
                "template": ins.get("template", "explainer"),
                "duration": float(ins.get("duration", 4.5)),
                "props": dict(ins.get("props") or {}),
            }
        )

    overlays: list[dict[str, Any]] = []
    for idx, ov in enumerate(edl.get("overlays", []), 1):
        overlays.append(
            {
                **ov,
                "id": canonical_overlay_id(ov, idx),
                "template": ov.get("template", "lower-third"),
                "duration": float(ov.get("duration", 4.0)),
                "alpha": bool(ov.get("alpha", True)),
                "props": dict(ov.get("props") or {}),
            }
        )

    return {
        **edl,
        "intro": intro,
        "cuts": cuts,
        "inserts": inserts,
        "overlays": overlays,
        "allow_drop_silent_actions": list(edl.get("allow_drop_silent_actions") or []),
    }


def iter_edl_sfx_specs(edl: dict[str, Any]) -> list[tuple[str, str, float]]:
    """Return canonical `(sfx_key, prompt, duration_seconds)` tuples for every EDL SFX cue."""
    norm = normalize_edl(edl)
    specs: list[tuple[str, str, float]] = []

    def add_spec(spec: Any, key: str) -> None:
        if not spec:
            return
        if isinstance(spec, str):
            prompt, dur = spec, 1.0
        else:
            prompt = spec.get("prompt")
            dur = float(spec.get("duration_seconds", 1.0))
        if prompt:
            specs.append((key, str(prompt), dur))

    if norm["intro"]:
        add_spec(norm["intro"].get("sfx"), "intro")
    for ins in norm["inserts"]:
        add_spec(ins.get("sfx"), f"insert:{ins['id']}")
    for ov in norm["overlays"]:
        add_spec(ov.get("sfx"), f"overlay:{ov['id']}")

    return specs


def check_silent_actions_preserved(
    manifest: dict[str, Any],
    edl: dict[str, Any],
    *,
    min_coverage: float = 0.65,
) -> list[dict[str, Any]]:
    """Flag any SILENT_ACTION interval dropped below `min_coverage` without explicit opt-out."""
    cuts = edl.get("cuts", [])
    allowed = set(edl.get("allow_drop_silent_actions") or [])
    dropped: list[dict[str, Any]] = []
    for s in manifest.get("silences", []):
        if s.get("classification") != "SILENT_ACTION":
            continue
        st, en = float(s["start"]), float(s["end"])
        dur = max(0.01, en - st)
        covered = 0.0
        for c in cuts:
            ov = max(0.0, min(en, float(c["end"])) - max(st, float(c["start"])))
            covered += ov
        coverage_ratio = covered / dur
        if coverage_ratio < min_coverage and s["id"] not in allowed:
            dropped.append(
                {
                    "id": s["id"],
                    "start": st,
                    "end": en,
                    "motion_score": s.get("motion_score"),
                    "coverage_ratio": round(coverage_ratio, 3),
                    "preview_strip": s.get("preview_strip"),
                }
            )
    return dropped


def atempo_chain(speed: float) -> str:
    """Build chained FFmpeg `atempo` filters (valid range 0.5..2.0 per stage)."""
    if abs(speed - 1.0) < 1e-3:
        return "anull"
    factors: list[float] = []
    s = float(speed)
    while s > 2.0:
        factors.append(2.0)
        s /= 2.0
    while s < 0.5:
        factors.append(0.5)
        s /= 0.5
    factors.append(s)
    return ",".join(f"atempo={f:.5f}" for f in factors)


def map_words_to_output(
    words: list[dict[str, Any]],
    timeline_entries: list[dict[str, Any]],
) -> list[dict[str, Any]]:
    """Project source word timestamps onto exact output timeline timestamps."""
    mapped: list[dict[str, Any]] = []
    for entry in timeline_entries:
        if entry["kind"] != "cut":
            continue
        s0, s1 = float(entry["source_start"]), float(entry["source_end"])
        o0 = float(entry["output_start"])
        spd = float(entry.get("speed", 1.0))
        for w in words:
            ws, we = float(w["start"]), float(w["end"])
            if we <= s0 or ws >= s1:
                continue
            cs = max(ws, s0)
            ce = min(we, s1)
            if ce - cs < 0.02:
                continue
            mapped.append(
                {
                    "word": w["word"],
                    "start": round(o0 + (cs - s0) / spd, 3),
                    "end": round(o0 + (ce - s0) / spd, 3),
                    "speaker": w.get("speaker", "S0"),
                    "cut_id": entry["id"],
                }
            )
    return mapped


def resolve_overlay_start(ov: dict[str, Any], mapped_words: list[dict[str, Any]]) -> float:
    """Resolve overlay start time either directly (`at_output_sec`) or anchored to a payoff word."""
    if ov.get("at_output_sec") is not None:
        return max(0.0, float(ov["at_output_sec"]))
    anchor = (ov.get("anchor_word") or "").strip().lower()
    reveal = float(ov.get("reveal_sec", 0.35))
    if anchor:
        for w in mapped_words:
            clean = w["word"].lower().strip(".,!?;:\"'()[]")
            if clean == anchor or anchor in clean:
                return max(0.0, round(float(w["start"]) - reveal, 3))
    return 0.0


def resolve_timeline(
    edl: dict[str, Any],
    *,
    graphics_manifest: dict[str, Any] | None = None,
    sfx_manifest: dict[str, Any] | None = None,
    words: list[dict[str, Any]] | None = None,
    actual_durations: dict[str, float] | None = None,
    sfx_gain_db: float = -12.0,
) -> dict[str, Any]:
    """Resolve an EDL into canonical entries, output words, overlays (preserving prores_path), and SFX events.

    Works both as a pure dry-run planner (when `actual_durations` is omitted) and as the exact
    timeline builder after segment encoding (when `actual_durations` maps entry IDs to measured durations).
    """
    norm = normalize_edl(edl)
    gfx = graphics_manifest or {}
    sfx = sfx_manifest or {}
    durs = actual_durations or {}

    entries: list[dict[str, Any]] = []
    sfx_events: list[dict[str, Any]] = []
    cursor = 0.0

    # 1. Optional Intro
    if norm["intro"] and (graphics_manifest is None or "intro" in gfx):
        g_intro = gfx.get("intro", {})
        dur = float(durs.get("intro", g_intro.get("duration", norm["intro"]["duration"])))
        entry: dict[str, Any] = {
            "id": "intro",
            "kind": "intro",
            "output_start": round(cursor, 4),
            "output_end": round(cursor + dur, 4),
            "duration": round(dur, 4),
        }
        if g_intro.get("path"):
            entry["graphic_path"] = g_intro["path"]
        entries.append(entry)
        if "intro" in sfx:
            sfx_events.append({"path": sfx["intro"], "at_sec": round(cursor + 0.05, 4), "gain_db": float(sfx_gain_db)})
        cursor += dur

    # Index full-screen inserts by after_cut_id
    inserts_by_cut: dict[str, list[dict[str, Any]]] = {}
    for ins in norm["inserts"]:
        inserts_by_cut.setdefault(ins["after_cut_id"], []).append(ins)

    # 2. Cuts + interleaved inserts
    for cut in norm["cuts"]:
        cid = cut["id"]
        dur = float(durs.get(cid, expected_cut_duration(cut["start"], cut["end"], cut["speed"])))
        entries.append(
            {
                "id": cid,
                "kind": "cut",
                "layout": cut["layout"],
                "speed": cut["speed"],
                "source_start": cut["start"],
                "source_end": cut["end"],
                "output_start": round(cursor, 4),
                "output_end": round(cursor + dur, 4),
                "duration": round(dur, 4),
                "beat": cut["beat"],
            }
        )
        cursor += dur

        for ins in inserts_by_cut.get(cid, []):
            iid = ins["id"]
            if graphics_manifest is not None and iid not in gfx:
                continue
            g_ins = gfx.get(iid, {})
            idur = float(durs.get(iid, g_ins.get("duration", ins["duration"])))
            ins_entry: dict[str, Any] = {
                "id": iid,
                "kind": "insert",
                "after_cut_id": cid,
                "output_start": round(cursor, 4),
                "output_end": round(cursor + idur, 4),
                "duration": round(idur, 4),
            }
            if g_ins.get("path"):
                ins_entry["graphic_path"] = g_ins["path"]
            entries.append(ins_entry)
            sfx_key = f"insert:{iid}"
            if sfx_key in sfx:
                sfx_events.append({"path": sfx[sfx_key], "at_sec": round(cursor + 0.05, 4), "gain_db": float(sfx_gain_db)})
            cursor += idur

    mapped_words = map_words_to_output(words or [], entries)

    # 3. Transparent overlays + overlay SFX
    resolved_overlays: list[dict[str, Any]] = []
    for ov in norm["overlays"]:
        oid = ov["id"]
        if graphics_manifest is not None and oid not in gfx:
            continue
        start_t = resolve_overlay_start(ov, mapped_words)
        g_ov = gfx.get(oid, {})
        ov_record: dict[str, Any] = {
            "id": oid,
            "path": g_ov.get("path", ""),
            "format": g_ov.get("format", "webm" if ov["alpha"] else "mp4"),
            "alpha": bool(g_ov.get("alpha", ov["alpha"])),
            "start_sec": start_t,
            "duration": float(g_ov.get("duration", ov["duration"])),
        }
        if g_ov.get("prores_path"):
            ov_record["prores_path"] = g_ov["prores_path"]
        resolved_overlays.append(ov_record)
        sfx_key = f"overlay:{oid}"
        if sfx_key in sfx:
            sfx_events.append({"path": sfx[sfx_key], "at_sec": round(start_t, 4), "gain_db": float(sfx_gain_db)})

    return {
        "entries": entries,
        "expected_duration": round(cursor, 4),
        "mapped_words": mapped_words,
        "overlays": resolved_overlays,
        "sfx": sfx_events,
    }


def fmt_ass_time(sec: float) -> str:
    sec = max(0.0, sec)
    h = int(sec // 3600)
    m = int((sec % 3600) // 60)
    s = sec % 60
    return f"{h}:{m:02d}:{s:05.2f}"


def build_ass_captions(mapped_words: list[dict[str, Any]], brand: dict[str, Any]) -> str:
    """Serialize output-mapped words into a complete ASS subtitle document."""
    cw, ch = int(brand["canvas"]["width"]), int(brand["canvas"]["height"])
    cap = brand["captions"]
    font = cap.get("font_name", "DejaVu Sans")
    size = int(cap.get("font_size", 52))
    margin_v = int(cap.get("margin_bottom", 64))
    max_words = int(cap.get("max_words_per_line", 5))

    header = f"""[Script Info]
ScriptType: v4.00+
PlayResX: {cw}
PlayResY: {ch}
WrapStyle: 0

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,{font},{size},&H00FFFFFF,&H0038BDF8,&H00121826,&H900B0F19,1,0,0,0,100,100,0,0,1,4,2,2,80,80,{margin_v},1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""
    lines = [header]
    clean_words = [w for w in mapped_words if not (w["word"].startswith("[") and w["word"].endswith("]"))]

    chunks: list[list[dict[str, Any]]] = []
    cur: list[dict[str, Any]] = []
    for w in clean_words:
        if cur:
            prev = cur[-1]
            crossed_cut = w.get("cut_id") != prev.get("cut_id")
            ended_sentence = prev["word"].endswith((".", "?", "!"))
            if len(cur) >= max_words or (w["start"] - prev["end"]) > 0.55 or crossed_cut or ended_sentence:
                chunks.append(cur)
                cur = []
        cur.append(w)
    if cur:
        chunks.append(cur)

    for chunk in chunks:
        st = chunk[0]["start"]
        en = max(st + 0.25, chunk[-1]["end"])
        text = " ".join(w["word"] for w in chunk).replace("{", "").replace("}", "")
        lines.append(f"Dialogue: 0,{fmt_ass_time(st)},{fmt_ass_time(en)},Default,,0,0,0,,{text}")

    return "\n".join(lines) + "\n"


def file_uri(path: str) -> str:
    return "file://" + quote(str(Path(path).resolve()))


def frames(sec: float, fps: int) -> int:
    return int(round(sec * fps))


def rational(sec: float, fps: int) -> str:
    return f"{frames(sec, fps)}/{fps}s"


def _pretty_xml(elem: ET.Element, doctype: str | None = None) -> str:
    raw = ET.tostring(elem, encoding="utf-8")
    parsed = minidom.parseString(raw)
    body = parsed.toprettyxml(indent="  ", encoding="utf-8").decode("utf-8")
    if doctype:
        lines = body.splitlines()
        return "\n".join([lines[0], doctype, *lines[1:]]) + "\n"
    return body


def _attach_fcpxml_timemap(clip_el: ET.Element, out_dur: float, src_st: float, src_en: float, fps: int) -> None:
    tm = ET.SubElement(clip_el, "timeMap")
    ET.SubElement(tm, "timept", time="0s", value=rational(src_st, fps), interp="linear")
    ET.SubElement(tm, "timept", time=rational(out_dur, fps), value=rational(src_en, fps), interp="linear")


def build_fcpxml(manifest: dict[str, Any], timeline_map: dict[str, Any], brand: dict[str, Any]) -> str:
    """Serialize a resolved timeline to speed-aware FCPXML 1.13 (Resolve / Final Cut Pro)."""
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
        duration=rational(float(timeline_map["expected_duration"]), fps),
        tcStart="0s",
        tcFormat="NDF",
    )
    spine = ET.SubElement(seq, "spine")

    for entry in timeline_map["entries"]:
        kind = entry["kind"]
        out_dur = float(entry["duration"])
        out_st = float(entry["output_start"])
        if kind in ("intro", "insert") and entry.get("graphic_path"):
            gid = register_asset(entry["graphic_path"], Path(entry["graphic_path"]).name, out_dur, False)
            ET.SubElement(
                spine,
                "asset-clip",
                ref=gid,
                offset=rational(out_st, fps),
                name=entry["id"],
                start="0s",
                duration=rational(out_dur, fps),
            )
        elif kind == "cut":
            src_st = float(entry["source_start"])
            src_en = float(entry["source_end"])
            speed = float(entry.get("speed", 1.0))
            is_retimed = abs(speed - 1.0) > 1e-3
            layout = entry.get("layout", "source")
            base_ref = screen_id if layout in ("screen_only", "pip", "split") else cam_id
            clip = ET.SubElement(
                spine,
                "asset-clip",
                ref=base_ref,
                offset=rational(out_st, fps),
                name=f"{entry['id']} ({layout})",
                start=rational(src_st, fps),
                duration=rational(out_dur, fps),
            )
            if is_retimed:
                _attach_fcpxml_timemap(clip, out_dur, src_st, src_en, fps)
            if layout in ("pip", "split") and cam_id != base_ref:
                cam_clip = ET.SubElement(
                    clip,
                    "asset-clip",
                    ref=cam_id,
                    lane="1",
                    offset=rational(src_st, fps),
                    name=f"{entry['id']}_cam",
                    start=rational(src_st, fps),
                    duration=rational(out_dur, fps),
                )
                if is_retimed:
                    _attach_fcpxml_timemap(cam_clip, out_dur, src_st, src_en, fps)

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

    return _pretty_xml(fcpxml, "<!DOCTYPE fcpxml>")


def _stable_file_id(path: str) -> str:
    digest = hashlib.sha1(path.encode("utf-8")).hexdigest()[:10]
    return f"file-{digest}"


def build_xmeml(manifest: dict[str, Any], timeline_map: dict[str, Any], brand: dict[str, Any]) -> str:
    """Serialize a resolved timeline to speed-aware FCP7 xmeml v5 (Adobe Premiere Pro)."""
    fps = int(brand["canvas"]["fps"])
    w = int(brand["canvas"]["width"])
    h = int(brand["canvas"]["height"])

    xmeml = ET.Element("xmeml", version="5")
    seq = ET.SubElement(xmeml, "sequence")
    ET.SubElement(seq, "name").text = "Screencast Rough Cut"
    ET.SubElement(seq, "duration").text = str(frames(float(timeline_map["expected_duration"]), fps))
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

    def add_clip(
        track: ET.Element,
        name: str,
        path: str,
        start_f: int,
        end_f: int,
        in_f: int,
        out_f: int,
        idx: int,
        speed: float = 1.0,
    ) -> None:
        ci = ET.SubElement(track, "clipitem", id=f"clipitem-{idx}")
        ET.SubElement(ci, "name").text = name
        ET.SubElement(ci, "start").text = str(start_f)
        ET.SubElement(ci, "end").text = str(end_f)
        ET.SubElement(ci, "in").text = str(in_f)
        ET.SubElement(ci, "out").text = str(out_f)
        f_el = ET.SubElement(ci, "file", id=_stable_file_id(path))
        ET.SubElement(f_el, "name").text = Path(path).name
        ET.SubElement(f_el, "pathurl").text = file_uri(path)
        if abs(speed - 1.0) > 1e-3:
            flt = ET.SubElement(ci, "filter")
            eff = ET.SubElement(flt, "effect")
            ET.SubElement(eff, "name").text = "Time Remap"
            ET.SubElement(eff, "effectid").text = "timeremap"
            ET.SubElement(eff, "effectcategory").text = "motion"
            ET.SubElement(eff, "effecttype").text = "motion"
            ET.SubElement(eff, "mediatype").text = "video"
            param = ET.SubElement(eff, "parameter")
            ET.SubElement(param, "parameterid").text = "speed"
            ET.SubElement(param, "name").text = "speed"
            ET.SubElement(param, "value").text = f"{speed * 100.0:.2f}"

    clip_idx = 1
    for entry in timeline_map["entries"]:
        st_f = frames(float(entry["output_start"]), fps)
        en_f = frames(float(entry["output_end"]), fps)
        if entry["kind"] == "cut":
            in_f = frames(float(entry["source_start"]), fps)
            out_f = frames(float(entry["source_end"]), fps)
            speed = float(entry.get("speed", 1.0))
            layout = entry.get("layout", "source")
            src = screen_path if layout in ("screen_only", "pip", "split") else cam_path
            add_clip(v1, f"{entry['id']} ({layout})", src, st_f, en_f, in_f, out_f, clip_idx, speed=speed)
            clip_idx += 1
            if layout in ("pip", "split") and screen_path != cam_path:
                add_clip(v2, f"{entry['id']}_cam", cam_path, st_f, en_f, in_f, out_f, clip_idx, speed=speed)
                clip_idx += 1
        elif entry.get("graphic_path"):
            add_clip(v1, entry["id"], entry["graphic_path"], st_f, en_f, 0, en_f - st_f, clip_idx)
            clip_idx += 1

    return _pretty_xml(xmeml, "<!DOCTYPE xmeml>")
