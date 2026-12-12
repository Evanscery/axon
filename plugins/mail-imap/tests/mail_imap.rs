//! The connector against a scripted IMAP server and an SMTP sink on 127.0.0.1.
//! No real mail server is involved.

mod support;

use axon_contracts::mail::{self, AccountState, Draft, Mail, Meta, Sent, Summary};
use axon_contracts::Item;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Error, Kernel, Layer, MemorySecrets, SecretStore, Store, Subscription, Value};
use axon_mail_imap::MailImap;
use mail_parser::MessageParser;
use std::sync::Arc;
use std::time::Duration;
use support::{base64, unbase64, ImapServer, SmtpSink};

const PASSWORD: &str = "s3cret";
const WAIT: Duration = Duration::from_secs(10);

struct Setup {
    imap: ImapServer,
    smtp: SmtpSink,
    store: Store,
    secrets: Arc<MemorySecrets>,
    /// More lines of the account's settings.
    account: String,
}

impl Setup {
    async fn new() -> Self {
        let secrets = Arc::new(MemorySecrets::default());
        secrets.set("mail/accounts.home.password", PASSWORD).unwrap();
        Setup {
            imap: ImapServer::start(PASSWORD).await,
            smtp: SmtpSink::start().await,
            store: Store::memory().unwrap(),
            secrets,
            account: String::new(),
        }
    }

    fn layers(&self, extra: &str) -> Vec<Layer> {
        let text = format!(
            r#"
[[entry]]
id = "mail"
name = "mail-imap"
[entry.config]
{extra}
[[entry.config.accounts]]
id = "home"
address = "me@example.test"
name = "Me Myself"
imap_host = "127.0.0.1"
imap_port = {}
imap_security = "none"
smtp_host = "127.0.0.1"
smtp_port = {}
smtp_security = "none"
{}
"#,
            self.imap.port, self.smtp.port, self.account
        );
        vec![Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]
    }

    /// A kernel running the plugin, with subscriptions to what it emits.
    async fn kernel(&self, extra: &str) -> (Kernel, Subscription, Subscription) {
        let k = Kernel::builder()
            .store(self.store.clone())
            .secrets(self.secrets.clone())
            .plugin(MailImap::default)
            .build()
            .unwrap();
        let received = k.subscribe(mail::TOPIC_RECEIVED);
        let states = k.subscribe(mail::TOPIC_STATE);
        let reports = k.start(&self.layers(extra)).await.unwrap();
        for r in &reports {
            assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
        }
        (k, received, states)
    }
}

async fn next_item(sub: &mut Subscription) -> Item {
    let ev = tokio::time::timeout(WAIT, sub.recv()).await.expect("no mail.received in time").unwrap();
    serde_json::from_value(ev.payload.clone()).unwrap()
}

