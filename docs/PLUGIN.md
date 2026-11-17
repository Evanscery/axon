# Writing an Axon plugin

Read this, `contracts/registry.toml`, the contract module for your domain in
`crates/contracts/src/`, and `plugins/wake/` (the reference plugin, with tests) before
writing anything.

## Rules

1. Before building anything run `tools/have <keyword>`. If the registry lists it, the
   code goes in the plugin that owns it. If a library does it, use the library.
2. A plugin depends on `axon-kernel` and `axon-contracts` only (`axon-testkit` as a
   dev-dependency). Never on another plugin. `tools/check-deps` enforces it.
3. Plugins talk in two ways, both JSON: bus events and capability calls. Types and names
   come from `crates/contracts`; a plugin never invents a name that is not in the
   registry under its own name (the kernel refuses to start it). What cannot be JSON
   (the audio of a call) goes through a byte stream, named in the registry the same way:
   its owner opens it, one other plugin takes the far end. Names known only while running
   (the tools of an MCP server) are a family: the manifest and the registry list
   `prefix.*`, the plugin registers names under it and takes them back with
   `ctx.withdraw`.
4. No test calls a real model, mail server or any network service. Use the fakes in
   `crates/testkit` (FakeJudge, FakeAgent, FakeModel, and `Stub` for any other plugin)
   or a scripted local server.
5. Builds on the dev box: `tools/cargo-nice test -p <crate>` (low priority, one job,
   inside a memory limit), one cargo command at a time. Crates that pull in the model
   gateway (`axon-models`, `axon-host`, `axon-accept`) may not fit in the limit; CI
   tests those.
6. Must build for Windows and Android (aarch64-linux-android): TLS is rustls, never
   OpenSSL / native-tls; no code that needs a shell or a
   subprocess. The one exception is a plugin whose work is a program beside the app
   (manifest `runtime: Sidecar`, e.g. `call-pipecat`): the code that starts the program
   sits behind `#[cfg(not(target_os = "android"))]` and the plugin still compiles for
   Android, where it either is not registered or, like `call-pipecat` (engine
   `native`), does the program's work in Rust inside the app. Such a plugin listens on
   loopback, hands the program a one-time token in its environment, and trusts only the
   connection that returns it; the program's files are embedded with `include_str!` and
   unpacked where the host says (`dir`).
   Native code compiled with the app (llama.cpp in `models-local`) is behind a cargo
   feature the host turns on; the plugin builds and tests without it. On Windows the
   build sets `/arch:AVX2` for every C/C++ dependency; on Android the NDK is reached
   through `tools/ndk-shim`, which replaces llama-cpp-sys-4's `-march=armv8.7a` with
   `armv8.2-a+dotprod` (minSdk 28).
7. Secrets (passwords, API keys) are never config values. Mark the field in the config
   schema `"x-secret" = true` and read it with `ctx.secret("<field>")`.
8. Text shown to the user or to the model comes from Fluent files:
   `locales/{en,zh-CN,ja}/<plugin>.ftl`, added at start with `ctx.i18n.load(…)`,
   read with `ctx.i18n.t(key, &[])`.
   All three languages are written, natively, not translated word for word.

## Layout

```
plugins/<name>/Cargo.toml        package axon-<name>
plugins/<name>/src/lib.rs        the Plugin impl; config.rs, db.rs … as needed
plugins/<name>/tests/<name>.rs   offline tests through a real Kernel
```

`Cargo.toml` copies `plugins/wake/Cargo.toml` (workspace versions; `rusqlite = { version
= "0.42", features = ["bundled"] }` only if the plugin stores anything).

## Kernel API (crate `axon_kernel`)

