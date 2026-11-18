//! A scripted IMAP4rev1 server and an SMTP sink on 127.0.0.1, plain TCP. They speak just
//! enough of each protocol for the plugin and record what they were sent.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

// ── IMAP ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Msg {
    pub uid: u32,
    pub flags: Vec<String>,
    pub raw: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub validity: u32,
    pub next: u32,
    pub special: Option<&'static str>,
    pub msgs: Vec<Msg>,
}

#[derive(Default)]
struct State {
    folders: BTreeMap<String, Folder>,
    password: String,
    /// Every command line, literals inlined after their `{n}`.
    commands: Vec<String>,
    connections: u32,
}

#[derive(Clone)]
pub struct ImapServer {
    pub port: u16,
    state: Arc<Mutex<State>>,
    changed: Arc<watch::Sender<u64>>,
}

impl ImapServer {
    /// INBOX (UIDVALIDITY 7) and Sent (`\Sent`, UIDVALIDITY 9), both empty.
    pub async fn start(password: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut folders = BTreeMap::new();
        folders.insert("INBOX".to_string(), Folder { validity: 7, next: 1, special: None, msgs: vec![] });
        folders.insert("Sent".to_string(), Folder { validity: 9, next: 1, special: Some("\\Sent"), msgs: vec![] });
        let server = ImapServer {
            port: listener.local_addr().unwrap().port(),
            state: Arc::new(Mutex::new(State { folders, password: password.into(), ..Default::default() })),
            changed: Arc::new(watch::channel(0).0),
        };
        let s = server.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                s.state.lock().unwrap().connections += 1;
                let s = s.clone();
                tokio::spawn(async move {
                    let _ = s.serve(sock).await;
                });
            }
        });
        server
    }

    /// Puts a message into a folder and wakes every IDLE. Returns its UID.
    pub fn deliver(&self, folder: &str, raw: &str) -> u32 {
        self.deliver_flagged(folder, raw, &[])
    }

    pub fn deliver_flagged(&self, folder: &str, raw: &str, flags: &[&str]) -> u32 {
        let uid = {
            let mut st = self.state.lock().unwrap();
            let f = st.folders.get_mut(folder).unwrap();
            let uid = f.next;
            f.next += 1;
            f.msgs.push(Msg {
                uid,
                flags: flags.iter().map(|s| s.to_string()).collect(),
                raw: raw.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes(),
            });
            uid
        };
        self.changed.send_modify(|n| *n += 1);
        uid
    }

    /// What LOGIN takes as the password, and AUTHENTICATE XOAUTH2 as the token.
    pub fn set_password(&self, password: &str) {
        self.state.lock().unwrap().password = password.into();
    }

    pub fn folder(&self, name: &str) -> Folder {
        self.state.lock().unwrap().folders[name].clone()
    }

    pub fn commands(&self) -> Vec<String> {
        self.state.lock().unwrap().commands.clone()
    }

    pub fn connections(&self) -> u32 {
        self.state.lock().unwrap().connections
    }

    fn count(&self, folder: &Option<String>) -> usize {
        let st = self.state.lock().unwrap();
        folder.as_ref().and_then(|f| st.folders.get(f)).map_or(0, |f| f.msgs.len())
    }

    async fn serve(&self, sock: TcpStream) -> std::io::Result<()> {
        let (r, mut w) = sock.into_split();
        let mut r = BufReader::new(r);
        let mut changed = self.changed.subscribe();
        w.write_all(b"* OK [CAPABILITY IMAP4rev1 IDLE SPECIAL-USE] scripted server ready\r\n").await?;
        let mut selected: Option<String> = None;
        let mut reported = 0usize;
        loop {
            let Some((tokens, line)) = read_command(&mut r, &mut w).await? else {
                return Ok(());
            };
            self.state.lock().unwrap().commands.push(line);
            if tokens.len() < 2 {
                w.write_all(b"* BAD what\r\n").await?;
                continue;
            }
            let tag = text(&tokens[0]);
            let cmd = text(&tokens[1]).to_uppercase();
            let args = &tokens[2..];
            let mut out = Vec::<u8>::new();
            match cmd.as_str() {
                "CAPABILITY" => out.extend(b"* CAPABILITY IMAP4rev1 IDLE SPECIAL-USE\r\n"),
                "NOOP" => {}
                "LOGIN" => {
                    let ok = args.len() == 2 && text(&args[1]) == self.state.lock().unwrap().password;
                    let reply = if ok {
                        format!("{tag} OK logged in\r\n")
                    } else {
                        format!("{tag} NO [AUTHENTICATIONFAILED] invalid credentials\r\n")
                    };
                    w.write_all(reply.as_bytes()).await?;
                    continue;
                }
                "AUTHENTICATE" => {
                    // XOAUTH2: "user=…^Aauth=Bearer …^A^A", base64, on the next line.
                    w.write_all(b"+ \r\n").await?;
                    let mut line = String::new();
                    r.read_line(&mut line).await?;
                    let said = String::from_utf8_lossy(&unbase64(line.trim())).into_owned();
                    let token = self.state.lock().unwrap().password.clone();
                    let ok = text(&args[0]).eq_ignore_ascii_case("XOAUTH2")
                        && said == format!("user=me@example.test\x01auth=Bearer {token}\x01\x01");
                    let reply = if ok {
                        format!("{tag} OK authenticated\r\n")
                    } else {
                        format!("{tag} NO [AUTHENTICATIONFAILED] invalid token\r\n")
                    };
                    w.write_all(reply.as_bytes()).await?;
                    continue;
                }
                "LIST" => {
                    let st = self.state.lock().unwrap();
                    for (name, f) in &st.folders {
                        let attrs = match f.special {
                            Some(s) => format!("\\HasNoChildren {s}"),
                            None => "\\HasNoChildren".into(),
                        };
                        out.extend(format!("* LIST ({attrs}) \"/\" \"{name}\"\r\n").bytes());
                    }
                }
                "SELECT" | "EXAMINE" => {
                    let name = text(&args[0]);
                    let found = self.state.lock().unwrap().folders.get(&name).cloned();
                    let Some(f) = found else {
                        w.write_all(format!("{tag} NO no such folder\r\n").as_bytes()).await?;
                        continue;
                    };
                    out.extend(
                        format!(
                            "* FLAGS (\\Seen \\Answered)\r\n* {} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY {}] ok\r\n* OK [UIDNEXT {}] ok\r\n",
                            f.msgs.len(),
                            f.validity,
                            f.next
                        )
                        .bytes(),
                    );
                    reported = f.msgs.len();
                    selected = Some(name);
                }
                "UID" => {
                    let sub = text(&args[0]).to_uppercase();
                    let folder = selected.clone().unwrap_or_default();
                    match sub.as_str() {
                        "SEARCH" => out.extend(self.search(&folder, &args[1..]).bytes()),
                        "FETCH" => out.extend(self.fetch(&folder, &text(&args[1]), &args[2..])),
                        _ => {
                            w.write_all(format!("{tag} BAD unsupported\r\n").as_bytes()).await?;
                            continue;
                        }
                    }
                }
                "APPEND" => {
                    let name = text(&args[0]);
                    let flags: Vec<String> = if args.len() > 2 {
                        text(&args[1]).trim_matches(|c| c == '(' || c == ')').split_whitespace().map(String::from).collect()
                    } else {
                        vec![]
                    };
                    let raw = args.last().unwrap().clone();
                    let reply = {
                        let mut st = self.state.lock().unwrap();
                        let f = st.folders.get_mut(&name).unwrap();
                        let uid = f.next;
                        f.next += 1;
                        f.msgs.push(Msg { uid, flags, raw });
                        format!("{tag} OK [APPENDUID {} {uid}] appended\r\n", f.validity)
                    };
                    self.changed.send_modify(|n| *n += 1);
                    w.write_all(reply.as_bytes()).await?;
                    continue;
                }
                "IDLE" => {
                    w.write_all(b"+ idling\r\n").await?;
                    loop {
                        let n = self.count(&selected);
                        if n > reported {
                            w.write_all(format!("* {n} EXISTS\r\n").as_bytes()).await?;
                            reported = n;
                        }
                        tokio::select! {
                            filled = r.fill_buf() => {
                                if filled?.is_empty() {
                                    return Ok(());
                                }
                                let mut line = String::new();
                                r.read_line(&mut line).await?;
                                if line.trim().eq_ignore_ascii_case("DONE") {
                                    break;
                                }
                            }
                            res = changed.changed() => { res.ok(); }
                        }
                    }
                    w.write_all(format!("{tag} OK IDLE terminated\r\n").as_bytes()).await?;
                    continue;
                }
                "LOGOUT" => {
                    w.write_all(format!("* BYE bye\r\n{tag} OK bye\r\n").as_bytes()).await?;
                    return Ok(());
                }
                _ => {
                    w.write_all(format!("{tag} BAD unknown command\r\n").as_bytes()).await?;
                    continue;
                }
            }
            out.extend(format!("{tag} OK {cmd} done\r\n").bytes());
            w.write_all(&out).await?;
        }
    }

    fn search(&self, folder: &str, args: &[Vec<u8>]) -> String {
        let st = self.state.lock().unwrap();
        let f = &st.folders[folder];
        let max = f.msgs.iter().map(|m| m.uid).max().unwrap_or(0);
        let mut i = 0;
        let mut tests: Vec<Box<dyn Fn(&Msg) -> bool>> = Vec::new();
        while i < args.len() {
            let key = text(&args[i]).to_uppercase();
            match key.as_str() {
                "CHARSET" => i += 1,
                "ALL" => {}
                "UNSEEN" => tests.push(Box::new(|m: &Msg| !m.flags.iter().any(|f| f == "\\Seen"))),
                "SINCE" => i += 1,
                "TEXT" => {
                    i += 1;
                    let needle = text(&args[i]).to_lowercase();
                    tests.push(Box::new(move |m: &Msg| String::from_utf8_lossy(&m.raw).to_lowercase().contains(&needle)));
                }
                "FROM" => {
                    i += 1;
                    let needle = text(&args[i]).to_lowercase();
                    tests.push(Box::new(move |m: &Msg| {
                        String::from_utf8_lossy(&m.raw)
                            .lines()
                            .find(|l| l.to_lowercase().starts_with("from:"))
                            .is_some_and(|l| l.to_lowercase().contains(&needle))
                    }));
                }
                "UID" => {
                    i += 1;
                    let set = text(&args[i]);
                    tests.push(Box::new(move |m: &Msg| in_set(&set, m.uid, max)));
                }
                _ => {}
            }
            i += 1;
        }
        let uids: Vec<String> = f.msgs.iter().filter(|m| tests.iter().all(|t| t(m))).map(|m| m.uid.to_string()).collect();
        format!("* SEARCH {}\r\n", uids.join(" ")).replace("SEARCH \r\n", "SEARCH\r\n")
    }

    fn fetch(&self, folder: &str, set: &str, items: &[Vec<u8>]) -> Vec<u8> {
        let items = items.iter().map(|t| text(t)).collect::<Vec<_>>().join(" ").to_uppercase();
        let header_only = items.contains("[HEADER]");
        let peek = items.contains("PEEK");
        let mut st = self.state.lock().unwrap();
        let f = st.folders.get_mut(folder).unwrap();
        let max = f.msgs.iter().map(|m| m.uid).max().unwrap_or(0);
        let mut out = Vec::new();
        for (i, m) in f.msgs.iter_mut().enumerate() {
            if !in_set(set, m.uid, max) {
                continue;
            }
            if !peek && !m.flags.iter().any(|f| f == "\\Seen") {
                m.flags.push("\\Seen".into());
            }
            let (section, data): (&str, &[u8]) = if header_only {
                let end = m.raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(m.raw.len(), |p| p + 4);
                ("BODY[HEADER]", &m.raw[..end])
            } else {
                ("BODY[]", &m.raw)
            };
            out.extend(
                format!(
                    "* {} FETCH (UID {} FLAGS ({}) INTERNALDATE \"01-Jan-2024 09:00:00 +0000\" {section} {{{}}}\r\n",
                    i + 1,
                    m.uid,
                    m.flags.join(" "),
                    data.len()
                )
                .bytes(),
            );
            out.extend(data);
            out.extend(b")\r\n");
        }
        out
    }
}

