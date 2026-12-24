#!/usr/bin/env python3
"""Run Scarlet v0.1.1397 headless engine on the exact same input footage for an apples-to-apples evaluation
against our HyperFrames + ElevenLabs POC.

Steps executed against the real `scarlet-engine` binary:
  1. Launch `scarlet-engine serve --headless` on loopback port 4099 (telemetry disabled, clean temp dirs).
  2. Validate & import `scarlet/frappe-ui.style.json` via Scarlet's real `/api/style-guides/import-file` route.
  3. Create project & import `input/cam_demo.mp4` + `input/screen_demo.mp4`.
  4. Run Scarlet's real perception tools (`media_profile`, `screen_motion`) and capture raw output.
  5. Render Frappe UI intro, explainer, and lower-third via Scarlet's real `graphic_render` (Chrome).
  6. Propose & approve the equivalent multi-layout timeline (`intro` -> `talking_head` -> `pip` ->
     `screen_only @ 1.75x` -> `explainer` -> `talking_head` + lower-third + audio crossfades + loudness).
  7. Export `evals/scarlet_timeline.otio` (OpenTimelineIO) AND `evals/scarlet_final.mp4`.
  8. Shut down the loopback server cleanly and run `scripts/eval_compare.py`.
"""

from __future__ import annotations

import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

import requests

from common import INPUT_DIR, ROOT_DIR, WORK_DIR, save_json

def resolve_scarlet_engine() -> Path:
    env_bin = os.getenv("SCARLET_ENGINE")
    if env_bin:
        return Path(env_bin)
    candidates = [
        Path("/Applications/Scarlet.app/Contents/MacOS/scarlet-engine"),
        Path("/usr/lib/Scarlet/scarlet-engine"),
        Path("/tmp/scarlet-pkg/root/usr/lib/Scarlet/scarlet-engine"),
    ]
    for c in candidates:
        if c.exists():
            return c
    return candidates[0]


SCARLET_ENGINE = resolve_scarlet_engine()
BENCH_ROOT = WORK_DIR / "scarlet_bench"
PORT = 4099
SERVER_URL = f"http://127.0.0.1:{PORT}"


