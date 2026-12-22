# Feature implementation

These rules apply to every new feature or milestone in Kinda (firmware, `kinda-ui`, `kinda-sim`).

1. Run the implementation in its own sub-session, not in the session the user is talking to. That session only orchestrates: it writes the brief, follows progress and checks the result. The user chose this so the main thread stays a short overview.
2. Write the code to `.claude/rules/code-review.md` from the start.
3. When a round builds and its tests pass, the sub-session starts a fresh `kinda-reviewer` agent (`.claude/agents/kinda-reviewer.md`) to review the change, giving it the base commit. The reviewer checks the change against `.claude/rules/code-review.md`, reads the code the change touches, not only the diff, and reports findings by severity, blocking first. It edits nothing.
4. The sub-session fixes every blocking finding. For each advisory finding it fixes it or says why not; for a blocking finding it disagrees with, it asks the user before skipping it. It runs the build, the tests and clippy (`cargo clippy --workspace --all-targets` at the root, `cargo clippy --release` in `fw/`, both with no warnings) again before reporting done, and lists the findings with what it did about each.

The features listed in the vault note `Kinda exercises.md` are the user's own exercises. Never write their implementation code: build only the signatures, `todo!()` stubs, failing tests and wiring that note allows.
