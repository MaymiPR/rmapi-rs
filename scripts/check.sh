#!/usr/bin/env bash
# The local check: what CI and Lint run, on this machine. Prints one CHECK line and exits 0 only when no step failed
# and none is incomplete. It installs nothing: a missing tool makes its step incomplete.
#
#   scripts/check.sh     committed secrets, markdown, yaml, workflows, shell, rustfmt, clippy, library docs, tests
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
results=()
run() { # name, tool that must exist, command...
    local name="$1" tool="$2"
    shift 2
    if ! command -v "$tool" >/dev/null 2>&1; then
        results+=("$name=incomplete")
        echo "== $name: $tool is not installed"
        return
    fi
    echo "== $name"
    if "$@"; then results+=("$name=ok"); else results+=("$name=fail"); fi
}
run secrets git scripts/check_secrets.sh
run markdown npx npx --yes markdownlint-cli2@0.24.1
run yaml yamllint yamllint --strict -c .yamllint.yaml .
run workflows actionlint actionlint
run shell shellcheck shellcheck scripts/*.sh crates/rm-system/tests/*.sh
# cargo-deny is built inside CI only (nothing is installed here for it): where it is missing the step says "ci"
if command -v cargo-deny >/dev/null 2>&1; then run deny cargo cargo deny check; else results+=("deny=ci"); fi
run format cargo cargo fmt --check
run clippy cargo cargo clippy --locked --all-targets -- -D warnings
run clippy-lib cargo cargo clippy --locked -p rmapi --no-default-features --all-targets -- -D warnings
run docs cargo env RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps -p rmapi -p rm-system
run tests cargo cargo test --locked
run tests-lib cargo cargo test --locked -p rmapi --no-default-features
line="CHECK ${results[*]}"
echo "$line"
case "$line" in *=fail*|*=incomplete*) exit 1 ;; esac
