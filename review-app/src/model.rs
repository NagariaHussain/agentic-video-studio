use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct TimelineMap {
    #[serde(alias = "video")]
    pub output_video: Option<String>,
    pub actual_duration: Option<f64>,
    pub expected_duration: Option<f64>,
    #[serde(default)]
    pub entries: Vec<TimelineEntry>,
}

fn null_as_zero<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or(0.0))
}

#[derive(Debug, Clone, Deserialize)]
pub struct TimelineEntry {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub layout: String,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default, deserialize_with = "null_as_zero")]
    pub source_start: f64,
    #[serde(default, deserialize_with = "null_as_zero")]
    pub source_end: f64,
    pub output_start: f64,
    pub output_end: f64,
}

fn default_speed() -> f64 {
    1.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct OutputWord {
    pub word: String,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub cut_id: String,
}

#[derive(Debug, Clone)]
pub struct TranscriptCue {
    pub start: f64,
    pub end: f64,
    pub cut_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AnnotationRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl AnnotationRect {
    pub fn normalized(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let lx = x0.min(x1).clamp(0.0, 1.0);
        let ly = y0.min(y1).clamp(0.0, 1.0);
        let rx = x0.max(x1).clamp(0.0, 1.0);
        let ry = y0.max(y1).clamp(0.0, 1.0);
        Self {
            x: lx,
            y: ly,
            w: (rx - lx).max(0.0),
            h: (ry - ly).max(0.0),
        }
    }

    pub fn is_meaningful(&self) -> bool {
        self.w >= 0.015 && self.h >= 0.015
    }

    pub fn px_1080p(&self) -> (i32, i32, i32, i32) {
        (
            (self.x * 1920.0).round() as i32,
            (self.y * 1080.0).round() as i32,
            (self.w * 1920.0).round() as i32,
            (self.h * 1080.0).round() as i32,
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedbackItem {
    #[serde(default)]
    pub id: i64,
    pub timestamp_sec: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_sec: Option<f64>,
    pub tag: String,
    pub text: String,
    #[serde(default)]
    pub cut_id: Option<String>,
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub source_sec: Option<f64>,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<AnnotationRect>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FeedbackFile {
    pub video: String,
    pub items: Vec<FeedbackItem>,
}

pub const FEEDBACK_TAGS: &[&str] = &[
    "Cut / Trim",
    "Layout",
    "Audio",
    "Pacing",
    "Keep More",
    "Note",
];

pub fn format_timecode(sec: f64) -> String {
    let sec = sec.max(0.0);
    let total_tenths = (sec * 10.0).round() as u64;
    let tenths = total_tenths % 10;
    let total_secs = total_tenths / 10;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{:02}:{:02}.{}", mins, secs, tenths)
}

pub fn format_mmss(sec: f64) -> String {
    let sec = sec.max(0.0).floor() as u64;
    format!("{:02}:{:02}", sec / 60, sec % 60)
}

pub fn human_layout_label(layout: &str, kind: &str) -> String {
    match layout {
        "talking_head" => "Camera".to_string(),
        "pip" => "PiP".to_string(),
        "pip_right" => "PiP Right".to_string(),
        "screen_only" => "Screen".to_string(),
        "graphic_card" => "Graphic".to_string(),
        "split" => "Split".to_string(),
        "" => match kind {
            "graphic" | "graphic_card" => "Graphic".to_string(),
            "" => "Clip".to_string(),
            other => other.replace('_', " "),
        },
        other => other.replace('_', " "),
    }
}

pub fn human_clip_label(id: &str) -> String {
    let trimmed = id.trim();
    if let Some(num) = trimmed
        .strip_prefix("cut_")
        .or_else(|| trimmed.strip_prefix('c'))
        .and_then(|s| s.parse::<u32>().ok())
    {
        format!("Clip {num}")
    } else if trimmed.is_empty() {
        String::new()
    } else {
        trimmed.replace('_', " ")
    }
}

pub fn format_compact_path(path: &Path) -> String {
    let file = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("video.mp4");
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        format!("{parent}/{file}")
    } else {
        file.to_string()
    }
}

pub fn is_same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

pub fn resolve_entry_at(entries: &[TimelineEntry], t: f64) -> Option<(&TimelineEntry, f64)> {
    for e in entries {
        if t >= e.output_start && t <= e.output_end + 0.05 {
            let spd = if e.speed > 0.0 { e.speed } else { 1.0 };
            let src = e.source_start + (t - e.output_start).max(0.0) * spd;
            return Some((e, src));
        }
    }
    entries.last().map(|e| (e, e.source_end))
}

pub fn load_timeline_map_for(root: &Path, video_path: &Path) -> Option<TimelineMap> {
    let mut candidates = Vec::new();
    if let Some(parent_name) = video_path.parent().and_then(|p| p.file_name()) {
        let dir = root.join("work").join(parent_name);
        if let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) {
            if let Some(suffix) = stem.strip_prefix("final_") {
                candidates.push(dir.join(format!("timeline_map_{suffix}.json")));
            }
        }
        candidates.push(dir.join("timeline_map.json"));
    }
    candidates.push(root.join("work/timeline_map.json"));
    for cand in candidates {
        let Ok(data) = fs::read_to_string(&cand) else {
            continue;
        };
        let Ok(tm) = serde_json::from_str::<TimelineMap>(&data) else {
            continue;
        };
        if let Some(out_v) = tm.output_video.as_deref() {
            if is_same_file(video_path, Path::new(out_v)) {
                return Some(tm);
            }
        }
    }
    None
}

pub fn load_transcript_cues_for(root: &Path, video_path: &Path) -> Vec<TranscriptCue> {
    let mut candidates = vec![root.join("work/words_output.json")];
    if let Some(parent_name) = video_path.parent().and_then(|p| p.file_name()) {
        candidates.insert(0, root.join("work").join(parent_name).join("words_output.json"));
    }
    // Only attach root words_output.json if video matches work/timeline_map.json
    let root_tm_matches = fs::read_to_string(root.join("work/timeline_map.json"))
        .ok()
        .and_then(|d| serde_json::from_str::<TimelineMap>(&d).ok())
        .and_then(|tm| tm.output_video)
        .map(|p| is_same_file(video_path, Path::new(&p)))
        .unwrap_or(false);

    let chosen = candidates.into_iter().find(|p| {
        if !p.exists() {
            return false;
        }
        if *p == root.join("work/words_output.json") {
            return root_tm_matches;
        }
        true
    });
    let Some(p) = chosen else {
        return Vec::new();
    };
    let Ok(data) = fs::read_to_string(p) else {
        return Vec::new();
    };
    let Ok(words) = serde_json::from_str::<Vec<OutputWord>>(&data) else {
        return Vec::new();
    };

    let mut cues = Vec::new();
    let mut buf: Vec<&OutputWord> = Vec::new();

    let flush = |buf: &mut Vec<&OutputWord>, cues: &mut Vec<TranscriptCue>| {
        if buf.is_empty() {
            return;
        }
        let start = buf.first().unwrap().start;
        let end = buf.last().unwrap().end;
        let cut_id = buf.first().unwrap().cut_id.clone();
        let text = buf
            .iter()
            .map(|w| w.word.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        cues.push(TranscriptCue {
            start,
            end,
            cut_id,
            text,
        });
        buf.clear();
    };

    for w in &words {
        if let Some(prev) = buf.last() {
            let ended_sentence = prev.word.ends_with('.')
                || prev.word.ends_with('?')
                || prev.word.ends_with('!');
            let long_gap = w.start - prev.end > 0.85;
            if buf.len() >= 14 || ended_sentence || long_gap {
                flush(&mut buf, &mut cues);
            }
        }
        buf.push(w);
    }
    flush(&mut buf, &mut cues);
    cues
}

pub fn build_agent_prompt(db_path: &Path, video_path: &Path, items: &[FeedbackItem]) -> String {
    let open: Vec<&FeedbackItem> = items.iter().filter(|i| !i.resolved).collect();
    if open.is_empty() {
        return "No open review comments yet.".to_string();
    }
    let mut out = String::new();
    out.push_str(&format!(
        "Apply these timestamped review edits to `{}` (stored in SQLite `{}`):\n\n",
        video_path.display(),
        db_path.display()
    ));
    for (idx, item) in open.iter().enumerate() {
        let range_str = match item.end_sec {
            Some(en) if en > item.timestamp_sec + 0.05 => format!(
                "{} - {}",
                format_timecode(item.timestamp_sec),
                format_timecode(en)
            ),
            _ => format_timecode(item.timestamp_sec),
        };
        let mut meta = Vec::new();
        if let Some(cid) = &item.cut_id {
            meta.push(cid.clone());
        }
        if let Some(lay) = &item.layout {
            meta.push(lay.clone());
        }
        if let Some(src) = item.source_sec {
            meta.push(format!("src {}", format_timecode(src)));
        }
        let meta_str = if meta.is_empty() {
            String::new()
        } else {
            format!(" ({})", meta.join(", "))
        };
        out.push_str(&format!(
            "{}. [{}]{} [{}] {}\n",
            idx + 1,
            range_str,
            meta_str,
            item.tag,
            item.text
        ));
        if let Some(rect) = item.rect {
            let (px_x, px_y, px_w, px_h) = rect.px_1080p();
            out.push_str(&format!(
                "   - Region box: x={:.1}% y={:.1}% w={:.1}% h={:.1}% (1920x1080: x={px_x} y={px_y} w={px_w} h={px_h})\n",
                rect.x * 100.0,
                rect.y * 100.0,
                rect.w * 100.0,
                rect.h * 100.0
            ));
        }
        if let Some(att) = &item.attachment_path {
            out.push_str(&format!("   - Attached image: `{att}`\n"));
        }
    }
    out
}
