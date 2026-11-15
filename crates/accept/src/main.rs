//! Acceptance against a real model service, inside a token budget.
//!
//! Every test in this repository is offline. This tool is the exception, and the only
//! one: it opens the same host the apps open, sets it up with a real provider, and walks
//! through what the MVP promises — a chat reply, a memory kept, a mail that wakes the
//! model and comes back as a notification the model wrote, a scheduled task.
//!
//!   axon-accept                      prints the plan and the most it can cost; spends nothing
//!   axon-accept --go                 runs it
//!   axon-accept --go --only chat     the cheapest check first
//!
//! The key is read from the environment (`--key-env`, default DEEPSEEK_API_KEY) and kept
//! in memory only. The budget is a hard stop: every call's tokens are counted as they are
//! reported, and the process ends the moment the total passes the budget. Each run adds a
//! row to data/costs.md.
//!
//! Scenarios stop at the first failure, so a broken setup costs one small call, not all.

use axon_host::{Host, Options};
use axon_kernel::{json, MemorySecrets, Value};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What one scenario may use at most, in tokens (input + output). The sum is the default budget.
const SCENARIOS: &[(&str, u64, &str)] = &[
    ("chat", 6_000, "one chat turn: the service answers through the gateway"),
    ("memory", 12_000, "a chat turn that must call a tool: the model keeps a fact, and it is in the memory afterwards"),
    ("wake", 24_000, "a mail arrives: the judge decides, the model is woken, and the user gets a notification the model wrote"),
    ("schedule", 14_000, "a task due in one minute fires and runs the model"),
];

struct Args {
    provider: String,
    main: Option<String>,
    light: Option<String>,
    base_url: Option<String>,
    key_env: String,
    budget: Option<u64>,
    only: Option<Vec<String>>,
    locale: String,
    price_in: f64,
    price_out: f64,
    costs: String,
    go: bool,
}

