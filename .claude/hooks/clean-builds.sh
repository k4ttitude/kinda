#!/bin/bash
# SessionEnd hook: delete ~/.cache/cargo-targets/<session id> and any cargo
# target dirs in this session's scratchpad. Nothing else is touched.
set -euo pipefail

input=$(cat)
session=$(jq -r '.session_id // empty' <<<"$input")
scratch=$(jq -r '.scratchpad_dir // empty' <<<"$input")
[[ $session =~ ^[0-9a-fA-F-]{36}$ ]] || exit 0

dirs=()
cache=$HOME/.cache/cargo-targets/$session
if [[ -d $cache ]]; then dirs+=("$cache"); fi
if [[ $scratch == /* && -d $scratch ]]; then
  while IFS= read -r -d '' tag; do
    # Other tools write CACHEDIR.TAG too, so check that cargo made this one.
    if grep -q 'created by cargo' "$tag"; then dirs+=("${tag%/*}"); fi
  done < <(find "$scratch" -mindepth 2 -name CACHEDIR.TAG -type f -print0)
fi

# Detached, so the delete finishes even if the app kills the session first.
if ((${#dirs[@]})); then setsid -f rm -rf -- "${dirs[@]}" >/dev/null 2>&1; fi
