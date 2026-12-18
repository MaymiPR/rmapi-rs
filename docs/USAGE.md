# Using rmapi

Every command of the Go rmapi v0.0.35 is here, with the same names and flags:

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
| `patch` | replace, add or remove files inside a document, keeping its id |
| interactive shell | `rmapi` without a command, with Tab completion |

## Examples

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

## Paths

Paths start at `/`. A name with a `/` in it (the tablet allows `notebook 5/7/2023`) is written with `\/`. The last
part of a path for `ls` may be a pattern: `*`, `?` and `[a-z]`, matched without regard to case. The trash is the
folder `/trash`.

## patch

`patch` names a document's files as in the document (`<id>.content`, `<id>/<page id>.rm`) or short: `.content`,
`.metadata` or `.pdf`, and `<page id>.rm` for a page. `--remove NAME` takes a file out. Every other file, and the
document's id, stay as they were; it is one commit.

## Without a terminal

`-ni` makes a command fail instead of asking for a code, for scripts and timers.

## Scripts

With `-json`, `put`, `mkdir`, `patch`, `get` and `geta` print the entry as `ls` lists it, with its `path`; `get` and
`geta` add the `file` they wrote (`get` also every path in `files`). `text` adds its `markdown`, the `pages` it came
from (each with its `id` and `markdown`), and the `file` with `-o`. `mv` prints the moved entries, and `rm` the removed
ones, each with `purged`. Nothing else goes to stdout. `get --extract` writes a folder with the document's files as
the cloud stores them (`<id>.metadata`, `<id>.content`, `<id>/<page id>.rm`), the layout of an unzipped `.rmdoc`.

## Exit codes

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
