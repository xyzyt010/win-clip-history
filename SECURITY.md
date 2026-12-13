# Security policy

## Reporting a vulnerability

Please report security issues privately through GitHub's
[private vulnerability reporting](https://github.com/simplex-ss/win-clip-history/security/advisories/new)
instead of opening a public issue.

## Scope notes

- Clipboard history is stored **unencrypted** in
  `~/.local/share/win-clip-history/history.json` so any other process running
  as your user can read it. Do not rely on it for secrets.
- The app makes no network connections.