fn in_set(set: &str, uid: u32, max: u32) -> bool {
    set.split(',').any(|part| {
        let n = |s: &str| if s == "*" { max } else { s.parse().unwrap_or(0) };
        match part.split_once(':') {
            Some((a, b)) => {
                let (a, b) = (n(a), n(b));
                (a.min(b)..=a.max(b)).contains(&uid)
            }
            None => n(part) == uid,
        }
    })
}

fn text(t: &[u8]) -> String {
    String::from_utf8_lossy(t).into_owned()
}

/// One command: its tokens (atoms, quoted strings unquoted, literals) and its text with
/// literals inlined. Answers `+` to every literal.
async fn read_command(
    r: &mut BufReader<OwnedReadHalf>,
    w: &mut tokio::net::tcp::OwnedWriteHalf,
) -> std::io::Result<Option<(Vec<Vec<u8>>, String)>> {
    let mut tokens = Vec::new();
    let mut logged = String::new();
    loop {
        let mut line = Vec::new();
        if r.read_until(b'\n', &mut line).await? == 0 {
            return Ok(None);
        }
        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            line.pop();
        }
        let s = String::from_utf8_lossy(&line).into_owned();
        logged.push_str(&s);
        let literal = s
            .strip_suffix('}')
            .and_then(|x| x.rfind('{').map(|i| (i, x[i + 1..].trim_end_matches('+').parse::<usize>())));
        match literal {
            Some((i, Ok(n))) => {
                tokens.extend(tokenize(&s[..i]));
                w.write_all(b"+ go ahead\r\n").await?;
                let mut buf = vec![0u8; n];
                r.read_exact(&mut buf).await?;
                logged.push_str(&String::from_utf8_lossy(&buf));
                tokens.push(buf);
            }
            _ => {
                tokens.extend(tokenize(&s));
                return Ok(Some((tokens, logged)));
            }
        }
    }
}

