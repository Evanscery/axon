use axon_contracts::agent::{RunKind, SessionInfo, Snippet};
use axon_contracts::models::{Message, Role};
use axon_kernel::{Result, Store};
use rusqlite::{params, OptionalExtension};

pub fn migrate(store: &Store) -> Result<()> {
    store.migrate(
        "agent",
        &["
        CREATE TABLE agent_sessions (
            id      TEXT PRIMARY KEY,
            kind    TEXT NOT NULL,
            title   TEXT NOT NULL DEFAULT '',
            created INTEGER NOT NULL,
            updated INTEGER NOT NULL,
            summary TEXT,
            folded  INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX agent_sessions_updated ON agent_sessions (updated);
        CREATE TABLE agent_messages (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            session TEXT NOT NULL,
            ts      INTEGER NOT NULL,
            role    TEXT NOT NULL,
            message TEXT NOT NULL
        );
        CREATE INDEX agent_messages_session ON agent_messages (session, id);
        CREATE VIRTUAL TABLE agent_fts USING fts5 (
            text, session UNINDEXED, role UNINDEXED, ts UNINDEXED, tokenize = 'trigram'
        );
        CREATE TABLE agent_digest (
            id   INTEGER PRIMARY KEY AUTOINCREMENT,
            ts   INTEGER NOT NULL,
            kind TEXT NOT NULL,
            line TEXT NOT NULL,
            seen INTEGER NOT NULL DEFAULT 0
        );
        ",
        // What the person wrote, when the turn sent to the model says more (the time,
        // what arrived): shown and searched instead of the whole turn.
        "ALTER TABLE agent_messages ADD COLUMN shown TEXT;",
        ],
    )
}

pub fn kind_of(s: &str) -> RunKind {
    match s {
        "wake" => RunKind::Wake,
        "batch" => RunKind::Batch,
        "schedule" => RunKind::Schedule,
        "reflect" => RunKind::Reflect,
        _ => RunKind::Chat,
    }
}

fn role_str(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

pub struct Session {
    pub summary: Option<String>,
    /// Messages after the ones the summary covers.
    pub history: Vec<Message>,
}

/// Opens the session, creating it when it does not exist.
pub fn open(store: &Store, id: &str, kind: RunKind, now: i64) -> Result<Session> {
    store.with(|c| {
        c.execute(
            "INSERT OR IGNORE INTO agent_sessions (id, kind, created, updated) VALUES (?1, ?2, ?3, ?3)",
            params![id, kind.as_str(), now],
        )?;
        let (summary, folded): (Option<String>, i64) = c.query_row(
            "SELECT summary, folded FROM agent_sessions WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut stmt = c.prepare(
            "SELECT message FROM agent_messages WHERE session = ?1 ORDER BY id LIMIT -1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![id, folded], |r| r.get::<_, String>(0))?;
        let mut history = Vec::new();
        for row in rows {
            history.push(serde_json::from_str(&row?)?);
        }
        Ok(Session { summary, history })
    })
}

pub fn append(store: &Store, session: &str, m: &Message, now: i64) -> Result<()> {
    append_shown(store, session, m, None, now)
}

/// A message whose `shown` text is what the transcript and search see of it; the model
/// keeps getting the whole message.
pub fn append_shown(store: &Store, session: &str, m: &Message, shown: Option<&str>, now: i64) -> Result<()> {
    let text = serde_json::to_string(m)?;
    store.with(|c| {
        c.execute(
            "INSERT INTO agent_messages (session, ts, role, message, shown) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session, now, role_str(m.role), text, shown],
        )?;
        let searched = shown.unwrap_or(&m.content);
        if matches!(m.role, Role::User | Role::Assistant) && !searched.trim().is_empty() {
            c.execute(
                "INSERT INTO agent_fts (text, session, role, ts) VALUES (?1, ?2, ?3, ?4)",
                params![searched, session, role_str(m.role), now],
            )?;
        }
        c.execute(
            "UPDATE agent_sessions SET updated = ?2 WHERE id = ?1",
            params![session, now],
        )?;
        Ok(())
    })
}

/// The first `dropped` messages of the current history are now covered by `summary`.
pub fn fold(store: &Store, session: &str, summary: &str, dropped: usize) -> Result<()> {
    store.with(|c| {
        c.execute(
            "UPDATE agent_sessions SET summary = ?2, folded = folded + ?3 WHERE id = ?1",
            params![session, summary, dropped as i64],
        )?;
        Ok(())
    })
}

pub fn set_title_if_empty(store: &Store, session: &str, title: &str) -> Result<()> {
    store.with(|c| {
        c.execute(
            "UPDATE agent_sessions SET title = ?2 WHERE id = ?1 AND title = ''",
            params![session, title],
        )?;
        Ok(())
    })
}

pub fn sessions(store: &Store, kind: Option<RunKind>, limit: u32) -> Result<Vec<SessionInfo>> {
    store.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, kind, title, updated FROM agent_sessions
             WHERE (?1 IS NULL OR kind = ?1) ORDER BY updated DESC, rowid DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![kind.map(RunKind::as_str), limit], |r| {
            Ok(SessionInfo {
                session: r.get(0)?,
                kind: kind_of(&r.get::<_, String>(1)?),
                title: r.get(2)?,
                updated: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    })
}

/// Deletes a session with its messages and recall index; whether there was one.
pub fn forget(store: &Store, session: &str) -> Result<bool> {
    store.with(|c| {
        c.execute("DELETE FROM agent_messages WHERE session = ?1", [session])?;
        c.execute("DELETE FROM agent_fts WHERE session = ?1", [session])?;
        Ok(c.execute("DELETE FROM agent_sessions WHERE id = ?1", [session])? > 0)
    })
}

/// The session as the person saw it: their own words, not the turn the model was given.
pub fn transcript(store: &Store, session: &str) -> Result<Vec<Message>> {
    store.with(|c| {
        let mut stmt =
            c.prepare("SELECT message, shown FROM agent_messages WHERE session = ?1 ORDER BY id")?;
        let rows = stmt.query_map([session], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (message, shown) = row?;
            let mut m: Message = serde_json::from_str(&message)?;
            if let Some(shown) = shown {
                m.content = shown;
            }
            out.push(m);
        }
        Ok(out)
    })
}

/// Passages containing every word of the query, newest first. The trigram index needs
/// three characters; shorter words (two-character CJK words) are matched by scanning.
pub fn recall(store: &Store, query: &str, limit: u32) -> Result<Vec<Snippet>> {
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let indexed = words.iter().all(|w| w.chars().count() >= 3);
    store.with(|c| {
        let mut out = Vec::new();
        let mut push = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
            let text: String = r.get(0)?;
            let session: String = r.get(1)?;
            out.push((text, session, r.get::<_, String>(2)?, r.get::<_, i64>(3)?));
            Ok(())
        };
        if indexed {
            let expr = words
                .iter()
                .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" AND ");
            let mut stmt = c.prepare(
                "SELECT text, session, role, ts FROM agent_fts WHERE agent_fts MATCH ?1
                 ORDER BY rowid DESC LIMIT ?2",
            )?;
            let mut rows = stmt.query(params![expr, limit])?;
            while let Some(r) = rows.next()? {
                push(r)?;
            }
        } else {
            let like = format!("%{}%", words[0].replace('%', "").replace('_', ""));
            let mut stmt = c.prepare(
                "SELECT text, session, role, ts FROM agent_fts WHERE text LIKE ?1
                 ORDER BY rowid DESC LIMIT ?2",
            )?;
            let mut rows = stmt.query(params![like, limit * 4])?;
            while let Some(r) = rows.next()? {
                push(r)?;
            }
        }
        let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let mut snippets = Vec::new();
        for (text, session, role, ts) in out {
            let hay = text.to_lowercase();
            if !lower.iter().all(|w| hay.contains(w)) {
                continue;
            }
            let kind: Option<String> = c
                .query_row("SELECT kind FROM agent_sessions WHERE id = ?1", [&session], |r| r.get(0))
                .optional()?;
            snippets.push(Snippet {
                kind: kind_of(kind.as_deref().unwrap_or("chat")),
                session,
                ts,
                role,
                text: window(&text, &words[0].to_lowercase(), 400),
            });
            if snippets.len() as u32 >= limit {
                break;
            }
        }
        Ok(snippets)
    })
}

/// About `chars` characters of `text` around the first occurrence of `word`.
fn window(text: &str, word: &str, chars: usize) -> String {
    let all: Vec<char> = text.chars().collect();
    if all.len() <= chars {
        return text.to_string();
    }
    let lower: Vec<char> = text.to_lowercase().chars().collect();
    let needle: Vec<char> = word.chars().collect();
    let at = lower
        .windows(needle.len().max(1))
        .position(|w| w == needle.as_slice())
        .unwrap_or(0)
        .min(all.len());
    let start = at.saturating_sub(chars / 3);
    let end = (start + chars).min(all.len());
    let mut s: String = all[start..end].iter().collect();
    if start > 0 {
        s.insert(0, '…');
    }
    if end < all.len() {
        s.push('…');
    }
    s
}

pub fn add_digest(store: &Store, ts: i64, kind: RunKind, line: &str, keep: u32) -> Result<()> {
    store.with(|c| {
        c.execute(
            "INSERT INTO agent_digest (ts, kind, line) VALUES (?1, ?2, ?3)",
            params![ts, kind.as_str(), line],
        )?;
        c.execute(
            "DELETE FROM agent_digest WHERE id NOT IN
             (SELECT id FROM agent_digest ORDER BY id DESC LIMIT ?1)",
            [keep],
        )?;
        Ok(())
    })
}

/// Background activity the chat has not been shown yet; marks it shown.
pub fn take_digest(store: &Store) -> Result<Vec<(i64, String, String)>> {
    store.with(|c| {
        let rows = {
            let mut stmt =
                c.prepare("SELECT ts, kind, line FROM agent_digest WHERE seen = 0 ORDER BY id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        c.execute("UPDATE agent_digest SET seen = 1 WHERE seen = 0", [])?;
        Ok(rows)
    })
}