async fn wait_state(sub: &mut Subscription, state: &str) -> AccountState {
    tokio::time::timeout(WAIT, async {
        loop {
            let ev = sub.recv().await.unwrap();
            let st: AccountState = serde_json::from_value(ev.payload.clone()).unwrap();
            if st.state == state {
                return st;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the account never became {state}"))
}

/// Nothing arrives for a while.
async fn quiet(sub: &mut Subscription) {
    if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(400), sub.recv()).await {
        panic!("unexpected {}: {}", ev.topic, ev.payload);
    }
}

async fn call<T: serde::de::DeserializeOwned>(k: &Kernel, cap: &str, args: Value, caller: &str) -> T {
    serde_json::from_value(k.invoke(cap, args, caller).await.unwrap()).unwrap()
}

/// A plain-text message.
fn msg(id: &str, from: &str, to: &str, subject: &str, date: &str, extra: &str, body: &str) -> String {
    format!(
        "From: {from}\nTo: {to}\nSubject: {subject}\nDate: {date}\nMessage-ID: <{id}>\n{extra}MIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\nContent-Transfer-Encoding: 8bit\n\n{body}\n"
    )
}

const JAN1: &str = "Mon, 1 Jan 2024 10:00:00 +0000";
const JAN2: &str = "Tue, 2 Jan 2024 10:00:00 +0000";
const JAN3: &str = "Wed, 3 Jan 2024 10:00:00 +0000";
const ME: &str = "Me Myself <me@example.test>";

#[tokio::test]
async fn mail_arriving_during_idle_is_emitted_once_with_its_fields_and_hints() {
    let s = Setup::new().await;
    // The user wrote to the boss before: learned once from the Sent folder.
    s.imap.deliver("Sent", &msg("sent1@example.test", ME, "The Boss <boss@corp.test>", "Lease", JAN1, "", "Can you sign?"));
    s.imap.deliver("INBOX", &msg("old@x.test", "ann@x.test", ME, "Old news", JAN1, "", "old"));
    let (k, mut received, mut states) = s.kernel("").await;
    assert_eq!(wait_state(&mut states, "online").await.address, "me@example.test");
    // backfill = 0: the mail already there is not handed over.
    quiet(&mut received).await;

    let reply = [
        "From: The Boss <boss@corp.test>",
        "To: Me Myself <me@example.test>",
        "Cc: hr@corp.test",
        "Subject: Re: Lease",
        "Date: Tue, 2 Jan 2024 10:00:00 +0000",
        "Message-ID: <boss1@corp.test>",
        "In-Reply-To: <sent1@example.test>",
        "MIME-Version: 1.0",
        "Content-Type: multipart/mixed; boundary=\"b1\"",
        "",
        "--b1",
        "Content-Type: text/plain; charset=utf-8",
        "",
        "Signed it, see attached.",
        "",
        "",
        "",
        "Talk soon.",
        "-- ",
        "The Boss | Corp",
        "",
        "On Mon, 1 Jan 2024, Me Myself <me@example.test> wrote:",
        "> Can you sign?",
        "--b1",
        "Content-Type: application/pdf; name=\"lease.pdf\"",
        "Content-Disposition: attachment; filename=\"lease.pdf\"",
        "Content-Transfer-Encoding: base64",
        "",
        "JVBERi0xLjQK",
        "--b1--",
        "",
    ]
    .join("\n");
    let uid = s.imap.deliver("INBOX", &reply);
    let item = next_item(&mut received).await;
    assert_eq!(item.kind, "mail");
    assert_eq!(item.source, "home");
    assert_eq!(item.id, format!("7:{uid}:INBOX"));
    assert_eq!(item.ts, 1_704_189_600_000);
    assert_eq!(item.from.as_deref(), Some("The Boss <boss@corp.test>"));
    assert_eq!(item.title, "Re: Lease");
    assert_eq!(item.text, "Signed it, see attached.\n\nTalk soon.");
    assert!(item.hints.known_sender && item.hints.in_thread, "{:?}", item.hints);
    assert!(!item.hints.bulk && !item.hints.automated, "{:?}", item.hints);
    let meta: Meta = serde_json::from_value(item.meta.clone()).unwrap();
    assert_eq!(
        meta,
        Meta {
            folder: "INBOX".into(),
            message_id: "boss1@corp.test".into(),
            to: vec![ME.into()],
            cc: vec!["hr@corp.test".into()],
            attachments: vec!["lease.pdf".into()],
        }
    );

    s.imap.deliver(
        "INBOX",
        &msg("n1@shop.test", "Shop <no-reply@shop.test>", ME, "Deals", JAN3, "List-Unsubscribe: <mailto:u@shop.test>\n", "50% off"),
    );
    let news = next_item(&mut received).await;
    assert_eq!(news.title, "Deals");
    assert!(news.hints.bulk && news.hints.automated && !news.hints.known_sender && !news.hints.in_thread);

    // Each message exactly once, and handing it over did not mark it as read.
    quiet(&mut received).await;
    assert!(s.imap.folder("INBOX").msgs.iter().all(|m| m.flags.is_empty()));
    // The fetches peeked.
    assert!(s.imap.commands().iter().filter(|c| c.contains("FETCH")).all(|c| c.contains("PEEK")));
    k.stop().await;
}

#[tokio::test]
async fn backfill_hands_over_the_newest_and_a_restart_nothing_twice() {
    let s = Setup::new().await;
    for (i, subject) in ["one", "two", "three"].iter().enumerate() {
        s.imap.deliver("INBOX", &msg(&format!("m{i}@x.test"), "ann@x.test", ME, subject, JAN1, "", subject));
    }
    let (k, mut received, mut states) = s.kernel("backfill = 2").await;
    assert_eq!(next_item(&mut received).await.title, "two");
    assert_eq!(next_item(&mut received).await.title, "three");
    wait_state(&mut states, "online").await;
    quiet(&mut received).await;
    k.stop().await;

    // Arrives while the assistant is not running.
    s.imap.deliver("INBOX", &msg("m4@x.test", "ann@x.test", ME, "four", JAN2, "", "four"));
    let (k, mut received, mut states) = s.kernel("backfill = 2").await;
    assert_eq!(next_item(&mut received).await.title, "four");
    wait_state(&mut states, "online").await;
    quiet(&mut received).await;
    k.stop().await;

    let (k, mut received, mut states) = s.kernel("backfill = 2").await;
    wait_state(&mut states, "online").await;
    quiet(&mut received).await;
    k.stop().await;
}

#[tokio::test]
async fn a_rejected_login_is_reported_as_auth_failed() {
    let s = Setup::new().await;
    s.secrets.set("mail/accounts.home.password", "wrong").unwrap();
    let (k, _received, mut states) = s.kernel("").await;
    assert_eq!(wait_state(&mut states, "connecting").await.account, "home");
    let failed = wait_state(&mut states, "auth_failed").await;
    assert!(failed.error.unwrap().contains("invalid credentials"));
    let accounts: Vec<AccountState> = call(&k, mail::ACCOUNTS, json!({}), "ui").await;
    assert_eq!(accounts[0].state, "auth_failed");

    // It does not hammer the server with the same password.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(s.imap.connections(), 1);
    quiet(&mut states).await;

    let err = k.invoke(mail::SEARCH, json!({ "text": "x" }), "ui").await.unwrap_err();
    assert!(err.to_string().contains("login refused"), "{err}");
    k.stop().await;
}

#[tokio::test]
async fn search_returns_summaries_newest_first_and_finds_chinese_text() {
    let s = Setup::new().await;
    s.imap.deliver_flagged("INBOX", &msg("a@x.test", "Ann <ann@x.test>", ME, "Lunch", JAN1, "", "noon?"), &["\\Seen"]);
    s.imap.deliver("INBOX", &msg("z@x.test", "张三 <zhang@x.test>", ME, "合同", JAN2, "", "关于续约的事情，请回复。"));
    s.imap.deliver("INBOX", &msg("b@x.test", "Boss <boss@corp.test>", ME, "Budget", JAN3, "", "numbers"));
    let (k, mut received, mut states) = s.kernel("").await;
    wait_state(&mut states, "online").await;

    let all: Vec<Summary> = call(&k, mail::SEARCH, json!({}), "agent:chat:r1").await;
    let subjects: Vec<&str> = all.iter().map(|m| m.subject.as_str()).collect();
    assert_eq!(subjects, ["Budget", "合同", "Lunch"]);
    assert_eq!(all.iter().map(|m| m.unread).collect::<Vec<_>>(), [true, true, false]);
    assert_eq!(all[0].account, "home");
    assert_eq!(all[0].from, "Boss <boss@corp.test>");
    assert_eq!(all[0].ts, 1_704_276_000_000);
    assert_eq!(all[2].id, "7:1:INBOX");

    let two: Vec<Summary> = call(&k, mail::SEARCH, json!({ "limit": 2 }), "ui").await;
    assert_eq!(two.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Budget", "合同"]);

    let cjk: Vec<Summary> = call(&k, mail::SEARCH, json!({ "text": "续约" }), "ui").await;
    assert_eq!(cjk.len(), 1);
    assert_eq!(cjk[0].from, "张三 <zhang@x.test>");
    let commands = s.imap.commands();
    assert!(
        commands.iter().any(|c| c.contains("UID SEARCH CHARSET UTF-8 TEXT {6}续约")),
        "{commands:?}"
    );

    let boss: Vec<Summary> = call(&k, mail::SEARCH, json!({ "from": "boss", "days": 36500 }), "ui").await;
    assert_eq!(boss.len(), 1);
    assert_eq!(boss[0].subject, "Budget");
    let unread: Vec<Summary> = call(&k, mail::SEARCH, json!({ "unread_only": true, "account": "home" }), "ui").await;
    assert_eq!(unread.len(), 2);
    let err = k.invoke(mail::SEARCH, json!({ "account": "nope" }), "ui").await.unwrap_err();
    assert!(matches!(err, Error::InvalidArgs { .. }), "{err}");

    // Searching used its own connections: the one in IDLE still delivers.
    s.imap.deliver("INBOX", &msg("c@x.test", "ann@x.test", ME, "After search", JAN3, "", "hi"));
    assert_eq!(next_item(&mut received).await.title, "After search");
    k.stop().await;
}

#[tokio::test]
async fn read_returns_the_slimmed_text_and_leaves_the_mail_unread() {
    let s = Setup::new().await;
    let body = "好的，周五签。\n\n\n\n李四\n\n在 2024年1月1日 10:00，Me Myself <me@example.test> 写道：\n> 周五可以签约吗？\n";
    let uid = s.imap.deliver("INBOX", &msg("li@x.test", "李四 <li@x.test>", ME, "回复：签约", JAN2, "Cc: Ann <ann@x.test>\n", body));
    let (k, _received, mut states) = s.kernel("").await;
    wait_state(&mut states, "online").await;

    let id = format!("7:{uid}:INBOX");
    let m: Mail = call(&k, mail::READ, json!({ "account": "home", "id": id }), "agent:chat:r1").await;
    assert_eq!(
        m,
        Mail {
            account: "home".into(),
            id,
            ts: 1_704_189_600_000,
            from: "李四 <li@x.test>".into(),
            to: vec![ME.into()],
            cc: vec!["Ann <ann@x.test>".into()],
            subject: "回复：签约".into(),
            text: "好的，周五签。\n\n李四".into(),
            attachments: vec![],
        }
    );
    assert!(s.imap.folder("INBOX").msgs[0].flags.is_empty(), "reading must not mark it as read");

    for bad in [json!({ "account": "home", "id": "nonsense" }), json!({ "account": "home", "id": "8:1:INBOX" })] {
        let err = k.invoke(mail::READ, bad, "ui").await.unwrap_err();
        assert!(matches!(err, Error::InvalidArgs { .. }), "{err}");
    }
    k.stop().await;
}

fn parsed(data: &str) -> mail_parser::Message<'_> {
    MessageParser::default().parse(data.as_bytes()).unwrap()
}

#[tokio::test]
async fn a_draft_is_sent_with_the_right_headers_and_a_reply_threads() {
    let s = Setup::new().await;
    let ann = s.imap.deliver(
        "INBOX",
        &msg("ann1@corp.test", "Ann Lee <ann@corp.test>", ME, "Contract", JAN1, "Reply-To: Desk <desk@corp.test>\nReferences: <root@corp.test>\n", "Please confirm."),
    );
    let (k, mut received, mut states) = s.kernel("").await;
    wait_state(&mut states, "online").await;

    let d: Draft = call(
        &k,
        mail::DRAFT,
        json!({ "to": ["Bob <bob@x.test>"], "subject": "Hello", "body": "Hi Bob,\nsee you at 3." }),
        "ui",
    )
    .await;
    assert_eq!((d.account.as_str(), d.by.as_str()), ("home", "ui"));
    let drafts: Vec<Draft> = call(&k, mail::DRAFTS, json!({}), "ui").await;
    assert_eq!(drafts, vec![d.clone()]);

    let sent: Sent = call(&k, mail::SEND, json!({ "draft": d.id }), "ui").await;
    let out = s.smtp.delivered();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].from, "me@example.test");
    assert_eq!(out[0].rcpt, ["bob@x.test"]);
    assert_eq!(out[0].auth.as_deref(), Some(base64(b"\0me@example.test\0s3cret").as_str()));
    let m = parsed(&out[0].data);
    let from = m.from().unwrap().first().unwrap();
    assert_eq!((from.name(), from.address()), (Some("Me Myself"), Some("me@example.test")));
    assert_eq!(m.to().unwrap().first().unwrap().address(), Some("bob@x.test"));
    assert_eq!(m.subject(), Some("Hello"));
    assert_eq!(m.message_id(), Some(sent.message_id.as_str()));
    assert!(sent.message_id.ends_with("@example.test"));
    assert!(m.in_reply_to().is_none());
    assert_eq!(m.body_text(0).unwrap().replace("\r\n", "\n").trim_end(), "Hi Bob,\nsee you at 3.");
    assert!(call::<Vec<Draft>>(&k, mail::DRAFTS, json!({}), "ui").await.is_empty());
    // A copy went to the Sent folder, marked read.
    let saved = s.imap.folder("Sent").msgs;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].flags, ["\\Seen"]);
    assert!(String::from_utf8_lossy(&saved[0].raw).contains(&sent.message_id));

    // A reply written by the model: recipients, subject and threading from the original.
    let reply: Draft = call(
        &k,
        mail::DRAFT,
        json!({ "reply_to": format!("7:{ann}:INBOX"), "body": "Confirmed." }),
        "agent:chat:r9",
    )
    .await;
    assert_eq!(reply.to, ["Desk <desk@corp.test>"]);
    assert_eq!(reply.subject, "Re: Contract");
    assert_eq!(reply.by, "agent:chat:r9");
    assert_eq!(reply.account, "home");
    let sent2: Sent = call(&k, mail::SEND, json!({ "draft": reply.id }), "ui").await;
    let out = s.smtp.delivered();
    assert_eq!(out[1].rcpt, ["desk@corp.test"]);
    let m = parsed(&out[1].data);
    assert_eq!(m.subject(), Some("Re: Contract"));
    assert_eq!(m.in_reply_to().unwrap().iter().collect::<Vec<_>>(), ["ann1@corp.test"]);
    assert_eq!(m.references().unwrap().iter().collect::<Vec<_>>(), ["root@corp.test", "ann1@corp.test"]);

    // What was sent feeds the hints of what comes back.
    s.imap.deliver(
        "INBOX",
        &msg("desk2@corp.test", "Desk <desk@corp.test>", ME, "Re: Contract", JAN3, &format!("In-Reply-To: <{}>\n", sent2.message_id), "Thanks!"),
    );
    let back = next_item(&mut received).await;
    assert!(back.hints.known_sender && back.hints.in_thread, "{:?}", back.hints);
    k.stop().await;
}