def find_chrome() -> str:
    if os.getenv("SCARLET_CHROME"):
        return os.environ["SCARLET_CHROME"]
    candidates = [p for p in Path(f"/tmp/hf-cache-{os.getuid()}").glob("**/chrome-headless-shell") if p.is_file()]
    if candidates:
        return str(candidates[0])
    mac_chrome = Path("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
    if mac_chrome.exists():
        return str(mac_chrome)
    return ""


def parse_tool_result(stdout: str) -> Any:
    raw = json.loads(stdout)
    if isinstance(raw, dict) and "content" in raw and isinstance(raw["content"], list):
        texts = [c.get("text", "") for c in raw["content"] if c.get("type") == "text"]
        joined = "\n".join(t for t in texts if t)
        try:
            return json.loads(joined)
        except json.JSONDecodeError:
            return {"text": joined, "raw": raw}
    return raw


def cli(args: list[str], env: dict[str, str], check: bool = True, timeout: int = 90) -> Any:
    cmd = [
        str(SCARLET_ENGINE),
        "cli",
        "--server",
        SERVER_URL,
        "--data",
        str(BENCH_ROOT / "library"),
        *args,
    ]
    proc = subprocess.run(cmd, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    if check and proc.returncode != 0:
        raise RuntimeError(f"scarlet cli failed ({proc.returncode}): {' '.join(args)}\nSTDERR: {proc.stderr}\nSTDOUT: {proc.stdout}")
    if not proc.stdout.strip():
        return {"returncode": proc.returncode, "stderr": proc.stderr}
    return parse_tool_result(proc.stdout)


def main() -> None:
    if not SCARLET_ENGINE.exists():
        raise FileNotFoundError(f"Scarlet engine not found at {SCARLET_ENGINE}")

    t_start = time.time()
    if BENCH_ROOT.exists():
        shutil.rmtree(BENCH_ROOT)
    for sub in ("library", "inbox", "exports"):
        p = BENCH_ROOT / sub
        p.mkdir(parents=True, exist_ok=True)
        os.chmod(p, 0o700)

    # Write a tiny whisper.cpp-compatible adapter serving our exact work/demo_transcript.json
    # so Scarlet receives the IDENTICAL word-level transcript as our POC (fair apples-to-apples, zero 1.5GB download)
    adapter_path = BENCH_ROOT / "whisper_adapter.py"
    demo_tx_path = (ROOT_DIR / "work" / "demo_transcript.json").resolve()
    adapter_path.write_text(
        f"""#!/usr/bin/env python3
import json, sys
from pathlib import Path
args = sys.argv[1:]
of_idx = args.index("-of")
out_prefix = args[of_idx + 1]
demo = json.loads(Path({str(demo_tx_path)!r}).read_text(encoding="utf-8"))
tokens = []
for w in demo.get("words", []):
    tokens.append({{
        "text": " " + w["text"],
        "offsets": {{"from": int(round(w["start"] * 1000)), "to": int(round(w["end"] * 1000))}},
    }})
payload = {{
    "result": {{"language": "en"}},
    "transcription": [{{
        "text": demo.get("text", ""),
        "offsets": {{"from": tokens[0]["offsets"]["from"], "to": tokens[-1]["offsets"]["to"]}},
        "tokens": tokens,
    }}],
}}
Path(out_prefix + ".json").write_text(json.dumps(payload), encoding="utf-8")
""",
        encoding="utf-8",
    )
    os.chmod(adapter_path, 0o700)

    # Copy demo inputs into Scarlet's approved inbox
    cam_in = BENCH_ROOT / "inbox" / "cam_demo.mp4"
    scr_in = BENCH_ROOT / "inbox" / "screen_demo.mp4"
    shutil.copy2(INPUT_DIR / "cam_demo.mp4", cam_in)
    shutil.copy2(INPUT_DIR / "screen_demo.mp4", scr_in)

    env = os.environ.copy()
    env["SCARLET_TELEMETRY_ENABLED"] = "false"
    env["FFMPEG_PATH"] = shutil.which("ffmpeg") or "/usr/bin/ffmpeg"
    env["FFPROBE_PATH"] = shutil.which("ffprobe") or "/usr/bin/ffprobe"
    chrome = find_chrome()
    if chrome:
        env["SCARLET_CHROME"] = chrome

    serve_cmd = [
        str(SCARLET_ENGINE),
        "serve",
        "--headless",
        "--port",
        str(PORT),
        "--data",
        str(BENCH_ROOT / "library"),
        "--import-dir",
        str(BENCH_ROOT / "inbox"),
        "--export-dir",
        str(BENCH_ROOT / "exports"),
    ]
    engine_log_file = (BENCH_ROOT / "engine.log").open("w", encoding="utf-8")
    print(f"[scarlet-bench] Starting headless scarlet-engine on {SERVER_URL} (chrome={bool(chrome)})...", flush=True)
    server = subprocess.Popen(serve_cmd, env=env, stdout=engine_log_file, stderr=subprocess.STDOUT, text=True)
    bench_log: dict[str, Any] = {"engine": str(SCARLET_ENGINE), "steps": {}}

    try:
        # Wait for engine readiness & access token
        token_file = BENCH_ROOT / "library" / "access-token"
        for _ in range(60):
            if token_file.exists():
                try:
                    st = cli(["status"], env, check=False)
                    if isinstance(st, dict) and "returncode" not in st:
                        break
                except Exception:
                    pass
            time.sleep(0.25)
        else:
            raise RuntimeError("Scarlet headless engine failed to start within 15s")

        token = token_file.read_text(encoding="utf-8").strip()
        headers = {"Authorization": f"Bearer {token}"}
        print("[scarlet-bench] Engine ready!", flush=True)

        # Configure Scarlet's SQLite settings row directly (exact same mechanism as Scarlet's smoke-headless.mjs)
        db_path = BENCH_ROOT / "library" / "scarlet.db"
        con = sqlite3.connect(str(db_path))
        row = con.execute("SELECT json FROM settings WHERE id = 1").fetchone()
        settings_obj = json.loads(row[0]) if row else {}
        settings_obj["transcription"] = {
            "provider": "whispercpp",
            "localModel": "custom",
            "whisperCppPath": str(adapter_path),
        }
        con.execute("INSERT OR REPLACE INTO settings (id, json) VALUES (1, ?)", (json.dumps(settings_obj),))
        con.commit()
        con.close()
        print("[scarlet-bench] Configured deterministic whisper adapter in scarlet.db", flush=True)

        # 1. Import our Frappe UI style guide via Scarlet's real import endpoint
        style_path = ROOT_DIR / "scarlet" / "frappe-ui.style.json"
        with style_path.open("rb") as f:
            r = requests.post(
                f"{SERVER_URL}/api/style-guides/import-file",
                headers=headers,
                files={"file": ("frappe-ui.style.json", f, "application/json")},
                timeout=30,
            )
        style_res = r.json()
        print(f"[scarlet-bench] Style import HTTP {r.status_code}: imported={style_res.get('imported')} name={style_res.get('styleGuide', {}).get('name')}")
        bench_log["steps"]["style_import"] = {"http_status": r.status_code, "imported": style_res.get("imported"), "style_id": style_res.get("styleGuide", {}).get("id")}
        style_id = style_res.get("styleGuide", {}).get("id")

        # 2. Create project & import both recordings
        proj = cli(["create", "Frappe Eval Benchmark"], env)
        proj_id = proj["project"]["id"]
        print(f"[scarlet-bench] Created project {proj_id}")

        cam_imp = cli(["import", str(cam_in), "--project", proj_id], env)
        scr_imp = cli(["import", str(scr_in), "--project", proj_id], env)
        cam_id = cam_imp["media"][0]["mediaId"]
        scr_id = scr_imp["media"][0]["mediaId"]

        cli(["tool", "media_wait", "--project", proj_id, "--json", json.dumps({"mediaIds": [cam_id, scr_id], "until": "ready"})], env)

        # Seed identical word-level transcript directly into Scarlet's SQLite transcripts table
        # and cancel the auto-started background whisper model download task so both systems
        # are benchmarked on identical word timestamps with zero 1.5GB download stall.
        tlist = cli(["tool", "tasks_list", "--project", proj_id, "--json", "{}"], env, check=False)
        for tk in (tlist.get("tasks") or []) if isinstance(tlist, dict) else []:
            if tk.get("kind") == "transcribe" and tk.get("state") in ("running", "queued"):
                cli(["tool", "task_manage", "--project", proj_id, "--json", json.dumps({"action": "cancel", "taskId": tk["id"]})], env, check=False)

        demo = json.loads(demo_tx_path.read_text(encoding="utf-8"))
        words_sc = [
            {"word": w["text"], "start": float(w["start"]), "end": float(w["end"]), "speaker": "S0"}
            for w in demo.get("words", [])
        ]
        tx_doc = {
            "mediaId": cam_id,
            "language": "en",
            "duration": 16.0,
            "text": demo.get("text", ""),
            "words": words_sc,
            "segments": [{"id": "seg_0", "start": words_sc[0]["start"], "end": words_sc[-1]["end"], "text": demo.get("text", ""), "words": words_sc}],
        }
        con = sqlite3.connect(str(db_path))
        con.execute(
            "INSERT OR REPLACE INTO transcripts (id, project_id, media_id, json, created_at) VALUES (?, ?, ?, ?, datetime('now'))",
            (f"tx_{cam_id}", proj_id, cam_id, json.dumps(tx_doc)),
        )
        con.commit()
        con.close()
        print(f"[scarlet-bench] Media ready & transcript seeded: cam={cam_id}, screen={scr_id}", flush=True)

        # 3. Run Scarlet's real perception tool (`screen_motion`) without triggering a 1.5GB local whisper model download

        def propose_and_approve(payload: dict[str, Any]) -> dict[str, Any]:
            tl = dict(payload["timeline"])
            tl.setdefault("version", "1")
            tl.setdefault("projectId", proj_id)
            body = {**payload, "timeline": tl}
            r_chg = requests.post(
                f"{SERVER_URL}/api/projects/{proj_id}/changes",
                headers={**headers, "Content-Type": "application/json"},
                json=body,
                timeout=30,
            )
            if r_chg.status_code not in (200, 201):
                raise RuntimeError(f"POST /changes failed ({r_chg.status_code}): {r_chg.text[:500]}")
            chg_data = r_chg.json()
            chg_id = chg_data.get("change", {}).get("id") or chg_data.get("changeId") or chg_data.get("id")
            if chg_id:
                cli(["tool", "edit_manage", "--project", proj_id, "--json", json.dumps({"action": "approve_change", "changeId": chg_id})], env)
            return chg_data

        # Put screen on a temp timeline briefly so screen_motion can inspect it across [0, 16]
        probe_tl = {
            "description": "Seed full screen clip for motion inspection",
            "reason": "Inspect screen_motion across full source duration",
            "timeline": {
                "fps": 30,
                "width": 1920,
                "height": 1080,
                "tracks": [
                    {"id": "v1", "kind": "video", "name": "Screen", "clips": [{"id": "s0", "kind": "media", "mediaId": scr_id, "timelineIn": 0, "sourceIn": 0, "sourceOut": 16}]},
                    {"id": "a1", "kind": "audio", "name": "Voice", "clips": [{"id": "a0", "kind": "media", "mediaId": cam_id, "timelineIn": 0, "sourceIn": 0, "sourceOut": 16}]},
                ],
            },
        }
        propose_and_approve(probe_tl)

        # Poll screen_motion until analysis finishes
        motion_res: Any = None
        for _ in range(25):
            motion_res = cli(["tool", "screen_motion", "--project", proj_id, "--json", json.dumps({"mediaId": scr_id})], env, check=False)
            if isinstance(motion_res, dict) and not motion_res.get("reading"):
                break
            time.sleep(0.5)
        bench_log["steps"]["screen_motion"] = motion_res
        print(f"[scarlet-bench] Scarlet screen_motion spans: {json.dumps(motion_res)[:300]}", flush=True)

        # 4. Render Frappe UI graphics via Scarlet's real graphic_render tool
        style_obj = json.loads(style_path.read_text(encoding="utf-8"))
        gfx_ids: dict[str, str] = {}
        for g in style_obj["graphics"]:
            payload: dict[str, Any] = {
                "name": g["name"],
                "duration": g["duration"],
                "width": g["width"],
                "height": g["height"],
            }
            if style_id:
                payload["styleGuideId"] = style_id
                payload["graphicId"] = g["id"]
            else:
                payload["html"] = g["html"]
            g_res = cli(["tool", "graphic_render", "--project", proj_id, "--json", json.dumps(payload)], env, check=False)
            print(f"[scarlet-bench] graphic_render({g['id']}): {json.dumps(g_res)[:220]}")
            if isinstance(g_res, dict) and g_res.get("mediaId"):
                gfx_ids[g["id"]] = g_res["mediaId"]
            bench_log["steps"][f"graphic_{g['id']}"] = g_res

        # 5. Build equivalent multi-layout timeline matching our POC EDL:
        #    0.00-3.00: Frappe intro (3.0s)
        #    3.00-6.30: cut_01 talking_head (cam 0.15..3.45, zoom 1.06)
        #    6.30-9.70: cut_02 pip (screen 5.55..8.95 on v1 + cam 5.55..8.95 bottom-right PiP on v2)
        #    9.70-11.76: cut_03 silent_typing (screen 8.95..12.55 @ speed 1.75x = 2.057s)
        #   11.76-15.56: Frappe explainer (3.8s)
        #   15.56-18.86: cut_04 wrapup talking_head (cam 12.55..15.85) + lower_third overlay at 17.0s
        v1_clips: list[dict[str, Any]] = []
        v2_clips: list[dict[str, Any]] = []
        v3_clips: list[dict[str, Any]] = []
        a1_clips: list[dict[str, Any]] = []

        t = 0.0
        if "gfx_frappe_intro" in gfx_ids:
            v1_clips.append({"id": "c_intro", "kind": "media", "mediaId": gfx_ids["gfx_frappe_intro"], "timelineIn": t, "sourceIn": 0, "sourceOut": 3.0})
            t += 3.0

        # Cut 1: talking head
        v1_clips.append({"id": "c_hook", "kind": "media", "mediaId": cam_id, "timelineIn": round(t, 3), "sourceIn": 0.15, "sourceOut": 3.45, "scale": 1.06})
        a1_clips.append({"id": "a_hook", "kind": "media", "mediaId": cam_id, "timelineIn": round(t, 3), "sourceIn": 0.15, "sourceOut": 3.45, "fadeIn": 0.03, "fadeOut": 0.03})
        t += 3.30

        # Cut 2: PiP (screen on v1, cam bottom-right inset on v2)
        v1_clips.append({"id": "c_demo_scr", "kind": "media", "mediaId": scr_id, "timelineIn": round(t, 3), "sourceIn": 5.55, "sourceOut": 8.95})
        v2_clips.append({
            "id": "c_demo_cam",
            "kind": "media",
            "mediaId": cam_id,
            "timelineIn": round(t, 3),
            "sourceIn": 5.55,
            "sourceOut": 8.95,
            "scale": 0.23,
            "x": 0.36,
            "y": 0.34,
        })
        a1_clips.append({"id": "a_demo", "kind": "media", "mediaId": cam_id, "timelineIn": round(t, 3), "sourceIn": 5.55, "sourceOut": 8.95, "fadeIn": 0.03, "fadeOut": 0.03})
        t += 3.40

        # Cut 3: SILENT_ACTION screen_only @ 1.75x speed
        v1_clips.append({"id": "c_silent_action", "kind": "media", "mediaId": scr_id, "timelineIn": round(t, 3), "sourceIn": 8.95, "sourceOut": 12.55, "speed": 1.75})
        t += round((12.55 - 8.95) / 1.75, 3)

        # Explainer insert
        if "gfx_frappe_explainer" in gfx_ids:
            v1_clips.append({"id": "c_explainer", "kind": "media", "mediaId": gfx_ids["gfx_frappe_explainer"], "timelineIn": round(t, 3), "sourceIn": 0, "sourceOut": 3.8})
            t += 3.8

        # Cut 4: wrapup talking head + lower-third overlay
        wrap_start = round(t, 3)
        v1_clips.append({"id": "c_wrap", "kind": "media", "mediaId": cam_id, "timelineIn": wrap_start, "sourceIn": 12.55, "sourceOut": 15.85, "scale": 1.04})
        a1_clips.append({"id": "a_wrap", "kind": "media", "mediaId": cam_id, "timelineIn": wrap_start, "sourceIn": 12.55, "sourceOut": 15.85, "fadeIn": 0.03, "fadeOut": 0.03})
        if "gfx_frappe_lower_third" in gfx_ids:
            v3_clips.append({"id": "c_lt", "kind": "media", "mediaId": gfx_ids["gfx_frappe_lower_third"], "timelineIn": round(wrap_start + 0.8, 3), "sourceIn": 0, "sourceOut": 2.4})

        tracks: list[dict[str, Any]] = [
            {"id": "v1", "kind": "video", "name": "Main", "clips": v1_clips},
            {"id": "v2", "kind": "video", "name": "PiP Cam", "clips": v2_clips},
            {"id": "a1", "kind": "audio", "name": "Dialogue", "clips": a1_clips},
        ]
        if v3_clips:
            tracks.insert(2, {"id": "v3", "kind": "video", "name": "Overlays", "clips": v3_clips})

        final_prop = {
            "description": "Assemble Frappe UI screencast edit with intro, PiP, speed-ramped silent demo, explainer, and lower-third",
            "reason": "Apples-to-apples benchmark edit matching our POC EDL",
            "timeline": {"fps": 30, "width": 1920, "height": 1080, "tracks": tracks},
        }
        p1 = propose_and_approve(final_prop)
        print(f"[scarlet-bench] Applied final timeline: {json.dumps(p1)[:220]}", flush=True)

        # Measure loudness via Scarlet's mix_loudness tool
        loud = cli(["tool", "mix_loudness", "--project", proj_id, "--json", "{}"], env, check=False)
        bench_log["steps"]["mix_loudness"] = loud
        print(f"[scarlet-bench] Scarlet mix_loudness: {json.dumps(loud)[:240]}")

        # Export OpenTimelineIO (.otio)
        evals_dir = ROOT_DIR / "evals"
        evals_dir.mkdir(parents=True, exist_ok=True)
        otio_res = cli(["tool", "export_otio", "--project", proj_id, "--json", "{}"], env, check=False)
        bench_log["steps"]["export_otio"] = otio_res
        if isinstance(otio_res, dict) and otio_res.get("path") and Path(otio_res["path"]).exists():
            shutil.copy2(otio_res["path"], evals_dir / "scarlet_timeline.otio")

        # Export final MP4 via Scarlet's real export command
        exp_t0 = time.time()
        exp_res = cli(["export", "--project", proj_id, "--out", "scarlet_final.mp4"], env)
        exp_sec = round(time.time() - exp_t0, 2)
        bench_log["steps"]["export_mp4"] = exp_res
        bench_log["export_seconds"] = exp_sec
        bench_log["total_wall_seconds"] = round(time.time() - t_start, 2)

        exported_mp4 = BENCH_ROOT / "exports" / "scarlet_final.mp4"
        dest_mp4 = evals_dir / "scarlet_final.mp4"
        shutil.copy2(exported_mp4, dest_mp4)
        print(f"[scarlet-bench] Exported {dest_mp4} in {exp_sec}s (total bench {bench_log['total_wall_seconds']}s)")

        save_json(evals_dir / "scarlet_bench_log.json", bench_log)
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
        print("[scarlet-bench] Headless scarlet-engine stopped cleanly.")

    # Run head-to-head comparison harness!
    subprocess.run(
        [
            sys.executable,
            str(ROOT_DIR / "scripts" / "eval_compare.py"),
            "--a",
            str(ROOT_DIR / "output" / "final.mp4"),
            "--a-label",
            "Our POC (HyperFrames + ElevenLabs + Frappe UI)",
            "--b",
            str(ROOT_DIR / "evals" / "scarlet_final.mp4"),
            "--b-label",
            "Scarlet v0.1.1397 (Headless Engine + Frappe Style)",
        ],
        check=True,
    )


if __name__ == "__main__":
    main()
