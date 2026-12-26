"""Run with uv run python -m unittest discover -s tests."""

import json
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from xml.etree import ElementTree

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import archive_project as archive


class ArchiveTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name).resolve()
        self.library = base / "Video Projects"
        self.studio = base / "studio"
        self.work = self.studio / "work"
        self.output = self.studio / "output"
        for folder in [self.work / "qc", self.output, self.studio / "input"]:
            folder.mkdir(parents=True)
        self.original = base / "cam & screen.mp4"
        self.original.write_bytes(b"original")
        link = self.studio / "input/cam.mp4"
        link.symlink_to(self.original)
        self.movie = self.output / "final_v2.mp4"
        self.movie.write_bytes(b"approved")
        self.layer = self.work / "title card.mov"
        self.layer.write_bytes(b"overlay")
        (self.work / "manifest.json").write_text(json.dumps({"cam": {"path": str(link)}}))
        (self.work / "timeline_map.json").write_text(json.dumps(
            {"output_video": str(self.movie), "expected_duration": 10}))
        (self.work / "edl.json").write_text(json.dumps({"overlay": str(self.layer)}))
        (self.work / "qc/qc_report.json").write_text(json.dumps(
            {"video": str(self.movie), "overall_status": "PASS"}))
        (self.output / "timeline_v2.fcpxml").write_text(
            f'<fcpxml><media-rep src="{link.as_uri()}"/></fcpxml>')
        (self.output / "timeline_v2_premiere.xml").write_text(
            f'<xmeml><pathurl>{self.layer.as_uri()}</pathurl></xmeml>')
        self.config = {"title": "My demo", "recorded": "2026-12-24",
                       "final": {"video": "output/final_v2.mp4", "edit": "work"}}
        self.enterContext(patch.object(archive, "ROOT_DIR", self.studio))
        self.enterContext(patch.object(archive, "ffprobe_info", return_value={"has_video": True, "duration": 10}))

    def plan(self):
        return archive.plan("demo", self.config, self.library)

    def test_independent_copy_and_feedback_scope(self):
        with sqlite3.connect(self.work / "review.db") as db:
            db.executescript("""
                CREATE TABLE videos(id, path);
                CREATE TABLE feedback(id, video_id, timestamp_sec, end_sec, resolved, tag, text, attachment_path);
                INSERT INTO feedback VALUES (1,1,1,NULL,0,'Note','Selected',NULL),(2,2,1,NULL,0,'Note','Unrelated',NULL);
            """)
            db.executemany("INSERT INTO videos VALUES (?,?)", [(1, str(self.movie)), (2, "/other/video.mp4")])
        plan = self.plan()
        plan.save(True)
        self.assertFalse(self.library.exists())
        plan.save(False)
        root = plan.target
        self.original.unlink()
        self.layer.unlink()
        camera = root / "03-footage/camera" / self.original.name
        self.assertEqual(camera.read_bytes(), b"original")
        edit = root / "05-edit/long-form"
        fcp = ElementTree.parse(edit / "timeline.fcpxml")
        self.assertEqual(fcp.find("media-rep").get("src"), camera.as_uri())
        xml = ElementTree.parse(edit / "timeline_premiere.xml")
        overlay = Path(json.loads((edit / "edl.json").read_text())["overlay"])
        self.assertTrue(overlay.is_relative_to(root))
        self.assertEqual(overlay.read_bytes(), b"overlay")
        self.assertEqual(xml.findtext("pathurl"), overlay.as_uri())
        feedback = (root / "06-review/feedback.md").read_text()
        self.assertIn("Selected", feedback)
        self.assertNotIn("Unrelated", feedback)
        with self.assertRaises(FileExistsError):
            self.plan()

    def test_reject_missing_media_and_mismatched_versions(self):
        self.layer.unlink()
        with self.assertRaises(FileNotFoundError):
            self.plan()
        self.layer.write_bytes(b"overlay")
        (self.work / "qc/qc_report.json").write_text(json.dumps({"video": str(self.original)}))
        with self.assertRaisesRegex(ValueError, "different render"):
            self.plan()
        self.assertFalse(self.library.exists())

    def test_failed_copy_leaves_no_project(self):
        plan = self.plan()
        with patch.object(archive.shutil, "copy2", side_effect=OSError("disk error")):
            with self.assertRaisesRegex(OSError, "disk error"):
                plan.save(False)
        self.assertEqual(list(self.library.iterdir()), [])
        self.assertTrue(self.original.is_file())