#[tokio::test]
async fn a_model_run_may_draft_but_not_send() {
    let s = Setup::new().await;
    let (k, _received, mut states) = s.kernel("").await;
    wait_state(&mut states, "online").await;

    let d: Draft = call(&k, mail::DRAFT, json!({ "to": ["bob@x.test"], "body": "hi" }), "agent:wake:r2").await;
    let err = k.invoke(mail::SEND, json!({ "draft": d.id }), "agent:wake:r2").await.unwrap_err();
    assert!(matches!(err, Error::Refused(_)), "{err}");
    assert!(s.smtp.delivered().is_empty());
    assert_eq!(call::<Vec<Draft>>(&k, mail::DRAFTS, json!({}), "ui").await.len(), 1);

    let err = k.invoke(mail::DRAFT, json!({ "body": "to nobody" }), "agent:wake:r2").await.unwrap_err();
    assert!(matches!(err, Error::InvalidArgs { .. }), "{err}");

    // The user rewrites it before sending: same draft, new text.
    let e: Draft = call(&k, mail::DRAFT, json!({ "draft": d.id, "subject": "Hello", "body": "hi there" }), "ui").await;
    assert_eq!((e.id.as_str(), e.to.as_slice(), e.subject.as_str(), e.body.as_str(), e.by.as_str()), (d.id.as_str(), d.to.as_slice(), "Hello", "hi there", "ui"));
    assert_eq!(call::<Vec<Draft>>(&k, mail::DRAFTS, json!({}), "ui").await, vec![e]);
    let err = k.invoke(mail::DRAFT, json!({ "draft": "dnone", "body": "x" }), "ui").await.unwrap_err();
    assert!(matches!(err, Error::InvalidArgs { .. }), "{err}");

    let gone: Value = call(&k, mail::DISCARD, json!({ "draft": d.id }), "ui").await;
    assert_eq!(gone["discarded"], true);
    let again: Value = call(&k, mail::DISCARD, json!({ "draft": d.id }), "ui").await;
    assert_eq!(again["discarded"], false);
    k.stop().await;

    // The user may allow it.
    let (k, _received, mut states) = s.kernel("model_may_send = true").await;
    wait_state(&mut states, "online").await;
    let d: Draft = call(&k, mail::DRAFT, json!({ "to": ["bob@x.test"], "body": "hi" }), "agent:wake:r3").await;
    let _: Sent = call(&k, mail::SEND, json!({ "draft": d.id }), "agent:wake:r3").await;
    assert_eq!(s.smtp.delivered().len(), 1);
    k.stop().await;
}

