# Security

rmapi holds a device token and a user token that give full access to a reMarkable account's documents, and it reads
and writes that account's library. A way to make rmapi send a token to a host the user did not configure, write a
file outside the folder a command was given, run something from the content of a document, or damage a library
beyond what a command says it does, is a security bug.

Please report one privately with GitHub's **Report a vulnerability** button (Security tab > Advisories), not in a
public issue. Include the version or commit, the system, and the steps that trigger it. Leave out your tokens, host
names and documents.

Fixes go into `main` and the next release; only the newest release is supported.

After a report: an answer within 7 days, and a fix or a plan within 30. A fix is released before its details are
made public; the advisory then names the fixed version and credits the reporter, if they want that. How a fix is
made is in [CONTRIBUTING.md](https://github.com/MaymiPR/rmfakecloud-rs/blob/main/CONTRIBUTING.md#security-fixes).

The config file holds the tokens: keep it readable by its owner only (rmapi writes it that way on Linux and macOS),
and never attach it to an issue. `rmapi reset` removes it.
