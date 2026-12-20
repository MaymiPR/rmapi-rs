# Changelog

User-facing changes per version, newest first. `## Unreleased` collects the next release. Under each version:
`### New`, `### Improved`, `### Fixed`, `### Known issues`, each only when it has content. The history of the Go
rmapi before this port is in its [CHANGELOG](https://github.com/ddvk/rmapi/blob/master/CHANGELOG.md).

## Unreleased

### New

- `ink::page_svg` draws a whole v6 page as SVG: its typed text in the fonts given, each letter as its outline as the
  PDF export draws it, the marks of typed text (bullets, check boxes, the line through a ticked item) and its ink.
  The SVG holds only shapes, not the text itself. `ink::svg` still draws the ink alone.
- The crate `rm-system` holds `persist`, the lasting changes to a tablet's system files under `/etc` that rmTripletap,
  rmKeepAwake, rmfakecloud-proxy-rs and rmLink share, in place of a copy in each.

## 0.1.0

### New

- `geta --fonts <folder>` and `Fonts::from_dir` set typed text in the owner's own copies of reMarkable Sans and
  reMarkable Serif Small, at the tablet's sizes; faces the folder lacks stay in the shipped fonts.
  `lines::parse_with` and `export::render_with` take the font set.
- rmapi in Rust: `ls`, `stat`, `account`, `refresh`, `help`, `version` and `reset`, with the Go rmapi's flags and
  config file.
- `cd`, `pwd`, `find`, `get`, `mget` and the interactive shell with Tab completion of commands and paths. `get -o`
  picks the output folder.
- `mkdir`, `put`, `mput`, `mv`, `rm` and `nuke`. `put` takes PDF, EPUB, `.rm` and `.rmdoc` files, with `--force`,
  `--content-only`, `--coverpage`, `--currentpage`, `--contrast`, `--tag` and `--legacy-content`. `rm --purge`
  deletes for good.
- `geta` (`-p`, `-a`, `-n`, `-o`): a PDF of a document with its strokes, highlights and typed text, from `.lines`
  versions 3, 5 and 6.
- Release archives for Linux, macOS and Windows on x86-64 and arm64, with checksums and provenance attestations.
- `-json` prints the result of `put`, `mkdir`, `mv`, `rm`, `get`, `geta` and `patch`: the entries with their ids
  and paths, and the files written.
- Exit codes tell failures apart: 2 usage, 3 not found, 4 not signed in, 5 conflict, 6 the cloud.
- `get --extract`: the document's files in a folder instead of an `.rmdoc`.
- Static Linux binaries (`musl`) for x86-64 and arm64.
- `patch`: replace, add or remove files inside a document in one commit, keeping its id (what `rmpatch` did next
  to the Go rmapi).
- The library as its own crate, `rmapi`, documented, with the HTTP client behind the default `net` feature, so
  other programs can use the formats and the sync model with a store of their own. It also builds the files of new
  documents and folders, patches a document (`Tree::patch`), and lists what changed between two copies of the
  library (`sync::diff`).
- `geta` draws pens as the tablet does, typed text with its headings, lists, check boxes, bold and italic, notebook
  pages at the size of the tablet they were written on, and their templates; `--templates <folder>` uses the
  tablet's own `.template` files. The library's `lines` and `export` are the reader and the export rmfakecloud-rs
  uses (`annotate` is now `export`).
- `text`: the typed text of a document as Markdown (headings, bullets, numbered lists, check boxes, bold and
  italic), the way rmObsidian writes page notes; `-o` writes it to a file. The library has it as `lines::markdown`.
- The library can mirror a library with a broken document (`Tree::lenient`): the document is kept as the server
  has it and reported, so one unreadable `.metadata` or missing blob does not block every write. It can also add a
  file whose blob is already stored (`Doc::add_stored`).
- The library reads the strokes of a v6 page with their layers (`ink::read_strokes`), moves them between the frame
  of a PDF page and of a notebook page (`ink::Frame`, `ink::Stroke::transformed`), writes them into a layer of a
  page the tablet keeps editing (`ink::write_strokes`, `ink::blank_page`), and draws a page's ink as SVG
  (`ink::svg`).
- The library writes the typed text of a v6 page from Markdown (`lines::set_markdown`, `lines::page_with_markdown`)
  the way the tablet edits it: characters that stay keep their ids, removed ones stay as tombstones, new ones come
  from an author of their own, and check boxes follow the tablet's rules. Every other block of the page stays byte
  for byte. `lines::text_items`, `lines::delete_text_items` and `lines::clock` say who wrote which text and take it
  out again.
- Hosts (`authhost`, `synchost`, `connecthost`) and a CA bundle (`cafile`) in the config file; `RMAPI_CA_FILE` and
  `RMAPI_CACHE_DIR`.

### Improved

- Fonts are read with `skrifa`, which is maintained, in place of `ttf-parser`, which is not; every letter keeps
  its shape and width.
- `geta` draws the template of a landscape page, across the page as the tablet shows it, from the name for
  lines, grids and dots or from the tablet's own landscape `.template` files.
- `ink::svg` draws ballpoints as the tablet's screen shows them: a software 3 ballpoint's grain thins out from full
  ink at pressure 0.7 to half the line at the lightest touch, and to 95% when moved fast; a software 2 ballpoint
  loses about 8% below pressure 0.8. `ink::svg_with` with `Look::Pdf` keeps the look of the PDF export, which stays
  solid, as the tablet's own export is.
- `ink::svg` draws paintbrushes and markers as the tablet's screen shows them: a software 3 paintbrush at its stored
  width, lighter as it is pressed lightly and thinner and lighter when moved fast, instead of graphite specks; a
  marker at its full stored width, a software 3 one lighter when moved fast, a software 2 one with its light
  stipple. The PDF export keeps the widths of the tablet's export.
- `ink::svg` draws a software 3 shader a fifth lighter when moved fast, as the tablet's screen does.
- `ink::svg` draws pencils as dense as the tablet's screen shows them, at their full stored width: a software 3
  pencil's grain fills a fifth of the line at pressure 0.4 and all of it from about 0.95, a mechanical pencil is
  always dense, and a software 2 pencil shows one of its three masks by pressure. The PDF keeps its graphite.
- `geta` and `ink::svg` draw colours from the tablet's own palette: red, green, pink, cyan, purple and the yellows
  as the tablet holds them, and the pale blue, orange and light grey of ids 14 to 16, which were black. A
  highlighter without a colour is the tablet's light yellow, and one in its quarter-strength black is laid over the
  page instead of darkening it, as on the tablet.
- `geta`: typed text is set in IBM Plex Sans and Noto Serif, chosen by measuring the tablet's own PDF export: Plex
  Sans has the tablet's x-height and cap height at its sizes, second subheadings are Medium as on the tablet, and
  titles have the tablet's taller lowercase. Letters these fonts lack come from Noto Sans.
- A write that leaves the library as it was writes no new root, so the server keeps its generation and no tablet
  is told to sync.
- The release binaries are built with link-time optimization and without debug symbols.

### Fixed

- `--help`, `-h`, `--version` and `-V` after any command answer without signing in or reaching the cloud, and
  `reset --help` shows its help instead of removing the config file.
- Writing typed text on a page whose author numbers are out of range is an error, not a stop of the program.
- A server with no library root no longer empties a library the cache knows to hold documents: the refresh is an
  error instead. `mget -d` removes nothing when the library folder is empty and the local copy has files.
- The index writer refuses a row it could not read back: a hash that is not 64 hex digits, or a type or id that
  is empty or holds a `:`, a line break or another control character (`sync::index::Entry::check`).
- Reading a page, a template or a document archive stays within fixed limits whatever the file claims: a run of
  deleted typed characters keeps only the ids other text is anchored to, template expressions nest at most 64 deep
  with at most 1024 tokens, every repeated tile and path segment of a template counts against its budget, and an
  archive unpacks to at most 1 GiB. `templates::validate` draws the template once on a portrait page.
- `ink::write_strokes` replaces the strokes in groups inside the layer too, as software 3.29 keeps grouped strokes,
  so emptying a layer takes all of its handwriting off.
- `geta` and `ink::svg` draw a yellow highlight yellow again, not black: software 3.29 stores opaque black as the
  exact colour of a text highlight in a colour of the palette, so the stored colour now counts only for colour id 9
  and for ids the palette does not hold.
- `geta` and `export::render` draw the ink of a PDF page turned by `/Rotate` (on the page or inherited) where the
  tablet showed it, and an export of the ink alone keeps the turn on its blank pages. `export::pdf_page_sizes` gives
  the size a viewer shows, turned: a 612 x 792 page turned a quarter is 792 wide.
- `geta`: without template files, lined, margin and grid pages are ruled as the tablet's own template files rule
  them: the rows, the first line and the margin line in the tablet's places on every paper size.
- `geta`: typed text sits where the tablet's own PDF export puts it. A title or subheading on the first line is
  no longer 66 units too low, text keeps the tablet's margin of 4, list levels are 48 apart, list marks and check
  boxes have the tablet's size and place, and text is black.
- `geta`: pencil and paintbrush strokes from software 3 no longer change width, or vanish, with the direction
  they were drawn in. Highlights lie under the text in their own colour, and a highlight of a colour id the
  palette does not know is yellow instead of grey. Pens on pages from software 3 are drawn as the
  tablet's own PDF export draws them: ballpoint, marker, pencils and paintbrush at the tablet's widths, pencil
  grain by pressure, highlights at full strength with the Darken blend, and the tablet's blue.
- Every blob request names a file with an extension, as the reMarkable cloud requires.
- 429 and 5xx answers are retried with backoff and `Retry-After`; an expired user token is renewed during a run.
- The pairing prompt shows the configured host.
- A `~/.rmapi` that is not an rmapi config is skipped instead of stopping every command.
- Names containing `/` can be reached with `\/`; a folder wins over a file of the same name inside a path.
- Downloaded files get safe local names: a document called `..` or `a/b` cannot write outside the output folder.
- A download that fails leaves no partial `.rmdoc`.
- A refused user token says that the account needs a paired tablet or a new pairing.
- Document sizes in the library root stay the sum of the files after a move or an upload.
- `rm` moves to the trash instead of deleting.
- Writes keep unknown `.metadata` and `.content` fields; `mv` no longer rewrites the `.content`.
- New documents use the current `.content` format (formatVersion 2).
- An uploaded `.rmdoc` keeps its metadata, and a document id already in the library is not reused.
- The library root keeps its schema; a commit that keeps failing is reported as an error.
- On Windows, `put dir\file.pdf` names the document `file`.
- `geta` works without a `.pagedata`, draws strokes in their colors and in groups anchored to text, keeps strokes
  in the margin by enlarging the page, and leaves no `.zip` behind.
- `geta`: handwriting on a PDF page from software 3 lands where the tablet shows it. The tablet places it at 227
  units an inch on every page and screen; the export fitted it to the tablet's paper, which drew it too large and
  too high on most pages.
- Pairing saves the hosts with the tokens (`authhost`, `synchost`, `connecthost`), so later runs need no
  `RMAPI_HOST`, and saved tokens are sent only to the hosts that issued them. A config paired without hosts keeps
  its tokens when the cloud refuses them, and sends them nowhere until `RMAPI_HOST` or `RMAPI_AUTH` names the host
  once; that host then checks the device token and is saved with it. Names, typed text and errors are printed with
  control characters as `?`; `get` refuses to unpack a stored name that is not a safe file name; a server reply is
  read up to 1 GiB; the config file is made private on every save.

### Known issues

- `geta` draws an EPUB without its PDF on blank sheets.
