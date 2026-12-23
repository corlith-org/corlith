#!/usr/bin/env bash
# Run a command (`bash .github/fenced.sh <command> [argument…]`) with GitHub's runner obeying no
# workflow command (`::error::`, `::add-mask::`, …) in what it prints: it reads none between
# `::stop-commands::<token>` and `::<token>::`, and the command is not told the random token.
# `cargo xtask` does the same for the cargo commands it runs; this is for those before it.
set -u
stop="$(openssl rand -hex 16)" || exit 1
echo "::stop-commands::$stop"
status=0
# Both streams in one: the runner reads a step's two streams apart.
"$@" 2>&1 || status=$?
# On a line of its own, whatever the command printed last.
printf '\n::%s::\n' "$stop"
exit "$status"
