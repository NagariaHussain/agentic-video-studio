use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Result as SqlResult, params};

use crate::model::{
    AnnotationRect, FeedbackFile, FeedbackItem, OutputWord, TimelineEntry, TimelineMap,
    TranscriptCue, build_agent_prompt, canonical_path, canonical_str, enrich_at,
    group_words_into_cues, is_same_file, normalize_end_sec,
};

#[derive(Debug, Clone)]
pub struct VideoRecord {
    pub id: i64,
    pub path: PathBuf,
    pub filename: String,
    pub duration_sec: f64,
    pub last_position_sec: f64,
    pub open_count: usize,
    pub total_count: usize,
}

#[derive(Debug, Clone)]
pub struct OpenedVideo {
    pub video_id: i64,
    pub canonical_path: PathBuf,
    pub duration_sec: f64,
    pub saved_position_sec: f64,
    pub entries: Vec<TimelineEntry>,
    pub transcript: Vec<TranscriptCue>,
    pub feedback: Vec<FeedbackItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentStatus {
    Open,
    Resolved,
    All,
}

impl CommentStatus {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw {
            "open" => Self::Open,
            "resolved" => Self::Resolved,
            _ => Self::All,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CommentFilter<'a> {
    pub status: CommentStatus,
    pub tag: Option<&'a str>,
}

impl<'a> CommentFilter<'a> {
    pub fn all() -> Self {
        Self {
            status: CommentStatus::All,
            tag: None,
        }
    }

