#!/usr/bin/env bash
# Looks through the tracked files for text that must not be committed: private keys, tokens, and details that name
# the maintainer's own machines (tailnet names, private addresses, home folders). Prints the file and line of each
# match, never the text, and exits 1 when there is one. GitHub's push protection is the second net, not the first.
# A file that must hold such text as a test value is named in ALLOW with the reason.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

# path patterns (git pathspecs) left out of every rule
ALLOW=(
    ':!scripts/check_secrets.sh' # the rules themselves
)

found=0
rule() { # name, extended regular expression, and optionally one for lines that are fine
    local hits
    hits=$(git grep -n -I -E -e "$2" -- . "${ALLOW[@]}" | grep -v -E -e "${3:-^$}" | cut -d: -f1,2)
    if [ -n "$hits" ]; then
        found=1
        while IFS= read -r hit; do echo "check_secrets: $1 at $hit"; done <<< "$hits"
    fi
}

rule "a private key" '-----BEGIN [A-Z ]*PRIVATE KEY-----'
rule "a signed token" 'eyJ[A-Za-z0-9_-]{16,}\.eyJ[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}'
rule "a GitHub token" '(gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})'
rule "an AWS key id" '(AKIA|ASIA)[0-9A-Z]{16}'
rule "a tailnet name" '[A-Za-z0-9-]+\.ts\.net'
rule "a tailnet address" '(^|[^0-9.])100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]{1,3}\.[0-9]{1,3}([^0-9]|$)'
rule "a home network address" '(^|[^0-9.])192\.168\.[0-9]{1,3}\.[0-9]{1,3}([^0-9]|$)'
# the tablet's only account is root, and a runner's is runner: neither names a person
rule "a home folder" '(/home/[a-z][a-z0-9_-]*/|/Users/[A-Za-z][A-Za-z0-9 ._-]*/|[A-Za-z]:\\+Users\\+[A-Za-z])' '/home/(root|runner)/'

if [ "$found" = 0 ]; then echo "check_secrets: nothing found"; fi
exit "$found"