fn tokenize(s: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == ' ' {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut t = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => t.extend(chars.next()),
                    '"' => break,
                    c => t.push(c),
                }
            }
            out.push(t.into_bytes());
        } else if c == '(' {
            // A parenthesised list stays one token.
            let mut t = String::new();
            let mut depth = 0;
            for c in chars.by_ref() {
                t.push(c);
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push(t.into_bytes());
        } else {
            let mut t = String::new();
            while let Some(&c) = chars.peek() {
                if c == ' ' {
                    break;
                }
                t.push(c);
                chars.next();
            }
            out.push(t.into_bytes());
        }
    }
    out
}

// ── SMTP ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct Delivered {
    pub from: String,
    pub rcpt: Vec<String>,
    pub data: String,
    /// What followed `AUTH PLAIN`, or `XOAUTH2 ` and the decoded `AUTH XOAUTH2` argument.
    pub auth: Option<String>,
}

#[derive(Clone)]
pub struct SmtpSink {
    pub port: u16,
    pub mail: Arc<Mutex<Vec<Delivered>>>,
}

impl SmtpSink {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sink = SmtpSink {
            port: listener.local_addr().unwrap().port(),
            mail: Default::default(),
        };
        let mail = sink.mail.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let mail = mail.clone();
                tokio::spawn(async move {
                    let _ = smtp_session(sock, mail).await;
                });
            }
        });
        sink
    }

    pub fn delivered(&self) -> Vec<Delivered> {
        self.mail.lock().unwrap().clone()
    }
}

