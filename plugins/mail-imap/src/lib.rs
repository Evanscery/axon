//! Mail over IMAP and SMTP.
//!
//! ```text
//! one task per account: connect → log in → hand over what is new → IDLE → …
//!                                            └→ mail.received (Item), mail.state
//! mail.search / mail.read: a separate short connection, never the one in IDLE
//! mail.draft → stored here → the user confirms → mail.send (SMTP, copy to Sent)
//! ```
//!
//! The highest UID handed over is kept per (account, folder, UIDVALIDITY), so a restart
//! never hands over a message twice.
//!
//! An account logs in with a password, or with a token from signing in in the browser
//! (`mail.sign_in`, see oauth.rs).

mod config;
mod db;
mod imap;
mod oauth;
mod parse;
mod slim;
mod smtp;

pub use config::{Account, MailConfig, Security, SignIn};
pub use slim::slim;

use axon_contracts::mail::{
    self, AccountState, Draft, DraftArgs, Get, Mail, Meta, Search, SendArgs, Sent, Summary,
};
use axon_contracts::Item;
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, Error, Manifest, Plugin, Result, Value};
use imap::{Arg, Failure, Imap, Login};
use tokio::sync::Notify;
use parse::Parsed;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;

const BACKOFF_MIN: Duration = Duration::from_secs(5);
const BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);
const AUTH_RETRY: Duration = Duration::from_secs(30 * 60);
/// Without IDLE the folder is polled this often.
const POLL: Duration = Duration::from_secs(60);
/// Fetching new mail may take longer than one command.
const FETCH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Messages fetched per command.
const BATCH: usize = 25;
/// Characters of text `mail.read` returns at most.
const READ_CHARS: usize = 50_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Default)]
pub struct MailImap {
    tasks: Mutex<Vec<JoinHandle<()>>>,
    inner: Mutex<Option<Arc<Inner>>>,
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[async_trait]
impl Plugin for MailImap {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "mail-imap".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [
                mail::ACCOUNTS,
                mail::SEARCH,
                mail::READ,
                mail::DRAFT,
                mail::DRAFTS,
                mail::SEND,
                mail::DISCARD,
                mail::SIGN_IN,
                mail::SIGN_INS,
            ]
            .map(String::from)
            .to_vec(),
            emits: vec![mail::TOPIC_RECEIVED.into(), mail::TOPIC_STATE.into()],
            egress: Egress::Service,
            config_schema: serde_json::to_value(schemars::schema_for!(MailConfig))
                .unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: MailConfig = ctx.config_as()?;
        let mut ids = std::collections::BTreeSet::new();
        for a in &cfg.accounts {
            if a.id.trim().is_empty() || a.id.contains(':') || !ids.insert(a.id.clone()) {
                return Err(Error::Config(format!(
                    "{}: every account needs its own id, without ':' (got {:?})",
                    ctx.id, a.id
                )));
            }
        }
        if !cfg.default_account.is_empty() && cfg.account(&cfg.default_account).is_none() {
            return Err(Error::Config(format!(
                "{}: default_account {:?} is not one of the accounts",
                ctx.id, cfg.default_account
            )));
        }
        db::migrate(&ctx.store)?;
        ctx.i18n.load(
            "mail",
            &[
                ("en", include_str!("../../../locales/en/mail.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/mail.ftl")),
                ("ja", include_str!("../../../locales/ja/mail.ftl")),
            ],
        )?;
        let kicks = cfg.accounts.iter().map(|a| (a.id.clone(), Arc::new(Notify::new()))).collect();
        let inner = Arc::new(Inner {
            ctx: ctx.clone(),
            cfg,
            states: Mutex::new(BTreeMap::new()),
            kicks,
            signing: Mutex::new(BTreeMap::new()),
        });

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::ACCOUNTS,
            "The user's mail accounts and whether each is connected.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.accounts())?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::SEARCH,
            "Search the user's mail. Returns the newest matches first; read one with mail.read.",
            move |args: Search, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.search(args).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::READ,
            "Read one mail: sender, recipients, subject, attachment names and its text without \
             quoted replies or signature. Does not mark it as read.",
            move |args: Get, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.read(args).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::DRAFT,
            "Write a mail, or a reply to a mail, for the user to confirm. Nothing is sent: the \
             user reviews the draft and sends it.",
            move |args: DraftArgs, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.draft(args, &cx.caller).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::DRAFTS,
            "Drafts waiting for the user's confirmation, newest first.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(db::drafts(&i.ctx.store)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::SEND,
            "Send a draft. Called when the user confirms it.",
            move |args: SendArgs, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.send(args, &cx.caller).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::DISCARD,
            "Throw a draft away.",
            move |args: SendArgs, _cx| {
                let i = i.clone();
                async move {
                    Ok(json!({ "discarded": db::delete_draft(&i.ctx.store, &args.draft)? }))
                }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            mail::SIGN_IN,
            "Start signing in to a mail account in the browser. Returns the page to open.",
            move |args: mail::SignIn, _cx| {
                let i = i.clone();
                async move { i.sign_in(args).await }
            },
        ))?;