    pub fn open() -> Self {
        Self {
            status: CommentStatus::Open,
            tag: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewComment<'a> {
    pub timestamp_sec: f64,
    pub end_sec: Option<f64>,
    pub tag: &'a str,
    pub text: &'a str,
    pub attachment_path: Option<&'a str>,
    pub rect: Option<AnnotationRect>,
    pub resolved: bool,
}

/// Deep module owning Nitpick's review workspace: SQLite persistence, schema migrations,
/// timeline/transcript sidecar resolution, canonical comment enrichment, attachment paths,
/// and agent review prompt generation.
pub struct ReviewStore {
    conn: Connection,
    project_root: PathBuf,
    db_path: PathBuf,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

impl ReviewStore {
    pub fn open(project_root: &Path) -> SqlResult<Self> {
        let db_path = project_root.join("work/review.db");
        let store = Self::open_at(project_root, db_path)?;
        store.migrate_legacy_json();
        Ok(store)
    }

    pub fn open_at(project_root: &Path, db_path: PathBuf) -> SqlResult<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let conn = Connection::open(&db_path)?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS videos (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                filename TEXT NOT NULL,
                duration_sec REAL NOT NULL DEFAULT 0.0,
                last_position_sec REAL NOT NULL DEFAULT 0.0,
                last_opened_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS feedback (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                video_id INTEGER NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
                timestamp_sec REAL NOT NULL,
                end_sec REAL,
                tag TEXT NOT NULL,
                text TEXT NOT NULL,
                cut_id TEXT,
                layout TEXT,
                source_sec REAL,
                resolved INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                attachment_path TEXT,
                rect_json TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_feedback_video_time
                ON feedback(video_id, timestamp_sec);
            ",
        )?;

        // Safe incremental migrations for existing DBs
        let _ = conn.execute(
            "ALTER TABLE videos ADD COLUMN last_position_sec REAL NOT NULL DEFAULT 0.0",
            [],
        );
        let _ = conn.execute("ALTER TABLE feedback ADD COLUMN attachment_path TEXT", []);
        let _ = conn.execute("ALTER TABLE feedback ADD COLUMN rect_json TEXT", []);

        Ok(Self {
            conn,
            project_root: project_root.to_path_buf(),
            db_path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.db_path
    }

    pub fn attachments_dir(&self, dev_mode: bool) -> PathBuf {
        let dir = if dev_mode {
            PathBuf::from("/tmp/studio-review-dev-attachments")
        } else {
            self.project_root.join("work/review_attachments")
        };
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn unique_attachment_path(&self, dev_mode: bool, ext: &str) -> PathBuf {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let clean_ext = ext.trim_start_matches('.').to_ascii_lowercase();
        let ext_use = if clean_ext.is_empty() {
            "png".to_string()
        } else {
            clean_ext
        };
        self.attachments_dir(dev_mode)
            .join(format!("att_{ms}.{ext_use}"))
    }

    /// One-time migration if a legacy `work/review_feedback.json` exists and DB is empty.
    fn migrate_legacy_json(&self) {
        let legacy = self.project_root.join("work/review_feedback.json");
        if !legacy.exists() {
            return;
        }
        let existing_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM feedback", [], |r| r.get(0))
            .unwrap_or(1);
        if existing_count > 0 {
            return;
        }
        let Ok(raw) = fs::read_to_string(&legacy) else {
            return;
        };
        let Ok(file) = serde_json::from_str::<FeedbackFile>(&raw) else {
            return;
        };
        let video_path = PathBuf::from(&file.video);
        if let Ok(vid) = self.upsert_video(&video_path, 0.0) {
            for item in &file.items {
                let _ = self.restore_comment(vid, item);
            }
        }
    }

    pub fn resolve_video_path(&self, raw: &str) -> PathBuf {
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            p
        } else {
            self.project_root.join(p)
        }
    }

    pub fn load_timeline_map(&self, video_path: &Path) -> Option<TimelineMap> {
        let mut candidates = Vec::new();
        if let Some(parent_name) = video_path.parent().and_then(|p| p.file_name()) {
            let dir = self.project_root.join("work").join(parent_name);
            if let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) {
                if let Some(suffix) = stem.strip_prefix("final_") {
                    candidates.push(dir.join(format!("timeline_map_{suffix}.json")));
                }
            }
            candidates.push(dir.join("timeline_map.json"));
        }
        candidates.push(self.project_root.join("work/timeline_map.json"));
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

    pub fn load_transcript_cues(&self, video_path: &Path) -> Vec<TranscriptCue> {
        let mut candidates = vec![self.project_root.join("work/words_output.json")];
        if let Some(parent_name) = video_path.parent().and_then(|p| p.file_name()) {
            candidates.insert(
                0,
                self.project_root
                    .join("work")
                    .join(parent_name)
                    .join("words_output.json"),
            );
        }
        let root_tm_matches = fs::read_to_string(self.project_root.join("work/timeline_map.json"))
            .ok()
            .and_then(|d| serde_json::from_str::<TimelineMap>(&d).ok())
            .and_then(|tm| tm.output_video)
            .map(|p| is_same_file(video_path, Path::new(&p)))
            .unwrap_or(false);

        let chosen = candidates.into_iter().find(|p| {
            if !p.exists() {
                return false;
            }
            if *p == self.project_root.join("work/words_output.json") {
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
        group_words_into_cues(&words)
    }

    /// Open a video in the review workspace: resolve canonical path, load timeline/transcript
    /// sidecars, upsert video record, load saved playhead position, and load feedback items.
    pub fn open_video_session(
        &self,
        raw_path: &Path,
        decoded_duration: f64,
    ) -> SqlResult<OpenedVideo> {
        let canon = canonical_path(raw_path);
        let timeline = self.load_timeline_map(&canon);
        let entries = timeline
            .as_ref()
            .map(|t| t.entries.clone())
            .unwrap_or_default();
        let mut duration = decoded_duration;
        if duration <= 0.1 {
            duration = timeline
                .as_ref()
                .and_then(|t| t.actual_duration.or(t.expected_duration))
                .unwrap_or(1.0);
        }
        let transcript = self.load_transcript_cues(&canon);
        let video_id = self.upsert_video(&canon, duration)?;
        let feedback = self.list_comments(video_id, CommentFilter::all())?;
        let saved_position_sec = self.get_video_position(video_id);
        Ok(OpenedVideo {
            video_id,
            canonical_path: canon,
            duration_sec: duration.max(1.0),
            saved_position_sec,
            entries,
            transcript,
            feedback,
        })
    }

    pub fn upsert_video(&self, path: &Path, duration_sec: f64) -> SqlResult<i64> {
        let canon = canonical_str(path);
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4")
            .to_string();
        let ts = now_unix();

        self.conn.execute(
            "INSERT INTO videos (path, filename, duration_sec, last_opened_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
               filename = excluded.filename,
               duration_sec = CASE WHEN excluded.duration_sec > 0.1 THEN excluded.duration_sec ELSE videos.duration_sec END,
               last_opened_at = excluded.last_opened_at",
            params![canon, filename, duration_sec, ts],
        )?;

        self.conn
            .query_row("SELECT id FROM videos WHERE path = ?1", params![canon], |r| {
                r.get(0)
            })
    }

    pub fn update_video_duration(&self, video_id: i64, duration_sec: f64) {
        if duration_sec > 0.1 {
            let _ = self.conn.execute(
                "UPDATE videos SET duration_sec = ?1 WHERE id = ?2",
                params![duration_sec, video_id],
            );
        }
    }

    pub fn get_video_position(&self, video_id: i64) -> f64 {
        self.conn
            .query_row(
                "SELECT last_position_sec FROM videos WHERE id = ?1",
                params![video_id],
                |r| r.get::<_, f64>(0),
            )
            .unwrap_or(0.0)
            .max(0.0)
    }

    pub fn update_video_position(&self, video_id: i64, position_sec: f64) {
        let rounded = round2(position_sec.max(0.0));
        let _ = self.conn.execute(
            "UPDATE videos SET last_position_sec = ?1 WHERE id = ?2",
            params![rounded, video_id],
        );
    }

    pub fn list_videos(&self) -> SqlResult<Vec<VideoRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT
                v.id,
                v.path,
                v.filename,
                v.duration_sec,
                v.last_position_sec,
                SUM(CASE WHEN f.id IS NOT NULL AND f.resolved = 0 THEN 1 ELSE 0 END) AS open_cnt,
                COUNT(f.id) AS total_cnt
             FROM videos v
             LEFT JOIN feedback f ON f.video_id = v.id
             GROUP BY v.id
             ORDER BY v.last_opened_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let p: String = row.get(1)?;
            Ok(VideoRecord {
                id: row.get(0)?,
                path: PathBuf::from(p),
                filename: row.get(2)?,
                duration_sec: row.get(3)?,
                last_position_sec: row.get::<_, f64>(4).unwrap_or(0.0).max(0.0),
                open_count: row.get::<_, i64>(5)?.max(0) as usize,
                total_count: row.get::<_, i64>(6)?.max(0) as usize,
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_comments(
        &self,
        video_id: i64,
        filter: CommentFilter<'_>,
    ) -> SqlResult<Vec<FeedbackItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, timestamp_sec, end_sec, tag, text, cut_id, layout, source_sec, resolved, attachment_path, rect_json
             FROM feedback
             WHERE video_id = ?1
             ORDER BY timestamp_sec ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![video_id], |row| {
            let id: i64 = row.get(0)?;
            let resolved_int: i64 = row.get(8)?;
            let attachment_path: Option<String> = row.get(9)?;
            let rect_json: Option<String> = row.get(10)?;
            let rect = rect_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<AnnotationRect>(s).ok());
            Ok(FeedbackItem {
                id,
                timestamp_sec: row.get(1)?,
                end_sec: row.get(2)?,
                tag: row.get(3)?,
                text: row.get(4)?,
                cut_id: row.get(5)?,
                layout: row.get(6)?,
                source_sec: row.get(7)?,
                resolved: resolved_int != 0,
                attachment_path,
                rect,
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            let item = r?;
            let status_ok = match filter.status {
                CommentStatus::Open => !item.resolved,
                CommentStatus::Resolved => item.resolved,
                CommentStatus::All => true,
            };
            let tag_ok = filter
                .tag
                .map(|t| item.tag.eq_ignore_ascii_case(t))
                .unwrap_or(true);
            if status_ok && tag_ok {
                out.push(item);
            }
        }
        Ok(out)
    }

    /// Add a new comment using one canonical enrichment, range-validation, and rect-validation path
    /// shared by both the Nitpick GUI and the MCP server.
    pub fn add_comment(
        &self,
        video_id: i64,
        video_path: &Path,
        entries_hint: Option<&[TimelineEntry]>,
        comment: NewComment<'_>,
    ) -> SqlResult<FeedbackItem> {
        let timestamp_sec = round2(comment.timestamp_sec.max(0.0));
        let end_sec = normalize_end_sec(timestamp_sec, comment.end_sec).map(round2);
        let tag = {
            let t = comment.tag.trim();
            if t.is_empty() { "Note" } else { t }
        };
        let rect = comment.rect.filter(AnnotationRect::is_meaningful);
        let attachment_path = comment
            .attachment_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let loaded_timeline;
        let entries: &[TimelineEntry] = match entries_hint {
            Some(e) => e,
            None => {
                loaded_timeline = self.load_timeline_map(video_path);
                loaded_timeline
                    .as_ref()
                    .map(|tm| tm.entries.as_slice())
                    .unwrap_or(&[])
            }
        };
        let enriched = enrich_at(entries, timestamp_sec);
        let source_sec = enriched.source_sec.map(round2);

        let item = FeedbackItem {
            id: 0,
            timestamp_sec,
            end_sec,
            tag: tag.to_string(),
            text: comment.text.to_string(),
            cut_id: enriched.cut_id,
            layout: enriched.layout,
            source_sec,
            resolved: comment.resolved,
            attachment_path,
            rect,
        };
        let id = self.insert_row(video_id, &item)?;
        Ok(FeedbackItem { id, ..item })
    }

    /// Re-insert an existing comment verbatim (used by Undo Delete and legacy JSON migration).
    pub fn restore_comment(&self, video_id: i64, item: &FeedbackItem) -> SqlResult<i64> {
        self.insert_row(video_id, item)
    }

    fn insert_row(&self, video_id: i64, item: &FeedbackItem) -> SqlResult<i64> {
        let rect_json = item.rect.and_then(|r| serde_json::to_string(&r).ok());
        self.conn.execute(
            "INSERT INTO feedback (
                video_id, timestamp_sec, end_sec, tag, text, cut_id, layout, source_sec, resolved, created_at, attachment_path, rect_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                video_id,
                round2(item.timestamp_sec),
                item.end_sec.map(round2),
                item.tag,
                item.text,
                item.cut_id.as_deref(),
                item.layout.as_deref(),
                item.source_sec.map(round2),
                if item.resolved { 1 } else { 0 },
                now_unix(),
                item.attachment_path.as_deref(),
                rect_json,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn data_version(&self) -> i64 {
        self.conn
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
    }

    pub fn has_external_changes(&self, last_seen: &mut i64) -> bool {
        let current = self.data_version();
        if current != *last_seen {
            *last_seen = current;
            true
        } else {
            false
        }
    }

    pub fn find_video(
        &self,
        video_id: Option<i64>,
        video_query: Option<&str>,
    ) -> SqlResult<Option<VideoRecord>> {
        let videos = self.list_videos()?;
        if let Some(id) = video_id {
            return Ok(videos.into_iter().find(|v| v.id == id));
        }
        if let Some(q) = video_query.map(str::trim).filter(|s| !s.is_empty()) {
            let q_canon = canonical_str(Path::new(q));
            if let Some(v) = videos
                .iter()
                .find(|v| v.path.to_string_lossy() == q_canon || v.path.to_string_lossy() == q)
            {
                return Ok(Some(v.clone()));
            }
            let q_lower = q.to_lowercase();
            if let Some(v) = videos.iter().find(|v| {
                v.path.to_string_lossy().to_lowercase().ends_with(&q_lower)
                    || v.filename.to_lowercase() == q_lower
            }) {
                return Ok(Some(v.clone()));
            }
            if let Some(v) = videos.iter().find(|v| {
                v.path.to_string_lossy().to_lowercase().contains(&q_lower)
                    || v.filename.to_lowercase().contains(&q_lower)
            }) {
                return Ok(Some(v.clone()));
            }
            return Ok(None);
        }
        Ok(videos.into_iter().next())
    }

    pub fn find_or_register_video(
        &self,
        video_id: Option<i64>,
        video_query: Option<&str>,
    ) -> SqlResult<Option<VideoRecord>> {
        if let Some(v) = self.find_video(video_id, video_query)? {
            return Ok(Some(v));
        }
        if let Some(q) = video_query.map(str::trim).filter(|s| !s.is_empty()) {
            let resolved = self.resolve_video_path(q);
            let id = self.upsert_video(&resolved, 0.0)?;
            return self.find_video(Some(id), None);
        }
        Ok(None)
    }

    pub fn set_resolved(&self, feedback_id: i64, resolved: bool) -> SqlResult<usize> {
        self.conn.execute(
            "UPDATE feedback SET resolved = ?1 WHERE id = ?2",
            params![if resolved { 1 } else { 0 }, feedback_id],
        )
    }

    pub fn toggle_resolved(&self, feedback_id: i64) -> SqlResult<()> {
        self.conn.execute(
            "UPDATE feedback SET resolved = CASE WHEN resolved = 0 THEN 1 ELSE 0 END WHERE id = ?1",
            params![feedback_id],
        )?;
        Ok(())
    }

    pub fn delete_comment(&self, feedback_id: i64) -> SqlResult<usize> {
        self.conn
            .execute("DELETE FROM feedback WHERE id = ?1", params![feedback_id])
    }

    pub fn format_review_prompt(&self, video_path: &Path, items: &[FeedbackItem]) -> String {
        build_agent_prompt(self.path(), video_path, items)
    }

    pub fn review_prompt_for_video(&self, video: &VideoRecord) -> SqlResult<String> {
        let items = self.list_comments(video.id, CommentFilter::open())?;
        Ok(self.format_review_prompt(&video.path, &items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempWorkspace {
        root: PathBuf,
    }

    impl TempWorkspace {
        fn new(prefix: &str) -> Self {
            let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let root = std::env::temp_dir().join(format!("nitpick_store_{prefix}_{pid}_{n}"));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("work")).unwrap();
            fs::create_dir_all(root.join("output")).unwrap();
            Self { root }
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn opens_migrates_legacy_json_once_and_preserves_comments() {
        let ws = TempWorkspace::new("legacy");
        let video = ws.root.join("output/final.mp4");
        fs::write(&video, b"fake").unwrap();

        let legacy_json = serde_json::json!({
            "video": video.to_string_lossy(),
            "items": [
                {
                    "timestamp_sec": 12.345,
                    "end_sec": 15.0,
                    "tag": "Cut / Trim",
                    "text": "Tighten pause",
                    "cut_id": "cut_01",
                    "layout": "pip",
                    "source_sec": 20.5,
                    "resolved": false
                }
            ]
        });
        fs::write(
            ws.root.join("work/review_feedback.json"),
            serde_json::to_string_pretty(&legacy_json).unwrap(),
        )
        .unwrap();

        let store = ReviewStore::open(&ws.root).unwrap();
        let videos = store.list_videos().unwrap();
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].open_count, 1);
        assert_eq!(videos[0].total_count, 1);

        // Reopening must not duplicate legacy comments.
        drop(store);
        let store2 = ReviewStore::open(&ws.root).unwrap();
        let items = store2
            .list_comments(videos[0].id, CommentFilter::all())
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].timestamp_sec, 12.35);
        assert_eq!(items[0].end_sec, Some(15.0));
        assert_eq!(items[0].cut_id.as_deref(), Some("cut_01"));
    }

    #[test]
    fn enriches_comments_consistently_with_or_without_entries_hint() {
        let ws = TempWorkspace::new("enrich");
        let video = ws.root.join("output/final.mp4");
        fs::write(&video, b"fake").unwrap();
        let canon = canonical_path(&video);

        let timeline_json = serde_json::json!({
            "output_video": canon.to_string_lossy(),
            "expected_duration": 14.0,
            "entries": [
                {
                    "id": "intro",
                    "kind": "intro",
                    "layout": "",
                    "speed": 1.0,
                    "source_start": 0.0,
                    "source_end": 4.0,
                    "output_start": 0.0,
                    "output_end": 4.0
                },
                {
                    "id": "cut_01",
                    "kind": "cut",
                    "layout": "pip",
                    "speed": 2.0,
                    "source_start": 10.0,
                    "source_end": 30.0,
                    "output_start": 4.0,
                    "output_end": 14.0
                }
            ]
        });
        fs::write(
            ws.root.join("work/timeline_map.json"),
            serde_json::to_string_pretty(&timeline_json).unwrap(),
        )
        .unwrap();

        let store = ReviewStore::open(&ws.root).unwrap();
        let opened = store.open_video_session(&video, 0.0).unwrap();
        assert_eq!(opened.duration_sec, 14.0);
        assert_eq!(opened.entries.len(), 2);

        // GUI path (passes loaded entries hint) on empty-layout intro entry -> falls back to kind
        let gui_intro = store
            .add_comment(
                opened.video_id,
                &opened.canonical_path,
                Some(&opened.entries),
                NewComment {
                    timestamp_sec: 1.5,
                    end_sec: Some(1.52), // <= 0.05s span dropped
                    tag: "",             // defaults to "Note"
                    text: "Intro card timing",
                    attachment_path: None,
                    rect: Some(AnnotationRect {
                        x: 0.1,
                        y: 0.1,
                        w: 0.005, // too small, filtered out
                        h: 0.005,
                    }),
                    resolved: false,
                },
            )
            .unwrap();

        // MCP path (entries_hint = None, loads sidecar) on same intro entry
        let mcp_intro = store
            .add_comment(
                opened.video_id,
                &opened.canonical_path,
                None,
                NewComment {
                    timestamp_sec: 1.5,
                    end_sec: Some(1.52),
                    tag: "",
                    text: "Intro card timing",
                    attachment_path: None,
                    rect: None,
                    resolved: false,
                },
            )
            .unwrap();

        assert_eq!(gui_intro.cut_id.as_deref(), Some("intro"));
        assert_eq!(gui_intro.layout.as_deref(), Some("intro"));
        assert_eq!(gui_intro.layout, mcp_intro.layout);
        assert_eq!(gui_intro.end_sec, None);
        assert_eq!(gui_intro.tag, "Note");
        assert_eq!(gui_intro.rect, None);

        // Speed-ramped cut (2.0x): output t=6.5s is 2.5s into cut -> source_sec = 10.0 + 2.5*2 = 15.0
        let cut_comment = store
            .add_comment(
                opened.video_id,
                &opened.canonical_path,
                None,
                NewComment {
                    timestamp_sec: 6.5,
                    end_sec: Some(8.25),
                    tag: "Pacing",
                    text: "Slow down demo",
                    attachment_path: Some(" /tmp/ref.png "),
                    rect: Some(AnnotationRect {
                        x: 0.25,
                        y: 0.25,
                        w: 0.5,
                        h: 0.5,
                    }),
                    resolved: false,
                },
            )
            .unwrap();
        assert_eq!(cut_comment.cut_id.as_deref(), Some("cut_01"));
        assert_eq!(cut_comment.layout.as_deref(), Some("pip"));
        assert_eq!(cut_comment.source_sec, Some(15.0));
        assert_eq!(cut_comment.end_sec, Some(8.25));
        assert_eq!(cut_comment.attachment_path.as_deref(), Some("/tmp/ref.png"));
        assert!(cut_comment.rect.is_some());
    }

    #[test]
    fn filters_resolves_deletes_restores_and_formats_prompts() {
        let ws = TempWorkspace::new("crud");
        let video = ws.root.join("output/final.mp4");
        fs::write(&video, b"fake").unwrap();

        let store = ReviewStore::open(&ws.root).unwrap();
        let vid = store.upsert_video(&video, 42.0).unwrap();

        let c1 = store
            .add_comment(
                vid,
                &video,
                Some(&[]),
                NewComment {
                    timestamp_sec: 5.0,
                    end_sec: Some(7.5),
                    tag: "Audio",
                    text: "Trim breath",
                    attachment_path: None,
                    rect: None,
                    resolved: false,
                },
            )
            .unwrap();
        let c2 = store
            .add_comment(
                vid,
                &video,
                Some(&[]),
                NewComment {
                    timestamp_sec: 12.0,
                    end_sec: None,
                    tag: "Layout",
                    text: "Switch to talking head",
                    attachment_path: None,
                    rect: None,
                    resolved: false,
                },
            )
            .unwrap();

        store.set_resolved(c2.id, true).unwrap();

        let open_only = store.list_comments(vid, CommentFilter::open()).unwrap();
        assert_eq!(open_only.len(), 1);
        assert_eq!(open_only[0].id, c1.id);

        let layout_resolved = store
            .list_comments(
                vid,
                CommentFilter {
                    status: CommentStatus::Resolved,
                    tag: Some("layout"),
                },
            )
            .unwrap();
        assert_eq!(layout_resolved.len(), 1);
        assert_eq!(layout_resolved[0].id, c2.id);

        let found = store.find_video(None, Some("final.mp4")).unwrap().unwrap();
        let prompt = store.review_prompt_for_video(&found).unwrap();
        assert!(prompt.contains("[00:05.0 - 00:07.5] [Audio] Trim breath"));
        assert!(!prompt.contains("Switch to talking head"));

        assert_eq!(store.delete_comment(c1.id).unwrap(), 1);
        assert!(store.list_comments(vid, CommentFilter::open()).unwrap().is_empty());

        let restored_id = store.restore_comment(vid, &c1).unwrap();
        assert_ne!(restored_id, c1.id);
        let restored = store.list_comments(vid, CommentFilter::open()).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].text, "Trim breath");
    }

    #[test]
    fn detects_external_writes_across_connections() {
        let ws = TempWorkspace::new("ext");
        let video = ws.root.join("output/final.mp4");
        fs::write(&video, b"fake").unwrap();

        let gui_store = ReviewStore::open(&ws.root).unwrap();
        let mcp_store = ReviewStore::open(&ws.root).unwrap();

        let vid = gui_store.upsert_video(&video, 10.0).unwrap();
        let mut last_ver = gui_store.data_version();
        assert!(!gui_store.has_external_changes(&mut last_ver));

        mcp_store
            .add_comment(
                vid,
                &video,
                Some(&[]),
                NewComment {
                    timestamp_sec: 2.0,
                    end_sec: None,
                    tag: "Note",
                    text: "From MCP",
                    attachment_path: None,
                    rect: None,
                    resolved: false,
                },
            )
            .unwrap();

        assert!(gui_store.has_external_changes(&mut last_ver));
        assert!(!gui_store.has_external_changes(&mut last_ver));
    }
}