// ── Signing in in the browser ───────────────────────────────────────────────────────

#[derive(Default)]
struct Provider {
    /// The PKCE challenge of the sign-in under way.
    challenge: Option<String>,
    /// Every form the token address was sent.
    forms: Vec<std::collections::HashMap<String, String>>,
    /// The next renewal is turned down.
    revoked: bool,
}

/// A provider's sign-in: a consent page that agrees at once, and the token address.
async fn provider() -> (String, Arc<std::sync::Mutex<Provider>>) {
    use axum::extract::{Form, Query, State};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::Json;
    use std::collections::HashMap;
    type Shared = Arc<std::sync::Mutex<Provider>>;
    let shared: Shared = Default::default();
    let app = axum::Router::new()
        .route(
            "/authorize",
            get(|State(p): State<Shared>, Query(q): Query<HashMap<String, String>>| async move {
                assert_eq!(q["client_id"], "my-app");
                assert_eq!(q["code_challenge_method"], "S256");
                assert_eq!(q["login_hint"], "me@example.test");
                assert_eq!(q["scope"], "mail offline");
                p.lock().unwrap().challenge = Some(q["code_challenge"].clone());
                (StatusCode::FOUND, [("location", format!("{}?code=c-1&state={}", q["redirect_uri"], q["state"]))])
            }),
        )
        .route(
            "/token",
            post(|State(p): State<Shared>, Form(f): Form<HashMap<String, String>>| async move {
                let mut p = p.lock().unwrap();
                p.forms.push(f.clone());
                match f["grant_type"].as_str() {
                    "authorization_code" => {
                        use sha2::Digest;
                        let digest = sha2::Sha256::digest(f["code_verifier"].as_bytes());
                        let mine = base64(&digest).replace('+', "-").replace('/', "_").trim_end_matches('=').to_string();
                        assert_eq!(Some(mine), p.challenge, "the verifier matches the challenge");
                        assert_eq!(f["code"], "c-1");
                        Json(json!({ "access_token": "tok-1", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "r-1" }))
                            .into_response()
                    }
                    _ if p.revoked => (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": "invalid_grant", "error_description": "The grant was revoked." })),
                    )
                        .into_response(),
                    _ => Json(json!({ "access_token": "tok-2", "token_type": "Bearer", "expires_in": 3600 })).into_response(),
                }
            }),
        )
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, shared)
}

