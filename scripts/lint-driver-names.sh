#!/usr/bin/env bash
# lint-driver-names.sh: nothing outside a driver's own code may branch on a
# driver or agent name.
#
# The rule (AGENTS.md rule 3; docs/architecture.md section 5 and D6): code
# outside a driver reads the session's capabilities and never compares a
# driver or agent name to decide what to do. Clients render from `tool.kind`
# and capabilities, never from names.
#
# What it catches, in Rust, TypeScript/JavaScript and Lua sources, for the
# literal names claude, codex, acp and native (any letter case, either quote):
#   comparisons    x == "codex"   "claude" != x   x === 'acp'   x ~= "native"
#   match arms     "codex" => ...   Some("claude") => ...
#   switch cases   case "codex":
#   matches!()     matches!(x, "acp")
#
# Where it does not look:
#   crates/ac-driver-*/  crates/ac-agent/  drivers/   (a driver's own code)
#   crates/ac-fixtures/  fixtures/  docs/  schema/
#   test code: tests/ and test/ directories, tests.rs, *_test.rs, *_tests.rs,
#     *.test.* and *.spec.* files, *_spec.lua, *_test.lua
#   Inline `#[cfg(test)] mod tests` blocks inside a source file ARE scanned;
#   move such tests into a `tests.rs` module file or use the opt-out below.
#
# Opt-out: the one legitimate place a name appears in a branch is the config
# code that maps a `driver = "..."` value from config.toml to a driver
# implementation. Put this marker on the same line:
#     "codex" => Box::new(CodexDriver::new(..)),  // lint:allow(driver-name)
#     -- lint:allow(driver-name)                     (Lua)
# Every use of the marker is reviewed. Do not use it for anything else; read
# capabilities instead.
#
# Usage: scripts/lint-driver-names.sh [--self-test]
# Needs ripgrep (rg). Exits 0 when clean, 1 on violations, 2 on usage errors.

set -euo pipefail

NAMES='claude|codex|acp|native'
MARKER='lint:allow(driver-name)'
Q="[\"']"
LIT="${Q}(${NAMES})${Q}"
PATTERN="(==|!=|===|!==|~=)\\s*${LIT}"
PATTERN+="|${LIT}\\s*(==|!=|===|!==|~=)"
PATTERN+="|${LIT}[)\\]]*\\s*=>"
PATTERN+="|\\bcase\\s+${LIT}\\s*:"
PATTERN+="|matches!\\([^)]*${LIT}"

scan() {
  local root=$1
  # rg exits 1 when nothing matches; that is the passing case.
  (cd "$root" && rg --no-heading --line-number --ignore-case \
    --type rust --type ts --type js --type lua \
    --glob '!crates/ac-driver-*/**' \
    --glob '!crates/ac-agent/**' \
    --glob '!crates/ac-fixtures/**' \
    --glob '!drivers/**' \
    --glob '!fixtures/**' \
    --glob '!docs/**' \
    --glob '!schema/**' \
    --glob '!**/node_modules/**' \
    --glob '!target/**' \
    --glob '!**/tests/**' \
    --glob '!**/test/**' \
    --glob '!**/tests.rs' \
    --glob '!**/*_test.rs' \
    --glob '!**/*_tests.rs' \
    --glob '!**/*.test.*' \
    --glob '!**/*.spec.*' \
    --glob '!**/*_spec.lua' \
    --glob '!**/*_test.lua' \
    -e "$PATTERN" . || true) | { grep -vF "$MARKER" || true; }
}

self_test() {
  local tmp
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' RETURN
  mkdir -p "$tmp/crates/ac-server/src" "$tmp/crates/ac-driver-codex/src" \
    "$tmp/clients/web/src" "$tmp/clients/nvim/lua"
  cat >"$tmp/crates/ac-server/src/bad.rs" <<'EOF'
if driver == "codex" { }
match name { "claude" => 1, _ => 0 }
match name { Some("acp") => 1, _ => 0 }
let x = matches!(name, "native");
if "Claude" != name { }
EOF
  cat >"$tmp/crates/ac-server/src/ok.rs" <<'EOF'
"codex" => Box::new(Codex), // lint:allow(driver-name)
if caps.supports_fork { }
let label = "claude";
EOF
  echo 'if (agent === "claude") {}' >"$tmp/clients/web/src/bad.ts"
  echo 'switch (d) { case "codex": break; }' >>"$tmp/clients/web/src/bad.ts"
  echo 'type DriverId = "claude" | "codex";' >"$tmp/clients/web/src/ok.ts"
  echo 'if name == "codex" then end' >"$tmp/clients/nvim/lua/bad.lua"
  echo 'if name ~= "acp" then end' >>"$tmp/clients/nvim/lua/bad.lua"
  echo 'if driver == "codex" { }' >"$tmp/crates/ac-driver-codex/src/lib.rs"
  echo 'expect(x === "claude")' >"$tmp/clients/web/src/x.test.ts"

  local out expected=9 got
  out=$(scan "$tmp")
  got=$(printf '%s' "$out" | grep -c . || true)
  if [[ "$got" -ne "$expected" ]] || printf '%s' "$out" | grep -q 'ok\.\|ac-driver-codex\|\.test\.'; then
    printf 'self-test failed: expected %d violations, all in bad.* files; got %d:\n%s\n' \
      "$expected" "$got" "$out" >&2
    return 1
  fi
  echo "lint-driver-names self-test passed ($got expected violations found)"
}

if ! command -v rg >/dev/null 2>&1; then
  echo "lint-driver-names: ripgrep (rg) is required" >&2
  exit 2
fi

case "${1:-}" in
  --self-test) self_test; exit $? ;;
  "") ;;
  *) echo "usage: $0 [--self-test]" >&2; exit 2 ;;
esac

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
violations=$(scan "$repo_root")
if [[ -n "$violations" ]]; then
  echo "Branching on a driver or agent name outside a driver's own code:" >&2
  printf '%s\n' "$violations" >&2
  echo >&2
  echo "Read capabilities instead (AGENTS.md rule 3). Config code that maps a" >&2
  echo "driver = \"...\" value to a driver may add: // $MARKER" >&2
  exit 1
fi
echo "lint-driver-names: ok"