        ctx.provide(FnCapability::new(
            mail::SIGN_INS,
            "Which providers this build signs in to in the browser by itself.",
            |_: Value, _cx| async move { Ok(serde_json::to_value(oauth::built_in())?) },
        ))?;

        let tasks = inner
            .cfg
            .accounts
            .iter()
            .map(|acc| {
                let (i, acc) = (inner.clone(), acc.clone());
                tokio::spawn(async move { i.watch(acc).await })
            })
            .collect();
        *self.tasks.lock().unwrap() = tasks;
        *self.inner.lock().unwrap() = Some(inner);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        for t in self.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        if let Some(inner) = self.inner.lock().unwrap().take() {
            for (_, t) in std::mem::take(&mut *inner.signing.lock().unwrap()) {
                t.abort();
            }
        }
        Ok(())
    }
}

struct Inner {
    ctx: Ctx,
    cfg: MailConfig,
    states: Mutex<BTreeMap<String, AccountState>>,
    /// By account id: wakes its task to try again now (after a sign-in).
    kicks: BTreeMap<String, Arc<Notify>>,
    /// By account id: a sign-in waiting for the browser.
    signing: Mutex<BTreeMap<String, JoinHandle<()>>>,
}

fn other(e: impl std::fmt::Display) -> Failure {
    Failure::Other(e.to_string())
}

async fn within<T>(limit: Duration, fut: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    tokio::time::timeout(limit, fut)
        .await
        .unwrap_or_else(|_| Err(Failure::Other("the server stopped answering".into())))
}

fn invalid(capability: &str, message: impl Into<String>) -> Error {
    Error::InvalidArgs {
        capability: capability.into(),
        message: message.into(),
    }
}

fn reply_subject(subject: &str) -> String {
    let s = subject.trim();
    let lower = s.to_lowercase().replace('：', ":");
    if ["re:", "aw:", "回复:", "答复:", "回覆:"].iter().any(|p| lower.starts_with(p)) {
        s.to_string()
    } else {
        format!("Re: {s}")
    }
}

impl Inner {
    // ── State ────────────────────────────────────────────────────────────────────────

    fn set_state(&self, acc: &Account, state: &str, error: Option<String>) {
        let st = AccountState {
            account: acc.id.clone(),
            address: acc.address.clone(),
            state: state.into(),
            error,
        };
        let changed = {
            let mut states = self.states.lock().unwrap();
            if states.get(&acc.id) == Some(&st) {
                false
            } else {
                states.insert(acc.id.clone(), st.clone());
                true
            }
        };
        if changed {
            if let Err(e) = serde_json::to_value(&st)
                .map_err(Error::from)
                .and_then(|v| self.ctx.emit(mail::TOPIC_STATE, v))
            {
                tracing::warn!(error = %e, "mail-imap: could not emit the account state");
            }
        }
    }

