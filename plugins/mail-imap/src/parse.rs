//! A raw message read into the few fields this plugin uses, and the hints derived from
//! its headers. No I/O here.

use axon_contracts::item::Hints;
use mail_parser::{AddressList, MessageParser};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
    /// Date header in ms, if it has one.
    pub date: Option<i64>,
    /// Without angle brackets.
    pub message_id: String,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub reply_to: Vec<String>,
    pub attachments: Vec<String>,
    /// text/plain body, else the HTML body as text. Not slimmed.
    pub body: String,
    pub list_header: bool,
    pub precedence: String,
    pub auto_submitted: Option<String>,
}

impl Parsed {
    /// `Name <addr>`, or the bare address.
    pub fn from(&self) -> String {
        display(&self.from_name, &self.from_addr)
    }
}

pub fn display(name: &str, addr: &str) -> String {
    let name = name.trim();
    if name.is_empty() || name == addr {
        addr.to_string()
    } else {
        format!("{name} <{addr}>")
    }
}

fn addresses(list: Option<AddressList<'_>>) -> Vec<String> {
    list.map(|l| {
        l.mailboxes()
            .filter_map(|m| {
                m.address()
                    .map(|a| display(m.name().unwrap_or(""), a))
            })
            .collect()
    })
    .unwrap_or_default()
}

fn ids<'a>(list: Option<impl Iterator<Item = &'a str>>) -> Vec<String> {
    list.map(|it| it.map(strip_id).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

pub fn strip_id(id: &str) -> String {
    id.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string()
}

/// Reads a raw message (full, or headers only). `None` when it is not a message at all.
pub fn parse(raw: &[u8]) -> Option<Parsed> {
    let msg = MessageParser::default().parse(raw)?;
    let headers = msg.headers();
    let from = msg.from().and_then(|l| l.first());
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|h| h.value().as_text().map(str::to_string))
            .or_else(|| {
                headers
                    .get(name)
                    .map(|h| String::from_utf8_lossy(h.raw_value()).trim().to_string())
            })
    };
    Some(Parsed {
        from_name: from.and_then(|m| m.name()).unwrap_or("").to_string(),
        from_addr: from.and_then(|m| m.address()).unwrap_or("").to_string(),
        subject: msg.subject().unwrap_or("").to_string(),
        date: msg.date().filter(|d| d.is_valid()).map(|d| d.to_timestamp() * 1000),
        message_id: msg.message_id().map(strip_id).unwrap_or_default(),
        in_reply_to: ids(msg.in_reply_to().map(|l| l.iter())),
        references: ids(msg.references().map(|l| l.iter())),
        to: addresses(msg.to()),
        cc: addresses(msg.cc()),
        reply_to: addresses(msg.reply_to()),
        attachments: msg
            .attachments()
            .filter_map(|p| p.attachment_name().map(str::to_string))
            .collect(),
        body: msg.body_text(0).map(|b| b.into_owned()).unwrap_or_default(),
        list_header: headers.contains("List-Unsubscribe") || headers.contains("List-Id"),
        precedence: text("Precedence").unwrap_or_default().trim().to_lowercase(),
        auto_submitted: text("Auto-Submitted").map(|s| s.trim().to_lowercase()),
    })
}

/// The bare address of `Name <addr>` or `addr`, lower-cased.
pub fn bare(addr: &str) -> String {
    let a = match (addr.rfind('<'), addr.rfind('>')) {
        (Some(l), Some(r)) if l < r => &addr[l + 1..r],
        _ => addr,
    };
    a.trim().to_lowercase()
}

/// Local parts machines send from.
fn machine_local_part(addr: &str) -> bool {
    let local = addr.split('@').next().unwrap_or("").to_lowercase();
    let squashed: String = local.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    ["noreply", "donotreply", "notification", "mailerdaemon"]
        .iter()
        .any(|p| squashed.starts_with(p))
}

