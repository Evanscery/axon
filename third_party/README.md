# Patched outside crates

Copies of published crates with a fix the release does not have yet, used through
`[patch.crates-io]` in the workspace's Cargo.toml. Each keeps its licence files. Drop a copy
(and its patch line) once a release has the fix.

## llama-cpp-4 0.12.0 (MIT OR Apache-2.0, https://github.com/eugenehp/llama-cpp-rs)

`src/fit.rs`: `fit_params` matched the status of `common_fit_params_one` against the
bindings' `COMMON_PARAMS_FIT_STATUS_*` constants as `u32`. bindgen makes those constants
`u32` on Linux and Android but `i32` with MSVC, so the crate did not compile for Windows.
Both sides are compared as `i64` now. Nothing else is changed; `benches/` and `tests/` of
the published crate are left out.
