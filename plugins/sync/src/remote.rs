//! Storage that only lists, reads, writes and deletes files, from NKNote
//! (crates/core/src/remote/): a folder (one a desktop sync client keeps in step, a mounted
//! drive) or a WebDAV server (Nextcloud, 坚果云, a NAS). Paths are relative to the vault's
//! root and made only of `[a-z0-9._/-]`.

use axon_kernel::async_trait;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

#[async_trait]
pub trait Remote: Send + Sync {
    /// Direct children of `dir` ("" is the root). A missing folder is empty.
    async fn list(&self, dir: &str) -> Result<Vec<Entry>>;
    /// A missing file is `None`.
    async fn get(&self, path: &str) -> Result<Option<Vec<u8>>>;
    /// Makes the folders it needs; replaces what was there.
    async fn put(&self, path: &str, data: &[u8]) -> Result<()>;
    /// A missing file is not an error.
    async fn delete(&self, path: &str) -> Result<()>;
}

pub struct Folder {
    root: PathBuf,
}

impl Folder {
    pub fn new(path: &str) -> Result<Folder> {
        if path.trim().is_empty() {
            return Err("no folder is set".into());
        }
        Ok(Folder { root: PathBuf::from(path.trim()) })
    }

    fn resolve(&self, rel: &str) -> Result<PathBuf> {
        let p = Path::new(rel.trim_end_matches('/'));
        if p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("not a path inside the vault: {rel}"));
        }
        Ok(self.root.join(p))
    }
}

fn io(what: &str, e: std::io::Error) -> String {
    format!("{what}: {e}")
}

#[async_trait]
impl Remote for Folder {
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let path = if dir.is_empty() { self.root.clone() } else { self.resolve(dir)? };
        let mut rd = match tokio::fs::read_dir(&path).await {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(io("reading the folder", e)),
        };
        let mut out = Vec::new();
        while let Some(e) = rd.next_entry().await.map_err(|e| io("reading the folder", e))? {
            let name = e.file_name().to_string_lossy().into_owned();
            // Half-written files, ours or a sync client's.
            if name.ends_with(".tmp") || name.starts_with('.') {
                continue;
            }
            let is_dir = e.file_type().await.map_err(|e| io("reading the folder", e))?.is_dir();
            out.push(Entry { name, is_dir });
        }
        Ok(out)
    }

    async fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        match tokio::fs::read(self.resolve(path)?).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io("reading from the folder", e)),
        }
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<()> {
        let p = self.resolve(path)?;
        if let Some(parent) = p.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| io("writing to the folder", e))?;
        }
        // Whole or not at all: a sync client must never pick up half a file.
        let tmp = p.with_extension(format!("{}.tmp", ulid::Ulid::new()));
        tokio::fs::write(&tmp, data).await.map_err(|e| io("writing to the folder", e))?;
        tokio::fs::rename(&tmp, &p).await.map_err(|e| io("writing to the folder", e))
    }

    async fn delete(&self, path: &str) -> Result<()> {
        match tokio::fs::remove_file(self.resolve(path)?).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io("deleting in the folder", e)),
            _ => Ok(()),
        }
    }
}

pub struct WebDav {
    base: String,
    base_path: String,
    user: String,
    password: String,
    client: reqwest::Client,
    made: Mutex<HashSet<String>>,
}

impl WebDav {
    pub fn new(url: &str, user: &str, password: &str) -> Result<WebDav> {
        let mut base = url.trim().to_string();
        if !base.starts_with("http://") && !base.starts_with("https://") {
            return Err("the WebDAV address starts with https:// (or http://)".into());
        }
        if !base.ends_with('/') {
            base.push('/');
        }
        let base_path = url::Url::parse(&base).map_err(|e| format!("{base}: {e}"))?.path().to_string();
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .user_agent("axon")
            .build()
            .map_err(|e| e.to_string())?;
        Ok(WebDav { base, base_path, user: user.to_string(), password: password.to_string(), client, made: Default::default() })
    }

    fn request(&self, method: &str, rel: &str) -> reqwest::RequestBuilder {
        let method = reqwest::Method::from_bytes(method.as_bytes()).expect("a WebDAV method");
        let r = self.client.request(method, format!("{}{rel}", self.base));
        if self.user.is_empty() && self.password.is_empty() {
            r
        } else {
            r.basic_auth(&self.user, Some(&self.password))
        }
    }

    async fn send(&self, what: &str, r: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        // The error of reqwest names the address; the user's server is theirs to see.
        r.send().await.map_err(|e| format!("WebDAV {what}: {}", e.without_url()))
    }

    async fn failed(what: &str, r: reqwest::Response) -> String {
        let status = r.status();
        let hint = match status.as_u16() {
            401 | 403 => " (check the user name and password)",
            404 => " (no such folder)",
            507 => " (the storage is full)",
            _ => "",
        };
        let body: String = r.text().await.unwrap_or_default().chars().take(200).collect();
        format!("WebDAV {what}: HTTP {status}{hint} {body}").trim_end().to_string()
    }