/// Facts about a message that cost nothing: `known(addr)` says whether the user wrote to
/// an address, `sent(id)` whether a Message-ID is one the user sent.
pub fn hints(p: &Parsed, known: impl Fn(&str) -> bool, sent: impl Fn(&str) -> bool) -> Hints {
    let from = p.from_addr.to_lowercase();
    Hints {
        bulk: p.list_header || matches!(p.precedence.as_str(), "bulk" | "list" | "junk"),
        automated: p.auto_submitted.as_deref().is_some_and(|v| !v.is_empty() && v != "no")
            || machine_local_part(&from),
        known_sender: !from.is_empty() && known(&from),
        in_thread: p.in_reply_to.iter().chain(&p.references).any(|id| sent(id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(headers: &str, body: &str) -> Vec<u8> {
        format!("{headers}Content-Type: text/plain; charset=utf-8\r\n\r\n{body}").into_bytes()
    }

    #[test]
    fn fields_are_read() {
        let p = parse(&raw(
            "From: =?UTF-8?B?5byg5LiJ?= <zhang@example.com>\r\nTo: Me <me@example.com>, b@example.com\r\nReply-To: desk@example.com\r\nSubject: =?UTF-8?B?57ut57qm?=\r\nDate: Mon, 1 Jan 2024 10:00:00 +0000\r\nMessage-ID: <abc@example.com>\r\nIn-Reply-To: <me1@example.com>\r\nReferences: <root@example.com> <me1@example.com>\r\n",
            "正文",
        ))
        .unwrap();
        assert_eq!(p.from(), "张三 <zhang@example.com>");
        assert_eq!(p.subject, "续约");
        assert_eq!(p.date, Some(1_704_103_200_000));
        assert_eq!(p.message_id, "abc@example.com");
        assert_eq!(p.in_reply_to, ["me1@example.com"]);
        assert_eq!(p.references, ["root@example.com", "me1@example.com"]);
        assert_eq!(p.to, ["Me <me@example.com>", "b@example.com"]);
        assert_eq!(p.reply_to, ["desk@example.com"]);
        assert_eq!(p.body, "正文");
    }

    #[test]
    fn html_only_mail_becomes_text() {
        let p = parse(b"From: a@x.test\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>Hello <b>there</b></p></body></html>").unwrap();
        assert!(p.body.contains("Hello there"), "{:?}", p.body);
        assert!(!p.body.contains('<'));
    }

    #[test]
    fn list_and_machine_mail_is_flagged() {
        let none = |_: &str| false;
        let list = parse(&raw("From: news@shop.test\r\nList-Unsubscribe: <mailto:u@shop.test>\r\n", "x")).unwrap();
        assert_eq!(hints(&list, none, none), Hints { bulk: true, ..Default::default() });
        let prec = parse(&raw("From: a@shop.test\r\nPrecedence: Bulk\r\n", "x")).unwrap();
        assert!(hints(&prec, none, none).bulk);
        let plain = parse(&raw("From: a@shop.test\r\nPrecedence: first-class\r\n", "x")).unwrap();
        assert!(!hints(&plain, none, none).bulk);

        for addr in ["no-reply@x.test", "noreply+abc@x.test", "do_not_reply@x.test", "Notifications@x.test", "MAILER-DAEMON@x.test"] {
            let p = parse(&raw(&format!("From: {addr}\r\n"), "x")).unwrap();
            assert!(hints(&p, none, none).automated, "{addr}");
        }
        let auto = parse(&raw("From: ann@x.test\r\nAuto-Submitted: auto-replied\r\n", "x")).unwrap();
        assert!(hints(&auto, none, none).automated);
        let human = parse(&raw("From: ann@x.test\r\nAuto-Submitted: no\r\n", "x")).unwrap();
        assert!(!hints(&human, none, none).automated);
    }

    #[test]
    fn known_sender_and_thread_come_from_what_the_user_sent() {
        let p = parse(&raw(
            "From: Ann <Ann@Example.com>\r\nIn-Reply-To: <mine@me.test>\r\n",
            "x",
        ))
        .unwrap();
        let h = hints(&p, |a| a == "ann@example.com", |id| id == "mine@me.test");
        assert!(h.known_sender && h.in_thread);
        let h = hints(&p, |_| false, |_| false);
        assert!(!h.known_sender && !h.in_thread);
        let refs = parse(&raw("From: b@x.test\r\nReferences: <a@x> <mine@me.test>\r\n", "x")).unwrap();
        assert!(hints(&refs, |_| false, |id| id == "mine@me.test").in_thread);
    }

    #[test]
    fn bare_addresses() {
        assert_eq!(bare("Ann <Ann@Example.com>"), "ann@example.com");
        assert_eq!(bare(" b@x.test "), "b@x.test");
    }
}
