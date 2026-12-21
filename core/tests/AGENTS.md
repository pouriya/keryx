# core/tests

`script.rs` exercises the evaluator, operation policy, replay, approvals and script limits in
integration tests, chosen by the author. `client.rs` drives discovery and run checkpoints
through the archive, server claim and durable outbox.

Core behavior uses distinct integration cases for successful flows, boundary inputs and refusals.
Cover persistence, retries and concurrency when they affect the operation. Name each test for the
behavior it verifies and assert what the client or its caller observes, chosen by the author.

## ⚠️⚠️⚠️ KEEP THE COVERAGE TABLE BELOW UPDATED ⚠️⚠️⚠️

**EVERY CHANGE TO `core/src/` OR `core/tests/` ENDS WITH THE TABLE IN THIS FILE
MATCHING THE CODE. A CHANGE WITH A STALE TABLE IS NOT FINISHED.**

- **Run `make coverage`.** It runs the tests and rewrites the table between the
  markers. `make all` runs it too, so passing the gate leaves the table current.
- **`make coverage` first removes every workspace crate's old coverage build and profiles,
  chosen by the author.** Core and the server share `target/llvm-cov-target`, and the other's
  test binaries, built from older source, would count a changed file twice.
- **Never edit the numbers by hand.** If the numbers look wrong, fix the measurement.
- **Commit the table with the change that moved it.** A diff in this file is how a
  reviewer sees what the change did to coverage.

## Coverage

Lines measured by `cargo-llvm-cov`, per file and in total.

<!-- coverage:start -->
| File | Lines | Covered | Coverage |
|------|------:|--------:|---------:|
| `src/call.rs` | 173 | 98 | 56.65% |
| `src/client.rs` | 13862 | 9411 | 67.89% |
| `src/file.rs` | 88 | 85 | 96.59% |
| `src/graph.rs` | 907 | 753 | 83.02% |
| `src/mls.rs` | 1959 | 1643 | 83.87% |
| `src/protocol.rs` | 375 | 364 | 97.07% |
| `src/queue.rs` | 136 | 132 | 97.06% |
| `src/script.rs` | 416 | 398 | 95.67% |
| `src/seed.rs` | 98 | 87 | 88.78% |
| `src/ulid.rs` | 81 | 77 | 95.06% |
| `src/wrap.rs` | 104 | 99 | 95.19% |
| **Total** | **18199** | **13147** | **72.24%** |
<!-- coverage:end -->

## ⚠️ To do later, marked very important by the author

- **Cover the remaining 7%.** What the tests miss is mostly error paths that are hard to trigger,
  such as a failing random source or an MLS operation failing internally. They are not to be
  written off as untestable: find a way to reach each one. Run `make coverage` for the current
  numbers.
- **Run `core/` in WASM.** `make wasm` only compiles it, so nothing proves that it works there. Find
  a way to run these tests under a WASM runtime. Only an earlier throwaway `openmls` probe has run
  in WASM, under Node and not in a browser, and it did not include any of keryx's own code. **The
  author put it off until after the web client has started.** Decided so far: the tests stay
  exactly as they are and run on `wasm32-wasip1` under wasmtime. WASI is a different target from
  the browser's `wasm32-unknown-unknown`, so this proves keryx's code and its dependencies run in
  WASM, not the browser's own clock and random source. **Still to ask:** whether wasmtime runs them
  as cargo's runner program, which has to be installed, or as a library in dev-dependencies driven
  by a native test that builds the `.wasm` files itself, and whether the run joins `make all`.

## Rules

[server/tests/AGENTS.md](../../server/tests/AGENTS.md) binds this directory too: no unit
tests, public surface only, the naming scheme, and adding a test file for a module on
the closed list needs no approval.

**`client.rs` is covered by a scripted server in `client.rs`, chosen by the author.** A small
in-memory stand-in answers the client's requests and frames, builds real MLS commits and Welcomes
with core's own `Device`, and can drop, fail, delay or refuse anything on cue, so every retry, gap
and failure is driven by hand and counts in this table. The server's tests stay as the end-to-end
proof against a real `keryx serve`.
