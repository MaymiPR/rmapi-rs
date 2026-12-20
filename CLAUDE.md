# CLAUDE.md: instructions for working in rmapi-rs

rmapi-rs is a command-line client for the reMarkable cloud and self-hosted clouds (AGPL-3.0), a Rust port of
ddvk/rmapi. It is a workspace: the library `crates/rmapi` (the formats and the sync model, with the HTTP client,
config and sign-in behind its default `net` feature), the binary `crates/rmapi-cli` (`main.rs` and `cli/`), and
`crates/rm-system`, the lasting changes to a tablet's system files that the tools on the tablet share.
rmfakecloud-rs uses the library, pinned to a commit. The Go rmapi v0.0.35 it replaces is on the `master` branch and
in ddvk/rmapi. Read [CONTRIBUTING.md](CONTRIBUTING.md) first.

## The check

```text
scripts/check.sh      secrets, markdown, yaml, workflows, shell, dependencies, rustfmt, clippy, library docs, tests
```

Run it before every push. It prints one `CHECK` line and exits 0 only when no step failed and none is incomplete.

## Rules for a change

- Branch from `main` (`feat/`, `fix/`, `docs/`, `chore/`, `ci/`); merge through a pull request with Lint and CI green.
  `master` mirrors the original project and is never changed here.
- A change to what rmapi does has a test. Write paths are tested against `sync::memory::MemoryRemote` and the fake
  cloud in `crates/rmapi-cli/tests/common/`.
- Never port a Go bug: sizes stay the sum of the file sizes, unknown JSON fields survive, a commit that did not happen
  is an error, `rm` moves to the trash, and the root keeps the schema the server has.
- Command names, flags and the config file stay compatible with the Go rmapi.
- Every public item of the library has rustdoc; another repository builds on it, so a breaking change to its API
  is named in the pull request.
- Documents: present tense, no em or en dashes.

## Never

- Never run a write command against a library that matters. Integration runs against the maintainer's own server
  need the maintainer's yes and stay inside a throwaway folder such as `/REA-test`, deleted afterwards.
- Never write a host name, address, token, device id, account name or a user's document into a tracked file, a
  commit message or an issue. Examples use `example.com`.
- Never push a tag or change the repository's settings without the maintainer's approval for that action.
