# Code review rules

The `kinda-reviewer` agent checks every feature round against these rules. The session that writes the code follows them too, so the review finds less.

Kinda runs on an ESP32-S31: RISC-V at 320 MHz, about 436 KB internal SRAM, a 16 MB PSRAM heap (slower), and code running from flash through a cache. Page turns must stay fast.

## Severity

- **Blocking**: fixed before the round is done.
- **Advisory**: fixed, or answered with a reason the user can read.

A finding takes the severity its rule gives. When a rule names "the page path", it means the code that runs on a page turn or a redraw: layout, shaping, rasterizing, drawing, frame building and the panel scan.

## Hot paths

The reviewer reads these in full when a change touches them, not only the diff, and applies group 3 there. A feature that adds a hot path adds it here.

- `Epd::scan_rewriting` and the row closure it runs (`fw/src/epd.rs`)
- The frame builder in `panel/`
- `Card::read` (`fw/src/sd.rs`)
- The UI loop in `fw/src/main.rs`
- Layout, shaping and the rasterizer in `ui/src/reader/` and `ui/src/fonts/`

## 1. Correctness and robustness

1.1 **No panics on outside data.** Data from files, the SD card, sensors or touch never reaches `unwrap()`, `expect()` or `slice[i]` that can fail. Return an error or skip the bad part. `expect("reason")` is only for real can't-happen cases, and the message says why. *Blocking.*

1.2 **Cap every size read from a file** before allocating for it: lengths, counts and sizes in EPUB, zip, font and JSON data. *Blocking.*

1.3 **No silent overflow or truncation.** Release builds wrap on overflow. Sizes and coordinates that can go below zero or past their limit use `saturating_*` or `checked_*`. A narrowing `as` cast uses `try_from` or has a comment saying why the value fits. *Blocking for values from outside, advisory otherwise.*

1.4 **A save never loses data.** A failed read never leads to writing defaults over the file. A write to `/.kinda/` leaves the old file or the new one after a power cut (write a temporary file, then rename). *Blocking.*

1.5 **Errors aren't thrown away silently.** `let _ =` and `.ok()` on a `Result` either handle the error, log it, or say why it's safe, preferably as `#[expect(clippy::let_underscore_must_use, reason = "...")]`. *Advisory.* The lint enforces `let _ =`.

1.6 **Code that must run never goes inside `log!`, `assert!` or `debug_assert!` arguments.** `log` skips its arguments when the level is off, and `debug_assert!` skips them in release. *Blocking.*

1.7 **Input applies to the screen the user saw.** Taps and keys queued during a panel update or a closing dialog are dropped if the screen changed. *Blocking.*

1.8 **No catch-all `_ =>` on Kinda's own enums.** List the variants, so a new variant fails the build where it needs handling. Other crates' enums may use `_` with `#[expect(clippy::wildcard_enum_match_arm, reason = "...")]` on the function or on a `match` statement. *Advisory.*

1.9 **Hardware is left safe on every way out**: error, early return or panic. That means panel high voltage off, frontlight off, SD unmounted. *Blocking.*

## 2. Memory

2.1 **No allocation per pixel, glyph or line in the page path.** Keep buffers in a struct and reuse them; `clear()` keeps the capacity. *Blocking in the page path, advisory elsewhere.*

2.2 **Hot data and DMA buffers go in internal SRAM; big or cold data goes in PSRAM.** A new large static in SRAM states its size in a comment. *Blocking for a DMA buffer or scan-loop data in PSRAM, advisory otherwise.*

2.3 **Big values stay off the stack.** Use a `Box`, a static or a reference. `Box::new([..])` and `StaticCell::init([..])` build the value on the stack first: use `vec![..].into_boxed_slice()` or `ConstStaticCell`. *Blocking above 4 KB in an Embassy task, advisory otherwise.*

2.4 **Every cache or growing list has a byte or item limit** and says what happens when it's full. *Blocking.*

2.5 **Fixed-size `heapless` types when the maximum is known and small.** A push onto a full one is handled (1.5). *Advisory.*

## 3. Performance

3.1 **A speed claim comes with numbers**: before and after, from the device log's `drawn in N ms` or a host benchmark such as `glyph_bench`. If neither could run, the report says so. Other page-path changes report their draw time. *Blocking for a change made for speed, advisory for other page-path changes.*

3.2 **No hidden copies.** `clone()`, `to_vec()`, `to_string()`, `collect()` and owned `Vec`/`String` parameters copy data; borrow `&[T]` and `&str` instead. *Blocking in the page path, advisory elsewhere.*

3.3 **Work that gives the same answer isn't redone each draw**: layout, shaping, measuring, parsing, decoding. Keep the result and redo it when the inputs change. *Blocking in the page path.*

