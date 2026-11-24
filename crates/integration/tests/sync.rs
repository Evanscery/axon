//! Devices that sync (plugin sync) through one folder: each its own kernel with the real memory and
//! skills plugins, the folder a temporary directory. Nothing leaves the machine.

use axon_contracts::memory::{self, State};
use axon_contracts::skills;
use axon_contracts::sync::{self, Connected, Problem, Round, Status};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{Kernel, Layer, MemorySecrets, Store};
use axon_sync::Sync;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let p = std::env::temp_dir().join(format!("axon-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn device(folder: &Path, name: &str) -> Kernel {
    let k = Kernel::builder()
        .store(Store::memory().unwrap())
        .secrets(Arc::new(MemorySecrets::default()))
        .plugin(axon_memory::Memory::default)
        .plugin(axon_skills::Skills::default)
        .plugin(Sync::default)
        .build()
        .unwrap();
    let text = format!(
        "[[entry]]\nid = \"memory\"\nname = \"memory\"\n[[entry]]\nid = \"skills\"\nname = \"skills\"\n\
         [[entry]]\nid = \"sync\"\nname = \"sync\"\n[entry.config]\nstorage = \"folder\"\nfolder = '{}'\ndevice_name = \"{name}\"\nminutes = 0\n",
        folder.display()
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    let sync = reports.iter().find(|r| r.id == "sync").unwrap();
    assert_eq!(serde_json::to_value(sync.egress).unwrap(), "none", "a folder stays on the device");
    k
}

async fn remember(k: &Kernel, args: Value) {
    k.invoke(memory::REMEMBER, args, "agent:chat:1").await.unwrap();
}

async fn texts(k: &Kernel) -> Vec<String> {
    let s: State = serde_json::from_value(k.invoke(memory::STATE, json!({}), "ui").await.unwrap()).unwrap();
    s.profile.iter().chain(&s.notes).map(|e| e.text.clone()).collect()
}

async fn skill(k: &Kernel, name: &str) -> Option<String> {
    k.invoke(skills::READ, json!({ "name": name }), "ui").await.ok().map(|v| v["body"].as_str().unwrap().to_string())
}

async fn write_skill(k: &Kernel, name: &str, body: &str) {
    let args = json!({ "name": name, "action": "save", "description": "When mail needs sorting", "body": body });
    k.invoke(skills::WRITE, args, "agent:chat:1").await.unwrap();
}

async fn now(k: &Kernel) -> Round {
    serde_json::from_value(k.invoke(sync::NOW, json!({}), "ui").await.unwrap()).unwrap()
}

async fn status_of(k: &Kernel) -> Status {
    serde_json::from_value(k.invoke(sync::STATUS, json!({}), "ui").await.unwrap()).unwrap()
}

async fn connect(k: &Kernel, password: &str, recovery: Option<&str>) -> Result<Connected, String> {
    let args = json!({ "password": password, "recovery": recovery });
    k.invoke(sync::CONNECT, args, "ui").await.map(|v| serde_json::from_value(v).unwrap()).map_err(|e| e.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn devices_settle_on_the_same_memory_and_skills_through_a_folder() {
    let dir = Dir::new("folder");
    let a = device(&dir.0, "Desk").await;
    let b = device(&dir.0, "Phone").await;

    remember(&a, json!({ "text": "Drinks tea, not coffee." })).await;
    write_skill(&a, "triage", "1. Read the sender.").await;
    remember(&b, json!({ "target": "notes", "text": "Answers in Japanese to the landlord." })).await;

    let made = connect(&a, "correct horse", None).await.unwrap();
    assert!(made.created);
    let code = made.recovery.unwrap();
    assert_eq!(now(&a).await, Round { pushed: 2, pulled: 0 });
    let vault = std::fs::read_to_string(dir.0.join("vault.json")).unwrap();
    assert!(!vault.contains("tea"));
    for f in walk(&dir.0) {
        let bytes = std::fs::read(&f).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("tea"), "{f:?} is not sealed");
    }

    assert!(connect(&b, "wrong horse", None).await.unwrap_err().contains("wrong password"));
    assert!(!connect(&b, "correct horse", None).await.unwrap().created);
    // Joining: the vault's first, then what only this device had.
    assert_eq!(now(&b).await, Round { pushed: 1, pulled: 2 });
    assert_eq!(now(&a).await, Round { pushed: 0, pulled: 1 });
    for k in [&a, &b] {
        let mut t = texts(k).await;
        t.sort();
        assert_eq!(t, ["Answers in Japanese to the landlord.", "Drinks tea, not coffee."]);
        assert_eq!(skill(k, "triage").await.as_deref(), Some("1. Read the sender."));
    }
    // Nothing changed: nothing to write.
    assert_eq!(now(&b).await, Round::default());

    // A removal on one, an edit on the other.
    remember(&a, json!({ "action": "remove", "old": "tea" })).await;
    write_skill(&b, "triage", "1. Read the sender.\n2. Flag invoices.").await;
    now(&a).await;
    now(&b).await;
    now(&a).await;
    for k in [&a, &b] {
        assert_eq!(texts(k).await, ["Answers in Japanese to the landlord."]);
        assert_eq!(skill(k, "triage").await.as_deref(), Some("1. Read the sender.\n2. Flag invoices."));
    }

    // Both change the same skill: the later round wins everywhere.
    write_skill(&a, "triage", "A's way").await;
    write_skill(&b, "triage", "B's way").await;
    now(&a).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    now(&b).await;
    now(&a).await;
    assert_eq!(skill(&a, "triage").await.as_deref(), Some("B's way"));
    assert_eq!(skill(&b, "triage").await.as_deref(), Some("B's way"));

    // Enough rounds on A for two snapshots: the logs before the first go.
    for i in 0..100 {
        remember(&a, json!({ "target": "notes", "text": format!("Note {i}.") })).await;
        now(&a).await;
        if i % 6 == 5 {
            remember(&a, json!({ "target": "notes", "action": "remove", "old": format!("Note {i}.") })).await;
        }
    }
    now(&a).await;
    let a_dir = std::fs::read_dir(dir.0.join("devices")).unwrap().map(|e| e.unwrap().path()).find(|p| p.join("snap").exists()).unwrap();
    assert!(!a_dir.join("log/0000000001.bin").exists(), "compacted away");

    // A third device, joined with the recovery code and a new password, gets it all.
    let c = device(&dir.0, "Laptop").await;
    assert!(!connect(&c, "new password", Some(&code)).await.unwrap().created);
    now(&c).await;
    let mut want = texts(&a).await;
    want.sort();
    let mut got = texts(&c).await;
    got.sort();
    assert_eq!(got, want);
    assert_eq!(got.len(), 1 + 100 - 16);
    assert_eq!(skill(&c, "triage").await.as_deref(), Some("B's way"));
    // The new password is the vault's now.
    assert!(connect(&b, "correct horse", None).await.is_err());

    let status: Status = serde_json::from_value(c.invoke(sync::STATUS, json!({}), "ui").await.unwrap()).unwrap();
    assert!(status.connected && status.error.is_none());
    assert_eq!(status.collections, ["memory", "skills"]);
    let mut names: Vec<_> = status.devices.iter().map(|d| d.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Desk", "Phone"]);
    // A failed joining is kept with what kind of trouble it is.
    assert_eq!(status_of(&b).await.problem, Some(Problem::WrongPassword));
    // The storage emptied under the vault: said so, and this device may build it anew.
    std::fs::remove_dir_all(&dir.0).unwrap();
    std::fs::create_dir_all(&dir.0).unwrap();
    assert!(c.invoke(sync::NOW, json!({}), "ui").await.is_err());
    let st = status_of(&c).await;
    assert_eq!((st.connected, st.problem), (false, Some(Problem::VaultGone)));
    assert!(connect(&c, "fresh start", None).await.unwrap().created);
    assert_eq!(status_of(&c).await.problem, None);
    for k in [a, b, c] {
        k.stop().await;
    }
}

fn walk(p: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(p).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// A WebDAV server in memory, behind a user name and password.
async fn webdav() -> String {
    use axum::extract::Request;
    use axum::response::IntoResponse;
    let dav = dav_server::DavHandler::builder()
        .filesystem(dav_server::memfs::MemFs::new())
        .locksystem(dav_server::fakels::FakeLs::new())
        .build_handler();
    let app = axum::Router::new().fallback(move |req: Request| {
        let dav = dav.clone();
        async move {
            // ann:pw
            if req.headers().get("authorization").and_then(|v| v.to_str().ok()) != Some("Basic YW5uOnB3") {
                return axum::http::StatusCode::UNAUTHORIZED.into_response();
            }
            dav.handle(req).await.into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/dav/Axon", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn webdav_device(url: &str, password: &str) -> Kernel {
    let secrets = Arc::new(MemorySecrets::default());
    axon_kernel::SecretStore::set(&*secrets, "sync/webdav_password", password).unwrap();
    let k = Kernel::builder()
        .store(Store::memory().unwrap())
        .secrets(secrets)
        .plugin(axon_memory::Memory::default)
        .plugin(axon_skills::Skills::default)
        .plugin(Sync::default)
        .build()
        .unwrap();
    let text = format!(
        "[[entry]]\nid = \"memory\"\nname = \"memory\"\n[[entry]]\nid = \"skills\"\nname = \"skills\"\n\
         [[entry]]\nid = \"sync\"\nname = \"sync\"\n[entry.config]\nstorage = \"webdav\"\nwebdav_url = \"{url}\"\nwebdav_user = \"ann\"\nminutes = 0\n"
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    let sync = reports.iter().find(|r| r.id == "sync").unwrap();
    assert_eq!(serde_json::to_value(sync.egress).unwrap(), "user-endpoint", "a server on this machine");
    k
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn devices_sync_through_a_webdav_server() {
    let url = webdav().await;
    let a = webdav_device(&url, "pw").await;
    let b = webdav_device(&url, "pw").await;
    remember(&a, json!({ "text": "Drinks tea, not coffee." })).await;
    // Folders on the server are made as needed, from the vault's own down.
    assert!(connect(&a, "correct horse", None).await.unwrap().created);
    assert_eq!(now(&a).await, Round { pushed: 1, pulled: 0 });
    connect(&b, "correct horse", None).await.unwrap();
    assert_eq!(now(&b).await, Round { pushed: 0, pulled: 1 });
    assert_eq!(texts(&b).await, ["Drinks tea, not coffee."]);

    let wrong = webdav_device(&url, "nope").await;
    let err = connect(&wrong, "correct horse", None).await.unwrap_err();
    assert!(err.contains("401") && err.contains("user name and password"), "{err}");
    for k in [a, b, wrong] {
        k.stop().await;
    }
}
