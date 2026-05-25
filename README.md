# blitz

**HTTP & WebSocket stress tester** — single static binary, zero runtime dependencies.  
Fire requests at your targets and watch real-time results in your terminal.

## Quick install

```bash
curl -LO https://github.com/user/blitz/releases/latest/download/blitz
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

## Config file

```yaml
url: https://example.com
rpm: 120
duration: 60
workers: 4
method: POST
body: '{"key": "value"}'
headers:
  Authorization: Bearer xxx
  Content-Type: application/json
mode: http
timeout: 10
verbose: false
no_dashboard: false
```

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
