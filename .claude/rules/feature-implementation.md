# Feature implementation

These rules apply to every new feature or milestone in Kinda (firmware, `kinda-ui`, `kinda-sim`).

1. Run the implementation in its own sub-session, not in the session the user is talking to. That session only orchestrates: it writes the brief, follows progress and checks the result.
2. When the first round of implementation builds and its tests pass, the sub-session starts a fresh subagent to review the change. The review covers code quality and performance, and it reads the code the change touches, not only the diff. Tell the reviewer that Kinda runs on an ESP32-S31 (RISC-V, 320 MHz, about 436 KB internal SRAM, 16 MB PSRAM heap), so hot paths, allocations and refresh time count. The reviewer reports findings and edits nothing.
3. The sub-session then fixes every finding it agrees with, and says why for each one it rejects. It runs the build, the tests and clippy (`cargo clippy --workspace --all-targets` at the root, `cargo clippy --release` in `fw/`) again before reporting done.

The features listed in the vault note `Kinda exercises.md` are the user's own exercises. Never write their implementation code: build only the signatures, `todo!()` stubs, failing tests and wiring that note allows.