```rust
#[async_trait]
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> Manifest;
    /// Egress for this config (default: manifest().egress).
    fn egress(&self, config: &Value) -> Egress { … }
    async fn start(&self, ctx: Ctx) -> Result<()>;
    async fn stop(&self) -> Result<()> { Ok(()) }   // abort spawned tasks here
}

Manifest { name, version, provides: Vec<String>, emits: Vec<String>, requires: Vec<String>,
           streams: Vec<String>, egress: Egress, runtime: Runtime, config_schema: Value }   // Default::default()
Egress::{None, Service, UserEndpoint, ThirdParty}
//  Service: talks only to the service that already holds the data (the user's mail
//  server). UserEndpoint: an endpoint the user configured. ThirdParty: anything else.

Ctx (Clone):
  ctx.id                         // config entry id
  ctx.config_as::<T>()?          // typed config (T: Deserialize, #[serde(default)])
  ctx.secret("field")?           // Option<String>
  ctx.store                      // Store: .migrate("ns", &["CREATE TABLE …"])?, .with(|conn| …)?
  ctx.i18n                       // Arc<I18n>
  ctx.privacy                    // PrivacyMode
  ctx.provide(cap)?              // cap must be in manifest.provides (or a family `x.*` there)
  ctx.withdraw("mcp.notes.echo") // takes back one capability this instance provides
  ctx.emit(topic, payload)?      // topic must be in manifest.emits
  ctx.subscribe("mail.received") // Subscription; .recv().await -> Option<Arc<Event>>
  ctx.has("judge.decide")
  ctx.invoke("agent.run", json).await?            // -> Value
  ctx.invoke_following(cap, corr, json).await?    // same, tagged with a correlation id
  ctx.invoke_as(cap, json, sub, corr).await?      // callee sees caller "<ctx.id>:<sub>"
  ctx.i18n.load("<plugin>", &[("en", include_str!(…)), ("zh-CN", …), ("ja", …)])?
  ctx.open_stream(NAME, id, capacity)?            // -> End { tx, rx } of Vec<u8>; NAME must be in manifest.streams
  ctx.take_stream(NAME, id)                       // -> Option<End>: the far end, handed out once

FnCapability::new(NAME, "Description the model reads.", move |args: ArgType, cx: CallCx| {
    let inner = inner.clone();
    async move { Ok(serde_json::to_value(inner.do_it(args, &cx.caller).await?)?) }
})   // ArgType: Deserialize + JsonSchema; cx.caller is "agent:<kind>:<run>" for a model call

Error::{Config(String), InvalidArgs{capability, message}, Refused(String), …}, Error::plugin(e)
Event { id, ts, topic, source, corr, payload }
axon_kernel::envelope::now_ms()
```

Store tables are prefixed with the plugin name. Migrations are append-only: add a new
string to the list, never edit an old one.

## Config

One `#[derive(Serialize, Deserialize, JsonSchema)] #[serde(default)]` struct with a
`Default` that works out of the box. Every field carries
`#[schemars(extend("x-level" = "basic"))]` or `"advanced"`; the settings page is drawn
from this schema, and the doc comment is the field's help text. Add
`"x-evolvable" = true` only to fields the assistant may tune by itself, and
`"x-secret" = true` to secrets.

What `x-evolvable` means: the field can be changed through `config.evolve` (the settings
door, in the host) and nothing else can. Mark single fields, not a whole struct that also
holds a budget: in a map, the mark on a field of the value type gives the path
`levels.*.immediate`. A field the user set themselves is never changed, and a learned
value that makes a plugin fail to start is set aside by the kernel. A plugin that tunes
settings reads them with `config.get` and never writes a layer itself; the only one that
does so today is `reflect`, and its changes are proposals in a log the user can undo.

A capability offered to the model only in some kinds of run goes into the agent's `only`
list for that kind (`reflect.propose` is offered to reflection runs alone) and checks
the caller itself with `agent::caller_kind`.

## Tests

Start a real `Kernel` with the plugin and fakes, drive it through capabilities and
events, assert on results, emitted events and what the fakes recorded
(`plugins/wake/tests/wake.rs`). Name tests after the behaviour they pin down.

## When done

Set the plugin's rows in `contracts/registry.toml` to `implemented`; run
`cargo test -p axon-<name>`, `cargo test -p axon-kernel` and `tools/check-deps`.
