# Contributing to rmapi-rs

How to build, test, change and release. [CLAUDE.md](CLAUDE.md) is the short form for a session.

## The one rule

A reMarkable library is someone's notes. A change to what rmapi writes runs against a throwaway folder on a real
cloud or rmfakecloud before it is released, never against a library that matters; the tests prove the logic, only a
server and a tablet prove what they accept.

## Build and test

Rust stable. On Windows the checks run in Git Bash.

```sh
cargo build
scripts/check.sh      # markdown, yaml, workflows, shell, rustfmt, clippy, tests
```

`scripts/check.sh` prints one `CHECK` line and exits 0 only when no step failed and none is incomplete. It needs
`npx` (Node), `yamllint`, `actionlint` and `shellcheck` on the path; a missing tool makes its step incomplete.

| Where | Covers |
|---|---|
| unit tests in `src/` | config, tokens, index blobs, the tree and its cache, commits, paths and patterns, metadata and content, new documents, `.lines` pages and the annotated PDF |
| `tests/transport.rs` | the HTTP client against a local server: headers, retries, token renewal |
| `tests/cli_*.rs` | the `rmapi` binary against a fake cloud (`tests/common/`) |
| `tests/parity.rs` | the same commands through the Go rmapi and this one; runs with `RMAPI_GO_BIN` set and `--ignored` |
| `tests/fixtures/` | `.metadata` and `.content` files written by a Paper Pro Move on 3.29, names redacted |

A change to what rmapi does comes with a test.

## Changing the code

1. Branch from an up-to-date `main`: `feat/`, `fix/`, `docs/`, `chore/` or `ci/` and a short name.
2. Make the change, with its test, and a line in `CHANGELOG.md` under `## Unreleased` when a user notices it.
3. `scripts/check.sh` passes.
4. Open a pull request into `main`. Lint and CI must pass, and the branch must be up to date with `main`. It merges
   as one squashed commit.
5. [Dependabot](.github/dependabot.yml) opens pull requests for crates and Actions every week; they pass the same
   checks.

## Making a release

1. `CHANGELOG.md` holds the version's entries under `## Unreleased`.
2. Set the version in `Cargo.toml`, run `cargo build` so `Cargo.lock` follows, date the CHANGELOG section as
   `## x.y.z (YYYY-MM-DD)`, and merge that through a pull request.
3. The maintainer tags the merged commit `vx.y.z` and pushes the tag. A pushed release tag cannot be moved or
   deleted.
4. `release.yml` checks the tag against `Cargo.toml`, builds and runs the binary on Linux, macOS and Windows for
   x86-64 and arm64, and publishes the archives, `SHA256SUMS`, provenance attestations and the CHANGELOG section as
   the GitHub release. Run it by hand to build the archives without publishing.

## Repository layout

| Path | Holds |
|---|---|
| `src/` | the library (`lib.rs` and its modules) and the binary (`main.rs`, `cli/`) |
| `tests/` | integration tests, the fake cloud they use, and sample files |
| `scripts/` | `check.sh` |
| `.github/` | the workflows, Dependabot's settings, issue forms, pull request template |
| `annotations/`, `api/`, `archive/`, `auth/`, `cloud/`, `config/`, `encoding/`, `filetree/`, `log/`, `model/`, `shell/`, `transport/`, `util/`, `version/`, `main.go`, `go.mod`, `go.sum` | the Go rmapi v0.0.35, the reference for the port |

## Where the code is

| Module | Does |
|---|---|
| `config` | the config file, its path, the hosts |
| `token` | the claims of a user token |
| `transport` | HTTP to the auth and sync hosts |
| `sync::index` | index blobs, schema 3 and 4 |
| `sync::tree` | the mirrored library and its cache |
| `document` | `.metadata` and `.content` as JSON objects |
| `filetree` | folders, paths and patterns |
| `session` | signing in and opening the library |
| `ops` | the changes a command makes, each one commit |
| `sync::write` | changing documents, committing a new root |
| `upload` | the files of a new document, `.rmdoc` archives |
| `download` | `.rmdoc` archives and safe local file names |
| `lines` | `.rm` pages of versions 3, 5 and 6 |
| `annotate` | the PDF `geta` writes |

## Deviations from the standard

- The Go sources of ddvk/rmapi stay in the tree, without CI, as the reference for the port until the Rust command
  line does everything they do; they are then removed in their own pull request.
