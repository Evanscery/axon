# Testing

## Offline, always

`cargo test` and `npm run check` call no model, no mail server and no network. What costs
money or needs an account is replaced by a stand-in that takes the real plugin's name and
provides the real capability, so the plugin under test cannot tell the difference:

| Stand-in | Where | Replaces |
|---|---|---|
| `FakeModel` | crates/testkit | the model gateway: scripted replies and tool calls |
| `FakeJudge` | crates/testkit | the judge: scripted probabilities |
| `FakeAgent` | crates/testkit | the agent: scripted run results, tool calls made as the run, a transcript |
| `Stub` | crates/testkit | any other plugin: closures answer its capabilities, every call is recorded |
| recorded HTTP exchanges | plugins/models tests | provider protocols (OpenAI-compatible, Anthropic, Gemini) |
| scripted HTTP server | plugins/judge tests | the Jev API on a local socket |
| IMAP and SMTP servers | plugins/mail-imap/tests/support | a mailbox on a local socket (LOGIN, AUTH PLAIN, and XOAUTH2 for both) |
| provider's sign-in | plugins/mail-imap/tests/mail_imap.rs | a mail provider's OAuth (consent page that agrees at once, PKCE checked, token and renewal, a withdrawn grant) on loopback (axum) |
| injected clock | plugins/scheduler (`Scheduler::with_clock`) | time |
| SIP registrar and phone | plugins/sip/tests/sip.rs | a phone service and the other party, with real SIP and RTP on loopback |
| devices syncing (folder, WebDAV) | crates/integration/tests/sync.rs | three kernels with the real memory and skills plugins through one temporary folder: a new vault, nothing readable in it, a wrong password refused, joining takes the vault's versions first, a removal and an edit carried both ways, the later of two edits winning on both, two snapshots and the early logs gone, a third device joining by recovery code with a new password; and two devices through a real WebDAV server in memory (dav-server), its folders made as needed, a wrong server password named |
| outside agents (ACP) | plugins/external-agent/tests/external.rs | the test binary is also a fake ACP agent it starts as a program: the tool per agent and its description, a banner on stdout skipped, read-only settings letting looking through and refusing edits and commands (reported), a follow-up in the same session, an unknown session named, edits allowed under `edit`, a task past its time cancelled, the program dying with its last stderr in the error and starting again with the next task |
| scripts (QuickJS) | plugins/script-host/tests/script.rs | a script's tools as capabilities (description, input), its event handler, `axon.call` only to allowed capabilities with the script as caller, a syntax error and a script turned off in `scripts.list`, a busy loop stopped at the time limit and a memory hog at the memory limit, the script working after both |
| ntfy and Telegram Bot API | plugins/notify-push/tests/push.rs | the two push services on loopback (axum): what is posted, urgency filter, a refusal tried again, finding the chat, a wrong token kept out of errors |
| stand-in sound system and line | plugins/audio-device/tests/audio.rs | the speaker and microphone (16 kHz, read and spoken into by the test) and the line's `call.monitor` |
| stand-in line, stand-in speech program | plugins/call-pipecat/tests/voice.rs | the `sip` plugin and the Python program, each end of the plugin's wire |
| Soniox, Fish and plugin ends | sidecars/call-pipecat/tests | the two speech services (WebSocket on loopback) and the plugin's end of the wire |

The speech program of calls is Python and has its own tests: `uv sync --frozen && uv run
--frozen pytest -q` in `sidecars/call-pipecat`. With `AXON_VOICE_PYTHON` set to that
environment's interpreter, `cargo test -p axon-call-pipecat` also starts the real program
and waits for it to get ready and ask its first question: the one test where the Rust and
the Python side of the wire meet. CI sets it on Linux and in a Windows job (`windows-calls`),
which also runs the line's tests there. No test reaches Soniox, Fish, a phone service or a
model; a call to a real number is a paid run and needs a go-ahead like any other.

The engine built into the app for calls (`call-pipecat` with `engine = "native"`, the one
Android uses) is tested like the speech program: `tests/native.rs` plays the plugin's end
of the pipe, Soniox and Fish as WebSockets on loopback, and runs the same calls as
`sidecars/call-pipecat/tests` (answered, placed, cut off, unreachable service), plus one
whole call through the plugin with a stand-in line and the scripted model. Offline, and
on the dev box.