/// The kept tokens run out, as an hour later.
fn expire(s: &Setup) {
    let mut kept: Value = serde_json::from_str(&s.secrets.get("mail/accounts.home.oauth").unwrap().unwrap()).unwrap();
    kept["expires_at"] = json!(0);
    s.secrets.set("mail/accounts.home.oauth", &kept.to_string()).unwrap();
}

#[tokio::test]
async fn an_account_signed_in_in_the_browser_logs_in_with_its_token_and_renews_it() {
    let (base, p) = provider().await;
    let mut s = Setup::new().await;
    s.imap.set_password("tok-1");
    s.account = format!(
        "sign_in = \"other\"\noauth_client_id = \"my-app\"\noauth_authorize_url = \"{base}/authorize\"\noauth_token_url = \"{base}/token\"\noauth_scopes = \"mail offline\"\n"
    );
    let (k, _received, mut states) = s.kernel("").await;
    let waiting = wait_state(&mut states, "sign_in").await;
    assert_eq!(waiting.error, None, "not signed in yet is no error");
    // Nothing is tried with the password the account does not use.
    assert_eq!(s.imap.connections(), 0);

    // A test build carries no client of its own: the account brings one.
    let built: mail::SignIns = call(&k, mail::SIGN_INS, json!({}), "ui").await;
    assert_eq!(built, mail::SignIns::default());
    let page: axon_contracts::auth::SignInPage = call(&k, mail::SIGN_IN, json!({ "account": "home" }), "ui").await;
    // The user's browser: the provider agrees and sends it back to the app.
    let back = reqwest::get(&page.url).await.unwrap().text().await.unwrap();
    assert!(back.contains("Signed in"), "{back}");
    wait_state(&mut states, "online").await;
    let kept: Value = serde_json::from_str(&s.secrets.get("mail/accounts.home.oauth").unwrap().unwrap()).unwrap();
    assert_eq!((kept["access"].as_str(), kept["refresh"].as_str()), (Some("tok-1"), Some("r-1")));

    // An hour later the token is renewed before mail goes out, and SMTP gets the new one.
    expire(&s);
    let d: Draft = call(&k, mail::DRAFT, json!({ "to": ["bob@x.test"], "subject": "Hi", "body": "Hello." }), "ui").await;
    let _: Sent = call(&k, mail::SEND, json!({ "draft": d.id }), "ui").await;
    assert_eq!(
        s.smtp.delivered()[0].auth.as_deref(),
        Some("XOAUTH2 user=me@example.test\x01auth=Bearer tok-2\x01\x01")
    );
    {
        let p = p.lock().unwrap();
        let renewal = p.forms.last().unwrap();
        assert_eq!((renewal["grant_type"].as_str(), renewal["refresh_token"].as_str()), ("refresh_token", "r-1"));
    }
    // The renewal handed out no new refresh token: the old one is kept.
    let kept: Value = serde_json::from_str(&s.secrets.get("mail/accounts.home.oauth").unwrap().unwrap()).unwrap();
    assert_eq!((kept["access"].as_str(), kept["refresh"].as_str()), (Some("tok-2"), Some("r-1")));

    // The provider withdraws the sign-in: the user is told to sign in again.
    p.lock().unwrap().revoked = true;
    expire(&s);
    let err = k.invoke(mail::SEARCH, json!({ "text": "x" }), "ui").await.unwrap_err();
    assert!(err.to_string().contains("The grant was revoked."), "{err}");
    k.stop().await;
}

#[test]
fn base64_round_trips() {
    assert_eq!(unbase64(&base64(b"user=a\x01auth=Bearer t\x01\x01")), b"user=a\x01auth=Bearer t\x01\x01");
}
