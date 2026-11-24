use axon_contracts::models::{Failing, SpendLine, Spent, SpendQuery, SpendReport, Trouble};
use axon_contracts::Usage;
use axon_kernel::{Result, Store};
use rusqlite::params;

pub fn migrate(store: &Store) -> Result<()> {
    store.migrate(
        "models",
        &["
        CREATE TABLE models_ledger (
            id       INTEGER PRIMARY KEY AUTOINCREMENT,
            ts       INTEGER NOT NULL,
            role     TEXT NOT NULL,
            purpose  TEXT NOT NULL,
            provider TEXT NOT NULL,
            model    TEXT NOT NULL,
            input    INTEGER NOT NULL,
            output   INTEGER NOT NULL,
            cached   INTEGER NOT NULL,
            usd      REAL,
            ms       INTEGER NOT NULL
        );
        CREATE INDEX models_ledger_ts ON models_ledger (ts);
        ", "
        CREATE TABLE models_failing (
            provider TEXT PRIMARY KEY,
            model    TEXT NOT NULL,
            trouble  TEXT NOT NULL,
            detail   TEXT NOT NULL,
            ts       INTEGER NOT NULL
        );
        "],
    )
}

pub fn record(store: &Store, ts: i64, s: &Spent) -> Result<()> {
    store.with(|c| {
        c.execute(
            "INSERT INTO models_ledger (ts, role, purpose, provider, model, input, output, cached, usd, ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                ts,
                s.role,
                s.purpose,
                s.provider,
                s.model,
                s.usage.input as i64,
                s.usage.output as i64,
                s.usage.cached as i64,
                s.usd,
                s.ms as i64
            ],
        )?;
        Ok(())
    })
}

pub fn spend(store: &Store, q: &SpendQuery, since: i64) -> Result<SpendReport> {
    store.with(|c| {
        let mut report = c.query_row(
            "SELECT count(*), coalesce(sum(input), 0), coalesce(sum(output), 0),
                    coalesce(sum(cached), 0), coalesce(sum(usd), 0.0)
             FROM models_ledger WHERE ts >= ?1 AND (?2 IS NULL OR purpose = ?2)",
            params![since, q.purpose],
            |r| {
                Ok(SpendReport {
                    calls: r.get::<_, i64>(0)? as u64,
                    usage: Usage {
                        input: r.get::<_, i64>(1)? as u64,
                        output: r.get::<_, i64>(2)? as u64,
                        cached: r.get::<_, i64>(3)? as u64,
                    },
                    usd: r.get(4)?,
                    by: Vec::new(),
                })
            },
        )?;
        {
            let mut stmt = c.prepare(
                "SELECT provider, model, count(*), coalesce(sum(input), 0), coalesce(sum(output), 0),
                        coalesce(sum(cached), 0), coalesce(sum(usd), 0.0), count(usd)
                 FROM models_ledger WHERE ts >= ?1 AND (?2 IS NULL OR purpose = ?2)
                 GROUP BY provider, model ORDER BY sum(input) + sum(output) DESC",
            )?;
            let rows = stmt.query_map(params![since, q.purpose], |r| {
                Ok(SpendLine {
                    provider: r.get(0)?,
                    model: r.get(1)?,
                    calls: r.get::<_, i64>(2)? as u64,
                    usage: Usage {
                        input: r.get::<_, i64>(3)? as u64,
                        output: r.get::<_, i64>(4)? as u64,
                        cached: r.get::<_, i64>(5)? as u64,
                    },
                    usd: r.get(6)?,
                    priced: r.get::<_, i64>(7)? > 0,
                })
            })?;
            report.by = rows.collect::<rusqlite::Result<_>>()?;
        }
        Ok(report)
    })
}

/// Keeps a provider's last failure.
pub fn failed(store: &Store, f: &Failing) -> Result<()> {
    let trouble = serde_json::to_value(f.trouble)?.as_str().unwrap_or("other").to_string();
    store.with(|c| {
        c.execute(
            "INSERT OR REPLACE INTO models_failing (provider, model, trouble, detail, ts) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![f.provider, f.model, trouble, f.detail, f.ts],
        )?;
        Ok(())
    })
}

/// Clears a provider that works again; whether it was failing.
pub fn recovered(store: &Store, provider: &str) -> Result<bool> {
    store.with(|c| Ok(c.execute("DELETE FROM models_failing WHERE provider = ?1", [provider])? > 0))
}

/// Newest first.
pub fn failing(store: &Store) -> Result<Vec<Failing>> {
    store.with(|c| {
        let mut stmt = c.prepare("SELECT provider, model, trouble, detail, ts FROM models_failing ORDER BY ts DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (provider, model, trouble, detail, ts) = row?;
            let trouble: Trouble = serde_json::from_value(serde_json::Value::String(trouble)).unwrap_or_default();
            out.push(Failing { provider, model, trouble, detail, ts });
        }
        Ok(out)
    })
}