    fn accounts(&self) -> Vec<AccountState> {
        let states = self.states.lock().unwrap();
        self.cfg
            .accounts
            .iter()
            .map(|a| {
                states.get(&a.id).cloned().unwrap_or_else(|| AccountState {
                    account: a.id.clone(),
                    address: a.address.clone(),
                    state: "connecting".into(),
                    error: None,
                })
            })
            .collect()
    }

    fn account(&self, id: &str, capability: &str) -> Result<&Account> {
        self.cfg
            .account(id)
            .ok_or_else(|| invalid(capability, format!("there is no mail account {id:?}")))
    }

    /// What the account logs in with. `Ok(None)`: a password account with no password (a
    /// server on this machine that takes mail without one).
    async fn login(&self, acc: &Account) -> Result<Option<Login>, Failure> {
        if acc.sign_in == SignIn::Password {
            let password = self.ctx.secret(&acc.secret_field()).map_err(other)?;
            return Ok(password.map(Login::Password));
        }
        oauth::access(&self.ctx, acc).await.map(|t| Some(Login::Token(t)))
    }

    fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
        let args: Vec<(&str, axon_kernel::FluentValue)> = args.iter().map(|(k, v)| (*k, v.to_string().into())).collect();
        self.ctx.i18n.t(key, &args)
    }

    // ── Signing in in the browser ───────────────────────────────────────────────────

    async fn sign_in(self: Arc<Self>, args: mail::SignIn) -> Result<Value> {
        let acc = self.account(&args.account, mail::SIGN_IN)?.clone();
        if acc.sign_in == SignIn::Password {
            return Err(invalid(mail::SIGN_IN, format!("mail account {} signs in with a password", acc.id)));
        }
        let started = oauth::begin(&self.ctx, &acc).await.map_err(|e| {
            Error::Plugin(if e == "no client id" {
                self.t("mail-no-client-id", &[])
            } else {
                self.t("mail-sign-in-failed", &[("error", &e)])
            })
        })?;
        let page = started.page.clone();
        let me = self.clone();
        let task = tokio::spawn(async move {
            let done = tokio::time::timeout(
                axon_kernel::loopback::PATIENCE,
                started.finish(&me.ctx, &acc, |r| match r {
                    Ok(()) => (me.t("mail-signed-in", &[]), me.t("mail-signed-in-note", &[])),
                    Err(e) => (me.t("mail-sign-in-failed", &[("error", e)]), String::new()),
                }),
            )
            .await;
            match done {
                Ok(Ok(())) => {
                    tracing::info!(account = %acc.id, "mail-imap: signed in");
                    if let Some(kick) = me.kicks.get(&acc.id) {
                        kick.notify_one();
                    }
                }
                Ok(Err(e)) => me.set_state(&acc, "sign_in", Some(me.t("mail-sign-in-failed", &[("error", &e)]))),
                // Left unfinished: the account still waits for a sign-in.
                Err(_) => {}
            }
            me.signing.lock().unwrap().remove(&acc.id);
        });
        if let Some(earlier) = self.signing.lock().unwrap().insert(args.account.clone(), task) {
            earlier.abort();
        }
        Ok(serde_json::to_value(axon_contracts::auth::SignInPage { url: page })?)
    }

    // ── The watching connection ─────────────────────────────────────────────────────

    async fn watch(self: Arc<Self>, acc: Account) {
        let mut backoff = BACKOFF_MIN;
        loop {
            self.set_state(&acc, "connecting", None);
            let failure = match self.login(&acc).await {
                Ok(Some(login)) => match self.session(&acc, &login, &mut backoff).await {
                    Ok(never) => match never {},
                    Err(f) => f,
                },
                Ok(None) => Failure::Auth("no password is stored for this account".into()),
                Err(f) => f,
            };
            match failure {
                Failure::Auth(m) => {
                    tracing::warn!(account = %acc.id, error = %m, "mail-imap: login refused");
                    if acc.sign_in == SignIn::Password {
                        self.set_state(&acc, "auth_failed", Some(m));
                    } else {
                        // Signing in (again) is the way out; the reason, unless it is
                        // only that the user never did.
                        let shown = (m != oauth::NOT_SIGNED_IN).then_some(m);
                        self.set_state(&acc, "sign_in", shown);
                    }
                    let kick = self.kicks.get(&acc.id).cloned().unwrap_or_default();
                    tokio::select! {
                        _ = tokio::time::sleep(AUTH_RETRY) => {}
                        _ = kick.notified() => {}
                    }
                }
                Failure::Other(m) => {
                    tracing::info!(account = %acc.id, error = %m, retry_in = ?backoff, "mail-imap: offline");
                    self.set_state(&acc, "offline", Some(m));
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    /// Runs one connection until it fails.
    async fn session(
        &self,
        acc: &Account,
        login: &Login,
        backoff: &mut Duration,
    ) -> Result<std::convert::Infallible, Failure> {
        let store = &self.ctx.store;
        let mut s = imap::connect(acc, login).await?;

        if self.cfg.learn_sent > 0 && !db::learned(store, &acc.id).map_err(other)? {
            match within(FETCH_TIMEOUT, self.learn(&mut s)).await {
                Ok(()) => db::set_learned(store, &acc.id).map_err(other)?,
                Err(e) => {
                    tracing::warn!(account = %acc.id, error = %e, "mail-imap: could not read the Sent folder");
                    return Err(e);
                }
            }
        }

        let mb = within(imap::COMMAND_TIMEOUT, imap::select(&mut s, &acc.folder)).await?;
        let validity = mb.uid_validity.unwrap_or(0);
        let mut last = match db::last_uid(store, &acc.id, &acc.folder, validity).map_err(other)? {
            Some(uid) => uid,
            None => {
                // A new account starts from its newest messages; a mailbox whose UIDs
                // were reset (new UIDVALIDITY) starts from now.
                let backfill = if db::account_seen(store, &acc.id).map_err(other)? {
                    0
                } else {
                    self.cfg.backfill as usize
                };
                let start = within(imap::COMMAND_TIMEOUT, starting_point(&mut s, mb.uid_next, backfill)).await?;
                db::set_last_uid(store, &acc.id, &acc.folder, validity, start).map_err(other)?;
                start
            }
        };
        let idle = within(imap::COMMAND_TIMEOUT, async { Ok(s.capabilities().await?) })
            .await?
            .has_str("IDLE");
        self.set_state(acc, "online", None);
        *backoff = BACKOFF_MIN;

        let idle_for = Duration::from_secs(u64::from(self.cfg.idle_minutes.clamp(1, 29)) * 60);
        loop {
            last = within(FETCH_TIMEOUT, self.fetch_new(&mut s, acc, validity, last)).await?;
            while s.unsolicited_responses.try_recv().is_ok() {}
            if idle {
                let mut handle = s.idle();
                within(imap::COMMAND_TIMEOUT, async { Ok(handle.init().await?) }).await?;
                let (wait, stop) = handle.wait_with_timeout(idle_for);
                let res = wait.await;
                drop(stop);
                res?;
                s = within(imap::COMMAND_TIMEOUT, async { Ok(handle.done().await?) }).await?;
            } else {
                tokio::time::sleep(POLL).await;
                within(imap::COMMAND_TIMEOUT, async { Ok(s.noop().await?) }).await?;
            }
        }
    }

    /// Hands over every message above `last`, oldest first. Returns the new highest UID.
    async fn fetch_new(&self, s: &mut Imap, acc: &Account, validity: u32, mut last: u32) -> Result<u32, Failure> {
        let uids: Vec<u32> = imap::uid_search(s, &[Arg::Atom("UID".into()), Arg::Atom(format!("{}:*", last + 1))])
            .await?
            .into_iter()
            .filter(|u| *u > last)
            .collect();
        for chunk in uids.chunks(BATCH) {
            let set = chunk.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            for f in imap::uid_fetch(s, &set, "(UID FLAGS INTERNALDATE BODY.PEEK[])").await? {
                let Some(uid) = f.uid.filter(|u| *u > last) else { continue };
                match f.body().and_then(parse::parse) {
                    Some(p) => {
                        let item = self.item(acc, validity, uid, &p, imap::internal_ms(&f));
                        self.ctx
                            .emit(mail::TOPIC_RECEIVED, serde_json::to_value(&item).map_err(other)?)
                            .map_err(other)?;
                    }
                    None => tracing::warn!(account = %acc.id, uid, "mail-imap: unreadable message skipped"),
                }
                db::set_last_uid(&self.ctx.store, &acc.id, &acc.folder, validity, uid).map_err(other)?;
                last = uid;
            }
        }
        Ok(last)
    }

    fn item(&self, acc: &Account, validity: u32, uid: u32, p: &Parsed, internal: Option<i64>) -> Item {
        let store = &self.ctx.store;
        let hints = parse::hints(
            p,
            |a| db::is_known(store, a).unwrap_or(false),
            |id| db::is_sent_id(store, id).unwrap_or(false),
        );
        let meta = Meta {
            folder: acc.folder.clone(),
            message_id: p.message_id.clone(),
            to: p.to.clone(),
            cc: p.cc.clone(),
            attachments: p.attachments.clone(),
        };
        let from = p.from();
        Item {
            kind: "mail".into(),
            id: imap::mail_id(&acc.folder, validity, uid),
            source: acc.id.clone(),
            ts: p.date.or(internal).unwrap_or_else(now_ms),
            from: Some(from).filter(|f| !f.is_empty()),
            title: p.subject.clone(),
            text: slim(&p.body, self.cfg.body_chars),
            hints,
            meta: serde_json::to_value(meta).unwrap_or(Value::Null),
        }
    }

    /// Reads the newest sent messages once: whom the user writes to, and what they sent.
    async fn learn(&self, s: &mut Imap) -> Result<(), Failure> {
        let Some(folder) = imap::sent_folder(s).await? else {
            return Ok(());
        };
        imap::examine(s, &folder).await?;
        let uids = imap::uid_search(s, &[Arg::Atom("ALL".into())]).await?;
        let newest = &uids[uids.len().saturating_sub(self.cfg.learn_sent as usize)..];
        let (mut addresses, mut ids) = (Vec::new(), Vec::new());
        for chunk in newest.chunks(100) {
            let set = chunk.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            for f in imap::uid_fetch(s, &set, "(UID BODY.PEEK[HEADER])").await? {
                if let Some(p) = f.header().and_then(parse::parse) {
                    addresses.extend(p.to.iter().chain(&p.cc).map(|a| parse::bare(a)));
                    ids.push(p.message_id);
                }
            }
        }
        db::add_known(&self.ctx.store, &addresses).map_err(other)?;
        db::add_sent_ids(&self.ctx.store, &ids).map_err(other)?;
        Ok(())
    }

    // ── On-demand connections ───────────────────────────────────────────────────────

    async fn open(&self, acc: &Account) -> Result<Imap> {
        let login = self
            .login(acc)
            .await?
            .ok_or_else(|| Error::Refused(format!("no password is stored for mail account {}", acc.id)))?;
        Ok(imap::connect(acc, &login).await?)
    }

    async fn search(&self, args: Search) -> Result<Vec<Summary>> {
        let limit = args.limit.unwrap_or(10).clamp(1, 100) as usize;
        let accounts: Vec<&Account> = match &args.account {
            Some(id) => vec![self.account(id, mail::SEARCH)?],
            None => self.cfg.accounts.iter().collect(),
        };
        let mut found = Vec::new();
        let mut failed = None;
        for acc in accounts {
            match self.search_account(acc, &args, limit).await {
                Ok(v) => found.extend(v),
                Err(e) if args.account.is_none() => {
                    tracing::warn!(account = %acc.id, error = %e, "mail-imap: search failed");
                    failed.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        if found.is_empty() {
            if let Some(e) = failed {
                return Err(e);
            }
        }
        found.sort_by(|a: &Summary, b: &Summary| b.ts.cmp(&a.ts));
        found.truncate(limit);
        Ok(found)
    }

    async fn search_account(&self, acc: &Account, args: &Search, limit: usize) -> Result<Vec<Summary>> {
        let mut s = self.open(acc).await?;
        let out = within(imap::COMMAND_TIMEOUT, async {
            let mb = imap::examine(&mut s, &acc.folder).await?;
            let validity = mb.uid_validity.unwrap_or(0);
            let words: Vec<&str> = args.text.split_whitespace().collect();
            let from = args.from.as_deref().map(str::trim).filter(|f| !f.is_empty());
            let mut q = Vec::new();
            if words.iter().any(|w| !w.is_ascii()) || from.is_some_and(|f| !f.is_ascii()) {
                q.push(Arg::Atom("CHARSET".into()));
                q.push(Arg::Atom("UTF-8".into()));
            }
            for w in words {
                q.push(Arg::Atom("TEXT".into()));
                q.push(Arg::Str(w.into()));
            }
            if let Some(f) = from {
                q.push(Arg::Atom("FROM".into()));
                q.push(Arg::Str(f.into()));
            }
            if let Some(days) = args.days {
                q.push(Arg::Atom("SINCE".into()));
                q.push(Arg::Atom(imap::imap_date(now_ms() - i64::from(days) * DAY_MS)));
            }
            if args.unread_only {
                q.push(Arg::Atom("UNSEEN".into()));
            }
            if !q.iter().any(|a| matches!(a, Arg::Atom(k) if k != "CHARSET" && k != "UTF-8")) {
                q.push(Arg::Atom("ALL".into()));
            }
            let uids = imap::uid_search(&mut s, &q).await?;
            let newest: Vec<String> = uids.iter().rev().take(limit).map(u32::to_string).collect();
            if newest.is_empty() {
                return Ok(Vec::new());
            }
            let fetches = imap::uid_fetch(&mut s, &newest.join(","), "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER])").await?;
            Ok(fetches
                .iter()
                .filter_map(|f| {
                    let uid = f.uid?;
                    let p = f.header().and_then(parse::parse).unwrap_or_default();
                    Some(Summary {
                        account: acc.id.clone(),
                        id: imap::mail_id(&acc.folder, validity, uid),
                        ts: p.date.or(imap::internal_ms(f)).unwrap_or(0),
                        from: p.from(),
                        subject: p.subject.clone(),
                        unread: imap::unread(f),
                    })
                })
                .collect::<Vec<_>>())
        })
        .await;
        let _ = tokio::time::timeout(Duration::from_secs(5), s.logout()).await;
        Ok(out?)
    }

    /// The message with this id, parsed; `header_only` fetches just its header.
    async fn fetch_parsed(&self, acc: &Account, id: &str, header_only: bool, capability: &str) -> Result<(Parsed, Option<i64>)> {
        let (folder, validity, uid) =
            imap::parse_id(id).ok_or_else(|| invalid(capability, format!("{id:?} is not a mail id")))?;
        let mut s = self.open(acc).await?;
        let out = within(imap::COMMAND_TIMEOUT, async {
            let mb = imap::examine(&mut s, &folder).await?;
            if mb.uid_validity.unwrap_or(0) != validity {
                return Ok(None);
            }
            let query = if header_only {
                "(UID INTERNALDATE BODY.PEEK[HEADER])"
            } else {
                "(UID INTERNALDATE BODY.PEEK[])"
            };
            let fetches = imap::uid_fetch(&mut s, &uid.to_string(), query).await?;
            Ok(fetches.iter().find(|f| f.uid == Some(uid)).and_then(|f| {
                let raw = if header_only { f.header() } else { f.body() };
                Some((raw.and_then(parse::parse)?, imap::internal_ms(f)))
            }))
        })
        .await;
        let _ = tokio::time::timeout(Duration::from_secs(5), s.logout()).await;
        out?.ok_or_else(|| invalid(capability, format!("mail {id} is not in account {}", acc.id)))
    }

    async fn read(&self, args: Get) -> Result<Mail> {
        let acc = self.account(&args.account, mail::READ)?;
        let (p, internal) = self.fetch_parsed(acc, &args.id, false, mail::READ).await?;
        Ok(Mail {
            account: acc.id.clone(),
            id: args.id,
            ts: p.date.or(internal).unwrap_or(0),
            from: p.from(),
            to: p.to.clone(),
            cc: p.cc.clone(),
            subject: p.subject.clone(),
            text: slim(&p.body, READ_CHARS),
            attachments: p.attachments,
        })
    }

    // ── Drafts and sending ──────────────────────────────────────────────────────────

    async fn draft(&self, args: DraftArgs, caller: &str) -> Result<Draft> {
        if let Some(id) = args.draft.clone() {
            return self.rewrite(&id, args, caller);
        }
        let (acc, original) = match (&args.reply_to, &args.account) {
            (Some(reply), Some(id)) => {
                let acc = self.account(id, mail::DRAFT)?;
                (acc, Some(self.fetch_parsed(acc, reply, true, mail::DRAFT).await?.0))
            }
            (Some(reply), None) => {
                // The account holding the mail: the default one first.
                let first = self.cfg.default_account().map(|a| a.id.as_str());
                let mut order: Vec<&Account> = self.cfg.default_account().into_iter().collect();
                order.extend(self.cfg.accounts.iter().filter(|a| Some(a.id.as_str()) != first));
                let mut found = None;
                for acc in order {
                    if let Ok((p, _)) = self.fetch_parsed(acc, reply, true, mail::DRAFT).await {
                        found = Some((acc, Some(p)));
                        break;
                    }
                }
                found.ok_or_else(|| invalid(mail::DRAFT, format!("no account holds mail {reply}")))?
            }
            (None, Some(id)) => (self.account(id, mail::DRAFT)?, None),
            (None, None) => (
                self.cfg
                    .default_account()
                    .ok_or_else(|| Error::Refused("no mail account is configured".into()))?,
                None,
            ),
        };

        let to = if !args.to.is_empty() {
            args.to.clone()
        } else if let Some(o) = &original {
            if o.reply_to.is_empty() {
                vec![o.from()]
            } else {
                o.reply_to.clone()
            }
        } else {
            Vec::new()
        };
        if to.iter().all(|t| t.trim().is_empty()) {
            return Err(invalid(mail::DRAFT, "give at least one recipient in `to`"));
        }
        for a in to.iter().chain(&args.cc) {
            smtp::mailbox(a, mail::DRAFT)?;
        }
        let subject = match &original {
            Some(o) if args.subject.trim().is_empty() => reply_subject(&o.subject),
            _ => args.subject.trim().to_string(),
        };
        let (in_reply_to, refs) = match &original {
            Some(o) if !o.message_id.is_empty() => {
                let mut refs = o.references.clone();
                if !refs.contains(&o.message_id) {
                    refs.push(o.message_id.clone());
                }
                (o.message_id.clone(), refs.join(" "))
            }
            _ => (String::new(), String::new()),
        };
        let draft = Draft {
            id: format!("d{}", new_id().to_lowercase()),
            account: acc.id.clone(),
            ts: now_ms(),
            to,
            cc: args.cc,
            subject,
            body: args.body,
            reply_to: args.reply_to,
            by: caller.to_string(),
        };
        db::save_draft(
            &self.ctx.store,
            &db::Stored {
                draft: draft.clone(),
                in_reply_to,
                refs,
            },
        )?;
        Ok(draft)
    }

    /// The user's (or the model's) changes to a waiting draft.
    fn rewrite(&self, id: &str, args: DraftArgs, caller: &str) -> Result<Draft> {
        let mut stored = db::draft(&self.ctx.store, id)?
            .ok_or_else(|| invalid(mail::DRAFT, format!("there is no draft {id:?}")))?;
        let d = &mut stored.draft;
        if !args.to.is_empty() {
            d.to = args.to;
        }
        if d.to.iter().all(|t| t.trim().is_empty()) {
            return Err(invalid(mail::DRAFT, "give at least one recipient in `to`"));
        }
        if !args.cc.is_empty() {
            d.cc = args.cc;
        }
        for a in d.to.iter().chain(&d.cc) {
            smtp::mailbox(a, mail::DRAFT)?;
        }
        if !args.subject.trim().is_empty() {
            d.subject = args.subject.trim().to_string();
        }
        d.body = args.body;
        d.ts = now_ms();
        d.by = caller.to_string();
        db::save_draft(&self.ctx.store, &stored)?;
        Ok(stored.draft)
    }

    async fn send(&self, args: SendArgs, caller: &str) -> Result<Sent> {
        if caller.starts_with("agent:") && !self.cfg.model_may_send {
            return Err(Error::Refused(
                "mail is sent only when the user confirms the draft; it is waiting in mail.drafts".into(),
            ));
        }
        let stored = db::draft(&self.ctx.store, &args.draft)?
            .ok_or_else(|| invalid(mail::SEND, format!("there is no draft {:?}", args.draft)))?;
        let d = &stored.draft;
        let acc = self.account(&d.account, mail::SEND)?;
        let login = self.login(acc).await?;
        let message_id = format!("{}@{}", new_id().to_lowercase(), acc.domain());
        let message = smtp::build(
            acc,
            &smtp::Outgoing {
                to: &d.to,
                cc: &d.cc,
                subject: &d.subject,
                body: &d.body,
                message_id: &message_id,
                in_reply_to: &stored.in_reply_to,
                refs: &stored.refs,
            },
            mail::SEND,
        )?;
        let raw = message.formatted();
        smtp::send(acc, login.as_ref(), message).await?;

        db::delete_draft(&self.ctx.store, &d.id)?;
        let recipients: Vec<String> = d.to.iter().chain(&d.cc).map(|a| parse::bare(a)).collect();
        db::add_known(&self.ctx.store, &recipients)?;
        db::add_sent_ids(&self.ctx.store, std::slice::from_ref(&message_id))?;
        if self.cfg.save_sent {
            if let Err(e) = self.save_sent(acc, &raw).await {
                tracing::warn!(account = %acc.id, error = %e, "mail-imap: sent, but not saved to the Sent folder");
            }
        }
        Ok(Sent { message_id })
    }

    async fn save_sent(&self, acc: &Account, raw: &[u8]) -> Result<()> {
        let mut s = self.open(acc).await?;
        let out = within(imap::COMMAND_TIMEOUT, async {
            if let Some(folder) = imap::sent_folder(&mut s).await? {
                imap::append(&mut s, &folder, raw).await?;
            }
            Ok(())
        })
        .await;
        let _ = tokio::time::timeout(Duration::from_secs(5), s.logout()).await;
        Ok(out?)
    }
}

/// The UID below the first message to hand over: everything when `backfill` is the
/// whole folder, else the newest `backfill`.
async fn starting_point(s: &mut Imap, uid_next: Option<u32>, backfill: usize) -> Result<u32, Failure> {
    if backfill == 0 {
        if let Some(next) = uid_next {
            return Ok(next.saturating_sub(1));
        }
    }
    let uids = imap::uid_search(s, &[Arg::Atom("ALL".into())]).await?;
    Ok(match uids.len().checked_sub(backfill + 1) {
        Some(i) => uids[i],
        None if backfill == 0 => uids.last().copied().unwrap_or(0),
        None => 0,
    })
}
