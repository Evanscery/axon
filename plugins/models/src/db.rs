use axon_contracts::models::{Spent, SpendQuery, SpendReport};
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
        Ok(c.query_row(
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
                })
            },
        )?)
    })
}