    /// Makes the folders of `path`, from the vault's own down; the first time, also the
    /// folders above the vault that are missing (`/dav/` exists, `/dav/Axon/` may not).
    async fn folders(&self, path: &str) -> Result<()> {
        if !self.made.lock().unwrap().contains("") {
            let origin = &self.base[..self.base.len() - self.base_path.len()];
            let segments: Vec<&str> = self.base_path.split('/').filter(|s| !s.is_empty()).collect();
            for n in 1..segments.len() {
                let url = format!("{origin}/{}/", segments[..n].join("/"));
                let method = reqwest::Method::from_bytes(b"MKCOL").expect("a WebDAV method");
                let mut r = self.client.request(method, url);
                if !(self.user.is_empty() && self.password.is_empty()) {
                    r = r.basic_auth(&self.user, Some(&self.password));
                }
                // Above the vault: most are there already or not the user's to make.
                let _ = r.send().await;
            }
        }
        let parts: Vec<&str> = path.split('/').collect();
        let mut dirs = vec![String::new()];
        let mut cur = String::new();
        for p in &parts[..parts.len().saturating_sub(1)] {
            cur.push_str(p);
            cur.push('/');
            dirs.push(cur.clone());
        }
        for d in dirs {
            if self.made.lock().unwrap().contains(&d) {
                continue;
            }
            let r = self.send("making a folder", self.request("MKCOL", &d)).await?;
            // 405: there already; some servers redirect to the form with a slash.
            if !(r.status().is_success() || matches!(r.status().as_u16(), 301 | 302 | 405)) {
                return Err(Self::failed("making a folder", r).await);
            }
            self.made.lock().unwrap().insert(d);
        }
        Ok(())
    }
}

#[async_trait]
impl Remote for WebDav {
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let rel = if dir.is_empty() || dir.ends_with('/') { dir.to_string() } else { format!("{dir}/") };
        let body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/></d:prop></d:propfind>"#;
        let r = self
            .send(
                "listing",
                self.request("PROPFIND", &rel).header("Depth", "1").header("Content-Type", "application/xml; charset=utf-8").body(body),
            )
            .await?;
        if r.status().as_u16() == 404 {
            return Ok(vec![]);
        }
        if !r.status().is_success() {
            return Err(Self::failed("listing", r).await);
        }
        let xml = r.text().await.map_err(|e| format!("WebDAV listing: {}", e.without_url()))?;
        Ok(parse_multistatus(&xml, &format!("{}{rel}", self.base_path)))
    }

    async fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let r = self.send("reading", self.request("GET", path)).await?;
        if r.status().as_u16() == 404 {
            return Ok(None);
        }
        if !r.status().is_success() {
            return Err(Self::failed("reading", r).await);
        }
        Ok(Some(r.bytes().await.map_err(|e| format!("WebDAV reading: {}", e.without_url()))?.to_vec()))
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<()> {
        for first in [true, false] {
            let r = self
                .send("writing", self.request("PUT", path).header("Content-Type", "application/octet-stream").body(data.to_vec()))
                .await?;
            if r.status().is_success() {
                return Ok(());
            }
            if first && matches!(r.status().as_u16(), 403 | 404 | 409) {
                self.folders(path).await?;
                continue;
            }
            return Err(Self::failed("writing", r).await);
        }
        unreachable!()
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let r = self.send("deleting", self.request("DELETE", path)).await?;
        if r.status().is_success() || r.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(Self::failed("deleting", r).await)
        }
    }
}

fn percent_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", s.replace('+', "%2B")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// The entries of a 207 Multi-Status answer, whatever prefix its namespace has.
pub fn parse_multistatus(xml: &str, self_path: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let (mut href, mut is_dir, mut in_resp) = (String::new(), false, false);
    let mut i = 0;
    while let Some(off) = xml[i..].find('<') {
        let start = i + off + 1;
        let Some(end_off) = xml[start..].find('>') else { break };
        let tag = &xml[start..start + end_off];
        i = start + end_off + 1;
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or("").to_ascii_lowercase();
        match (local.as_str(), closing) {
            ("response", false) => {
                in_resp = true;
                href.clear();
                is_dir = false;
            }
            ("response", true) => {
                if in_resp && !href.is_empty() {
                    let path = percent_decode(href.trim());
                    let path = url::Url::parse(&path).map(|u| u.path().to_string()).unwrap_or(path);
                    let norm = |p: &str| p.trim_end_matches('/').to_string();
                    if norm(&path) != norm(self_path) {
                        if let Some(name) = path.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty()) {
                            out.push(Entry { name: name.to_string(), is_dir: is_dir || path.ends_with('/') });
                        }
                    }
                }
                in_resp = false;
            }
            ("href", false) if in_resp => {
                let end = xml[i..].find('<').map(|o| i + o).unwrap_or(xml.len());
                href = xml[i..end].to_string();
            }
            ("collection", false) if in_resp => is_dir = true,
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_is_read_whatever_the_namespace_prefix() {
        let xml = r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:">
<D:response><D:href>/dav/Axon/devices/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>
<D:response><D:href>/dav/Axon/devices/01j%20x/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>
<D:response><D:href>https://h.example/dav/Axon/devices/head.bin</D:href><D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat></D:response>
</D:multistatus>"#;
        let got = parse_multistatus(xml, "/dav/Axon/devices/");
        assert_eq!(got, [Entry { name: "01j x".into(), is_dir: true }, Entry { name: "head.bin".into(), is_dir: false }]);
        let xml = r#"<multistatus xmlns="DAV:"><response><href>/r/a.bin</href><propstat><prop><resourcetype/></prop></propstat></response></multistatus>"#;
        assert_eq!(parse_multistatus(xml, "/r/"), [Entry { name: "a.bin".into(), is_dir: false }]);
    }
}
