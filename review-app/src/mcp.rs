use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::db::{ReviewDb, VideoRecord};
use crate::model::{
    AnnotationRect, FEEDBACK_TAGS, build_agent_prompt, format_mmss, format_timecode,
    load_timeline_map_for, resolve_entry_at,
};

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "bwh-review";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct McpConfig {
    pub project_root: PathBuf,
    pub db_path: Option<PathBuf>,
    pub ipc_socket: String,
}

pub fn run_stdio_server(cfg: McpConfig) -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line_res in stdin.lock().lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                write_json_line(&mut stdout, &resp)?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC notifications (no `id`) receive no response.
        if id.is_none() || method.starts_with("notifications/") {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => {
                let client_proto = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(PROTOCOL_VERSION);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": client_proto,
                        "capabilities": {
                            "tools": { "listChanged": false }
                        },
                        "serverInfo": {
                            "name": SERVER_NAME,
                            "version": SERVER_VERSION
                        },
                        "instructions": "BWH Review MCP server. Pull timestamped video review comments stored by the BWH Review desktop app in SQLite (work/review.db), resolve comments after applying edits, add agent notes, or open a rendered video in a BWH Review tab."
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match dispatch_tool(&cfg, name, &args) {
                    Ok(result) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": result
                    }),
                    Err(err_msg) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": err_msg }],
                            "isError": true
                        }
                    }),
                }
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {other}") }
            }),
        };

        write_json_line(&mut stdout, &response)?;
    }

    Ok(())
}

fn write_json_line(out: &mut impl Write, val: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, val)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
    out.write_all(b"\n")?;
    out.flush()
}

fn open_db(cfg: &McpConfig) -> Result<ReviewDb, String> {
    if let Some(p) = &cfg.db_path {
        ReviewDb::open_at(p.clone()).map_err(|e| format!("Failed to open DB {}: {e}", p.display()))
    } else {
        ReviewDb::open(&cfg.project_root).map_err(|e| {
            format!(
                "Failed to open review DB under {}: {e}",
                cfg.project_root.display()
            )
        })
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_videos",
            "description": "List all videos tracked in BWH Review's SQLite database, ordered by most recently opened, with open/total comment counts, duration, and saved playhead position.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "get_comments",
            "description": "Pull timestamped review comments for a video from BWH Review. Defaults to the most recently opened video and open (unresolved) comments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "video_id": {
                        "type": "integer",
                        "description": "Optional numeric video ID from list_videos."
                    },
                    "video": {
                        "type": "string",
                        "description": "Optional path, filename, or substring matching the video (e.g. 'astra/final.mp4' or 'output/final.mp4'). Defaults to the most recently opened video."
                    },
                    "status": {
                        "type": "string",
                        "enum": ["open", "resolved", "all"],
                        "description": "Filter by resolution state. Defaults to 'open'."
                    },
                    "tag": {
                        "type": "string",
                        "description": "Optional tag filter (e.g. 'Cut / Trim', 'Layout', 'Audio', 'Pacing', 'Keep More', 'Note')."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "get_review_prompt",
            "description": "Return the formatted Markdown edit-feedback prompt for a video's open comments (identical to the 'Copy Prompt' button in BWH Review).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "video_id": { "type": "integer" },
                    "video": { "type": "string" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "resolve_comments",
            "description": "Mark one or more review comments as resolved (or reopen them with resolved=false). The running BWH Review app reflects changes automatically.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "description": "List of comment IDs to update."
                    },
                    "resolved": {
                        "type": "boolean",
                        "description": "true to mark resolved (default), false to reopen."
                    }
                },
                "required": ["ids"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_comment",
            "description": "Add a timestamped comment or marker to a video in BWH Review (automatically resolves cut_id/layout/source_sec from timeline_map.json when available).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "video_id": { "type": "integer" },
                    "video": { "type": "string" },
                    "timestamp_sec": {
                        "type": "number",
                        "description": "Start timestamp in seconds."
                    },
                    "end_sec": {
                        "type": "number",
                        "description": "Optional end timestamp in seconds for a range comment."
                    },
                    "tag": {
                        "type": "string",
                        "description": "Category tag (default: 'Note'). Standard tags: Cut / Trim, Layout, Audio, Pacing, Keep More, Note."
                    },
                    "text": {
                        "type": "string",
                        "description": "Comment body."
                    },
                    "attachment_path": {
                        "type": "string",
                        "description": "Optional path to an attached screenshot or reference image."
                    },
                    "rect": {
                        "type": "object",
                        "description": "Optional normalized region annotation {x, y, w, h} in [0..1].",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "w": { "type": "number" },
                            "h": { "type": "number" }
                        },
                        "required": ["x", "y", "w", "h"]
                    }
                },
                "required": ["timestamp_sec", "text"],
                "additionalProperties": false
            }
        },
        {
            "name": "delete_comment",
            "description": "Permanently delete a review comment by ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer" }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        },
        {
            "name": "open_video",
            "description": "Open a video file in BWH Review (adds a tab or switches to it if already open; launches BWH Review if not currently running).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute or project-relative path to the video file (e.g. 'output/final.mp4')."
                    }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        }
    ])
}

