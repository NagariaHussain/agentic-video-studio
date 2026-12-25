use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Result as SqlResult, params};

use crate::model::{AnnotationRect, FeedbackFile, FeedbackItem};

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

pub struct ReviewDb {
    conn: Connection,
    db_path: PathBuf,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn canonical_str(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

impl ReviewDb {
    pub fn open(project_root: &Path) -> SqlResult<Self> {
        let db_path = project_root.join("work/review.db");
        let db = Self::open_at(db_path)?;
        db.migrate_legacy_json(project_root);
        Ok(db)
    }

    pub fn open_at(db_path: PathBuf) -> SqlResult<Self> {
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

        Ok(Self { conn, db_path })
    }

    pub fn path(&self) -> &Path {
        &self.db_path
    }

    /// One-time migration if a legacy `work/review_feedback.json` exists and DB is empty.
    fn migrate_legacy_json(&self, project_root: &Path) {
        let legacy = project_root.join("work/review_feedback.json");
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
                let _ = self.insert_feedback(
                    vid,
                    item.timestamp_sec,
                    item.end_sec,
                    &item.tag,
                    &item.text,
                    item.cut_id.as_deref(),
                    item.layout.as_deref(),
                    item.source_sec,
                    item.resolved,
                    item.attachment_path.as_deref(),
                    item.rect,
                );
            }
        }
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
        let rounded = (position_sec.max(0.0) * 100.0).round() / 100.0;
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
            if let Ok(v) = r {
                out.push(v);
            }
        }
        Ok(out)
    }

    pub fn list_feedback(&self, video_id: i64) -> SqlResult<Vec<FeedbackItem>> {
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
            if let Ok(item) = r {
                out.push(item);
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_feedback(
        &self,
        video_id: i64,
        timestamp_sec: f64,
        end_sec: Option<f64>,
        tag: &str,
        text: &str,
        cut_id: Option<&str>,
        layout: Option<&str>,
        source_sec: Option<f64>,
        resolved: bool,
        attachment_path: Option<&str>,
        rect: Option<AnnotationRect>,
    ) -> SqlResult<i64> {
        let rect_json = rect.and_then(|r| serde_json::to_string(&r).ok());
        self.conn.execute(
            "INSERT INTO feedback (
                video_id, timestamp_sec, end_sec, tag, text, cut_id, layout, source_sec, resolved, created_at, attachment_path, rect_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                video_id,
                (timestamp_sec * 100.0).round() / 100.0,
                end_sec.map(|e| (e * 100.0).round() / 100.0),
                tag,
                text,
                cut_id,
                layout,
                source_sec.map(|s| (s * 100.0).round() / 100.0),
                if resolved { 1 } else { 0 },
                now_unix(),
                attachment_path,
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

    pub fn delete_feedback(&self, feedback_id: i64) -> SqlResult<usize> {
        self.conn
            .execute("DELETE FROM feedback WHERE id = ?1", params![feedback_id])
    }
}