async fn smtp_session(sock: TcpStream, mail: Arc<Mutex<Vec<Delivered>>>) -> std::io::Result<()> {
    let (r, mut w) = sock.into_split();
    let mut r = BufReader::new(r);
    w.write_all(b"220 sink ESMTP\r\n").await?;
    let mut cur = Delivered::default();
    let mut auth = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let line = line.trim_end().to_string();
        let upper = line.to_uppercase();
        let reply: &[u8] = if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            b"250-sink\r\n250-AUTH PLAIN LOGIN XOAUTH2\r\n250 8BITMIME\r\n"
        } else if upper.starts_with("AUTH XOAUTH2 ") {
            auth = Some(format!("XOAUTH2 {}", String::from_utf8_lossy(&unbase64(line[13..].trim()))));
            b"235 2.7.0 accepted\r\n"
        } else if upper.starts_with("AUTH PLAIN") {
            let arg = line[10..].trim().to_string();
            if arg.is_empty() {
                w.write_all(b"334 \r\n").await?;
                let mut l = String::new();
                r.read_line(&mut l).await?;
                auth = Some(l.trim().to_string());
            } else {
                auth = Some(arg);
            }
            b"235 2.7.0 accepted\r\n"
        } else if upper.starts_with("MAIL FROM:") {
            cur = Delivered { from: line[10..].trim().trim_matches(|c| c == '<' || c == '>').split('>').next().unwrap_or("").to_string(), auth: auth.clone(), ..Default::default() };
            b"250 ok\r\n"
        } else if upper.starts_with("RCPT TO:") {
            cur.rcpt.push(line[8..].trim().trim_matches(|c| c == '<' || c == '>').to_string());
            b"250 ok\r\n"
        } else if upper == "DATA" {
            w.write_all(b"354 go on\r\n").await?;
            let mut data = String::new();
            loop {
                let mut l = String::new();
                if r.read_line(&mut l).await? == 0 {
                    return Ok(());
                }
                if l == ".\r\n" || l == ".\n" {
                    break;
                }
                data.push_str(l.strip_prefix('.').filter(|_| l.starts_with("..")).unwrap_or(&l));
            }
            cur.data = data;
            mail.lock().unwrap().push(std::mem::take(&mut cur));
            b"250 queued\r\n"
        } else if upper == "QUIT" {
            w.write_all(b"221 bye\r\n").await?;
            return Ok(());
        } else if upper == "RSET" || upper == "NOOP" {
            b"250 ok\r\n"
        } else {
            b"502 not here\r\n"
        };
        w.write_all(reply).await?;
    }
}

/// Standard base64 decoded; padding and anything else outside the alphabet is skipped.
pub fn unbase64(input: &str) -> Vec<u8> {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in input.bytes() {
        let Some(v) = A.iter().position(|a| *a == c) else { continue };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Standard base64, for checking `AUTH PLAIN`.
pub fn base64(input: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
