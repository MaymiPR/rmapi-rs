# Changelog

User-facing changes per version, newest first. `## Unreleased` collects the next release. Under each version:
`### New`, `### Improved`, `### Fixed`, `### Known issues`, each only when it has content. The history of the Go
rmapi before this port is in its [CHANGELOG](https://github.com/ddvk/rmapi/blob/master/CHANGELOG.md).

## Unreleased

### New

- rmapi in Rust: `ls`, `stat`, `account`, `refresh`, `help`, `version` and `reset`, with the Go rmapi's flags and
  config file.
- `cd`, `pwd`, `find`, `get`, `mget` and the interactive shell with Tab completion of commands and paths. `get -o`
  picks the output folder.
- Hosts (`authhost`, `synchost`, `connecthost`) and a CA bundle (`cafile`) in the config file; `RMAPI_CA_FILE` and
  `RMAPI_CACHE_DIR`.

### Fixed

- Every blob request names a file with an extension, as the reMarkable cloud requires.
- 429 and 5xx answers are retried with backoff and `Retry-After`; an expired user token is renewed during a run.
- The pairing prompt shows the configured host.
- A `~/.rmapi` that is not an rmapi config is skipped instead of stopping every command.
- Names containing `/` can be reached with `\/`; a folder wins over a file of the same name inside a path.
- Downloaded files get safe local names: a document called `..` or `a/b` cannot write outside the output folder.
- A download that fails leaves no partial `.rmdoc`.
- A refused user token says that the account needs a paired tablet or a new pairing.
