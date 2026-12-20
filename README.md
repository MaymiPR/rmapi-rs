<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.svg">
    <img src="docs/images/banner-light.svg" alt="rmapi-rs: the reMarkable cloud from your command line" width="100%">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/MaymiPR/rmapi-rs/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/MaymiPR/rmapi-rs?color=2447B8&label=release"></a>
  <a href="https://github.com/MaymiPR/rmapi-rs/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/MaymiPR/rmapi-rs/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: AGPL v3" src="https://img.shields.io/badge/license-AGPL--3.0-2447B8"></a>
  <a href="https://claude.com/claude-code"><img alt="Built with Claude Code" src="https://img.shields.io/badge/built%20with-Claude%20Code-D97757?logo=claude&logoColor=white"></a>
</p>

# rmapi-rs

A command-line client for the reMarkable cloud and self-hosted rmfakecloud: list, upload, download, move and export
annotated documents from Linux, macOS or Windows. A Rust port of [ddvk/rmapi](https://github.com/ddvk/rmapi) that
keeps document sizes, metadata and trash semantics correct.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.svg">
    <img src="docs/images/hero.svg" width="100%"
      alt="rmapi against a test server: mkdir /Books, two uploads, ls / lists Books, Notes, Sketch and trash,
      ls -l /Books, and find --tag work finds /Books/paper">
  </picture>
</p>

rmapi-rs is an independent project. It is not affiliated with, endorsed by or sponsored by reMarkable AS.

## Features

- **Every Go rmapi command.** The commands, flags and config file of the Go rmapi v0.0.35, so scripts and an
  existing config keep working.
- **Writes the library the way the tablet does.** Sizes are the sum of the files, unknown fields survive every
  write, `rm` moves to the trash, and a commit that loses a race is tried again or fails, never half done.

  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/trash-dark.svg">
    <img src="docs/images/trash.svg"
      alt="mv /Books/paper /Notes, then rm /Notes/paper prints deleting: paper, and ls /trash lists paper">
  </picture>

- **Typed text as Markdown.** `text` prints headings, lists, check boxes, bold and italic from a notebook.

  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/text-dark.svg">
    <img src="docs/images/text.svg"
      alt="text /Notes/Meeting prints a heading, an open and a checked box, a bullet and three heading sizes">
  </picture>

- **Annotated PDFs.** `geta` draws pens, highlights, typed text and templates over the PDF or on the notebook's own
  sheets, in open fonts or in [your own copies of the tablet's fonts](docs/FONTS.md). `geta "/Books/A book"` writes
  `A book-annotations.pdf` to the current folder, and `-p` numbers its pages.

- **Self-hosted clouds.** Pairing saves the server's hosts with the tokens, and the tokens go to those hosts only.
- **Made for scripts.** `-json` output, `-ni` to never prompt, and exit codes that say what failed.
- **A library.** The crate `rmapi` holds the formats and the sync model; rmfakecloud-rs builds on it.

## Quick start

Download the archive for your system from the [latest release](https://github.com/MaymiPR/rmapi-rs/releases/latest):
Linux (glibc, or static `musl` for any distribution), macOS and Windows, each on x86-64 and arm64. Put `rmapi`
(`rmapi.exe`) on your `PATH`. Check it against `SHA256SUMS`, and optionally its build provenance:

```sh
gh attestation verify <archive> -R MaymiPR/rmapi-rs
```

Or build it with [Rust](https://www.rust-lang.org/tools/install) (stable):

```sh
cargo install --locked --git https://github.com/MaymiPR/rmapi-rs rmapi-cli
```

The first command that needs the cloud asks for a one-time code:

```text
$ rmapi ls /
Enter one-time code (go to https://my.remarkable.com/device/browser/connect):
```

Open the page, sign in, and type the 8-character code. rmapi keeps the tokens in its config file and renews them by
itself. For a self-hosted cloud, name the server on the first run; pairing saves it:

```sh
RMAPI_HOST=https://cloud.example.com rmapi ls /
```

## Usage

| Command | Does |
|---|---|
| `ls`, `stat`, `find` | list a folder, show an entry's metadata, search by name, tag or star |
| `cd`, `pwd`, `get`, `mget` | browse, download a document as `.rmdoc`, mirror a folder tree |
| `geta`, `text` | a PDF with the annotations; the typed text as Markdown |
| `mkdir`, `put`, `mput`, `mv`, `rm` | change the library: `put` takes PDF, EPUB, `.rm` and `.rmdoc` |
| `patch` | replace, add or remove files inside a document, keeping its id |
| `account`, `refresh`, `nuke` | the signed-in account, read the library again, delete everything |
| `help`, `version`, `reset` | the commands, the version, remove the config file |

`rmapi` with no command opens an interactive shell with Tab completion. Paths start at `/`, and the trash is `/trash`.

```text
$ rmapi find --tag work /
[f] /Books/paper
$ rmapi -ni ls /Nothing
Error: entry '/Nothing' doesn't exist
```

[docs/USAGE.md](docs/USAGE.md) has every option, the `-json` output and the exit codes.

## Configuration

The config file is the Go rmapi's: `RMAPI_CONFIG`, else `~/.rmapi`, else `rmapi/rmapi.conf` in the platform's config
folder. It holds the tokens and, after pairing with a self-hosted cloud, its hosts.

| Variable | Effect |
|---|---|
| `RMAPI_HOST` | one host for auth, sync and pairing (a self-hosted cloud) |
| `RMAPI_AUTH` | the auth host only |
| `RMAPI_CONFIG` | the config file |
| `RMAPI_CACHE_DIR` | the folder of the tree cache |
| `RMAPI_CA_FILE` | CA certificates (PEM) to trust instead of the built-in roots |
| `RMAPI_CONCURRENT` | parallel downloads while reading the library (default 20) |
| `RMAPI_TRACE` | `1` logs every request, `2` the steps |

[docs/CONFIGURATION.md](docs/CONFIGURATION.md) has the file format, self-hosted clouds and configs paired by the Go
rmapi.

## As a library

The crate `rmapi` in `crates/rmapi` reads and writes index blobs, `.metadata`, `.content`, `.rmdoc` archives and
`.lines` pages, and exports PDFs. Its default `net` feature adds the HTTP client, the config file and sign-in.
Without it, a program implements `sync::Remote` over its own store:

```toml
rmapi = { git = "https://github.com/MaymiPR/rmapi-rs", rev = "<commit>", default-features = false }
```

The crate `rm-system` in `crates/rm-system` is for programs that run on the tablet: its `persist` module makes a
change to the system files under `/etc` last over a restart and take effect at once, also where `/etc` is an overlay
on a read-only root (the Paper Pro family). It does not depend on `rmapi`:

```toml
rm-system = { git = "https://github.com/MaymiPR/rmapi-rs", rev = "<commit>" }
```

`cargo doc --open -p rmapi` shows the API.

## Documentation

| Document | For |
|---|---|
| [docs/USAGE.md](docs/USAGE.md) | Every command, scripts and exit codes |
| [docs/CONFIGURATION.md](docs/CONFIGURATION.md) | The config file, variables and self-hosted clouds |
| [docs/FONTS.md](docs/FONTS.md) | Setting typed text in your own copies of the tablet's fonts |
| [docs/DIFFERENCES.md](docs/DIFFERENCES.md) | What this port fixes compared with the Go rmapi |
| [CHANGELOG.md](CHANGELOG.md) | Changes per version |

## Security

The config file holds tokens with full access to your account: rmapi keeps it private to you on Linux and macOS,
sends the tokens only to the hosts saved at pairing, and checks every TLS certificate. A server you do not trust can
still change or remove your library. Keep the config file to yourself, and run `rmapi reset` on a machine you leave.
Report a weakness privately, as [SECURITY.md](SECURITY.md) describes.

## Contributing and license

Issues and pull requests are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md) first. rmapi-rs is free software under
the [AGPL-3.0](LICENSE), as the Go rmapi it ports, written by Javier Uruen Val and maintained by ddvk and its
contributors.