3.4 **Inner loops stay lean.** No bounds-checked `slice[i]` (use iterators, `chunks`, `as_chunks`), no `dyn` calls, no per-pixel embedded-graphics drawing (fill rows or rectangles), no division by a variable. *Blocking in per-pixel and per-glyph loops, advisory elsewhere.*

3.5 **No logging in hot loops.** One line per draw is fine. *Blocking.*

3.6 **A firmware setting change is measured.** A change to the esp-hal pin, the `esp_hal::init` config, the build profile, rustflags, linker arguments or the flash speed reports the boot CPU and flash speed and the page draw time, before and after. *Blocking.*

3.7 **`fw/` hot paths are read in full** (see Hot paths). Any slowdown there is *blocking*.

3.8 **Hot code goes in RAM (`#[ram]`) only where measured faster**, with its SRAM size noted. *Advisory.*

## 4. Embedded and async

4.1 **No long blocking calls in async tasks**: busy-waits, `delay_ms`, esp-hal `Blocking` drivers. Use the async driver or `Timer::after(..).await`. A short blocking call states its duration in a comment. *Blocking.* Known exception today: the SD driver (`fw/src/sd.rs`), pending the `fw/` performance audit.

4.2 **Every `unsafe` block has a `// SAFETY:` comment** saying why it's sound. *Blocking.* The lint enforces it.

4.3 **A buffer is never touched while DMA uses it.** Where DMA uses PSRAM, write the cache back first. *Blocking.*

4.4 **Tasks share state only through Embassy `Signal`, `Channel` or `Mutex`.** Each channel has a fixed size and a full policy (drop the oldest, or wait). *Blocking.* Known exception, accepted by the user on 2026-12-12: the per-phase handover between core 0 and core 1 during a panel update (`fw/src/core1.rs`, `kinda_panel::handshake`) uses atomics, because a `Signal` wakes through an interrupt and the handover must land within µs of the scan's start. Between updates core 1 sleeps on a `Signal`. The handshake's host tests, the timeout and the one-core fallback keep it safe.

4.5 **Every hardware wait has a timeout and an error path**: SD ready, I2C, panel busy. Power sequences follow the datasheet order, named in a comment. *Blocking.*

## 5. Tests

5.1 **New logic gets a host test** (a branch, a loop, a parser, math). In `fw/`, logic that can move to a host crate moves there, as `panel/` did; the rest states how it was checked. *Blocking in `ui/`, `panel/`, `sim/`; advisory in `fw/`.*

5.2 **Every bug fix comes with a test that fails without the fix.** *Blocking where the host can reproduce the bug.*

5.3 **Parsers of outside data are tested with truncated, oversized and garbage input**, expecting an error, not a panic or a huge allocation. *Blocking.*

5.4 **Tests assert results, not private structure**, and use no timing or sleeps. *Advisory.*

5.5 **The user's exercise tests are their spec.** Never edit, delete, un-ignore or weaken a test in `statusbar/`, `ruled/`, `stats/` or `glyphcache/` without the user's yes. *Blocking.*

## 6. Readability and API

6.1 **Comments say why** (a reason, a measurement, a datasheet), in plain words. Public items whose use isn't obvious get `///` docs. *Advisory.*

6.2 **Numbers in logic are named consts, and names carry units**: `_ms`, `_px`, `_mv`, `_pct`. *Advisory.*

6.3 **Types rule out wrong values**: enums over bool flags and magic integers, newtypes where mixing two kinds is a real risk, the smallest visibility that works. *Advisory.*

6.4 **Idiomatic Rust**: iterators, `?`, `let ... else`. The reviewer explains why a change is idiomatic, because the user is learning Rust. *Advisory.*

6.5 **Functions over 100 lines or files over about 800 get a second look.** Suggest a split only where it makes the code clearer. *Advisory.*

## 7. Lints

The build enforces these, in `[workspace.lints.clippy]` in the root `Cargo.toml` and `[lints.clippy]` in `fw/Cargo.toml` (keep the two the same):

- deny: `undocumented_unsafe_blocks`, `let_underscore_must_use`, `unwrap_used`, `allow_attributes_without_reason`
- warn: `wildcard_enum_match_arm`, `large_stack_arrays`, `too_many_lines`, `redundant_clone`, `needless_pass_by_value`

Clippy must finish with no warnings. Allow a lint only with `#[expect(lint, reason = "...")]` on the smallest item that holds it, never a bare `#[allow]`.

The reviewer also runs these on the lines the change added, and reports each hit with the severity its rule gives: `indexing_slicing` (1.1, 3.4), `cast_possible_truncation`, `cast_possible_wrap`, `cast_sign_loss` (1.3), `expect_used` (1.1), `large_types_passed_by_value` (2.3), and `pedantic` (6.4, advisory). They aren't enforced because the existing code has hundreds of correct hits.

## The user's exercises

Reviews of the user's own exercise code (see `Kinda exercises.md` in the vault) give comments only, never fixed code.