fn video_to_json(v: &VideoRecord) -> Value {
    json!({
        "id": v.id,
        "path": v.path.to_string_lossy(),
        "filename": v.filename,
        "duration_sec": v.duration_sec,
        "duration_mmss": format_mmss(v.duration_sec),
        "last_position_sec": v.last_position_sec,
        "last_position_timecode": format_timecode(v.last_position_sec),
        "open_count": v.open_count,
        "total_count": v.total_count
    })
}

fn dispatch_tool(cfg: &McpConfig, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "list_videos" => {
            let db = open_db(cfg)?;
            let videos = db.list_videos().map_err(|e| format!("DB error: {e}"))?;
            let payload = json!({
                "db_path": db.path().to_string_lossy(),
                "count": videos.len(),
                "videos": videos.iter().map(video_to_json).collect::<Vec<_>>()
            });
            Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
        }
        "get_comments" => {
            let db = open_db(cfg)?;
            let video_id = args.get("video_id").and_then(Value::as_i64);
            let video_q = args.get("video").and_then(Value::as_str);
            let status = args.get("status").and_then(Value::as_str).unwrap_or("open");
            let tag_filter = args.get("tag").and_then(Value::as_str);

            let Some(vid) = db
                .find_video(video_id, video_q)
                .map_err(|e| format!("DB error: {e}"))?
            else {
                return Err("No matching video found in review DB.".to_string());
            };

            let all_items = db
                .list_feedback(vid.id)
                .map_err(|e| format!("DB error: {e}"))?;

            let filtered: Vec<_> = all_items
                .into_iter()
                .filter(|item| match status {
                    "open" => !item.resolved,
                    "resolved" => item.resolved,
                    _ => true,
                })
                .filter(|item| {
                    tag_filter
                        .map(|t| item.tag.eq_ignore_ascii_case(t))
                        .unwrap_or(true)
                })
                .map(|item| {
                    let range = match item.end_sec {
                        Some(en) if en > item.timestamp_sec + 0.05 => format!(
                            "{} -> {}",
                            format_timecode(item.timestamp_sec),
                            format_timecode(en)
                        ),
                        _ => format_timecode(item.timestamp_sec),
                    };
                    let rect_val = item.rect.map(|r| {
                        let (px_x, px_y, px_w, px_h) = r.px_1080p();
                        json!({
                            "x": (r.x * 1000.0).round() / 1000.0,
                            "y": (r.y * 1000.0).round() / 1000.0,
                            "w": (r.w * 1000.0).round() / 1000.0,
                            "h": (r.h * 1000.0).round() / 1000.0,
                            "px_1080p": { "x": px_x, "y": px_y, "w": px_w, "h": px_h }
                        })
                    });
                    json!({
                        "id": item.id,
                        "timestamp_sec": item.timestamp_sec,
                        "end_sec": item.end_sec,
                        "timecode": range,
                        "tag": item.tag,
                        "text": item.text,
                        "cut_id": item.cut_id,
                        "layout": item.layout,
                        "source_sec": item.source_sec,
                        "source_mmss": item.source_sec.map(format_mmss),
                        "resolved": item.resolved,
                        "attachment_path": item.attachment_path,
                        "rect": rect_val
                    })
                })
                .collect();

            let payload = json!({
                "video": video_to_json(&vid),
                "status_filter": status,
                "count": filtered.len(),
                "comments": filtered
            });
            Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
        }
        "get_review_prompt" => {
            let db = open_db(cfg)?;
            let video_id = args.get("video_id").and_then(Value::as_i64);
            let video_q = args.get("video").and_then(Value::as_str);
            let Some(vid) = db
                .find_video(video_id, video_q)
                .map_err(|e| format!("DB error: {e}"))?
            else {
                return Err("No matching video found in review DB.".to_string());
            };
            let items = db
                .list_feedback(vid.id)
                .map_err(|e| format!("DB error: {e}"))?;
            let prompt = build_agent_prompt(db.path(), &vid.path, &items);
            Ok(text_result(prompt))
        }
        "resolve_comments" => {
            let db = open_db(cfg)?;
            let ids: Vec<i64> = args
                .get("ids")
                .and_then(Value::as_array)
                .ok_or("Missing required array parameter 'ids'")?
                .iter()
                .filter_map(Value::as_i64)
                .collect();
            if ids.is_empty() {
                return Err("'ids' must contain at least one integer comment ID".to_string());
            }
            let resolved = args
                .get("resolved")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut updated = 0usize;
            for id in &ids {
                updated += db
                    .set_resolved(*id, resolved)
                    .map_err(|e| format!("DB error updating id {id}: {e}"))?;
            }
            let payload = json!({
                "updated": updated,
                "resolved": resolved,
                "ids": ids
            });
            Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
        }
        "add_comment" => {
            let db = open_db(cfg)?;
            let video_id = args.get("video_id").and_then(Value::as_i64);
            let video_q = args.get("video").and_then(Value::as_str);
            let timestamp_sec = args
                .get("timestamp_sec")
                .and_then(Value::as_f64)
                .ok_or("Missing required numeric parameter 'timestamp_sec'")?;
            let end_sec = args
                .get("end_sec")
                .and_then(Value::as_f64)
                .filter(|&e| e > timestamp_sec + 0.05);
            let tag = args
                .get("tag")
                .and_then(Value::as_str)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("Note");
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("Missing required non-empty string parameter 'text'")?;

            let vid = match db
                .find_video(video_id, video_q)
                .map_err(|e| format!("DB error: {e}"))?
            {
                Some(v) => v,
                None => {
                    if let Some(q) = video_q {
                        let p = resolve_video_path(&cfg.project_root, q);
                        let id = db
                            .upsert_video(&p, 0.0)
                            .map_err(|e| format!("DB error: {e}"))?;
                        db.find_video(Some(id), None)
                            .map_err(|e| format!("DB error: {e}"))?
                            .ok_or("Failed to register video in DB")?
                    } else {
                        return Err("No matching video found in review DB.".to_string());
                    }
                }
            };

            let timeline = load_timeline_map_for(&cfg.project_root, &vid.path);
            let (cut_id, layout, source_sec) = timeline
                .as_ref()
                .and_then(|tl| resolve_entry_at(&tl.entries, timestamp_sec))
                .map(|(entry, src)| {
                    (
                        Some(entry.id.clone()),
                        if entry.layout.is_empty() {
                            Some(entry.kind.clone())
                        } else {
                            Some(entry.layout.clone())
                        },
                        Some(src),
                    )
                })
                .unwrap_or((None, None, None));

            let attachment_path = args
                .get("attachment_path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let rect = args
                .get("rect")
                .and_then(|v| serde_json::from_value::<AnnotationRect>(v.clone()).ok())
                .filter(AnnotationRect::is_meaningful);

            let new_id = db
                .insert_feedback(
                    vid.id,
                    timestamp_sec,
                    end_sec,
                    tag,
                    text,
                    cut_id.as_deref(),
                    layout.as_deref(),
                    source_sec,
                    false,
                    attachment_path,
                    rect,
                )
                .map_err(|e| format!("DB error: {e}"))?;

            let payload = json!({
                "id": new_id,
                "video_id": vid.id,
                "video": vid.path.to_string_lossy(),
                "timestamp_sec": timestamp_sec,
                "end_sec": end_sec,
                "tag": tag,
                "known_tags": FEEDBACK_TAGS,
                "cut_id": cut_id,
                "layout": layout,
                "source_sec": source_sec
            });
            Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
        }
        "delete_comment" => {
            let db = open_db(cfg)?;
            let id = args
                .get("id")
                .and_then(Value::as_i64)
                .ok_or("Missing required integer parameter 'id'")?;
            let deleted = db
                .delete_feedback(id)
                .map_err(|e| format!("DB error: {e}"))?;
            let payload = json!({ "deleted": deleted, "id": id });
            Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
        }
        "open_video" => {
            let raw = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("Missing required string parameter 'path'")?;
            let path = resolve_video_path(&cfg.project_root, raw);
            if !path.exists() {
                return Err(format!("Video file does not exist: {}", path.display()));
            }
            let canon = fs::canonicalize(&path).unwrap_or(path);
            let via = if let Ok(mut stream) = UnixStream::connect(&cfg.ipc_socket) {
                let line = format!("{}\n", canon.to_string_lossy());
                stream
                    .write_all(line.as_bytes())
                    .map_err(|e| format!("Failed writing to IPC socket: {e}"))?;
                "ipc_tab"
            } else {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("Could not resolve current binary: {e}"))?;
                Command::new(exe)
                    .arg(&canon)
                    .current_dir(&cfg.project_root)
                    .spawn()
                    .map_err(|e| format!("Failed to launch BWH Review: {e}"))?;
                "launched"
            };
            let payload = json!({
                "opened": canon.to_string_lossy(),
                "mode": via
            });
            Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
        }
        other => Err(format!("Unknown tool: {other}")),
    }
}

fn resolve_video_path(project_root: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else {
        project_root.join(p)
    }
}

fn text_result(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }]
    })
}
