#!/bin/sh
# Claude Code PreToolUse hook on Bash for every agent role. Human-owned.
# Under the conductor (CONDUCTOR_LEAN_CTX=1, set only when lean-ctx is installed) it hands the tool
# call to `lean-ctx hook rewrite`, which wraps the command in `lean-ctx -c` so its output reaches the
# agent compressed. lean-ctx never rewrites past a deny or ask rule. Anywhere else it does nothing:
# no output and exit 0 leave the command unchanged.
# The role hook (roles.py) runs alongside and still checks the original command.
[ "${CONDUCTOR_LEAN_CTX:-}" = "1" ] || exit 0
command -v lean-ctx >/dev/null 2>&1 || exit 0
exec lean-ctx hook rewrite
