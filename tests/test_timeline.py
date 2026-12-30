"""In-process tests for scripts/timeline.py (EDL normalization, timeline math, silent guard, captions, NLE XML)."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path
from xml.etree import ElementTree as ET

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))

import timeline as tl


BRAND = {
    "canvas": {"width": 1920, "height": 1080, "fps": 30},
    "audio": {"sfx_gain_db": -12.0},
    "captions": {
        "enabled": True,
        "font_name": "Inter",
        "font_size": 52,
        "margin_bottom": 64,
        "max_words_per_line": 4,
    },
}

MANIFEST = {
    "cam": {"path": "/studio/input/cam.mp4", "filename": "cam.mp4", "duration": 60.0},
    "screen": {"path": "/studio/input/screen.mp4", "filename": "screen.mp4", "duration": 60.0},
    "silences": [
        {"id": "sil_01", "start": 10.0, "end": 14.0, "classification": "SILENT_ACTION", "motion_score": 0.045},
        {"id": "sil_02", "start": 25.0, "end": 29.0, "classification": "SILENT_ACTION", "motion_score": 0.031},
        {"id": "sil_03", "start": 40.0, "end": 43.0, "classification": "DEAD_AIR", "motion_score": 0.001},
    ],
}


class TimelineTest(unittest.TestCase):
    def test_canonical_ids_match_between_edl_normalization_and_sfx_specs(self) -> None:
        edl = {
            "intro": {"duration": 3.5, "sfx": {"prompt": "soft whoosh", "duration_seconds": 0.8}},
            "cuts": [{"start": 0.0, "end": 10.0, "layout": "pip"}],
            "inserts": [{"after_cut_id": "cut_01", "duration": 4.0, "sfx": "clean chime"}],
            "overlays": [{"at_output_sec": 5.0, "duration": 3.0, "sfx": {"prompt": "subtle pop", "duration_seconds": 0.5}}],
        }
        norm = tl.normalize_edl(edl)
        self.assertEqual(norm["cuts"][0]["id"], "cut_01")
        self.assertEqual(norm["inserts"][0]["id"], "insert_01")
        self.assertEqual(norm["overlays"][0]["id"], "overlay_01")

        # Previously audio_enhance used 0-based `insert:0`/`overlay:0` while assemble looked up `insert:insert_01`
        sfx_keys = [key for key, _, _ in tl.iter_edl_sfx_specs(edl)]
        self.assertEqual(sfx_keys, ["intro", "insert:insert_01", "overlay:overlay_01"])

    def test_resolve_timeline_speed_ramps_words_overlays_sfx_and_prores(self) -> None:
        edl = {
            "intro": {"duration": 3.0, "sfx": "whoosh"},
            "cuts": [
                {"id": "cut_01", "start": 0.0, "end": 10.0, "layout": "talking_head", "speed": 1.0},
                {"id": "cut_02", "start": 10.0, "end": 20.0, "layout": "pip", "speed": 2.0},
            ],
            "inserts": [{"after_cut_id": "cut_01", "duration": 4.0, "sfx": "chime"}],
            "overlays": [{"anchor_word": "deploy", "reveal_sec": 0.5, "duration": 3.0, "sfx": "pop"}],
        }
        graphics = {
            "intro": {"path": "/studio/work/graphics/intro.mp4", "format": "mp4", "duration": 3.0},
            "insert_01": {"path": "/studio/work/graphics/insert_01.mp4", "format": "mp4", "duration": 4.0},
            "overlay_01": {
                "path": "/studio/work/graphics/overlay_01.webm",
                "prores_path": "/studio/work/graphics/overlay_01_prores4444.mov",
                "format": "webm",
                "alpha": True,
                "duration": 3.0,
            },
        }
        sfx = {
            "intro": "/studio/work/sfx/intro.wav",
            "insert:insert_01": "/studio/work/sfx/ins.wav",
            "overlay:overlay_01": "/studio/work/sfx/ov.wav",
        }
        words = [
            {"word": "Hello", "start": 1.0, "end": 1.4},
            {"word": "deploy!", "start": 14.0, "end": 14.6},  # 4s into 2x cut_02 -> output 17.0 + 2.0 = 19.0s
        ]

        resolved = tl.resolve_timeline(
            edl,
            graphics_manifest=graphics,
            sfx_manifest=sfx,
            words=words,
            sfx_gain_db=-10.0,
        )

        # intro (0..3) + cut_01 (3..13) + insert_01 (13..17) + cut_02 at 2x (17..22)
        self.assertEqual(resolved["expected_duration"], 22.0)
        self.assertEqual([e["id"] for e in resolved["entries"]], ["intro", "cut_01", "insert_01", "cut_02"])
        self.assertEqual(resolved["entries"][3]["output_start"], 17.0)
        self.assertEqual(resolved["entries"][3]["output_end"], 22.0)
        self.assertEqual(resolved["entries"][3]["duration"], 5.0)

        # Word projection on 2x speed cut
        self.assertEqual(resolved["mapped_words"][1]["word"], "deploy!")
        self.assertEqual(resolved["mapped_words"][1]["start"], 19.0)
        self.assertEqual(resolved["mapped_words"][1]["end"], 19.3)

        # Overlay anchored to "deploy!" minus 0.5s reveal AND preserves prores_path
        self.assertEqual(len(resolved["overlays"]), 1)
        ov = resolved["overlays"][0]
        self.assertEqual(ov["start_sec"], 18.5)
        self.assertEqual(ov["prores_path"], "/studio/work/graphics/overlay_01_prores4444.mov")

        # All 3 SFX matched using canonical keys
        self.assertEqual(len(resolved["sfx"]), 3)
        self.assertEqual([ev["at_sec"] for ev in resolved["sfx"]], [0.05, 13.05, 18.5])

    def test_silent_action_guard_flags_dropped_and_respects_opt_out(self) -> None:
        edl = {
            "cuts": [
                {"start": 0.0, "end": 14.0},  # covers sil_01 (10..14) 100%
                {"start": 25.0, "end": 26.0},  # covers sil_02 (25..29) only 25% (<65%)
            ],
            "allow_drop_silent_actions": [],
        }
        dropped = tl.check_silent_actions_preserved(MANIFEST, edl)
        self.assertEqual([d["id"] for d in dropped], ["sil_02"])
        self.assertEqual(dropped[0]["coverage_ratio"], 0.25)

        edl["allow_drop_silent_actions"] = ["sil_02"]
        self.assertEqual(tl.check_silent_actions_preserved(MANIFEST, edl), [])

    def test_build_ass_captions_chunks_on_cut_sentence_and_filters_placeholders(self) -> None:
        words = [
            {"word": "[speech_segment_1]", "start": 0.0, "end": 1.0, "cut_id": "cut_01"},
            {"word": "First", "start": 1.0, "end": 1.2, "cut_id": "cut_01"},
            {"word": "sentence.", "start": 1.2, "end": 1.5, "cut_id": "cut_01"},
            {"word": "Next", "start": 1.6, "end": 1.8, "cut_id": "cut_01"},
            {"word": "{clean}", "start": 1.8, "end": 2.0, "cut_id": "cut_02"},
        ]
        ass = tl.build_ass_captions(words, BRAND)
        dialogues = [line for line in ass.splitlines() if line.startswith("Dialogue:")]
        self.assertEqual(len(dialogues), 3)
        self.assertIn("First sentence.", dialogues[0])
        self.assertIn("Next", dialogues[1])
        self.assertIn("clean", dialogues[2])
        self.assertNotIn("{", dialogues[2])
        self.assertNotIn("[speech_segment_1]", ass)

    def test_fcpxml_and_xmeml_handle_speed_ramps_without_overlap_and_preserve_prores(self) -> None:
        edl = {
            "cuts": [
                {"id": "cut_01", "start": 0.0, "end": 10.0, "layout": "pip", "speed": 2.0},
                {"id": "cut_02", "start": 20.0, "end": 25.0, "layout": "talking_head", "speed": 1.0},
            ],
            "overlays": [{"id": "lt_01", "at_output_sec": 1.0, "duration": 2.0}],
        }
        graphics = {
            "lt_01": {
                "path": "/studio/work/graphics/lt_01.webm",
                "prores_path": "/studio/work/graphics/lt_01_prores4444.mov",
                "format": "webm",
                "alpha": True,
                "duration": 2.0,
            }
        }
        resolved = tl.resolve_timeline(edl, graphics_manifest=graphics)

        # FCPXML checks: cut_01 is 10s source at 2x -> 5s (150/30s) on spine; cut_02 starts at 150/30s (no overlap!)
        fcpxml_str = tl.build_fcpxml(MANIFEST, resolved, BRAND)
        root = ET.fromstring(fcpxml_str)
        spine_clips = root.findall("./library/event/project/sequence/spine/asset-clip")
        self.assertEqual(len(spine_clips), 2)
        self.assertEqual(spine_clips[0].attrib["offset"], "0/30s")
        self.assertEqual(spine_clips[0].attrib["duration"], "150/30s")
        self.assertEqual(spine_clips[1].attrib["offset"], "150/30s")
        self.assertEqual(spine_clips[1].attrib["duration"], "150/30s")

        # Retimed cut carries FCPXML <timeMap> on both base clip and lane-1 PiP cam clip
        base_tm = spine_clips[0].find("timeMap")
        self.assertIsNotNone(base_tm)
        pts = base_tm.findall("timept")
        self.assertEqual([(p.attrib["time"], p.attrib["value"]) for p in pts], [("0s", "0/30s"), ("150/30s", "300/30s")])

        cam_lane = spine_clips[0].find("asset-clip[@lane='1']")
        self.assertIsNotNone(cam_lane)
        self.assertIsNotNone(cam_lane.find("timeMap"))

        # ProRes 4444 alpha asset used for overlay
        assets = {a.attrib["name"]: a for a in root.findall("./resources/asset")}
        self.assertIn("lt_01_prores4444.mov", assets)

        # Premiere xmeml checks: deterministic file IDs + Time Remap speed=200.00 filter
        xmeml_str = tl.build_xmeml(MANIFEST, resolved, BRAND)
        xroot = ET.fromstring(xmeml_str)
        v1_clips = xroot.findall("./sequence/media/video/track[1]/clipitem")
        self.assertEqual(len(v1_clips), 2)
        self.assertEqual((v1_clips[0].findtext("start"), v1_clips[0].findtext("end")), ("0", "150"))
        self.assertEqual((v1_clips[1].findtext("start"), v1_clips[1].findtext("end")), ("150", "300"))
        self.assertEqual(v1_clips[0].findtext("filter/effect/parameter/value"), "200.00")
        self.assertIsNone(v1_clips[1].find("filter"))
        self.assertEqual(xmeml_str, tl.build_xmeml(MANIFEST, resolved, BRAND))

    def test_atempo_chain_and_validation(self) -> None:
        self.assertEqual(tl.atempo_chain(1.0), "anull")
        self.assertEqual(tl.atempo_chain(4.0), "atempo=2.00000,atempo=2.00000")
        self.assertEqual(tl.atempo_chain(0.25), "atempo=0.50000,atempo=0.50000")
        with self.assertRaises(ValueError):
            tl.expected_cut_duration(5.0, 5.0, 1.0)
        with self.assertRaises(ValueError):
            tl.expected_cut_duration(0.0, 5.0, 0.0)


if __name__ == "__main__":
    unittest.main()
