#!/usr/bin/env bash
# Windows smoke test of the CLI from Git Bash. Usage: smoke.sh <path to rhumbly.exe>
set -euo pipefail

binary=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
[[ -x "$binary" ]] || { echo "not an executable: $binary" >&2; exit 2; }
root=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/rhumbly smoke bash.XXXXXX")
trap 'cd /; rm -rf "$root"' EXIT
failed=0

# check <name> <expected output> <rhumbly arguments...>
check() {
    local name=$1 expected=$2 code=0 output problems=""
    shift 2
    output=$("$binary" "$@" 2>&1) || code=$?
    [[ $code -eq 0 ]] || problems+=" [exit code $code]"
    grep -qF -- "$expected" <<<"$output" || problems+=" [expected '$expected']"
    ! grep -qF -- '\\?\' <<<"$output" || problems+=' [output contains \\?\]'
    if [[ -n $problems ]]; then
        failed=$((failed + 1))
        printf 'FAIL %s:%s\n%s\n' "$name" "$problems" "$output"
    else
        printf 'PASS %s\n' "$name"
    fi
}

mkdir -p "$root/temp repo/src"
cd "$root/temp repo"
git init -q
git config core.autocrlf true
printf '%s\n' 'fn helper() -> u32 { 1 }' 'fn main() { let _ = helper(); }' >src/main.rs
git add src/main.rs
git -c user.name=smoke -c user.email=smoke@example.invalid commit -q -m fixture
rm src/main.rs
git checkout -q -- src/main.rs
# Without CRLF on disk and a clean tree, the impact check would prove nothing.
endings=$(git ls-files --eol src/main.rs)
[[ $endings =~ i/lf[[:space:]]+w/crlf ]] || { echo "fixture is not a CRLF checkout: $endings" >&2; exit 1; }
changes=$(git status --porcelain)
[[ -z $changes ]] || { echo "fixture checkout is not clean: $changes" >&2; exit 1; }

check init 'init:' init
check index 'generation 1' index
check symbol 'function helper' symbol helper
check callers 'main:' callers helper
check search 'src/main.rs:' search helper
check context 'function helper' context 'change helper'
check status 'status: fresh' status
check impact-clean-checkout '"changed_files": []' --format json impact --base HEAD
check ast-backslash-path 'rhumbly.ast.v1' ast 'src\main.rs'
check help 'Usage:' help

if [[ $failed -ne 0 ]]; then
    echo "$failed check(s) failed"
    exit 1
fi
