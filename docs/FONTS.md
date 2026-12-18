# Fonts for geta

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