MCP servers (`mcp-client`): `tests/mcp.rs` runs rmcp's own server over Streamable HTTP
on loopback (axum, dev-dependency only): tools registered and filtered, token sent,
calls, a tool's error and silence, the tool list changing, the server going away (tools
withdrawn) and coming back, settings that cannot work, a server that turns away a
wrong token, and the privacy mode by where the server is. Signing in (OAuth): the test
server also plays the authorization server (metadata, registration, a consent page that
agrees at once, the token); the test opens the sign-in page as a browser would, follows it
back to the plugin's loopback page, sees the server connect with the new token, the
tokens kept in the secret store, and the server connect again after a restart without
signing in. Programs over stdio are not
run in tests. The browser's way back (`axon_kernel::loopback`) is shared with mail
sign-ins and has its own test in the kernel.

The models inside the app (`axon-models-local`) are tested in two layers. Without the
`llama` feature the tests drive the plugin with a scripted engine and a loopback file
server: download, resume with a Range header, a damaged file, a 404, streaming, stopping
when the caller goes away, choosing. `cargo test -p axon-models-local --features llama`
also compiles llama.cpp (needs cmake and libclang, so CI only) and runs
`tests/engine.rs` against real files named by two variables: `AXON_LOCAL_GGUF` (any
model: load, limits, prefix reuse, stop, choose) and `AXON_LOCAL_CHAT_GGUF` (a chat model
that answers, calls a tool, reads the tool's result and picks the urgent mail). The CI job
`local-engine` runs both with stories260K and Qwen3.5 0.8B on the runner's CPU, and
`windows-calls` runs the first with the AVX2 flags the installer uses. Nothing is paid
for.

CI (.github/workflows/ci.yml) runs exactly this on every push to main, and on any branch
when started by hand (`gh workflow run ci.yml --ref <branch>`). The dev box builds inside
a memory limit (`tools/cargo-nice`) that the model gateway's dependencies can exceed, so
`axon-models`, `axon-host` and `axon-accept` are tested by CI: push the branch, start the
run, merge when it is green.

### The app end to end (tests/e2e)

The built UI in Chromium (Playwright), against the devserver: the real host with every
plugin, built without llama.cpp so it compiles on any machine. `tests/e2e/fake.mjs`
stands in for an OpenAI-compatible model (it echoes, and calls the `notes` tool when asked)
and for an MCP server with that tool, also behind a sign-in (`/locked/mcp`), all on
127.0.0.1. The tests go through the wizard
with "my own server", chat with streamed replies, connect the MCP server in Settings and
use its tool from the chat, sign in to the locked one through a real browser page,
switch the language, change an advanced setting and see it
kept, and reopen the chat to check it reads as written.

    cargo build -p axon-devserver && npm run build && npm run e2e

On a failure CI keeps the report and traces as the `e2e-report` artifact
(`npx playwright show-trace <trace.zip>`).

## Real models: only through `axon-accept`

`crates/accept` is the only code in the repository that spends money. It opens the same
host the apps open, sets it up with a real provider, and checks what the MVP promises.

```
cargo run -p axon-accept                      # the plan and the most it can cost; spends nothing
cargo run -p axon-accept -- --go --only chat  # the cheapest check first
cargo run -p axon-accept -- --go              # all of it
```

| Scenario | Cap (tokens) | Passes when |
|---|---|---|
| chat | 6 000 | the service answers through the gateway |
| memory | 12 000 | the model calls `memory.remember` and the fact is in the memory |
| wake | 24 000 | a mail is judged, the model is woken, and the user gets a notification in the model's own words |
| schedule | 14 000 | a task due in one minute fires and its run ends well |

Rules it enforces:

- Nothing is spent without `--go`.
- The budget (`--budget`, default: the sum of the chosen caps) is a hard stop. Tokens are
  counted as the gateway reports each call (`models.spent`); the process ends the moment
  the total passes the budget.
- Scenarios run cheapest first and stop at the first failure.
- The key comes from the environment (`--key-env`), is kept in memory, and is never
  written to disk. The data directory is temporary and removed afterwards.
- Every run adds a row to data/costs.md.

Order of preference for anything that needs a real model during development: work that
a subscription can do (reviewing output, writing fixtures) goes to the subscription;
provider-protocol acceptance needs a real API and uses DeepSeek's official service.

## Local models

The development machine cannot run them. A tiny GGUF only proves that the binding loads;
real Qwen, Gemma and Jev-style models get one smoke test on a real device.

## On a device

What only a device can show is listed in docs/DEVICE.md, with what to look at when it
fails. The app keeps a log (Settings, Advanced, Log) that can be copied out.