fn args() -> Result<Args, String> {
    let mut a = Args {
        provider: "deepseek".into(),
        main: None,
        light: None,
        base_url: None,
        key_env: "DEEPSEEK_API_KEY".into(),
        budget: None,
        only: None,
        locale: "en".into(),
        // USD per million tokens: deepseek-flash at peak hours, uncached (2026-11). Pass
        // your provider's.
        price_in: 0.30,
        price_out: 1.20,
        costs: "data/costs.md".into(),
        go: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match flag.as_str() {
            "--provider" => a.provider = value("--provider")?,
            "--main" => a.main = Some(value("--main")?),
            "--light" => a.light = Some(value("--light")?),
            "--base-url" => a.base_url = Some(value("--base-url")?),
            "--key-env" => a.key_env = value("--key-env")?,
            "--budget" => a.budget = Some(value("--budget")?.parse().map_err(|_| "--budget: a number of tokens")?),
            "--only" => a.only = Some(value("--only")?.split(',').map(|s| s.trim().to_string()).collect()),
            "--locale" => a.locale = value("--locale")?,
            "--price-in" => a.price_in = value("--price-in")?.parse().map_err(|_| "--price-in: USD per million tokens")?,
            "--price-out" => a.price_out = value("--price-out")?.parse().map_err(|_| "--price-out: USD per million tokens")?,
            "--costs" => a.costs = value("--costs")?,
            "--go" => a.go = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if let Some(only) = &a.only {
        if let Some(bad) = only.iter().find(|n| !SCENARIOS.iter().any(|(name, ..)| name == n)) {
            return Err(format!("no scenario named {bad}"));
        }
    }
    Ok(a)
}

/// Tokens counted so far, as the gateway reports each call.
#[derive(Default)]
struct Spent {
    calls: AtomicU64,
    input: AtomicU64,
    output: AtomicU64,
}

impl Spent {
    fn total(&self) -> u64 {
        self.input.load(Ordering::SeqCst) + self.output.load(Ordering::SeqCst)
    }
    fn usd(&self, a: &Args) -> f64 {
        (self.input.load(Ordering::SeqCst) as f64 * a.price_in + self.output.load(Ordering::SeqCst) as f64 * a.price_out) / 1e6
    }
}

struct Run {
    host: Arc<Host>,
    events: Arc<Mutex<Vec<Arc<axon_kernel::Event>>>>,
}

impl Run {
    async fn invoke(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        self.host
            .call("invoke", json!({ "capability": capability, "arguments": arguments }))
            .await
            .map_err(|e| format!("{capability}: {e}"))
    }

    /// Waits for an event that fits, among those seen since `from`.
    async fn wait(&self, from: usize, seconds: u64, fits: impl Fn(&axon_kernel::Event) -> bool) -> Option<Arc<axon_kernel::Event>> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        loop {
            if let Some(e) = self.events.lock().unwrap().iter().skip(from).find(|e| fits(e)) {
                return Some(e.clone());
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn mark(&self) -> usize {
        self.events.lock().unwrap().len()
    }

    async fn chat(&self, input: &str, budget: u64) -> Result<Value, String> {
        let result = self.invoke("agent.run", json!({ "kind": "chat", "input": input, "budget": budget })).await?;
        match result["end"].as_str() {
            Some("done") => Ok(result),
            end => Err(format!("the run ended {:?}: {}", end.unwrap_or("?"), result["error"].as_str().unwrap_or(""))),
        }
    }

    async fn notifications(&self) -> Result<Vec<Value>, String> {
        Ok(self.invoke("notify.list", json!({})).await?.as_array().cloned().unwrap_or_default())
    }
}

fn short(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 160 {
        format!("{}…", one.chars().take(160).collect::<String>())
    } else {
        one
    }
}

/// Runs one scenario; `Ok` carries what to show.
async fn scenario(run: &Run, name: &str, cap: u64) -> Result<String, String> {
    match name {
        "chat" => {
            let r = run.chat("Reply with one short sentence saying that you are ready.", cap).await?;
            let text = r["text"].as_str().unwrap_or_default();
            if text.trim().is_empty() {
                return Err("the reply is empty".into());
            }
            Ok(format!("reply: {}", short(text)))
        }
        "memory" => {
            let r = run.chat("Please remember this about me: I prefer meetings in the morning.", cap).await?;
            let called = r["steps"].as_array().is_some_and(|s| s.iter().any(|s| s["name"] == "memory.remember" && s["ok"] == true));
            let state = run.invoke("memory.state", json!({})).await?;
            let kept = state.to_string().to_lowercase().contains("morning");
            match (called, kept) {
                (true, true) => Ok(format!("the model called memory.remember; memory: {}", short(&state.to_string()))),
                (false, _) => Err(format!("the model did not call memory.remember; it said: {}", short(r["text"].as_str().unwrap_or_default()))),
                (true, false) => Err(format!("memory.remember was called but the fact is not in the memory: {}", short(&state.to_string()))),
            }
        }
        "wake" => {
            let text = "Dear tenant, the water in the whole building will be shut off tomorrow from 9:00 to 12:00 \
                        for an urgent pipe repair. Please store water in advance. Reply to this mail today if you \
                        need the plumber to enter your flat during that time. Building management";
            let item = json!({
                "kind": "mail", "id": "acceptance-1", "source": "acceptance",
                "ts": chrono::Utc::now().timestamp_millis(),
                "from": "Building management <office@building.example>",
                "title": "Water shut-off tomorrow 9:00-12:00, reply needed today",
                "text": text,
            });
            run.host
                .call("apply", json!({ "changes": [{ "id": "wake", "path": ["run_tokens"], "value": cap }] }))
                .await
                .map_err(|e| format!("apply: {e}"))?;
            run.invoke("wake.set_level", json!({ "level": "heightened" })).await?;
            let before = run.notifications().await?.len();
            let from = run.mark();
            let decision = run.invoke("wake.consider", item).await?;
            let action = decision["action"].as_str().unwrap_or("?").to_string();
            let judged = format!("judged {action} ({})", short(&decision["answers"].to_string()));
            match action.as_str() {
                "immediate" => {}
                "batch" => {
                    run.invoke("wake.flush", json!({})).await?;
                }
                _ => return Err(format!("{judged}: the model was not woken for a mail that needs an answer today")),
            }
            let ended = run
                .wait(from, 120, |e| e.topic == "wake.decided" && e.payload["item"]["id"] == "acceptance-1" && !e.payload["outcome"].is_null())
                .await
                .ok_or(format!("{judged}, but the run did not end within 120 s"))?;
            let outcome = ended.payload["outcome"].as_str().unwrap_or("?");
            let list = run.notifications().await?;
            if outcome != "notified" || list.len() <= before {
                return Err(format!("{judged}; the run ended {outcome:?} without a notification"));
            }
            // The newest is the model's; it must be its own words, not the mail passed through.
            let newest = list.iter().max_by_key(|n| n["ts"].as_i64().unwrap_or(0)).cloned().unwrap_or_default();
            let (title, body) = (newest["title"].as_str().unwrap_or_default(), newest["body"].as_str().unwrap_or_default());
            if body.trim().is_empty() || body.contains(text) {
                return Err(format!("{judged}; the notification is not the model's own text: {}", short(body)));
            }
            Ok(format!("{judged}; notification [{}] {}: {}", newest["urgency"].as_str().unwrap_or("?"), short(title), short(body)))
        }
        "schedule" => {
            let from = run.mark();
            let task = run
                .invoke(
                    "schedule.add",
                    json!({
                        "title": "Acceptance check",
                        "when": { "in": 1 },
                        "prompt": "Tell the user in one sentence that the scheduled acceptance check ran.",
                    }),
                )
                .await?;
            let id = task["id"].as_str().unwrap_or_default().to_string();
            run.wait(from, 90, |e| e.topic == "schedule.fired" && e.payload["id"] == id.as_str())
                .await
                .ok_or("the task did not fire within 90 s")?;
            let ended = run
                .wait(from, 120, |e| e.topic == "agent.run.finished" && e.payload["kind"] == "schedule")
                .await
                .ok_or("the task fired but its run did not end within 120 s")?;
            if ended.payload["end"] != "done" {
                return Err(format!("the scheduled run ended {}: {}", ended.payload["end"], ended.payload["error"]));
            }
            let told = ended.payload["steps"].as_array().is_some_and(|s| s.iter().any(|s| s["name"] == "notify.send" && s["ok"] == true));
            Ok(format!(
                "fired and ran; {}; it said: {}",
                if told { "the model notified the user" } else { "the model did not call notify.send" },
                short(ended.payload["text"].as_str().unwrap_or_default())
            ))
        }
        other => Err(format!("no scenario named {other}")),
    }
}

fn record(a: &Args, model: &str, names: &[&str], spent: &Spent, result: &str) {
    let fresh = !std::path::Path::new(&a.costs).exists();
    if let Some(dir) = std::path::Path::new(&a.costs).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&a.costs) else {
        eprintln!("could not write {}", a.costs);
        return;
    };
    if fresh {
        let _ = writeln!(file, "# Real-model spending\n\nOne row per acceptance run (crates/accept). Nothing else in this repository calls a paid service.\n");
        let _ = writeln!(file, "| when | service | scenarios | calls | input | output | USD | result |\n|---|---|---|---|---|---|---|---|");
    }
    let _ = writeln!(
        file,
        "| {} | {}/{} | {} | {} | {} | {} | {:.4} | {} |",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        a.provider,
        model,
        names.join(", "),
        spent.calls.load(Ordering::SeqCst),
        spent.input.load(Ordering::SeqCst),
        spent.output.load(Ordering::SeqCst),
        spent.usd(a),
        result
    );
}

#[tokio::main]
async fn main() {
    let a = match args() {
        Ok(a) => Arc::new(a),
        Err(e) => {
            eprintln!("{e}\nsee the top of crates/accept/src/main.rs");
            std::process::exit(2);
        }
    };
    let chosen: Vec<(&str, u64, &str)> =
        SCENARIOS.iter().copied().filter(|(name, ..)| a.only.as_ref().is_none_or(|o| o.iter().any(|n| n == name))).collect();
    let names: Vec<&str> = chosen.iter().map(|(n, ..)| *n).collect();
    let budget = a.budget.unwrap_or(chosen.iter().map(|(_, cap, _)| cap).sum());
    // The most it can cost: every token of the budget billed at the dearer of the two prices.
    let ceiling = budget as f64 * a.price_in.max(a.price_out) / 1e6;

    println!("service   {} (key from ${})", a.provider, a.key_env);
    for (name, cap, what) in &chosen {
        println!("  {name:<9} up to {cap:>6} tokens   {what}");
    }
    println!("budget    {budget} tokens, at most ${ceiling:.4} at ${}/${} per million tokens in/out", a.price_in, a.price_out);
    if !a.go {
        println!("\nnothing was spent. Add --go to run.");
        return;
    }
    let key = match std::env::var(&a.key_env) {
        Ok(k) if !k.trim().is_empty() => k,
        _ => {
            eprintln!("${} is not set", a.key_env);
            std::process::exit(2);
        }
    };

    let dir = std::env::temp_dir().join(format!("axon-accept-{}", std::process::id()));
    let options = Options { secrets: Some(Arc::new(MemorySecrets::default())), locale: Some(a.locale.clone()), ..Options::new(&dir) };
    let host = match Host::open(options).await {
        Ok(h) => Arc::new(h),
        Err(e) => {
            eprintln!("the host did not open: {e}");
            std::process::exit(1);
        }
    };
    let setup = json!({ "provider": a.provider, "api_key": key, "base_url": a.base_url, "main": a.main, "light": a.light });
    if let Err(e) = host.call("setup", setup).await {
        eprintln!("setup: {e}");
        std::process::exit(1);
    }
    let state = host.state();
    let model = state
        .plugins
        .iter()
        .find(|p| p.report.id == "models")
        .and_then(|p| p.config.pointer("/models/chat/model"))
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_string();
    println!("model     {model}\n");

    // The budget: counted as the gateway reports each call, and a hard stop.
    let spent = Arc::new(Spent::default());
    let events = Arc::new(Mutex::new(Vec::new()));
    {
        let (spent, events, a, model, names) = (spent.clone(), events.clone(), a.clone(), model.clone(), names.join(", "));
        let mut bus = host.subscribe("*");
        tokio::spawn(async move {
            while let Some(e) = bus.recv().await {
                if e.topic == "models.spent" {
                    spent.calls.fetch_add(1, Ordering::SeqCst);
                    spent.input.fetch_add(e.payload["usage"]["input"].as_u64().unwrap_or(0), Ordering::SeqCst);
                    spent.output.fetch_add(e.payload["usage"]["output"].as_u64().unwrap_or(0), Ordering::SeqCst);
                    if spent.total() > budget {
                        eprintln!("\nSTOPPED: {} tokens used, the budget is {budget}", spent.total());
                        record(&a, &model, &[names.as_str()], &spent, "stopped: over budget");
                        std::process::exit(3);
                    }
                }
                events.lock().unwrap().push(e);
            }
        });
    }

    let run = Run { host: host.clone(), events };
    let mut failed = None;
    for (name, cap, _) in &chosen {
        let before = spent.total();
        let outcome = scenario(&run, name, *cap).await;
        // Calls are reported just after they return; let the last one be counted.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let used = spent.total() - before;
        match outcome {
            Ok(shown) => println!("PASS {name:<9} {used:>6} tokens   {shown}"),
            Err(why) => {
                println!("FAIL {name:<9} {used:>6} tokens   {why}");
                failed = Some(*name);
                break;
            }
        }
    }
    host.close().await;
    let _ = std::fs::remove_dir_all(&dir);

    let result = match failed {
        None => "passed".to_string(),
        Some(name) => format!("failed at {name}"),
    };
    println!(
        "\n{result}: {} calls, {} input + {} output tokens, ${:.4}",
        spent.calls.load(Ordering::SeqCst),
        spent.input.load(Ordering::SeqCst),
        spent.output.load(Ordering::SeqCst),
        spent.usd(&a)
    );
    record(&a, &model, &names, &spent, &result);
    std::process::exit(if failed.is_some() { 1 } else { 0 });
}
