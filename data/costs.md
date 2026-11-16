# Real-model spending

One row per acceptance run (crates/accept). Nothing else in this repository calls a paid service.

| when | service | scenarios | calls | input | output | USD | result |
|---|---|---|---|---|---|---|---|
| 2026-11-16 06:25 | deepseek/deepseek-flash | chat | 1 | 3401 | 13 | 0.0010 | passed |
| 2026-11-16 06:26 | deepseek/deepseek-flash | memory, wake, schedule | 10 | 38562 | 1760 | 0.0137 | passed |
