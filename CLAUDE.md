# Builds

Never put cargo target dirs in `/tmp` or the session scratchpad. `/tmp` has a per-user quota, and when it runs out `rust-lld` crashes with SIGBUS. If a build needs its own target dir, use `~/.cache/cargo-targets/$CLAUDE_CODE_SESSION_ID/<name>`. The `SessionEnd` hook in `.claude/hooks/clean-builds.sh` deletes it when the session ends.
