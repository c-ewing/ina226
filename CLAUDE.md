# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A `no_std` Rust driver crate (`ina226`) for the Texas Instruments INA226 current/voltage/power monitor, built on `embedded-hal` 1.0's blocking `I2c` trait and, optionally, `embedded-hal-async` 1.0's `I2c` trait. The whole implementation lives in `src/lib.rs`; there is no `src/` module tree. `ina226.pdf` in the repo root is the TI datasheet (SBOS547C) — register addresses, bit layouts, and calibration equations should be checked against it, not assumed.

## Commands

```sh
cargo test                                                  # unit tests + integration tests, default (sync only) feature
cargo test --features sync,async                            # same, with both sync and async compiled together
cargo test --no-default-features --features async            # async-only, catches sync-only assumptions
cargo test <test_name>                                      # run a single test by name (substring match); sync/async variants are suffixed _sync/_async
cargo clippy --all-targets --features sync,async             # lint; this crate is kept clippy-clean
cargo fmt -- --check                                        # the maybe_async_cfg-annotated impl blocks and attributes drift out of formatting easily — check before committing
cargo doc --no-deps --features sync,async                    # crate has #![deny(missing_docs)] — this must build cleanly, and AsyncIna226 only exists under `async`
cargo build --target thumbv7em-none-eabihf --no-default-features --features sync   # verify no_std/no-libstd compilation, sync
cargo build --target thumbv7em-none-eabihf --no-default-features --features async  # same, async
```

`cargo test` alone does not prove the crate is `no_std`-clean, since the test harness links `std`. Always cross-check non-trivial `src/lib.rs` changes — especially anything touching floating point or formatting — with the `thumbv7em-none-eabihf` build, under **both** the `sync` and `async` features; that target is already installed via rustup in this environment. Also check the `sync`/`async` feature combinations independently (not just `--features sync,async`): a change can compile fine with both enabled yet be wrong under one alone, since `maybe_async_cfg` generates the two variants from a single source.

## Architecture

