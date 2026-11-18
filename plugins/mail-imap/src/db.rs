use axon_contracts::mail::Draft;
use axon_kernel::{Result, Store};
use rusqlite::{params, OptionalExtension};

pub fn migrate(store: &Store) -> Result<()> {
    store.migrate(
        "mail-imap",
        &["
        CREATE TABLE mail_imap_seen (
            account     TEXT NOT NULL,
            folder      TEXT NOT NULL,
            uidvalidity INTEGER NOT NULL,
            last_uid    INTEGER NOT NULL,
            PRIMARY KEY (account, folder, uidvalidity)
        );
        CREATE TABLE mail_imap_known (
            address TEXT PRIMARY KEY
        );
        CREATE TABLE mail_imap_sent_ids (
            message_id TEXT PRIMARY KEY
        );
        CREATE TABLE mail_imap_drafts (
            id          TEXT PRIMARY KEY,
            ts          INTEGER NOT NULL,
            draft       TEXT NOT NULL,
            in_reply_to TEXT NOT NULL DEFAULT '',
            refs        TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE mail_imap_learned (
            account TEXT PRIMARY KEY
        );
        "],
    )
}

/// Highest UID handed over for this mailbox incarnation.
pub fn last_uid(store: &Store, account: &str, folder: &str, validity: u32) -> Result<Option<u32>> {
    store.with(|c| {
        Ok(c.query_row(
            "SELECT last_uid FROM mail_imap_seen WHERE account = ?1 AND folder = ?2 AND uidvalidity = ?3",
            params![account, folder, validity],
            |r| r.get(0),
        )
        .optional()?)
    })
}

/// Whether this account was ever connected.
pub fn account_seen(store: &Store, account: &str) -> Result<bool> {
    store.with(|c| {
        Ok(c.query_row(
            "SELECT 1 FROM mail_imap_seen WHERE account = ?1 LIMIT 1",
            [account],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
    })
}

pub fn set_last_uid(store: &Store, account: &str, folder: &str, validity: u32, uid: u32) -> Result<()> {
    store.with(|c| {
        c.execute(
            "INSERT INTO mail_imap_seen (account, folder, uidvalidity, last_uid) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(account, folder, uidvalidity) DO UPDATE SET last_uid = max(last_uid, excluded.last_uid)",
            params![account, folder, validity, uid],
        )?;
        Ok(())
    })
}

pub fn add_known(store: &Store, addresses: &[String]) -> Result<()> {
    store.with(|c| {
        let tx = c.transaction()?;
        for a in addresses {
            let a = a.trim().to_lowercase();
            if !a.is_empty() {
                tx.execute("INSERT OR IGNORE INTO mail_imap_known (address) VALUES (?1)", [a])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

pub fn is_known(store: &Store, address: &str) -> Result<bool> {
    store.with(|c| {
        Ok(c.query_row(
            "SELECT 1 FROM mail_imap_known WHERE address = ?1",
            [address.to_lowercase()],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
    })
}

pub fn add_sent_ids(store: &Store, ids: &[String]) -> Result<()> {
    store.with(|c| {
        let tx = c.transaction()?;
        for id in ids {
            if !id.is_empty() {
                tx.execute("INSERT OR IGNORE INTO mail_imap_sent_ids (message_id) VALUES (?1)", [id])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

pub fn is_sent_id(store: &Store, id: &str) -> Result<bool> {
    store.with(|c| {
        Ok(c.query_row("SELECT 1 FROM mail_imap_sent_ids WHERE message_id = ?1", [id], |_| Ok(()))
            .optional()?
            .is_some())
    })
}

pub fn learned(store: &Store, account: &str) -> Result<bool> {
    store.with(|c| {
        Ok(c.query_row("SELECT 1 FROM mail_imap_learned WHERE account = ?1", [account], |_| Ok(()))
            .optional()?
            .is_some())
    })
}

pub fn set_learned(store: &Store, account: &str) -> Result<()> {
    store.with(|c| {
        c.execute("INSERT OR IGNORE INTO mail_imap_learned (account) VALUES (?1)", [account])?;
        Ok(())
    })
}

/// A stored draft and the threading headers it will be sent with.
#[derive(Debug, Clone)]
pub struct Stored {
    pub draft: Draft,
    /// Message-ID replied to, without brackets; empty for a new mail.
    pub in_reply_to: String,
    /// Space-separated Message-IDs, without brackets.
    pub refs: String,
}

pub fn save_draft(store: &Store, d: &Stored) -> Result<()> {
    let text = serde_json::to_string(&d.draft)?;
    store.with(|c| {
        c.execute(
            "INSERT OR REPLACE INTO mail_imap_drafts (id, ts, draft, in_reply_to, refs) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![d.draft.id, d.draft.ts, text, d.in_reply_to, d.refs],
        )?;
        Ok(())
    })
}

pub fn draft(store: &Store, id: &str) -> Result<Option<Stored>> {
    let row: Option<(String, String, String)> = store.with(|c| {
        Ok(c.query_row(
            "SELECT draft, in_reply_to, refs FROM mail_imap_drafts WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
    })?;
    Ok(match row {
        Some((text, in_reply_to, refs)) => Some(Stored {
            draft: serde_json::from_str(&text)?,
            in_reply_to,
            refs,
        }),
        None => None,
    })
}

/// Newest first.
pub fn drafts(store: &Store) -> Result<Vec<Draft>> {
    let texts: Vec<String> = store.with(|c| {
        let mut stmt = c.prepare("SELECT draft FROM mail_imap_drafts ORDER BY ts DESC, rowid DESC")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    })?;
    texts.iter().map(|t| Ok(serde_json::from_str(t)?)).collect()
}

pub fn delete_draft(store: &Store, id: &str) -> Result<bool> {
    store.with(|c| Ok(c.execute("DELETE FROM mail_imap_drafts WHERE id = ?1", [id])? > 0))
}
