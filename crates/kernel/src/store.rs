use crate::error::Result;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The one SQLite database. Each plugin keeps its own tables, named `<namespace>_…`, and
/// brings them up to date with [`Store::migrate`]. Plugins do not read each other's tables.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Store::init(conn)
    }

    pub fn memory() -> Result<Self> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS kernel_migrations (
                 namespace TEXT PRIMARY KEY,
                 version   INTEGER NOT NULL
             )",
        )?;
        Ok(Store {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Runs the steps this database has not seen yet, in order. Step `n` (from 1) is the
    /// n-th element; steps are only ever appended.
    pub fn migrate(&self, namespace: &str, steps: &[&str]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let done: i64 = tx
            .query_row(
                "SELECT version FROM kernel_migrations WHERE namespace = ?1",
                [namespace],
                |r| r.get(0),
            )
            .unwrap_or(0);
        for step in steps.iter().skip(done as usize) {
            tx.execute_batch(step)?;
        }
        tx.execute(
            "INSERT INTO kernel_migrations (namespace, version) VALUES (?1, ?2)
             ON CONFLICT(namespace) DO UPDATE SET version = excluded.version",
            rusqlite::params![namespace, steps.len() as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Runs `f` with the connection. Queries here are small and local; a plugin with a
    /// heavy one wraps the call in `spawn_blocking`.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut conn = self.conn.lock().unwrap();
        f(&mut conn)
    }
}
