# Configuration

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

## A self-hosted cloud

Point rmapi at the server before the first command, either for one run or in the config file (above):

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
