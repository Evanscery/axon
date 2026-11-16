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
| IMAP and SMTP servers | plugins/mail-imap/tests/support | a mailbox on a local socket |
| injected clock | plugins/scheduler (`Scheduler::with_clock`) | time |

CI (.github/workflows/ci.yml) runs exactly this on every push to main, and on any branch
when started by hand (`gh workflow run ci.yml --ref <branch>`). The dev box builds inside
a memory limit (`tools/cargo-nice`) that the model gateway's dependencies can exceed, so
`axon-models`, `axon-host` and `axon-accept` are tested by CI: push the branch, start the
run, merge when it is green.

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
