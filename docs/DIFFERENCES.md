# What is different from the Go rmapi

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
  your own copies of reMarkable Sans and reMarkable Serif Small, exactly as the tablet sets it ([FONTS.md](FONTS.md)).
- `put --tag` tags the new document ([ddvk/rmapi#82](https://github.com/ddvk/rmapi/pull/82)).
- Failures exit with codes that say what failed, and `-json` covers what the write commands did ([USAGE.md](USAGE.md)).
- `patch` replaces files inside a document, and `get --extract` writes them as plain files.

Known limit of `geta`: an EPUB without its PDF is drawn on blank sheets.
The tablet's templates are not part of this project: copy them from `/usr/share/remarkable/templates` on the
tablet.
