#![allow(clippy::type_complexity)]
//! SQLite persistence: reviews, viewed marks, drafts, journal. Tokens never go here.
use rusqlite::{params, Connection, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub id: i64,
    pub file: Option<String>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub body: String,
    pub ai: bool,
    /// The line numbers refer to the old (removed) side of the diff, as for a comment on a deleted line.
    pub old_side: bool,
    /// The draft lost its place when the review moved to a newer head (its lines did not survive); it needs a new anchor.
    pub stale: bool,
}

/// A draft about to be stored (see [`Store::add_drafts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NewDraft {
    pub file: Option<String>,
    pub lines: Option<(u32, u32)>,
    pub body: String,
    pub ai: bool,
    pub old_side: bool,
}

/// Which drafts [`Store::delete_drafts`] removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftScope {
    Ai,
    All,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentRow {
    pub id: i64,
    pub key: String,
    pub title: String,
    pub viewed: u32,
    pub total: u32,
    pub drafts: u32,
    pub pinned: bool,
    pub state: String,
    pub mr_state: String,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        // WAL + synchronous NORMAL: every change is durable across app crashes.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.execute_batch("
            CREATE TABLE IF NOT EXISTS reviews(id INTEGER PRIMARY KEY, key TEXT UNIQUE, title TEXT, head TEXT, pinned INTEGER DEFAULT 0,
                state TEXT DEFAULT 'open', total_files INTEGER DEFAULT 0, last_opened INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS viewed(review INTEGER, path TEXT, PRIMARY KEY(review, path));
            CREATE TABLE IF NOT EXISTS drafts(id INTEGER PRIMARY KEY, review INTEGER, file TEXT, start_line INTEGER, end_line INTEGER, body TEXT, ai INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS chat(id INTEGER PRIMARY KEY, review INTEGER, role TEXT, text TEXT);
            CREATE TABLE IF NOT EXISTS journal(id INTEGER PRIMARY KEY, review INTEGER, at INTEGER, event TEXT);
            CREATE TABLE IF NOT EXISTS groups(review INTEGER, gid INTEGER, path TEXT, PRIMARY KEY(review, path));
            CREATE TABLE IF NOT EXISTS review_ui(review INTEGER PRIMARY KEY, filter TEXT, sort TEXT);
            CREATE TABLE IF NOT EXISTS review_pos(review INTEGER PRIMARY KEY, file TEXT, newest TEXT, oldest TEXT);
            CREATE TABLE IF NOT EXISTS file_index(review INTEGER PRIMARY KEY, base TEXT, head TEXT, data TEXT);")?;
        // additive migrations for databases created by earlier versions
        for alter in [
            "ALTER TABLE reviews ADD COLUMN mr_state TEXT DEFAULT ''",
            "ALTER TABLE reviews ADD COLUMN conv INTEGER DEFAULT 0",
            "ALTER TABLE chat ADD COLUMN conv INTEGER DEFAULT 0",
            "ALTER TABLE drafts ADD COLUMN old_side INTEGER DEFAULT 0",
            "ALTER TABLE drafts ADD COLUMN stale INTEGER DEFAULT 0",
            "ALTER TABLE reviews ADD COLUMN base TEXT DEFAULT ''",
        ] {
            let _ = conn.execute(alter, []);
        }
        Ok(Store { conn })
    }
    pub fn memory() -> Result<Self> {
        Self::open(":memory:")
    }

    fn log(&self, review: i64, event: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO journal(review, at, event) VALUES(?1, strftime('%s','now'), ?2)",
            params![review, event],
        )?;
        Ok(())
    }
    /// Opens (or creates) a review pinned to `head`.
    pub fn open_review(&self, key: &str, title: &str, head: &str, total_files: u32) -> Result<i64> {
        self.conn.execute("INSERT INTO reviews(key,title,head,total_files) VALUES(?1,?2,?3,?4) ON CONFLICT(key) DO UPDATE SET last_opened=strftime('%s','now'), total_files=?4",
            params![key, title, head, total_files])?;
        self.conn
            .query_row("SELECT id FROM reviews WHERE key=?1", params![key], |r| {
                r.get(0)
            })
    }
    pub fn pinned_head(&self, review: i64) -> Result<String> {
        self.conn.query_row(
            "SELECT head FROM reviews WHERE id=?1",
            params![review],
            |r| r.get(0),
        )
    }
    /// The base commit the review was last read against (empty when not recorded): old-side drafts count its lines.
    pub fn base_of(&self, review: i64) -> Result<String> {
        self.conn.query_row(
            "SELECT COALESCE(base,'') FROM reviews WHERE id=?1",
            params![review],
            |r| r.get(0),
        )
    }
    pub fn set_base(&self, review: i64, base: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET base=?2 WHERE id=?1",
            params![review, base],
        )?;
        Ok(())
    }
    /// The cached file index of a review, only if it was built for this base and head.
    pub fn file_index(&self, review: i64, base: &str, head: &str) -> Result<Option<String>> {
        match self.conn.query_row(
            "SELECT data FROM file_index WHERE review=?1 AND base=?2 AND head=?3",
            params![review, base, head],
            |r| r.get(0),
        ) {
            Ok(data) => Ok(Some(data)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Replaces the review's cached file index.
    pub fn save_file_index(&self, review: i64, base: &str, head: &str, data: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO file_index(review, base, head, data) VALUES(?1,?2,?3,?4)",
            params![review, base, head, data],
        )?;
        Ok(())
    }
    /// Re-pins a review without touching its drafts, for a head that stands for the same content.
    pub fn set_head(&self, review: i64, head: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET head=?2 WHERE id=?1",
            params![review, head],
        )?;
        Ok(())
    }
    /// Remembers the file filter expression and sort of a review (restored when it is opened again).
    pub fn set_ui(&self, review: i64, filter: &str, sort: &str) -> Result<()> {
        self.conn.execute("INSERT INTO review_ui(review,filter,sort) VALUES(?1,?2,?3) ON CONFLICT(review) DO UPDATE SET filter=?2, sort=?3", params![review, filter, sort])?;
        Ok(())
    }
    /// The remembered (filter, sort); `None` when the user never changed them in this review.
    pub fn ui(&self, review: i64) -> Result<Option<(String, String)>> {
        match self.conn.query_row(
            "SELECT filter, sort FROM review_ui WHERE review=?1",
            params![review],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        ) {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Remembers where the reviewer was: the open file and the commit range selected in the graph (newest, oldest sha).
    pub fn set_position(
        &self,
        review: i64,
        file: Option<&str>,
        commits: Option<(&str, &str)>,
    ) -> Result<()> {
        let (n, o) = commits
            .map(|(n, o)| (Some(n), Some(o)))
            .unwrap_or((None, None));
        self.conn.execute("INSERT INTO review_pos(review,file,newest,oldest) VALUES(?1,?2,?3,?4) ON CONFLICT(review) DO UPDATE SET file=?2, newest=?3, oldest=?4", params![review, file, n, o])?;
        Ok(())
    }
    /// The remembered (file, (newest, oldest) commit range); `None` when nothing was saved yet.
    #[allow(clippy::type_complexity)]
    pub fn position(
        &self,
        review: i64,
    ) -> Result<Option<(Option<String>, Option<(String, String)>)>> {
        match self.conn.query_row(
            "SELECT file, newest, oldest FROM review_pos WHERE review=?1",
            params![review],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        ) {
            Ok((f, n, o)) => Ok(Some((f, n.zip(o)))),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// True when leaving would lose work: not submitted yet and there are drafts or a partly finished viewed list.
    pub fn unfinished(&self, review: i64) -> Result<bool> {
        let state: String = self.conn.query_row(
            "SELECT state FROM reviews WHERE id=?1",
            params![review],
            |r| r.get(0),
        )?;
        if state == "submitted" {
            return Ok(false);
        }
        let drafts: u32 = self.conn.query_row(
            "SELECT COUNT(*) FROM drafts WHERE review=?1",
            params![review],
            |r| r.get(0),
        )?;
        let (v, t) = self.progress(review)?;
        Ok(drafts > 0 || (v > 0 && v < t))
    }
    /// New work after a submit makes the review unfinished again.
    fn reopen(&self, review: i64) {
        let _ = self.conn.execute(
            "UPDATE reviews SET state='open' WHERE id=?1 AND state='submitted'",
            params![review],
        );
    }
    pub fn set_viewed(&self, review: i64, path: &str, viewed: bool) -> Result<()> {
        if viewed {
            self.reopen(review);
        } // un-viewing is not new work
        if viewed {
            self.conn.execute(
                "INSERT OR IGNORE INTO viewed VALUES(?1,?2)",
                params![review, path],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM viewed WHERE review=?1 AND path=?2",
                params![review, path],
            )?;
        }
        self.log(review, &format!("viewed {path} {viewed}"))
    }
    /// Manual file groups (made with Ctrl/Shift+click), by path, so they survive closing the review.
    pub fn save_groups(&self, review: i64, groups: &[Vec<String>]) -> Result<()> {
        self.conn
            .execute("DELETE FROM groups WHERE review=?1", params![review])?;
        for (i, g) in groups.iter().enumerate() {
            for p in g {
                self.conn.execute(
                    "INSERT OR REPLACE INTO groups VALUES(?1,?2,?3)",
                    params![review, i as i64, p],
                )?;
            }
        }
        Ok(())
    }
    pub fn load_groups(&self, review: i64) -> Result<Vec<Vec<String>>> {
        let mut s = self
            .conn
            .prepare("SELECT gid,path FROM groups WHERE review=?1 ORDER BY gid, rowid")?;
        let rows: Vec<(i64, String)> = s
            .query_map(params![review], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        let mut out: Vec<Vec<String>> = vec![];
        let mut last = None;
        for (g, p) in rows {
            if last != Some(g) {
                out.push(vec![]);
                last = Some(g);
            }
            out.last_mut().unwrap().push(p);
        }
        Ok(out)
    }
    pub fn viewed(&self, review: i64) -> Result<Vec<String>> {
        let mut s = self
            .conn
            .prepare("SELECT path FROM viewed WHERE review=?1 ORDER BY path")?;
        let r = s.query_map(params![review], |r| r.get(0))?.collect();
        r
    }
    /// (viewed, total) for the progress bar.
    pub fn progress(&self, review: i64) -> Result<(u32, u32)> {
        let v: u32 = self.conn.query_row(
            "SELECT COUNT(*) FROM viewed WHERE review=?1",
            params![review],
            |r| r.get(0),
        )?;
        let t: u32 = self.conn.query_row(
            "SELECT total_files FROM reviews WHERE id=?1",
            params![review],
            |r| r.get(0),
        )?;
        Ok((v, t))
    }
    pub fn add_draft(
        &self,
        review: i64,
        file: Option<&str>,
        lines: Option<(u32, u32)>,
        body: &str,
        ai: bool,
    ) -> Result<i64> {
        self.add_draft_side(review, file, lines, body, ai, false)
    }
    pub fn add_draft_side(
        &self,
        review: i64,
        file: Option<&str>,
        lines: Option<(u32, u32)>,
        body: &str,
        ai: bool,
        old_side: bool,
    ) -> Result<i64> {
        self.conn.execute("INSERT INTO drafts(review,file,start_line,end_line,body,ai,old_side) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![review, file, lines.map(|l| l.0), lines.map(|l| l.1), body, ai, old_side])?;
        self.reopen(review);
        let id = self.conn.last_insert_rowid();
        self.log(review, &format!("draft+ {id}"))?;
        Ok(id)
    }
    pub fn edit_draft(&self, id: i64, body: &str) -> Result<()> {
        self.conn
            .execute("UPDATE drafts SET body=?2 WHERE id=?1", params![id, body])?;
        Ok(())
    }
    pub fn delete_draft(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM drafts WHERE id=?1", params![id])?;
        Ok(())
    }
    pub fn drafts(&self, review: i64) -> Result<Vec<Draft>> {
        let mut s = self.conn.prepare("SELECT id,file,start_line,end_line,body,ai,COALESCE(old_side,0),COALESCE(stale,0) FROM drafts WHERE review=?1 ORDER BY id")?;
        let r = s
            .query_map(params![review], |r| {
                Ok(Draft {
                    id: r.get(0)?,
                    file: r.get(1)?,
                    start_line: r.get(2)?,
                    end_line: r.get(3)?,
                    body: r.get(4)?,
                    ai: r.get(5)?,
                    old_side: r.get::<_, i64>(6)? != 0,
                    stale: r.get::<_, i64>(7)? != 0,
                })
            })?
            .collect();
        r
    }
    /// One draft of `review`, `None` when the id does not exist or belongs to another review.
    pub fn draft(&self, review: i64, id: i64) -> Result<Option<Draft>> {
        Ok(self.drafts(review)?.into_iter().find(|d| d.id == id))
    }
    /// Replaces the body of a draft of `review`; false when there is no such draft.
    pub fn edit_draft_in(&self, review: i64, id: i64, body: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE drafts SET body=?3 WHERE id=?1 AND review=?2",
            params![id, review, body],
        )?;
        if n > 0 {
            self.log(review, &format!("draft~ {id}"))?;
        }
        Ok(n > 0)
    }
    /// Deletes a draft of `review`; false when there is no such draft.
    pub fn delete_draft_in(&self, review: i64, id: i64) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM drafts WHERE id=?1 AND review=?2",
            params![id, review],
        )?;
        if n > 0 {
            self.log(review, &format!("draft- {id}"))?;
        }
        Ok(n > 0)
    }
    /// Deletes every AI draft, or every draft, of `review`. Returns how many went.
    pub fn delete_drafts(&self, review: i64, scope: DraftScope) -> Result<usize> {
        let n = self.conn.execute(
            match scope {
                DraftScope::Ai => "DELETE FROM drafts WHERE review=?1 AND ai=1",
                DraftScope::All => "DELETE FROM drafts WHERE review=?1",
            },
            params![review],
        )?;
        if n > 0 {
            self.log(
                review,
                &format!(
                    "draft- {n} ({})",
                    if scope == DraftScope::Ai { "ai" } else { "all" }
                ),
            )?;
        }
        Ok(n)
    }
    /// Adds all of `drafts` or none (one transaction). Returns the new ids in order.
    pub fn add_drafts(&self, review: i64, drafts: &[NewDraft]) -> Result<Vec<i64>> {
        let tx = self.conn.unchecked_transaction()?;
        let mut ids = Vec::with_capacity(drafts.len());
        for d in drafts {
            tx.execute("INSERT INTO drafts(review,file,start_line,end_line,body,ai,old_side) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![review, d.file, d.lines.map(|l| l.0), d.lines.map(|l| l.1), d.body, d.ai, d.old_side])?;
            ids.push(tx.last_insert_rowid());
        }
        tx.commit()?;
        if !ids.is_empty() {
            self.reopen(review);
            self.log(
                review,
                &format!(
                    "draft+ {}",
                    ids.iter()
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            )?;
        }
        Ok(ids)
    }
    /// The draft of `review` with exactly this file, lines, side and body (used to make retries idempotent).
    pub fn find_draft(
        &self,
        review: i64,
        file: Option<&str>,
        lines: Option<(u32, u32)>,
        body: &str,
        old_side: bool,
    ) -> Result<Option<i64>> {
        Ok(self
            .drafts(review)?
            .into_iter()
            .find(|d| {
                d.file.as_deref() == file
                    && d.start_line == lines.map(|l| l.0)
                    && d.end_line == lines.map(|l| l.1)
                    && d.body == body
                    && (d.old_side == old_side || file.is_none())
            })
            .map(|d| d.id))
    }
    /// Marks a draft as having lost (or regained) its place.
    /// Gives a draft of `review` a new anchor and clears its stale flag; false when there is no such draft.
    pub fn relocate_draft(
        &self,
        review: i64,
        id: i64,
        file: &str,
        lines: Option<(u32, u32)>,
        old_side: bool,
    ) -> Result<bool> {
        let n = self.conn.execute("UPDATE drafts SET file=?3,start_line=?4,end_line=?5,old_side=?6,stale=0 WHERE id=?1 AND review=?2", params![id, review, file, lines.map(|l| l.0), lines.map(|l| l.1), old_side])?;
        if n > 0 {
            self.log(review, &format!("draft~ {id}"))?;
        }
        Ok(n > 0)
    }
    pub fn set_draft_stale(&self, id: i64, stale: bool) -> Result<()> {
        self.conn
            .execute("UPDATE drafts SET stale=?2 WHERE id=?1", params![id, stale])?;
        Ok(())
    }
    /// Markdown export of the drafts, grouped by file.
    pub fn export_markdown(&self, review: i64) -> Result<String> {
        let title: String = self.conn.query_row(
            "SELECT title FROM reviews WHERE id=?1",
            params![review],
            |r| r.get(0),
        )?;
        let mut out = format!("# Review: {title}\n");
        for d in self.drafts(review)? {
            let loc = match (&d.file, d.start_line, d.end_line) {
                (Some(f), Some(a), Some(b)) if a != b => format!("`{f}:{a}-{b}`"),
                (Some(f), Some(a), _) => format!("`{f}:{a}`"),
                (Some(f), ..) => format!("`{f}`"),
                _ => "General".into(),
            };
            out += &format!(
                "\n- **{loc}**{} {}\n",
                if d.ai { " _(AI)_" } else { "" },
                d.body.replace('\n', "\n  ")
            );
        }
        Ok(out)
    }
    /// Moves a review to a new head, re-anchoring drafts via `content(file, which)` where which = old/new head.
    /// Returns ids of drafts that could not be re-anchored (flagged for manual placement). A draft already flagged is left
    /// as it is and reported again: its line numbers belong to older code, so mapping them could put it on unrelated lines.
    pub fn move_head(
        &self,
        review: i64,
        new_head: &str,
        content: &dyn Fn(&str, bool) -> Option<String>,
    ) -> Result<Vec<i64>> {
        let mut lost = Vec::new();
        for d in self.drafts(review)? {
            if d.stale {
                lost.push(d.id);
                continue;
            }
            if d.old_side {
                continue;
            }
            let (Some(f), Some(a), Some(b)) = (&d.file, d.start_line, d.end_line) else {
                continue;
            };
            let moved = match (content(f, true), content(f, false)) {
                (Some(o), Some(n)) => perusal_diff::text::reanchor(&o, &n, (a, b)),
                _ => None,
            };
            match moved {
                Some((x, y)) => {
                    self.conn.execute(
                        "UPDATE drafts SET start_line=?2,end_line=?3,stale=0 WHERE id=?1",
                        params![d.id, x, y],
                    )?;
                }
                None => {
                    self.set_draft_stale(d.id, true)?;
                    lost.push(d.id)
                }
            }
        }
        self.conn.execute(
            "UPDATE reviews SET head=?2 WHERE id=?1",
            params![review, new_head],
        )?;
        self.log(review, &format!("moved head {new_head}"))?;
        Ok(lost)
    }
    /// Docked chat is saved with the review.
    fn conv(&self, review: i64) -> i64 {
        self.conn
            .query_row(
                "SELECT COALESCE(conv,0) FROM reviews WHERE id=?1",
                params![review],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }
    pub fn add_message(&self, review: i64, role: &str, text: &str) -> Result<()> {
        let c = self.conv(review);
        self.conn.execute(
            "INSERT INTO chat(review,role,text,conv) VALUES(?1,?2,?3,?4)",
            params![review, role, text, c],
        )?;
        Ok(())
    }
    /// Messages of the current conversation.
    pub fn messages(&self, review: i64) -> Result<Vec<(String, String)>> {
        let mut s = self.conn.prepare(
            "SELECT role,text FROM chat WHERE review=?1 AND COALESCE(conv,0)=?2 ORDER BY id",
        )?;
        let r = s
            .query_map(params![review, self.conv(review)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect();
        r
    }
    /// Starts a fresh conversation; earlier ones stay in the database.
    pub fn new_chat(&self, review: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET conv=COALESCE(conv,0)+1 WHERE id=?1",
            params![review],
        )?;
        Ok(())
    }
    pub fn rename_review(&self, review: i64, title: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET title=?2 WHERE id=?1",
            params![review, title],
        )?;
        Ok(())
    }
    pub fn set_mr_state(&self, review: i64, state: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET mr_state=?2 WHERE id=?1",
            params![review, state],
        )?;
        Ok(())
    }
    pub fn review_title(&self, review: i64) -> Result<String> {
        self.conn.query_row(
            "SELECT title FROM reviews WHERE id=?1",
            params![review],
            |r| r.get(0),
        )
    }
    pub fn set_state(&self, review: i64, state: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET state=?2 WHERE id=?1",
            params![review, state],
        )?;
        Ok(())
    }
    pub fn set_pinned(&self, review: i64, pinned: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE reviews SET pinned=?2 WHERE id=?1",
            params![review, pinned],
        )?;
        Ok(())
    }
    /// Retention: reviews stay until submitted or discarded; submitted/merged ones expire after `days`; pinned never expire.
    /// `now` is unix seconds. Returns how many were removed.
    pub fn expire(&self, now: i64, days: i64) -> Result<usize> {
        let ids = self.expirable(now, days)?;
        for id in &ids {
            self.discard(*id)?;
        }
        Ok(ids.len())
    }
    /// The reviews `expire` would remove (same rule, nothing is deleted), for a dry run.
    pub fn expirable(&self, now: i64, days: i64) -> Result<Vec<i64>> {
        let mut s = self.conn.prepare("SELECT id FROM reviews WHERE pinned=0 AND state IN ('submitted','merged') AND last_opened < ?1 ORDER BY id")?;
        let ids = s
            .query_map(params![now - days * 86400], |r| r.get(0))?
            .collect::<Result<Vec<i64>>>()?;
        Ok(ids)
    }
    pub fn discard(&self, review: i64) -> Result<()> {
        for t in [
            "viewed",
            "drafts",
            "journal",
            "chat",
            "groups",
            "review_ui",
            "review_pos",
            "file_index",
        ] {
            self.conn
                .execute(&format!("DELETE FROM {t} WHERE review=?1"), params![review])?;
        }
        self.conn
            .execute("DELETE FROM reviews WHERE id=?1", params![review])?;
        Ok(())
    }
    /// Rows for the recent-reviews page, pinned first then most recently opened.
    pub fn recent_rows(&self) -> Result<Vec<RecentRow>> {
        let mut s = self.conn.prepare("SELECT r.id, r.key, r.title, (SELECT COUNT(*) FROM viewed v WHERE v.review=r.id), r.total_files,
            (SELECT COUNT(*) FROM drafts d WHERE d.review=r.id), r.pinned, r.state, COALESCE(r.mr_state,'') FROM reviews r ORDER BY r.pinned DESC, r.last_opened DESC, r.id DESC")?;
        let r = s
            .query_map([], |r| {
                Ok(RecentRow {
                    id: r.get(0)?,
                    key: r.get(1)?,
                    title: r.get(2)?,
                    viewed: r.get(3)?,
                    total: r.get(4)?,
                    drafts: r.get(5)?,
                    pinned: r.get::<_, i64>(6)? != 0,
                    state: r.get(7)?,
                    mr_state: r.get(8)?,
                })
            })?
            .collect();
        r
    }
    /// Row count of every table, by name.
    pub fn table_counts(&self) -> Result<Vec<(String, i64)>> {
        let names: Vec<String> = self.conn.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?.query_map([], |r| r.get(0))?.collect::<Result<_>>()?;
        names
            .into_iter()
            .map(|n| {
                let c = self.conn.query_row(
                    &format!("SELECT COUNT(*) FROM \"{}\"", n.replace('"', "\"\"")),
                    [],
                    |r| r.get(0),
                )?;
                Ok((n, c))
            })
            .collect()
    }
    /// Compacts the database and empties the write-ahead log. Waits only briefly for another process's lock, then fails (see [`is_locked`]).
    pub fn vacuum(&self) -> Result<()> {
        self.conn
            .busy_timeout(std::time::Duration::from_millis(500))?;
        self.conn.execute_batch("VACUUM")?;
        // TRUNCATE reports a blocked checkpoint in its row, not as an error; the database itself is already compact
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
    }
    /// Recent-reviews page rows: (id, title, viewed, total, drafts, pinned).
    pub fn recent(&self) -> Result<Vec<(i64, String, u32, u32, u32, bool)>> {
        let mut s = self.conn.prepare("SELECT r.id, r.title, (SELECT COUNT(*) FROM viewed v WHERE v.review=r.id), r.total_files,
            (SELECT COUNT(*) FROM drafts d WHERE d.review=r.id), r.pinned FROM reviews r ORDER BY r.pinned DESC, r.last_opened DESC, r.id DESC")?;
        let r = s
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get::<_, i64>(5)? != 0,
                ))
            })?
            .collect();
        r
    }
}

/// Whether the error means another process holds the database.
pub fn is_locked(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_filter_sort_and_knows_when_unfinished() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "T", "h", 3).unwrap();
        assert_eq!(s.ui(r).unwrap(), None);
        s.set_ui(r, "additions > 5", "-additions").unwrap();
        s.set_ui(r, "", "name").unwrap();
        assert_eq!(s.ui(r).unwrap(), Some((String::new(), "name".into())));
        assert!(!s.unfinished(r).unwrap()); // untouched
        s.set_viewed(r, "a", true).unwrap();
        assert!(s.unfinished(r).unwrap()); // partly viewed
        s.set_viewed(r, "b", true).unwrap();
        s.set_viewed(r, "c", true).unwrap();
        assert!(!s.unfinished(r).unwrap()); // all viewed, no drafts
        s.add_draft(r, None, None, "x", false).unwrap();
        assert!(s.unfinished(r).unwrap());
        s.set_state(r, "submitted").unwrap();
        assert!(!s.unfinished(r).unwrap());
        s.add_draft(r, None, None, "more", false).unwrap();
        assert!(s.unfinished(r).unwrap()); // new work reopens it
        s.set_state(r, "submitted").unwrap();
        s.set_viewed(r, "a", false).unwrap();
        assert!(!s.unfinished(r).unwrap()); // un-viewing keeps a submitted review closed
        s.discard(r).unwrap();
        assert!(s.ui(r).unwrap().is_none());
    }
    #[test]
    fn relocating_a_draft_clears_stale() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "T", "h", 3).unwrap();
        let d = s.add_draft(r, Some("a"), Some((2, 2)), "x", false).unwrap();
        assert!(s.relocate_draft(r, d, "b", Some((5, 7)), true).unwrap());
        let got = &s.drafts(r).unwrap()[0];
        assert_eq!(
            (
                got.file.as_deref(),
                got.start_line,
                got.end_line,
                got.old_side,
                got.stale
            ),
            (Some("b"), Some(5), Some(7), true, false)
        );
        assert!(!s
            .relocate_draft(r + 1, d, "b", Some((5, 7)), false)
            .unwrap()); // another review's draft
    }
    #[test]
    fn remembers_position() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "T", "h", 3).unwrap();
        assert_eq!(s.position(r).unwrap(), None);
        s.set_position(r, Some("a/b.rs"), Some(("n1", "o1")))
            .unwrap();
        assert_eq!(
            s.position(r).unwrap(),
            Some((Some("a/b.rs".into()), Some(("n1".into(), "o1".into()))))
        );
        s.set_position(r, Some("c.rs"), None).unwrap();
        assert_eq!(s.position(r).unwrap(), Some((Some("c.rs".into()), None)));
        s.discard(r).unwrap();
        assert_eq!(s.position(r).unwrap(), None);
    }
    #[test]
    fn the_file_index_is_keyed_by_review_base_and_head() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h1", 1).unwrap();
        assert_eq!(s.file_index(r, "b", "h1").unwrap(), None);
        s.save_file_index(r, "b", "h1", "one").unwrap();
        assert_eq!(s.file_index(r, "b", "h1").unwrap().as_deref(), Some("one"));
        assert_eq!(s.file_index(r, "b2", "h1").unwrap(), None);
        s.save_file_index(r, "b", "h2", "two").unwrap();
        assert_eq!(s.file_index(r, "b", "h1").unwrap(), None);
        s.discard(r).unwrap();
        assert_eq!(s.file_index(r, "b", "h2").unwrap(), None);
    }

    #[test]
    fn review_lifecycle() {
        let s = Store::memory().unwrap();
        let r = s.open_review("gh/o/r#1", "Fix", "abc", 4).unwrap();
        assert_eq!(s.open_review("gh/o/r#1", "Fix", "zzz", 4).unwrap(), r);
        assert_eq!(s.pinned_head(r).unwrap(), "abc"); // pinned to first head
        s.set_viewed(r, "a.rs", true).unwrap();
        s.set_viewed(r, "b.rs", true).unwrap();
        s.set_viewed(r, "b.rs", false).unwrap();
        assert_eq!(s.progress(r).unwrap(), (1, 4));
        let d = s
            .add_draft(r, Some("a.rs"), Some((3, 5)), "why?", false)
            .unwrap();
        s.add_draft(r, None, None, "overall ok", true).unwrap();
        s.edit_draft(d, "why this?").unwrap();
        let md = s.export_markdown(r).unwrap();
        assert!(md.contains("`a.rs:3-5`") && md.contains("why this?") && md.contains("(AI)"));
        assert_eq!(s.recent().unwrap()[0].4, 2);
        let row = &s.recent_rows().unwrap()[0];
        assert_eq!(
            (row.key.as_str(), row.viewed, row.total, row.drafts),
            ("gh/o/r#1", 1, 4, 2)
        );
        s.discard(r).unwrap();
        assert!(s.recent().unwrap().is_empty());
    }
    #[test]
    fn old_side_drafts_keep_their_side_and_lines_on_move() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h1", 1).unwrap();
        let d = s
            .add_draft_side(r, Some("f"), Some((4, 4)), "was removed", false, true)
            .unwrap();
        let n = s
            .add_draft(r, Some("f"), Some((2, 2)), "new side", false)
            .unwrap();
        let lost = s.move_head(r, "h2", &|_, _| Some("a\nb\n".into())).unwrap();
        assert!(!lost.contains(&d));
        let ds = s.drafts(r).unwrap();
        assert!(
            ds.iter().find(|x| x.id == d).unwrap().old_side
                && ds.iter().find(|x| x.id == d).unwrap().start_line == Some(4)
        );
        assert!(!ds.iter().find(|x| x.id == n).unwrap().old_side);
    }
    #[test]
    fn manual_groups_roundtrip() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h", 3).unwrap();
        s.save_groups(
            r,
            &[
                vec!["a.h".into(), "a.c".into()],
                vec!["x".into(), "y".into()],
            ],
        )
        .unwrap();
        assert_eq!(
            s.load_groups(r).unwrap(),
            vec![
                vec!["a.h".to_string(), "a.c".to_string()],
                vec!["x".to_string(), "y".to_string()]
            ]
        );
        s.save_groups(r, &[]).unwrap();
        assert!(s.load_groups(r).unwrap().is_empty());
    }
    #[test]
    fn move_head_reanchors() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h1", 1).unwrap();
        let ok = s
            .add_draft(r, Some("f"), Some((3, 3)), "keep", false)
            .unwrap();
        let gone = s
            .add_draft(r, Some("f"), Some((2, 2)), "edited line", false)
            .unwrap();
        let lost = s
            .move_head(r, "h2", &|_, old| {
                Some(if old {
                    "a\nb\nc\n".into()
                } else {
                    "z\na\nB\nc\n".into()
                })
            })
            .unwrap();
        assert_eq!(lost, vec![gone]);
        assert_eq!(s.pinned_head(r).unwrap(), "h2");
        assert_eq!(
            s.drafts(r)
                .unwrap()
                .iter()
                .find(|d| d.id == ok)
                .unwrap()
                .start_line,
            Some(4)
        );
    }
    #[test]
    fn chat_saved_and_answer_becomes_draft() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h", 1).unwrap();
        s.add_message(r, "user", "why?").unwrap();
        s.add_message(r, "agent", "because").unwrap();
        assert_eq!(s.messages(r).unwrap().len(), 2);
        let m = s.messages(r).unwrap();
        s.add_draft(r, Some("a"), Some((1, 1)), &m[1].1, true)
            .unwrap();
        assert!(s.drafts(r).unwrap()[0].ai);
        s.discard(r).unwrap();
        assert!(s.messages(r).unwrap().is_empty());
    }
    #[test]
    fn rename_state_and_new_chat() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "old", "h", 1).unwrap();
        s.rename_review(r, "Nicer title").unwrap();
        assert_eq!(s.review_title(r).unwrap(), "Nicer title");
        s.set_mr_state(r, "merged").unwrap();
        assert_eq!(s.recent_rows().unwrap()[0].mr_state, "merged");
        s.add_message(r, "user", "one").unwrap();
        s.new_chat(r).unwrap();
        assert!(s.messages(r).unwrap().is_empty());
        s.add_message(r, "user", "two").unwrap();
        assert_eq!(
            s.messages(r).unwrap(),
            vec![("user".to_string(), "two".to_string())]
        );
        // re-opening keeps a custom title
        s.open_review("k", "auto title", "h", 1).unwrap();
        assert_eq!(s.review_title(r).unwrap(), "Nicer title");
    }
    #[test]
    fn retention() {
        let s = Store::memory().unwrap();
        let a = s.open_review("a", "a", "h", 1).unwrap();
        let b = s.open_review("b", "b", "h", 1).unwrap();
        let c = s.open_review("c", "c", "h", 1).unwrap();
        let d = s.open_review("d", "d", "h", 1).unwrap();
        s.set_state(a, "submitted").unwrap();
        s.set_state(b, "submitted").unwrap();
        s.set_pinned(b, true).unwrap();
        s.set_state(c, "merged").unwrap();
        let _ = d; // open and unsubmitted: kept forever
        let far = 4_000_000_000;
        assert_eq!(s.expire(far, 30).unwrap(), 2);
        let left: Vec<String> = s.recent().unwrap().into_iter().map(|r| r.1).collect();
        assert!(
            left.contains(&"b".to_string()) && left.contains(&"d".to_string()) && left.len() == 2
        );
        assert_eq!(s.expire(0, 30).unwrap(), 0);
    }
    #[test]
    fn survives_reopen_on_disk() {
        let p = std::env::temp_dir().join(format!("perusal-db-{}.sqlite", std::process::id()));
        let ps = p.to_str().unwrap();
        {
            let s = Store::open(ps).unwrap();
            let r = s.open_review("k", "t", "h", 1).unwrap();
            s.add_draft(r, None, None, "kept", false).unwrap();
        }
        let s = Store::open(ps).unwrap();
        let r = s.open_review("k", "t", "h", 1).unwrap();
        assert_eq!(s.drafts(r).unwrap()[0].body, "kept");
        for e in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{ps}{e}"));
        }
    }
    #[test]
    fn draft_helpers_scope_to_their_review_and_batches_are_atomic() {
        let s = Store::memory().unwrap();
        let a = s.open_review("a", "a", "h", 1).unwrap();
        let b = s.open_review("b", "b", "h", 1).unwrap();
        let nd = |body: &str, ai| NewDraft {
            file: Some("f".into()),
            lines: Some((2, 4)),
            body: body.into(),
            ai,
            old_side: false,
        };
        let ids = s
            .add_drafts(a, &[nd("one", false), nd("two", true)])
            .unwrap();
        assert_eq!(ids.len(), 2);
        let other = s.add_drafts(b, &[nd("x", false)]).unwrap()[0];
        assert_eq!(s.draft(a, ids[1]).unwrap().unwrap().body, "two");
        assert!(
            s.draft(a, other).unwrap().is_none(),
            "another review's draft is not visible"
        );
        assert!(!s.edit_draft_in(a, other, "hijack").unwrap());
        assert!(!s.delete_draft_in(a, other).unwrap());
        assert_eq!(s.drafts(b).unwrap()[0].body, "x");
        assert!(s.edit_draft_in(a, ids[0], "uno").unwrap());
        assert_eq!(
            s.find_draft(a, Some("f"), Some((2, 4)), "uno", false)
                .unwrap(),
            Some(ids[0])
        );
        assert_eq!(
            s.find_draft(a, Some("f"), Some((2, 4)), "uno", true)
                .unwrap(),
            None,
            "the side is part of the identity"
        );
        assert_eq!(s.delete_drafts(a, DraftScope::Ai).unwrap(), 1);
        assert_eq!(s.drafts(a).unwrap().len(), 1);
        assert_eq!(s.delete_drafts(a, DraftScope::All).unwrap(), 1);
        assert_eq!(s.drafts(b).unwrap().len(), 1);
    }
    #[test]
    fn counts_rows_and_refuses_to_vacuum_a_locked_database() {
        let d = std::env::temp_dir().join(format!("perusal-vac-{}.sqlite", std::process::id()));
        let ds = d.to_str().unwrap();
        for e in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{ds}{e}"));
        }
        let s = Store::open(ds).unwrap();
        s.open_review("k", "t", "h", 1).unwrap();
        assert!(s
            .table_counts()
            .unwrap()
            .contains(&("reviews".to_string(), 1)));
        let other = Connection::open(ds).unwrap();
        other
            .execute_batch("BEGIN IMMEDIATE; UPDATE reviews SET title='x'")
            .unwrap();
        assert!(is_locked(&s.vacuum().unwrap_err()));
        other.execute_batch("ROLLBACK").unwrap();
        s.vacuum().unwrap();
        drop((s, other));
        for e in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{ds}{e}"));
        }
    }
    #[test]
    fn moving_the_head_flags_lost_drafts_stale_and_never_places_them_again() {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h", 1).unwrap();
        let keep = s
            .add_draft(r, Some("f"), Some((3, 3)), "keep", false)
            .unwrap();
        let gone = s
            .add_draft(r, Some("f"), Some((2, 2)), "gone", false)
            .unwrap();
        s.set_draft_stale(keep, true).unwrap();
        let lost = s
            .move_head(r, "h2", &|_, was_old| {
                Some(if was_old {
                    "a\nb\nc\n".into()
                } else {
                    "x\na\nB\nc\n".to_string()
                })
            })
            .unwrap();
        assert_eq!(lost, vec![keep, gone]);
        let ds = s.drafts(r).unwrap();
        // `keep` had already lost its place: its numbers belong to older code, so they are not mapped again
        let kept = ds.iter().find(|d| d.id == keep).unwrap();
        assert_eq!(
            (
                kept.start_line,
                kept.stale,
                ds.iter().find(|d| d.id == gone).unwrap().stale
            ),
            (Some(3), true, true)
        );
    }
    /// A database made before drafts had `old_side` and `stale` still opens, keeps its drafts, and takes new ones.
    #[test]
    fn an_old_schema_database_is_migrated_in_place() {
        let p = std::env::temp_dir().join(format!("perusal-old-{}.sqlite", std::process::id()));
        let ps = p.to_str().unwrap();
        for e in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{ps}{e}"));
        }
        {
            let c = Connection::open(ps).unwrap();
            c.execute_batch("CREATE TABLE reviews(id INTEGER PRIMARY KEY, key TEXT UNIQUE, title TEXT, head TEXT, pinned INTEGER DEFAULT 0, state TEXT DEFAULT 'open', total_files INTEGER DEFAULT 0, last_opened INTEGER DEFAULT 0);
            CREATE TABLE drafts(id INTEGER PRIMARY KEY, review INTEGER, file TEXT, start_line INTEGER, end_line INTEGER, body TEXT, ai INTEGER DEFAULT 0);
            INSERT INTO reviews(id,key,title,head) VALUES(1,'k','t','h');
            INSERT INTO drafts(review,file,start_line,end_line,body,ai) VALUES(1,'a.rs',3,5,'old draft',1),(1,NULL,NULL,NULL,'general',0);").unwrap();
        }
        let s = Store::open(ps).unwrap();
        let ds = s.drafts(1).unwrap();
        assert_eq!(ds.len(), 2);
        assert_eq!(
            (
                ds[0].file.as_deref(),
                ds[0].start_line,
                ds[0].end_line,
                ds[0].ai,
                ds[0].old_side,
                ds[0].stale
            ),
            (Some("a.rs"), Some(3), Some(5), true, false, false)
        );
        let n = s
            .add_draft_side(1, Some("a.rs"), Some((1, 1)), "new", false, true)
            .unwrap();
        s.set_draft_stale(n, true).unwrap();
        let d = s.draft(1, n).unwrap().unwrap();
        assert!(d.old_side && d.stale);
        drop(s);
        Store::open(ps).unwrap(); // opening twice is fine: the additive ALTERs are idempotent
        for e in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{ps}{e}"));
        }
    }
}
