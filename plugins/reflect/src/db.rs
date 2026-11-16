//! What the plugin keeps: the proposals (the log the user reads), what was collected
//! for the next reflection run, the passes, and a few marks.

use axon_contracts::reflect::{Cycle, Proposal, State, What};
use axon_kernel::{Result, Store, Value};
use rusqlite::{params, OptionalExtension};

pub fn migrate(store: &Store) -> Result<()> {
    store.migrate(
        "reflect",
        &[
            // `key` names what a proposal is about (one setting, one skill), so the
            // same thing is not proposed again right after the user said no. `undo`
            // holds what takes an applied proposal back.
            "CREATE TABLE reflect_proposals (
                id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, by TEXT NOT NULL,
                key TEXT NOT NULL, what TEXT NOT NULL, summary TEXT NOT NULL, reason TEXT NOT NULL,
                evidence TEXT NOT NULL, state TEXT NOT NULL, error TEXT, undo TEXT
            );",
            "CREATE TABLE reflect_signals (
                id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, kind TEXT NOT NULL, data TEXT NOT NULL
            );",
            "CREATE TABLE reflect_cycles (id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, cycle TEXT NOT NULL);",
            "CREATE TABLE reflect_marks (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        ],
    )
}

fn state_name(s: State) -> &'static str {
    match s {
        State::Pending => "pending",
        State::Applied => "applied",
        State::Rejected => "rejected",
        State::Undone => "undone",
        State::Failed => "failed",
    }
}

fn state_of(s: &str) -> State {
    match s {
        "applied" => State::Applied,
        "rejected" => State::Rejected,
        "undone" => State::Undone,
        "failed" => State::Failed,
        _ => State::Pending,
    }
}

const COLUMNS: &str = "id, ts, by, what, summary, reason, evidence, state, error";

fn proposal(r: &rusqlite::Row<'_>) -> rusqlite::Result<(Proposal, String, String)> {
    let state: String = r.get(7)?;
    Ok((
        Proposal {
            id: r.get(0)?,
            ts: r.get(1)?,
            by: r.get(2)?,
            // Filled in by the caller: it is stored as JSON.
            what: What::Config(Vec::new()),
            summary: r.get(4)?,
            reason: r.get(5)?,
            evidence: Vec::new(),
            state: state_of(&state),
            error: r.get(8)?,
        },
        r.get(3)?,
        r.get(6)?,
    ))
}

fn whole((mut p, what, evidence): (Proposal, String, String)) -> Result<Proposal> {
    p.what = serde_json::from_str(&what)?;
    p.evidence = serde_json::from_str(&evidence)?;
    Ok(p)
}

pub struct New<'a> {
    pub ts: i64,
    pub by: &'a str,
    pub key: &'a str,
    pub what: &'a What,
    pub summary: &'a str,
    pub reason: &'a str,
    pub evidence: &'a [String],
    pub state: State,
    pub undo: Option<&'a Value>,
}

pub fn insert(store: &Store, n: New<'_>) -> Result<Proposal> {
    let id = store.with(|db| {
        db.execute(
            "INSERT INTO reflect_proposals (ts, by, key, what, summary, reason, evidence, state, undo)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                n.ts,
                n.by,
                n.key,
                serde_json::to_string(n.what)?,
                n.summary,
                n.reason,
                serde_json::to_string(n.evidence)?,
                state_name(n.state),
                n.undo.map(Value::to_string),
            ],
        )?;
        Ok(db.last_insert_rowid())
    })?;
    get(store, id)?.ok_or_else(|| axon_kernel::Error::plugin("proposal vanished"))
}

pub fn get(store: &Store, id: i64) -> Result<Option<Proposal>> {
    let row = store.with(|db| {
        Ok(db
            .query_row(&format!("SELECT {COLUMNS} FROM reflect_proposals WHERE id = ?1"), [id], proposal)
            .optional()?)
    })?;
    row.map(whole).transpose()
}

