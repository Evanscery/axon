//! The record of calls and of what was said in them. It never leaves the device.

use axon_contracts::call::{Call, Direction, Line, Outcome, Speaker, State};
use axon_kernel::{Result, Store};
use rusqlite::{params, OptionalExtension, Row};

pub fn migrate(store: &Store) -> Result<()> {
    store.migrate(
        "sip",
        &[
            "CREATE TABLE sip_calls (
                id TEXT PRIMARY KEY, line TEXT NOT NULL, direction TEXT NOT NULL,
                peer TEXT NOT NULL, peer_name TEXT, state TEXT NOT NULL,
                goal TEXT NOT NULL DEFAULT '', language TEXT NOT NULL DEFAULT '',
                asked_by TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL,
                started INTEGER, ended INTEGER, outcome TEXT, error TEXT)",
            "CREATE INDEX sip_calls_created ON sip_calls (created)",
            "CREATE TABLE sip_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT, call TEXT NOT NULL,
                who TEXT NOT NULL, text TEXT NOT NULL, ts INTEGER NOT NULL)",
            "CREATE INDEX sip_notes_call ON sip_notes (call, id)",
        ],
    )
}

fn word<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn from_word<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

const COLUMNS: &str =
    "id, line, direction, peer, peer_name, state, goal, language, asked_by, created, started, ended, outcome, error";

fn call(row: &Row) -> rusqlite::Result<Call> {
    Ok(Call {
        id: row.get(0)?,
        line: row.get(1)?,
        direction: from_word(&row.get::<_, String>(2)?).unwrap_or(Direction::In),
        peer: row.get(3)?,
        peer_name: row.get(4)?,
        state: from_word(&row.get::<_, String>(5)?).unwrap_or(State::Ended),
        goal: row.get(6)?,
        language: row.get(7)?,
        by: row.get(8)?,
        created: row.get(9)?,
        started: row.get(10)?,
        ended: row.get(11)?,
        outcome: row
            .get::<_, Option<String>>(12)?
            .and_then(|s| from_word::<Outcome>(&s)),
        error: row.get(13)?,
        ..Default::default()
    })
}

pub fn save(store: &Store, c: &Call) -> Result<()> {
    store.with(|conn| {
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO sip_calls ({COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"
            ),
            params![
                c.id,
                c.line,
                word(&c.direction),
                c.peer,
                c.peer_name,
                word(&c.state),
                c.goal,
                c.language,
                c.by,
                c.created,
                c.started,
                c.ended,
                c.outcome.as_ref().map(word),
                c.error,
            ],
        )?;
        Ok(())
    })
}

pub fn get(store: &Store, id: &str) -> Result<Option<Call>> {
    store.with(|conn| {
        Ok(conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM sip_calls WHERE id = ?1"),
                params![id],
                call,
            )
            .optional()?)
    })
}

pub fn list(store: &Store, state: Option<State>, limit: u32) -> Result<Vec<Call>> {
    store.with(|conn| {
        let state = state.as_ref().map(word);
        let mut q = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM sip_calls WHERE (?1 IS NULL OR state = ?1)
             ORDER BY created DESC, id DESC LIMIT ?2"
        ))?;
        let rows = q.query_map(params![state, limit], call)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Calls that were under way when the app last stopped.
pub fn unfinished(store: &Store, line: &str) -> Result<Vec<Call>> {
    store.with(|conn| {
        let mut q = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM sip_calls WHERE line = ?1 AND state IN ('dialing', 'ringing', 'talking')"
        ))?;
        let rows = q.query_map(params![line], call)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub fn note(store: &Store, line: &Line) -> Result<()> {
    store.with(|conn| {
        conn.execute(
            "INSERT INTO sip_notes (call, who, text, ts) VALUES (?1, ?2, ?3, ?4)",
            params![line.call, word(&line.who), line.text, line.ts],
        )?;
        Ok(())
    })
}

pub fn notes(store: &Store, call: &str) -> Result<Vec<Line>> {
    store.with(|conn| {
        let mut q = conn.prepare("SELECT who, text, ts FROM sip_notes WHERE call = ?1 ORDER BY id")?;
        let rows = q.query_map(params![call], |row| {
            Ok(Line {
                call: call.to_string(),
                who: from_word(&row.get::<_, String>(0)?).unwrap_or(Speaker::Peer),
                text: row.get(1)?,
                ts: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}
