use axon_contracts::wake::{Action, Decision, LogQuery, Watch};
use axon_contracts::Item;
use axon_kernel::{Result, Store};
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;

pub fn migrate(store: &Store) -> Result<()> {
    store.migrate(
        "wake",
        &["
        CREATE TABLE wake_items (
            key      TEXT PRIMARY KEY,
            ts       INTEGER NOT NULL,
            action   TEXT NOT NULL,
            decision TEXT NOT NULL,
            pending  INTEGER NOT NULL DEFAULT 0,
            attempts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX wake_items_ts ON wake_items (ts);
        CREATE INDEX wake_items_pending ON wake_items (pending, ts);
        CREATE TABLE wake_runs (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            run     TEXT,
            ts      INTEGER NOT NULL,
            kind    TEXT NOT NULL,
            items   INTEGER NOT NULL,
            outcome TEXT NOT NULL,
            tokens  INTEGER NOT NULL
        );
        CREATE INDEX wake_runs_ts ON wake_runs (ts);
        CREATE TABLE wake_watches (
            id        TEXT PRIMARY KEY,
            condition TEXT NOT NULL,
            created   INTEGER NOT NULL,
            expires   INTEGER NOT NULL,
            note      TEXT NOT NULL,
            by        TEXT NOT NULL,
            hits      INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE wake_state (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        "],
    )
}

pub fn key(item: &Item) -> String {
    format!("{}|{}", item.source, item.id)
}

fn action_str(a: Action) -> &'static str {
    match a {
        Action::Immediate => "immediate",
        Action::Batch => "batch",
        Action::Store => "store",
    }
}

pub fn decision(store: &Store, key: &str) -> Result<Option<Decision>> {
    store.with(|c| {
        let text: Option<String> = c
            .query_row("SELECT decision FROM wake_items WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(match text {
            Some(t) => Some(serde_json::from_str(&t)?),
            None => None,
        })
    })
}

pub fn save(store: &Store, key: &str, d: &Decision, pending: bool) -> Result<()> {
    let text = serde_json::to_string(d)?;
    store.with(|c| {
        c.execute(
            "INSERT INTO wake_items (key, ts, action, decision, pending) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET decision = excluded.decision, pending = excluded.pending",
            params![key, d.ts, action_str(d.action), text, pending as i64],
        )?;
        Ok(())
    })
}

/// Records a run over some items and writes its outcome into each of them. An item whose
/// run failed stays pending for the next batch, until it has failed `max_attempts` times.
#[allow(clippy::too_many_arguments)]
pub fn record_run(
    store: &Store,
    run: Option<&str>,
    ts: i64,
    kind: &str,
    keys: &[&str],
    outcome: &str,
    tokens: u64,
    max_attempts: u32,
) -> Result<()> {
    let failed = outcome == "failed";
    let share = tokens / keys.len().max(1) as u64;
    store.with(|c| {
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO wake_runs (run, ts, kind, items, outcome, tokens) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![run, ts, kind, keys.len() as i64, outcome, tokens as i64],
        )?;
        for key in keys {
            let row: Option<(String, i64)> = tx
                .query_row(
                    "SELECT decision, attempts FROM wake_items WHERE key = ?1",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((text, attempts)) = row else { continue };
            let mut d: Decision = serde_json::from_str(&text)?;
            d.run = run.map(str::to_string);
            d.outcome = Some(outcome.to_string());
            d.tokens += share;
            let attempts = attempts + failed as i64;
            let pending = failed && attempts < max_attempts as i64;
            tx.execute(
                "UPDATE wake_items SET decision = ?2, pending = ?3, attempts = ?4 WHERE key = ?1",
                params![key, serde_json::to_string(&d)?, pending as i64, attempts],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}

pub fn pending(store: &Store, limit: u32) -> Result<Vec<(String, Decision)>> {
    store.with(|c| {
        let mut stmt = c.prepare(
            "SELECT key, decision FROM wake_items WHERE pending = 1 ORDER BY ts LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (key, text) = row?;
            out.push((key, serde_json::from_str(&text)?));
        }
        Ok(out)
    })
}

pub fn pending_count(store: &Store) -> Result<u32> {
    store.with(|c| {
        Ok(c.query_row("SELECT count(*) FROM wake_items WHERE pending = 1", [], |r| r.get(0))?)
    })
}

/// Tokens wake and batch runs used since `ts`.
pub fn spent_since(store: &Store, ts: i64) -> Result<u64> {
    store.with(|c| {
        let n: i64 = c.query_row(
            "SELECT coalesce(sum(tokens), 0) FROM wake_runs WHERE ts >= ?1",
            [ts],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    })
}

pub fn log(store: &Store, q: &LogQuery) -> Result<Vec<Decision>> {
    store.with(|c| {
        let mut stmt = c.prepare(
            "SELECT decision FROM wake_items
             WHERE ts >= ?1 AND (?2 IS NULL OR action = ?2)
             ORDER BY ts DESC, rowid DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![
                q.since.unwrap_or(0),
                q.action.map(action_str),
                q.limit.unwrap_or(100).min(1000)
            ],
            |r| r.get::<_, String>(0),
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    })
}

// ── Watches ──────────────────────────────────────────────────────────────────────────

pub fn add_watch(store: &Store, w: &Watch) -> Result<()> {
    store.with(|c| {
        c.execute(
            "INSERT INTO wake_watches (id, condition, created, expires, note, by, hits)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![w.id, w.condition, w.created, w.expires, w.note, w.by, w.hits],
        )?;
        Ok(())
    })
}

/// Watches that have not expired, oldest first.
pub fn watches(store: &Store, now: i64) -> Result<Vec<Watch>> {
    store.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, condition, created, expires, note, by, hits FROM wake_watches
             WHERE expires > ?1 ORDER BY created, id",
        )?;
        let rows = stmt.query_map([now], |r| {
            Ok(Watch {
                id: r.get(0)?,
                condition: r.get(1)?,
                created: r.get(2)?,
                expires: r.get(3)?,
                note: r.get(4)?,
                by: r.get(5)?,
                hits: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    })
}

/// Conditions by id, expired ones included: a batch run may explain an old match.
pub fn all_watch_conditions(store: &Store) -> Result<BTreeMap<String, String>> {
    store.with(|c| {
        let mut stmt = c.prepare("SELECT id, condition FROM wake_watches")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<BTreeMap<_, _>, _>>()?)
    })
}

pub fn remove_watch(store: &Store, id: &str) -> Result<bool> {
    store.with(|c| Ok(c.execute("DELETE FROM wake_watches WHERE id = ?1", [id])? > 0))
}

pub fn hit_watch(store: &Store, id: &str) -> Result<()> {
    store.with(|c| {
        c.execute("UPDATE wake_watches SET hits = hits + 1 WHERE id = ?1", [id])?;
        Ok(())
    })
}

// ── State ────────────────────────────────────────────────────────────────────────────

fn get_state(store: &Store, key: &str) -> Result<Option<String>> {
    store.with(|c| {
        Ok(c.query_row("SELECT value FROM wake_state WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    })
}

fn set_state(store: &Store, key: &str, value: Option<&str>) -> Result<()> {
    store.with(|c| {
        match value {
            Some(v) => c.execute(
                "INSERT INTO wake_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?,
            None => c.execute("DELETE FROM wake_state WHERE key = ?1", [key])?,
        };
        Ok(())
    })
}

/// The level set at run time (by the user or the model), and when it ends.
pub fn level_override(store: &Store) -> Result<Option<(String, Option<i64>)>> {
    Ok(match get_state(store, "level")? {
        Some(text) => Some(serde_json::from_str(&text)?),
        None => None,
    })
}

pub fn set_level_override(store: &Store, level: &str, until: Option<i64>) -> Result<()> {
    set_state(store, "level", Some(&serde_json::to_string(&(level, until))?))
}

pub fn clear_level_override(store: &Store) -> Result<()> {
    set_state(store, "level", None)
}

pub fn last_batch(store: &Store) -> Result<Option<i64>> {
    Ok(get_state(store, "last_batch")?.and_then(|s| s.parse().ok()))
}

pub fn set_last_batch(store: &Store, ts: i64) -> Result<()> {
    set_state(store, "last_batch", Some(&ts.to_string()))
}
