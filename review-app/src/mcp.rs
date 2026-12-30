use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

use crate::model::{
    AnnotationRect, FEEDBACK_TAGS, format_mmss, format_time_range, format_timecode,
};
use crate::review_store::{CommentFilter, CommentStatus, NewComment, ReviewStore, VideoRecord};

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "nitpick";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct McpConfig {
    pub project_root: PathBuf,
    pub db_path: Option<PathBuf>,
    pub ipc_socket: String,
}

pub struct McpServer {
    cfg: McpConfig,
    store: Option<ReviewStore>,
}

impl McpServer {
    pub fn new(cfg: McpConfig) -> Self {
        Self { cfg, store: None }
    }

    fn store(&mut self) -> Result<&ReviewStore, String> {
        if self.store.is_none() {
            let opened = if let Some(p) = &self.cfg.db_path {
                ReviewStore::open_at(&self.cfg.project_root, p.clone())
                    .map_err(|e| format!("Failed to open DB {}: {e}", p.display()))?
            } else {
                ReviewStore::open(&self.cfg.project_root).map_err(|e| {
                    format!(
                        "Failed to open review DB under {}: {e}",
                        self.cfg.project_root.display()
                    )
                })?
            };
            self.store = Some(opened);
        }
        Ok(self.store.as_ref().expect("store initialized"))
    }