**Sync and async are one source, expanded by `maybe-async-cfg`, not two hand-maintained copies.** The `Ina226` struct and all its inherent `impl` blocks are written once in `src/lib.rs` as `async fn`/`.await`, annotated with `#[maybe_async_cfg::maybe(idents(...), sync(feature = "sync"), async(feature = "async"))]`. That macro expands each annotated item into two concrete items — `Ina226Sync`/`Ina226Async`, with `.await` stripped from the sync copy — gated behind the `sync`/`async` Cargo features respectively (`sync` is on by default; either or both may be enabled at once, since they're distinct generated types with no name collision). `Ina226` and `AsyncIna226` are plain type aliases to whichever generated type its feature enables. Modeled after [c-ewing/dacx0501](https://github.com/c-ewing/dacx0501).
- When editing an existing method or adding a new one to the driver, edit the single `async fn` source once; do not hand-write a second sync/async copy.
- The trait bound `I2C: I2c` inside a `maybe_async_cfg`-annotated `impl` block refers to a plain, unimported identifier `I2c` that only resolves after macro expansion (to `embedded_hal::i2c::I2c as I2cSync` or `embedded_hal_async::i2c::I2c as I2cAsync`, aliased at the top of the file) — pass `I2c` in that block's `idents(...)` list or it won't be renamed and both variants will fail to compile.
- Every reference to the type `Ina226` inside such a block (including in `Self`-adjacent return types like `Result<Ina226<I2C, Calibrated>, ...>`) needs `Ina226` present in that same `idents(...)` list for the same reason.
- Non-async helper functions (e.g. a plain constructor) can coexist in the same annotated `impl` block as `async fn`s — the macro only rewrites `async`/`.await`; it passes plain `fn`s through untouched.
- `tests/calibration.rs` mirrors this: each test is one `async fn` annotated with `idents(Ina226(sync, async = "AsyncIna226")), sync(feature = "sync", inner(test)), async(feature = "async", inner(tokio::test))`, expanding into a blocking `#[test]` and an async `#[tokio::test]` against the same `embedded-hal-mock` expectations. Add new integration tests this way rather than writing separate sync/async test functions by hand.
- If neither `sync` nor `async` is enabled, a `compile_error!` at the top of `src/lib.rs` fails the build immediately rather than silently compiling a near-empty crate.

**Typestate calibration is the central design decision.** The INA226's Current and Power registers read back as zero until its Calibration Register has been programmed from a shunt resistance and expected max current (datasheet §6.5). Rather than expose that as a runtime `Option`/error on every scaled reading, the driver encodes it in the type:

- `Ina226<I2C, Uncalibrated>` (the default) exposes raw register access and configuration only.
- `Ina226<I2C, Calibrated>` — reached only via `Ina226::calibrate()`, which consumes the `Uncalibrated` driver — additionally exposes `current_amps()` and `power_watts()`.
- `Uncalibrated` and `Calibrated` both implement a private `sealed::CalibrationState` trait, so no other type can be substituted as the state parameter.
- Raw register accessors (shunt/bus voltage, power/current raw registers, the raw calibration register, mask/enable, alert limit, IDs) live in a single `impl<I2C: I2c, S: sealed::CalibrationState> Ina226<I2C, S>` block and are available in **every** state — "raw access always works" is a hard invariant here, not an implementation detail. Don't move any of those methods into the state-specific `impl` blocks.
- `calibrate()` returns `Result<Ina226<I2C, Calibrated>, (Self, Error<I2C::Error>)>` — on failure it hands the `Uncalibrated` driver back alongside the error rather than dropping the I2C peripheral. Preserve this shape in any similar fallible-transition method; don't simplify it to just returning `Error<I2C::Error>`, since that would strand the caller's I2C bus.
- `set_calibration_raw()` deliberately does **not** change the typestate — writing an arbitrary register value doesn't tell the driver what `current_lsb`/`power_lsb` to use, so it can't unlock the scaled getters. Only `calibrate()`/`recalibrate()` (which compute and store those LSBs alongside the register write) can.

**Register field decoding is infallible by construction, not by convention.** `Avg`, `ConversionTime`, and `Mode` are all 3-bit Configuration Register fields with exactly 8 defined values; their `From<u8>` impls mask with `& 0b111` and match all 8 patterns, with an `unreachable!()` fallback arm required only because the compiler can't see that the mask bounds the input — this is intentionally different from returning `Option`/`Result` from a decode that can never actually fail. If a register field is ever added where not all bit patterns are valid, don't force it into this same infallible pattern — that would just move the dead-`Option` problem the codebase is deliberately avoiding into a silent wrong answer instead.

**Numeric type is `f32`, not `f64`, throughout** (shunt/bus voltage, current, power, calibration inputs, and the `current_lsb`/`power_lsb` stored in `Calibrated`). This targets real Cortex-M parts, whose FPUs (when present at all) are almost always single-precision; `f64` would silently force software-emulated double-precision math. Keep new scaled-value code in `f32`.

Calibration-register math (`compute_calibration`) rounds via `+ 0.5` before an `as u16` cast rather than `.round()`, because `f32::round()` requires `std`/`libm` and isn't available in `core`. This only works because the value being rounded is always positive (both inputs are checked `> 0.0` first) — if similar rounding is ever needed on a value that isn't provably non-negative, this trick does not generalize.

## Testing

- `src/lib.rs` unit tests cover the pure calculation and bit-decoding functions (`compute_calibration`, `Configuration` register round-tripping) without any I2C involved.
- `tests/calibration.rs` is an `embedded-hal-mock`-based integration test that drives the full `Ina226`/`AsyncIna226` API against a mock I2C bus, checked against the datasheet's Table 6-1 worked example; see the `maybe-async-cfg` note in Architecture for how each test covers both sync and async from one source. Note `Mock` is `Arc<Mutex<_>>`-backed internally — the idiomatic pattern (used in every test there) is to `.clone()` the mock before moving the original into the driver, then call `.done()` on the clone afterward to assert all expected transactions were consumed. This is also why the driver has no `destroy()`/"give the I2C back" method — it isn't needed for testing or otherwise, so don't add one without a concrete need.
