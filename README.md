# rmapi-rs

A command-line client for the reMarkable cloud and for self-hosted clouds such as rmfakecloud: list, upload,
download, move and export annotated documents from Linux, macOS or Windows. It is a Rust port of
[ddvk/rmapi](https://github.com/ddvk/rmapi) that keeps document sizes, metadata and trash semantics correct.

Every command of the Go rmapi v0.0.35 is here, with the same names, flags and config file:

| Command | What it does |
|---|---|
| `help`, `version`, `reset` | offline commands |
| `account` | the account the tokens belong to |
| `refresh` | reads the library again |
| `ls`, `stat` | list a folder, show an entry |
| `cd`, `pwd`, `find`, `get`, `mget` | browse and download |
| `mkdir`, `put`, `mput`, `mv`, `rm`, `nuke` | change the library |
| `geta` | a PDF with the annotations |
| `text` | the typed text of a document as Markdown |
| interactive shell | `rmapi` without a command, with Tab completion |

## Install

Download the archive for your system from the [latest release](https://github.com/MaymiPR/rmapi-rs/releases/latest):
Linux, macOS and Windows, each for x86-64 and arm64 (Apple silicon included). The Linux `musl` archives hold a
static binary that runs on any distribution and in any container image, Alpine included. An archive holds one
binary, `rmapi` or `rmapi.exe`; put it on your `PATH`. `SHA256SUMS` lists the checksums, and every archive has a build provenance
attestation (`gh attestation verify <archive> -R MaymiPR/rmapi-rs`).

Or build it with [Rust](https://www.rust-lang.org/tools/install) (stable):

```sh
cargo install --locked --git https://github.com/MaymiPR/rmapi-rs rmapi-cli
```

## First run

The first command that needs the cloud asks for a one-time code:

```text
$ rmapi ls /
Enter one-time code (go to https://my.remarkable.com/device/browser/connect):
```

Open that page, sign in, and type the 8-character code it shows. rmapi stores the device token it gets in its
config file and renews the user token by itself from then on. `rmapi reset` removes the config file.

### A self-hosted cloud

Point rmapi at the server before the first command, either for one run or in the config file (see Configuration):

```sh
RMAPI_HOST=https://cloud.example.com rmapi ls /
```

The prompt then names that server's page instead of my.remarkable.com. On rmfakecloud-rs, **Devices** in the web UI
shows the one-time code; on rmfakecloud, its web UI's code page. Pairing saves the server's hosts in the config file with
the tokens, so later runs reach the same server without `RMAPI_HOST`. The tokens are sent only to those hosts: with
`RMAPI_HOST` or `RMAPI_AUTH` pointing elsewhere, rmapi sends nothing and says which host they belong to. A config
paired without hosts (by the Go rmapi) sends its tokens nowhere until `RMAPI_HOST` names the server once, or
`RMAPI_AUTH=https://webapp-prod.cloud.remarkable.engineering` the reMarkable cloud; the host is then saved with the
tokens. A new pairing works too. A server with a certificate from its own CA needs `cafile` in the config file or
`RMAPI_CA_FILE`.

## Use

```sh
rmapi ls /                    # [d] folders, [f] files
rmapi ls -l -t /Books         # long format, sorted by time
rmapi -json ls /Books         # JSON, for scripts; also the result of put, mkdir, mv, rm, get, geta, text, patch
rmapi stat "/Books/A book"    # the entry's metadata as JSON
rmapi find --tag work /       # everything tagged "work"; also --starred and a regular expression
rmapi get "/Books/A book"     # A book.rmdoc in the current folder; --extract writes its files to a folder
rmapi mget -i -o backup /     # the whole library as .rmdoc files, only what changed
rmapi geta -p "/Books/A book" # A book-annotations.pdf: the PDF with strokes, highlights and typed text
rmapi text /Notes/Meeting     # the typed text as Markdown: headings, lists, check boxes, bold, italic; -o a file
rmapi mkdir /Books/Papers     # a new folder
rmapi put paper.pdf /Books    # upload a PDF, EPUB, .rm page or .rmdoc; --tag, --currentpage, --coverpage, --contrast
rmapi put --force paper.pdf   # replace it (the old one goes to the trash); --content-only swaps just the PDF
rmapi mput --src notes /Notes # a local folder tree, in one commit
rmapi mv "/Books/A book" /Old # move, or rename with a new name as the destination
rmapi rm "/Old/A book"        # to the trash; -r for a folder, --purge to delete for good
rmapi patch "/Books/A book" .content=c.json p1.rm=page.rm  # replace or add files inside it, same id
rmapi                         # the interactive shell: cd, ls, get, ..., exit
rmapi help                    # every command
```

Paths start at `/`. A name with a `/` in it (the tablet allows `notebook 5/7/2023`) is written with `\/`. The last
part of a path for `ls` may be a pattern: `*`, `?` and `[a-z]`, matched without regard to case. The trash is the
folder `/trash`.

`patch` names a document's files as in the document (`<id>.content`, `<id>/<page id>.rm`) or short: `.content`,
`.metadata` or `.pdf`, and `<page id>.rm` for a page. `--remove NAME` takes a file out. Every other file, and the
document's id, stay as they were; it is one commit.

`-ni` makes a command fail instead of asking for a code, for scripts and timers.

### Scripts

With `-json`, `put`, `mkdir`, `patch`, `get` and `geta` print the entry as `ls` lists it, with its `path`; `get` and
`geta` add the `file` they wrote (`get` also every path in `files`). `text` adds its `markdown`, the `pages` it came
from (each with its `id` and `markdown`), and the `file` with `-o`. `mv` prints the moved entries, and `rm` the removed
ones, each with `purged`. Nothing else goes to stdout. `get --extract` writes a folder with the document's files as
the cloud stores them (`<id>.metadata`, `<id>.content`, `<id>/<page id>.rm`), the layout of an unzipped `.rmdoc`.

### Exit codes

| Code | Means |
|---|---|
| 0 | done |
| 1 | any other failure |
| 2 | a wrong command, option or argument |
| 3 | the path, id or file does not exist |
| 4 | not paired, or the cloud refused the tokens: run `rmapi` without `-ni` to pair again |
| 5 | other clients kept changing the library and nothing was written: run the command again |
| 6 | the cloud could not be reached or answered with an error |

The Go rmapi exits 1 on every failure.

## Configuration

The config file is the first of:

1. `RMAPI_CONFIG`, a path;
2. `~/.rmapi`, when it is an rmapi config (a file of another tool by that name is skipped with a warning);
3. `rmapi/rmapi.conf` in the platform's config folder: `%APPDATA%` on Windows, `~/.config` on Linux,
   `~/Library/Application Support` on macOS.

It is the Go rmapi's file, so an existing one keeps working:

```yaml
devicetoken: <set by pairing>
usertoken: <renewed by rmapi>
# for a self-hosted cloud (saved by pairing; the tokens go to these hosts only):
authhost: https://cloud.example.com
synchost: https://cloud.example.com
connecthost: https://cloud.example.com
# a PEM file with the CA that signed the server's certificate:
cafile: /path/to/ca.pem
```

| Variable | Effect |
|---|---|
| `RMAPI_HOST` | one host for auth, sync and pairing (a self-hosted cloud); for a config whose hosts are saved, it must name the same host |
| `RMAPI_AUTH` | the auth host only |
| `RMAPI_CONFIG` | the config file |
| `RMAPI_CACHE_DIR` | the folder of the tree cache (default: the platform's cache folder, `rmapi`) |
| `RMAPI_CA_FILE` | CA certificates (PEM) to trust instead of the built-in roots |
| `RMAPI_CONCURRENT` | parallel downloads while reading the library (default 20) |
| `RMAPI_TRACE` | `1` logs every request, `2` the steps |

## Fonts

`geta` sets typed text in IBM Plex Sans and Noto Serif, which ship with rmapi and come close to the tablet's own
fonts. reMarkable's fonts are not part of rmapi and cannot be shipped. If you have your own copies of reMarkable Sans
and reMarkable Serif Small, put them in a folder and pass it as `geta --fonts <folder>` (a library user passes
`Fonts::from_dir`): typed text is then set in them at the tablet's sizes.

- The folder holds `.ttf`, `.otf` or `.ttc` files, directly in it. A file is recognised by the family and weight in
  its own names, else by a file name such as `reMarkableSans-Medium.ttf`.
- The faces used are reMarkable Sans Regular, Italic, Medium (second subheadings), SemiBold, Bold and Bold Italic,
  and reMarkable Serif Small Regular, Italic and Bold (titles and first subheadings). Any face the folder lacks
  stays in the shipped fonts; the tablet has no SemiBold, so that one always does.

The fonts belong to reMarkable. Copies you make are for your own use on your own installation: do not share them,
publish them, or commit them to a repository. To get them from your own tablet (checked on software 3.29):

1. Turn on SSH access. On the Paper Pro family this means developer mode, as reMarkable's support pages describe;
   the tablet then shows its SSH password in its settings. Only read from the tablet; change nothing on it.
2. Copy the interface program, `/usr/bin/xochitl`, to your computer with `scp`. The two families are not separate
   files on the tablet: they are built into this program as Qt resources.
3. Extract the Qt resources from your copy with a general-purpose Qt resource (rcc) extractor that handles
   zstd-compressed entries, or decompress each entry with a zstd tool. The fonts are together in one small tree.
4. Put these files in your fonts folder: `reMarkableSans-Regular.ttf`, `-RegularItalic`, `-Medium`, `-Bold`,
   `-BoldItalic`, and `reMarkableSerifSmall-Regular.ttf`, `-RegularItalic`, `-Bold`. The other weights are not used.
5. Check that a font viewer opens each file and shows the family "reMarkable Sans" or "reMarkable Serif Small". A file
   that does not open was decompressed wrongly. `geta` logs the faces it found and any file it skipped.

After a software update you may repeat this for the newest versions.

## What is different from the Go rmapi

Fixed so far:

- Every blob request names a file with an extension; the reMarkable cloud rejects bare names
  ([ddvk/rmapi#62](https://github.com/ddvk/rmapi/issues/62)).
- 429 and 5xx answers are retried with backoff, honoring `Retry-After`
  ([ddvk/rmapi#50](https://github.com/ddvk/rmapi/issues/50)); an expired user token is renewed during a run.
- The pairing prompt shows the configured host's page, not my.remarkable.com.
- Hosts and a CA bundle can be set in the config file ([ddvk/rmapi#81](https://github.com/ddvk/rmapi/issues/81)).
- An unparseable `~/.rmapi` no longer stops every command ([ddvk/rmapi#73](https://github.com/ddvk/rmapi/issues/73)).
- The cache folder can be set, by `RMAPI_CACHE_DIR` or by a library caller
  ([ddvk/rmapi#80](https://github.com/ddvk/rmapi/issues/80)).
- Names with `/` can be reached, and a path through a name that is both a folder and a file goes through the folder
  ([ddvk/rmapi#29](https://github.com/ddvk/rmapi/issues/29)).
- A 400 when minting a user token says what it means: the account has no paired tablet or the device token was
  revoked ([ddvk/rmapi#69](https://github.com/ddvk/rmapi/issues/69)).
- `.metadata` and `.content` are read as the objects the tablet wrote, keeping every field.
- Downloads get file names that are valid on every system and cannot leave the output folder: a document named
  `..` or `a/b` becomes `_.rmdoc` or `a_b.rmdoc`, and a download is complete or absent, never half written.
- `mget -d` keeps the files of every document it saw, and `find` skips everything inside the trash.
- A document's size in the library root is the sum of its files after every change, so a moved document no longer
  shows a size of 0 on the tablet.
- `mv` and `rm` change only the `.metadata`, and every write keeps the fields rmapi does not know.
- `rm` moves to the trash, as the tablet does; `rm --purge`, or `rm` of an entry already in the trash, deletes for
  good.
- New documents get the `.content` the current firmware writes (formatVersion 2), so the tablet does not rewrite
  them; `put --legacy-content` writes the old format.
- An uploaded `.rmdoc` keeps its own `.metadata`; only its folder, name and time change. Its id is not reused when
  the library has it, unless `--force`.
- The library root keeps the schema the server has, and a server that refuses schema 3 gets schema 4.
- A commit that loses the race with another client is tried again on the new library, and after ten tries it is an
  error, never a silent success.
- `put dir\file.pdf` on Windows names the document `file`.
- `geta` reads the pages from `.content`, so documents without a `.pagedata` (most on current firmware) export
  ([ddvk/rmapi#60](https://github.com/ddvk/rmapi/issues/60)); it draws `.lines` version 6 strokes in their colors,
  strokes anchored to typed text where the text is, the typed text itself, and highlights; a stroke in the margin
  enlarges the page instead of being cut off ([ddvk/rmapi#83](https://github.com/ddvk/rmapi/issues/83)); and it
  leaves no `.zip` behind.
- `geta` draws each pen as the tablet does (pressure, tilt, pencil grain), typed text as the tablet lays it out
  (headings, lists, check boxes, bold and italic, in open fonts of nearly the same widths), notebook pages on sheets
  the size of the tablet they were written on, and their templates: ruled from the name for lines, grids and dots,
  or from the tablet's own `.template` files with `--templates <folder>`. With `--fonts <folder>`, typed text is set in
  your own copies of reMarkable Sans and reMarkable Serif Small, exactly as the tablet sets it (see Fonts).
- `put --tag` tags the new document ([ddvk/rmapi#82](https://github.com/ddvk/rmapi/pull/82)).
- Failures exit with codes that say what failed, and `-json` covers what the write commands did (see Scripts).
- `patch` replaces files inside a document, and `get --extract` writes them as plain files.

Known limit of `geta`: an EPUB without its PDF is drawn on blank sheets.
The tablet's templates are not part of this project: copy them from `/usr/share/remarkable/templates` on the
tablet.

## As a library

The crate `rmapi` in `crates/rmapi` holds what the command line is built on: index blobs and the mirrored library,
`.metadata` and `.content`, new documents and `.rmdoc` archives, `.lines` pages and the PDF export. Its default
`net` feature adds the HTTP client, the config file and sign-in. Without it, a program implements `sync::Remote` over
its own store and commits through the same tested code:

```toml
rmapi = { git = "https://github.com/MaymiPR/rmapi-rs", rev = "<commit>", default-features = false }
```

`cargo doc --open -p rmapi` shows the API.

## Building and contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Security reports: [SECURITY.md](SECURITY.md).

## Security

**What it protects.** The config file with the device and user tokens is kept readable by its owner only on Linux
and macOS, set again at every save. The tokens are sent only to the hosts saved with them at pairing. Every
connection uses TLS with the server's certificate checked. `get --extract` writes only safe file names, and names
are printed with control characters shown as `?`.

**What it does not.** rmapi does what the server it talks to says: a server you do not trust can change or remove
your library. Anyone who can read the config file has the tokens, which give full access to the account.
`mget -d` removes local files of documents that are gone from the cloud, as its name says; a library whose root
is missing removes nothing.

**What you do.** Keep the config file to yourself, and use `rmapi reset` to remove it from a machine you leave.

A way to make rmapi send a token where it should not, or write outside the folder a command was given, is a
security bug: please report it privately, as [SECURITY.md](SECURITY.md) describes, not in a public issue.

## License

[AGPL-3.0](LICENSE), as the Go rmapi it is ported from. rmapi was written by Javier Uruen Val and is maintained by
ddvk and its contributors.