    pub fn serve(&mut self, reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
        for line_res in reader.lines() {
            let line = line_res?;
            if let Some(resp) = self.handle_line(&line) {
                write_json_line(&mut writer, &resp)?;
            }
        }
        Ok(())
    }

    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }

        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                }));
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC notifications (no `id`) receive no response.
        if id.is_none() || method.starts_with("notifications/") {
            return None;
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
                        "instructions": "Nitpick MCP server. Pull timestamped video review comments stored by the Nitpick desktop app in SQLite (work/review.db), resolve comments after applying edits, add agent notes, or open a rendered video in a Nitpick tab."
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
                match self.dispatch_tool(name, &args) {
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

        Some(response)
    }

    fn dispatch_tool(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "list_videos" => {
                let store = self.store()?;
                let videos = store.list_videos().map_err(|e| format!("DB error: {e}"))?;
                let payload = json!({
                    "db_path": store.path().to_string_lossy(),
                    "count": videos.len(),
                    "videos": videos.iter().map(video_to_json).collect::<Vec<_>>()
                });
                Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
            }
            "get_comments" => {
                let store = self.store()?;
                let video_id = args.get("video_id").and_then(Value::as_i64);
                let video_q = args.get("video").and_then(Value::as_str);
                let status = args.get("status").and_then(Value::as_str).unwrap_or("open");
                let tag_filter = args.get("tag").and_then(Value::as_str);

                let Some(vid) = store
                    .find_video(video_id, video_q)
                    .map_err(|e| format!("DB error: {e}"))?
                else {
                    return Err("No matching video found in review DB.".to_string());
                };

                let items = store
                    .list_comments(
                        vid.id,
                        CommentFilter {
                            status: CommentStatus::from_str_lossy(status),
                            tag: tag_filter,
                        },
                    )
                    .map_err(|e| format!("DB error: {e}"))?;

                let filtered: Vec<_> = items
                    .into_iter()
                    .map(|item| {
                        let range = format_time_range(item.timestamp_sec, item.end_sec, " -> ");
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
                let store = self.store()?;
                let video_id = args.get("video_id").and_then(Value::as_i64);
                let video_q = args.get("video").and_then(Value::as_str);
                let Some(vid) = store
                    .find_video(video_id, video_q)
                    .map_err(|e| format!("DB error: {e}"))?
                else {
                    return Err("No matching video found in review DB.".to_string());
                };
                let prompt = store
                    .review_prompt_for_video(&vid)
                    .map_err(|e| format!("DB error: {e}"))?;
                Ok(text_result(prompt))
            }
            "resolve_comments" => {
                let store = self.store()?;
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
                    updated += store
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
                let store = self.store()?;
                let video_id = args.get("video_id").and_then(Value::as_i64);
                let video_q = args.get("video").and_then(Value::as_str);
                let timestamp_sec = args
                    .get("timestamp_sec")
                    .and_then(Value::as_f64)
                    .ok_or("Missing required numeric parameter 'timestamp_sec'")?;
                let end_sec = args.get("end_sec").and_then(Value::as_f64);
                let tag = args.get("tag").and_then(Value::as_str).unwrap_or("Note");
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or("Missing required non-empty string parameter 'text'")?;

                let Some(vid) = store
                    .find_or_register_video(video_id, video_q)
                    .map_err(|e| format!("DB error: {e}"))?
                else {
                    return Err("No matching video found in review DB.".to_string());
                };

                let attachment_path = args.get("attachment_path").and_then(Value::as_str);
                let rect = args
                    .get("rect")
                    .and_then(|v| serde_json::from_value::<AnnotationRect>(v.clone()).ok());

                let created = store
                    .add_comment(
                        vid.id,
                        &vid.path,
                        None,
                        NewComment {
                            timestamp_sec,
                            end_sec,
                            tag,
                            text,
                            attachment_path,
                            rect,
                            resolved: false,
                        },
                    )
                    .map_err(|e| format!("DB error: {e}"))?;

                let payload = json!({
                    "id": created.id,
                    "video_id": vid.id,
                    "video": vid.path.to_string_lossy(),
                    "timestamp_sec": created.timestamp_sec,
                    "end_sec": created.end_sec,
                    "tag": created.tag,
                    "known_tags": FEEDBACK_TAGS,
                    "cut_id": created.cut_id,
                    "layout": created.layout,
                    "source_sec": created.source_sec
                });
                Ok(text_result(serde_json::to_string_pretty(&payload).unwrap()))
            }
            "delete_comment" => {
                let store = self.store()?;
                let id = args
                    .get("id")
                    .and_then(Value::as_i64)
                    .ok_or("Missing required integer parameter 'id'")?;
                let deleted = store
                    .delete_comment(id)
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
                let path = self.store()?.resolve_video_path(raw);
                if !path.exists() {
                    return Err(format!("Video file does not exist: {}", path.display()));
                }
                let canon = fs::canonicalize(&path).unwrap_or(path);
                let via = if let Ok(mut stream) = UnixStream::connect(&self.cfg.ipc_socket) {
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
                        .current_dir(&self.cfg.project_root)
                        .spawn()
                        .map_err(|e| format!("Failed to launch Nitpick: {e}"))?;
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
}

pub fn run_stdio_server(cfg: McpConfig) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut server = McpServer::new(cfg);
    server.serve(stdin.lock(), stdout.lock())
}

fn write_json_line(out: &mut impl Write, val: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, val)
        .map_err(|e| io::Error::other(e.to_string()))?;
    out.write_all(b"\n")?;
    out.flush()
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_videos",
            "description": "List all videos tracked in Nitpick's SQLite database, ordered by most recently opened, with open/total comment counts, duration, and saved playhead position.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "get_comments",
            "description": "Pull timestamped review comments for a video from Nitpick. Defaults to the most recently opened video and open (unresolved) comments.",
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
            "description": "Return the formatted Markdown edit-feedback prompt for a video's open comments (identical to the 'Copy Prompt' button in Nitpick).",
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
            "description": "Mark one or more review comments as resolved (or reopen them with resolved=false). The running Nitpick app reflects changes automatically.",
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
            "description": "Add a timestamped comment or marker to a video in Nitpick (automatically resolves cut_id/layout/source_sec from timeline_map.json when available).",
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
            "description": "Open a video file in Nitpick (adds a tab or switches to it if already open; launches Nitpick if not currently running).",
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

fn text_result(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static MCP_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn mcp_roundtrip_reuses_review_store_and_enriches_comments() {
        let n = MCP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("nitpick_mcp_{}_{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("work")).unwrap();
        fs::create_dir_all(root.join("output")).unwrap();
        let video = root.join("output/final.mp4");
        fs::write(&video, b"fake").unwrap();

        let mut server = McpServer::new(McpConfig {
            project_root: root.clone(),
            db_path: None,
            ipc_socket: root.join("unused.sock").to_string_lossy().to_string(),
        });

        let init = server
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "nitpick");

        // Notifications return no response.
        assert!(
            server
                .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );

        let add = server
            .handle_line(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "add_comment",
                    "arguments": {
                        "video": "output/final.mp4",
                        "timestamp_sec": 3.2,
                        "end_sec": 5.4,
                        "tag": "Cut / Trim",
                        "text": "Tighten intro"
                    }
                }
            }).to_string())
            .unwrap();
        assert!(add["result"].get("isError").is_none());

        let list = server
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_comments","arguments":{}}}"#)
            .unwrap();
        let body: Value =
            serde_json::from_str(list["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["count"], 1);
        assert_eq!(body["comments"][0]["timecode"], "00:03.2 -> 00:05.4");
        assert_eq!(body["comments"][0]["text"], "Tighten intro");

        let _ = fs::remove_dir_all(&root);
    }
}
