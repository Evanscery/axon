# Reuse list

Code that already exists in the other projects on this machine. Look here (or run
`tools/have <keyword>`) before writing something new.

## NKNote — ~/projects/diary-editor (Tauri 2 + Rust core + Svelte 5, Android shipped)

- crates/core/src/crypto.rs — Argon2id key derivation, XChaCha20-Poly1305, recovery code. Use for encryption at rest.
- crates/core/src/sync.rs, crates/core/src/remote/ — serverless multi-device sync over dumb storage (folder, WebDAV, Google Drive). Taken into `plugins/sync` (crypto.rs, remote.rs; the round in lib.rs follows sync.rs with keyed records instead of Loro documents).
- crates/devserver — the core exposed over HTTP for browser development and Playwright tests. Pattern for crates/devserver here.
- src-tauri/ (gen/android, keystore.properties handling) — Android project, signing, compressed native lib.
- tests/e2e — Playwright two-instance browser tests.

## hotaru-call — ~/projects/hotaru-call (Pipecat voice calls)

- config.toml — vocabulary `[providers.<name>]` + `[models.<role>]` with fallback. The models plugin keeps it.
- server/models.py — build_llm / build_stt / build_classifier: dispatch on provider protocol; Vertex token cache and fallback model.
- server/reply.py — sentence splitter; EmotionJudge: how a Jev answer is used (`probabilities[choice] < min_probability` → ignore).
- server/stt.py, server/tts.py — Soniox and Fish services connecting in the background, stall net (FINALIZE after 1.2 s of silence).
- server/call.py — the pipeline and turn strategies. The Windows call sidecar is this, with the transport swapped.
  Taken into sidecars/call-pipecat/axon_voice: `stt.py` and `tts.py` (the background-connecting Soniox and Fish
  services, without push-to-talk), `call.py` (the pipeline, the one retry of a failed model request, speaking into
  a quiet line). Not taken: the browser transport (→ `transport.py`, 8 kHz frames over the plugin's loopback wire),
  the LLM services (→ `llm.py` asks the plugin, which calls `models.chat` role `call`), characters, emotions, memory.
- server/memory.py — table memory. Reference for the memory plugin.
- tests/ — fakes: FakeTTS, FakeClassifier, FakeClient (google-genai stream + 429), httpx.MockTransport.
- data/costs.md — spend ledger format (when | service | what | est. USD, budgets in the header).
- scripts/judge_bench.py — how to compare judge models on a fixed set (latency, agreement).
- Jev request/response: POST {base_url}/v1/systemone, body {model, state, questions:{name:{type:"choice", instructions, criteria:[…]}}}, reply {answers:{name:{choice, probabilities, confidence}}, usage}; retries on 429/529.

## watchmate — ~/projects/watchmate (Android, Kotlin)

- server/log_receiver.py — receives debug logs from the phone (Caddy /watchmate-log → 127.0.0.1:8110).
- app/ — accessibility service, notification listener, overlay: Android background-permission experience.

## dsh — @deepseek-ai/dsh (reference only; Node, cannot run on Android)

- `dsh --dump-config-schema` — entry / patch-list schema that the config layers follow.
- Plugin split worth copying: compaction, spill, session persistence, token meter, approval as separate plugins.

## Libraries taken in whole (licences checked)

- rmcp 3.10 (Apache-2.0) — the official Rust SDK of MCP; client side in `mcp-client`, its server side only in that plugin's tests.
- earshot 1.2 (MIT OR Apache-2.0) — voice activity detection in pure Rust, for call-pipecat's native engine.
- tokio-tungstenite 0.29 (MIT), rmp-serde 1.3 (MIT) — WebSockets and MessagePack for Soniox and Fish Audio in the native engine.
- oauth2 5.0 (MIT OR Apache-2.0) — signing in to mail accounts in the browser (PKCE), in `mail-imap`.
- chacha20poly1305 0.10, argon2 0.5, hkdf 0.12 (MIT OR Apache-2.0) — the sync vault's encryption, as NKNote has it; dav-server 0.12 (Apache-2.0) only in the sync plugin's tests.
- ACP (Agent Client Protocol, Apache-2.0) spoken directly in `plugins/external-agent/src/acp.rs` (JSON-RPC lines over stdio, the client methods a task needs). Not the `agent-client-protocol` crate: it brings its own async runtime (async-io, async-process) and turns on serde_json's `preserve_order` for the whole workspace.
- rquickjs 0.14 (MIT) with QuickJS-ng (MIT) — the JavaScript runtime of `script-host`, without its standard library (no file or network access).
- llama-cpp-4 0.12.0 (MIT OR Apache-2.0) with llama.cpp (MIT) — models inside the app; a patched copy in third_party/ (see its README).
