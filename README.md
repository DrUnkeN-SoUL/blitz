# blitz

**HTTP & WebSocket stress tester** — single static binary, zero runtime dependencies.  
Fire requests at your targets and watch real-time results in your terminal.

## Quick install

```bash
curl -LO https://github.com/DrUnkeN-SoUL/blitz/releases/latest/download/blitz
chmod +x blitz
./blitz --help
```

## Usage

```bash
# Basic HTTP GET, 60 RPM, 30 seconds
blitz -u https://example.com

# Custom rate, duration, and workers
blitz -u https://example.com -r 120 -d 60 -w 4

# Multiple URLs
blitz -u https://a.com -u https://b.com -u https://c.com

# POST with body and headers
blitz -u https://example.com/api -m POST -b '{"key":"value"}' -H "Authorization: Bearer xxx"

# WebSocket mode
blitz -u wss://example.com/ws --mode ws --ws-message '{"action":"ping"}'

# Config file
blitz --config tests.yaml

# JSON output (no terminal dashboard)
blitz -u https://example.com -o results.json --no-dashboard
```

## Config file (multi-test pipeline)

Define multiple scenarios with per-test settings for CI/CD.

```yaml
exit_on_failure: true

tests:
  - name: "Health Check"
    url: "https://api.example.com/health"
    method: GET
    rpm: 60
    duration: 10
    workers: 2

  - name: "Login"
    url: "https://api.example.com/login"
    method: POST
    body: '{"user":"admin","pass":"secret"}'
    headers:
      Content-Type: application/json
    rpm: 30
    duration: 5
    workers: 1

  - name: "Dashboard"
    url: "https://api.example.com/dashboard"
    headers:
      Authorization: "Bearer <token>"
    rpm: 120
    duration: 30
    workers: 4
```

Each test inherits no defaults — settings must be provided per-test.  
A summary table with pass/fail status is printed at the end.

## CLI options

| Option | Description |
|---|---|
| `-u, --url <URL>` | Target URL(s) — repeatable |
| `--config <FILE>` | YAML config file |
| `-r, --rpm <NUM>` | Requests per minute (default: 60) |
| `-d, --duration <SEC>` | Test duration in seconds (default: 30) |
| `-w, --workers <NUM>` | Concurrent workers (default: 1) |
| `-m, --method <METHOD>` | HTTP method (default: GET) |
| `-b, --body <BODY>` | Request body |
| `-H, --header <HEADER>` | Custom header(s) — repeatable |
| `--mode <MODE>` | `http` or `ws` |
| `--ws-message <MSG>` | WebSocket message payload (default: `{"ping":1}`) |
| `--ws-persistent` | Keep WebSocket connection open |
| `--timeout <SEC>` | Request timeout (default: 10) |
| `-v, --verbose` | Verbose output |
| `-o, --output <FILE>` | Output results to JSON file |
| `--no-dashboard` | Disable real-time terminal dashboard |
| `-h, --help` | Print help |
| `-V, --version` | Print version |

## Building from source

```bash
# Using Docker (recommended — produces static musl binary)
./build.sh

# Or natively (requires Rust toolchain)
cargo build --release
```

The Docker build produces a fully static binary at `./blitz` (~3 MB).

## CI/CD

Push a tag matching `v*` to automatically build and create a GitHub Release:

```bash
git tag v0.1.0
git push origin v0.1.0
```

The [release workflow](.github/workflows/release.yml) builds the static binary with Docker and uploads it to the release.  
A [CI workflow](.github/workflows/ci.yml) runs on every push/PR to `main` to verify the build.
