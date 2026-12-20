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
scripts/check.sh      # secrets, markdown, yaml, workflows, shell, dependencies, rustfmt, clippy, library docs, tests
```

`scripts/check.sh` prints one `CHECK` line and exits 0 only when no step failed and none is incomplete. It needs
`npx` (Node), `yamllint`, `actionlint` and `shellcheck` on the path; a missing tool makes its step incomplete.

| Where | Covers |
|---|---|
| unit tests in `crates/rmapi/src/` | config, tokens, index blobs, the tree and its cache, commits, paths and patterns, metadata and content, new documents, `.lines` pages, the PDF export and templates |
| `crates/rmapi/tests/transport.rs` | the HTTP client against a local server: headers, retries, token renewal |
| `crates/rmapi/tests/fixtures/` | `.metadata` and `.content` files written by a Paper Pro Move on 3.29, names redacted |
| `crates/rmapi-cli/tests/cli_*.rs` | the `rmapi` binary against a fake cloud (`tests/common/`) |
| unit tests in `crates/rm-system/src/` | the tablet's mounts, which paths are under `/etc`, and puts, links, removes and edits under a test root |
| `crates/rm-system/tests/overlay.sh` | the lasting writes on real mounts shaped like a Paper Pro's, as root; CI runs it on Linux |
| `crates/rmapi-cli/tests/parity.rs` | the same commands through the Go rmapi and this one; runs with `RMAPI_GO_BIN` set and `--ignored` |
| `fuzz/` | fuzz targets for every parser of outside files, with their seeds; `scripts/fuzz.sh` runs them (CI does) |

The check also builds, lints and tests the library without its `net` feature, and builds its documentation with
warnings as errors: every public item has rustdoc.

A change to what rmapi does comes with a test.

## Changing the code

1. Branch from an up-to-date `main`: `feat/`, `fix/`, `docs/`, `chore/` or `ci/` and a short name.
2. Make the change, with its test, and a line in `CHANGELOG.md` under `## Unreleased` when a user notices it.
3. `scripts/check.sh` passes.
4. Open a pull request into `main`. Lint and CI must pass, and the branch must be up to date with `main`. It merges
   as one squashed commit.
5. [Dependabot](.github/dependabot.yml) opens pull requests for crates and Actions every week; they pass the same
   checks.

## Security fixes

A fix for a reported weakness follows the project's
[security fix flow](https://github.com/MaymiPR/rmfakecloud-rs/blob/main/CONTRIBUTING.md#security-fixes):
a draft advisory, neutral branch and pull request titles, the release, then the advisory. Never describe an unfixed
weakness in a public issue, pull request, commit message or CHANGELOG entry.

## Making a release

1. `CHANGELOG.md` holds the version's entries under `## Unreleased`.
2. Set the version in `[workspace.package]` of the top `Cargo.toml`, run `cargo build` so `Cargo.lock` follows,
   date the CHANGELOG section as `## x.y.z (YYYY-MM-DD)`, and merge that through a pull request.
3. The maintainer tags the merged commit `vx.y.z` and pushes the tag. A pushed release tag cannot be moved or
   deleted.
4. `release.yml` checks the tag against `Cargo.toml`, builds and runs the binary on Linux, macOS and Windows for
   x86-64 and arm64, and publishes the archives, `SHA256SUMS`, provenance attestations and the CHANGELOG section as
   the GitHub release. Run it by hand to build the archives without publishing.

## Repository layout

| Path | Holds |
|---|---|
| `Cargo.toml` | the workspace and the version its crates share |
| `crates/rmapi/` | the library: `src/lib.rs` and its modules, its tests and sample files |
| `crates/rmapi-cli/` | the binary `rmapi`: `src/main.rs`, `src/cli/`, its tests and the fake cloud they use |
| `crates/rm-system/` | `persist`, the lasting changes to a tablet's system files that the tools on the tablet share, and `tests/overlay.sh` |
| `docs/` | the user guides the README links to, and its pictures (`docs/images`) |
| `fuzz/` | the fuzz targets and their seeds, a workspace of its own |
| `scripts/` | `check.sh`, `check_secrets.sh` (the check's secrets step) and `fuzz.sh` |
| `deny.toml` | the advisories, licences and sources `cargo deny` accepts |
| `.github/` | the workflows, Dependabot's settings, issue forms, pull request template |

## Where the code is

The library's modules, in `crates/rmapi/src/`. Those marked * need the `net` feature (on by default); without it the
library has no HTTP client, and a program brings its own store by implementing `sync::Remote`.

| Module | Does |
|---|---|
| `config`* | the config file, its path, the hosts |
| `token`* | the claims of a user token |
| `transport`* | HTTP to the auth and sync hosts |
| `sync::index` | index blobs, schema 3 and 4 |
| `sync::tree` | the mirrored library and its cache |
| `document` | `.metadata` and `.content` as JSON objects |
| `filetree` | folders, paths and patterns |
| `session`* | signing in and opening the library |
| `ops`* | the changes a command makes, each one commit |
| `sync::write` | changing documents, patching one, committing a new root |
| `sync::diff` | what changed between two copies of the library |
| `upload` | the files of a new document or folder, `.rmdoc` archives |
| `download` | `.rmdoc` archives and safe local file names |
| `lines` | `.rm` pages of versions 3, 5 and 6, typed text laid out as the tablet does |
| `lines::text` | the typed text of a v6 page changed to match Markdown, as the tablet changes it |
| `export` | the PDF `geta` writes |
| `ink` | strokes of a v6 page read out, moved between page frames, written into a layer, drawn as SVG |
| `fonts` | the fonts typed text is set in, from `crates/rmapi/assets/fonts` (SIL Open Font License), or an owner's own folder (`Fonts::from_dir`); no reMarkable font is ever committed, tests use renamed free fonts |
| `templates` | page templates drawn from the tablet's `.template` files |

The binary, in `crates/rmapi-cli/src/`: `main.rs` reads the flags, `cli/` holds the commands and the shell.

## Deviations from the standard

- CI and Lint also run on a push to `main`, because only caches saved on the default branch reach pull requests,
  and without them every pull request builds cold.
- The local check reports the dependency check as `deny=ci` when `cargo-deny` is not installed, because the
  maintainer's computer gets no tools installed for the checks; CI builds it at a fixed version and runs it.
- CI also runs once a week, because an advisory can be published against a dependency without any change here, and
  to fuzz each parser for ten minutes instead of one.