/// What takes an applied proposal back.
pub fn undo(store: &Store, id: i64) -> Result<Option<Value>> {
    let text: Option<Option<String>> = store.with(|db| {
        Ok(db.query_row("SELECT undo FROM reflect_proposals WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    })?;
    Ok(text.flatten().map(|t| serde_json::from_str(&t)).transpose()?)
}

pub fn set_state(store: &Store, id: i64, state: State, error: Option<&str>, undo: Option<&Value>) -> Result<()> {
    store.with(|db| {
        db.execute(
            "UPDATE reflect_proposals SET state = ?2, error = ?3, undo = COALESCE(?4, undo) WHERE id = ?1",
            params![id, state_name(state), error, undo.map(Value::to_string)],
        )?;
        Ok(())
    })
}

pub fn log(store: &Store, state: Option<State>, limit: u32) -> Result<Vec<Proposal>> {
    let rows = store.with(|db| {
        let mut stmt = db.prepare(&format!(
            "SELECT {COLUMNS} FROM reflect_proposals WHERE (?1 IS NULL OR state = ?1) ORDER BY id DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![state.map(state_name), limit], proposal)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    })?;
    rows.into_iter().map(whole).collect()
}

pub fn count(store: &Store, state: State) -> Result<u32> {
    store.with(|db| {
        Ok(db.query_row("SELECT COUNT(*) FROM reflect_proposals WHERE state = ?1", [state_name(state)], |r| r.get(0))?)
    })
}

/// Proposals made since `ts`.
pub fn made_since(store: &Store, ts: i64) -> Result<u32> {
    store.with(|db| Ok(db.query_row("SELECT COUNT(*) FROM reflect_proposals WHERE ts >= ?1", [ts], |r| r.get(0))?))
}

/// Proposals a run made.
pub fn made_by(store: &Store, by: &str) -> Result<u32> {
    store.with(|db| Ok(db.query_row("SELECT COUNT(*) FROM reflect_proposals WHERE by = ?1", [by], |r| r.get(0))?))
}

/// Whether proposing about `key` again would repeat an open question or go against an
/// answer the user gave since `since`.
pub fn settled(store: &Store, key: &str, since: i64) -> Result<bool> {
    let last: Option<(String, i64)> = store.with(|db| {
        Ok(db
            .query_row(
                "SELECT state, ts FROM reflect_proposals WHERE key = ?1 ORDER BY id DESC LIMIT 1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    })?;
    Ok(match last {
        Some((state, ts)) => match state_of(&state) {
            State::Pending => true,
            State::Rejected | State::Undone => ts >= since,
            State::Applied | State::Failed => false,
        },
        None => false,
    })
}

pub fn add_signal(store: &Store, ts: i64, kind: &str, data: &Value) -> Result<()> {
    store.with(|db| {
        db.execute(
            "INSERT INTO reflect_signals (ts, kind, data) VALUES (?1, ?2, ?3)",
            params![ts, kind, data.to_string()],
        )?;
        Ok(())
    })
}

/// What was collected, oldest first: (id, kind, data).
pub fn signals(store: &Store) -> Result<Vec<(i64, String, Value)>> {
    let rows: Vec<(i64, String, String)> = store.with(|db| {
        let mut stmt = db.prepare("SELECT id, kind, data FROM reflect_signals ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    })?;
    rows.into_iter().map(|(id, kind, data)| Ok((id, kind, serde_json::from_str(&data)?))).collect()
}

/// Drops what a reflection run has gone through, and whatever is older than `before`.
pub fn drop_signals(store: &Store, up_to: i64, before: i64) -> Result<()> {
    store.with(|db| {
        db.execute("DELETE FROM reflect_signals WHERE id <= ?1 OR ts < ?2", params![up_to, before])?;
        Ok(())
    })
}

pub fn add_cycle(store: &Store, cycle: &Cycle) -> Result<()> {
    store.with(|db| {
        db.execute(
            "INSERT INTO reflect_cycles (ts, cycle) VALUES (?1, ?2)",
            params![cycle.ts, serde_json::to_string(cycle)?],
        )?;
        db.execute("DELETE FROM reflect_cycles WHERE id NOT IN (SELECT id FROM reflect_cycles ORDER BY id DESC LIMIT 60)", [])?;
        Ok(())
    })
}

pub fn last_cycle(store: &Store) -> Result<Option<Cycle>> {
    let text: Option<String> = store.with(|db| {
        Ok(db.query_row("SELECT cycle FROM reflect_cycles ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).optional()?)
    })?;
    Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
}

pub fn mark(store: &Store, key: &str) -> Result<Option<String>> {
    store.with(|db| {
        Ok(db.query_row("SELECT value FROM reflect_marks WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    })
}

pub fn set_mark(store: &Store, key: &str, value: &str) -> Result<()> {
    store.with(|db| {
        db.execute(
            "INSERT INTO reflect_marks (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    })
}
