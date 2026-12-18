#!/usr/bin/env bash
# Runs every fuzz target in fuzz/fuzz_targets, one after the other, and stops at the first that finds an input that
# panics, aborts, runs longer than ten seconds or takes more memory than a small server has. CI runs it for a minute
# a target on every pull request and for ten minutes a target once a week. It needs a nightly toolchain and
# cargo-fuzz, and it installs neither.
#
#   scripts/fuzz.sh [seconds for each target, default 60]
set -euo pipefail
cd "$(dirname "$0")/.."
seconds="${1:-60}"
# the address sanitizer keeps freed memory back for a while (256 MB by default), which would count against the
# memory limit below; a small amount still catches a use after free
export ASAN_OPTIONS="${ASAN_OPTIONS:-quarantine_size_mb=32}"
pages=crates/rmapi/tests/fixtures/rm6 # real pages, for the targets that read one

for file in fuzz/fuzz_targets/*.rs; do
    target=$(basename "$file" .rs)
    # what the run learns goes to fuzz/corpus (not committed); fuzz/seeds holds the committed starting inputs
    mkdir -p "fuzz/corpus/$target" "fuzz/seeds/$target"
    inputs=("fuzz/corpus/$target" "fuzz/seeds/$target")
    case "$target" in lines_parse | ink_strokes) inputs+=("$pages") ;; esac
    echo "== $target for ${seconds}s"
    cargo +nightly fuzz run "$target" "${inputs[@]}" -- \
        -max_total_time="$seconds" -timeout=10 -rss_limit_mb=512 -malloc_limit_mb=256 -max_len=65536 \
        -print_final_stats=1
done
