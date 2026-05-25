use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[91m";
const GREEN: &str = "\x1b[92m";
const YELLOW: &str = "\x1b[93m";
const CYAN: &str = "\x1b[96m";
const MAGENTA: &str = "\x1b[95m";

fn c(color: &str, text: impl std::fmt::Display) -> String {
    format!("{color}{text}{RESET}")
}

const DFLT_RPM: f64 = 60.0;
const DFLT_DUR: f64 = 30.0;
const DFLT_WORKERS: usize = 1;
const DFLT_METHOD: &str = "GET";
const DFLT_TIMEOUT: f64 = 10.0;
const DFLT_WS_MSG: &str = r#"{"ping": 1}"#;

fn default_rpm() -> f64 { DFLT_RPM }
fn default_dur() -> f64 { DFLT_DUR }
fn default_workers() -> usize { DFLT_WORKERS }
fn default_method() -> String { DFLT_METHOD.to_string() }
fn default_timeout() -> f64 { DFLT_TIMEOUT }
fn default_ws_msg() -> String { DFLT_WS_MSG.to_string() }

#[derive(Parser)]
#[command(name = "blitz", version, about = "HTTP & WebSocket stress tester")]
enum Cli {
    #[command(about = "Run a stress test", alias = "r")]
    Run(RunArgs),
    #[command(about = "Install dependencies (tor, torsocks)")]
    Install(InstallArgs),
}

#[derive(Parser, Clone)]
struct RunArgs {
    #[arg(short = 'u', long)]
    url: Vec<String>,
    #[arg(long)]
    config: Option<String>,
    #[arg(short = 'r', long)]
    rpm: Option<f64>,
    #[arg(short = 'd', long)]
    duration: Option<f64>,
    #[arg(short = 'w', long)]
    workers: Option<usize>,
    #[arg(short = 'm', long)]
    method: Option<String>,
    #[arg(short = 'b', long)]
    body: Option<String>,
    #[arg(short = 'H', long = "header")]
    header: Vec<String>,
    #[arg(long)]
    mode: Option<String>,
    #[arg(long)]
    ws_message: Option<String>,
    #[arg(long)]
    ws_persistent: bool,
    #[arg(long)]
    timeout: Option<f64>,
    #[arg(short = 'v', long)]
    verbose: bool,
    #[arg(short = 'o', long)]
    output: Option<String>,
    #[arg(long)]
    no_dashboard: bool,
    #[arg(short = 'p', long)]
    proxy: Vec<String>,
    #[arg(long)]
    proxy_rotate: bool,
    #[arg(long)]
    tor: bool,
    #[arg(short = 'y', long)]
    yes: bool,
}

#[derive(Parser, Clone)]
struct InstallArgs {
    #[arg()]
    package: String,
    #[arg(short = 'y', long)]
    yes: bool,
}

#[derive(Deserialize, Clone, Default)]
struct TestConfig {
    url: String,
    name: Option<String>,
    #[serde(default = "default_rpm")]
    rpm: f64,
    #[serde(default = "default_dur")]
    duration: f64,
    #[serde(default = "default_workers")]
    workers: usize,
    #[serde(default = "default_method")]
    method: String,
    body: Option<String>,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default = "default_ws_msg")]
    ws_message: String,
    #[serde(default)]
    ws_persistent: bool,
    #[serde(default = "default_timeout")]
    timeout: f64,
    #[serde(default)]
    verbose: bool,
    #[serde(default)]
    no_dashboard: bool,
    output: Option<String>,
    #[serde(default)]
    proxies: Vec<String>,
    #[serde(default)]
    proxy_rotate: bool,
}

#[derive(Deserialize)]
struct ConfigFile {
    #[serde(default)]
    tests: Vec<TestConfig>,
    #[serde(default)]
    exit_on_failure: bool,
}

#[derive(Default)]
struct InnerStats {
    sent: u64,
    success: u64,
    fail: u64,
    latencies: VecDeque<f64>,
    errors: HashMap<String, u64>,
    status_codes: HashMap<u16, u64>,
}

struct SharedStats {
    inner: Mutex<InnerStats>,
    start: Instant,
}

#[derive(Serialize)]
struct Summary {
    sent: u64,
    success: u64,
    fail: u64,
    avg_ms: f64,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    min_ms: f64,
    max_ms: f64,
    rps: f64,
    errors: HashMap<String, u64>,
    status_codes: HashMap<u16, u64>,
}

impl SharedStats {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(InnerStats::default()),
            start: Instant::now(),
        })
    }

    fn record(&self, ok: bool, lat: f64, label: &str, status: u16) {
        let mut i = self.inner.lock().unwrap();
        i.sent += 1;
        if i.latencies.len() >= 10_000 {
            i.latencies.pop_front();
        }
        i.latencies.push_back(lat);
        if ok {
            i.success += 1;
        } else {
            i.fail += 1;
            *i.errors.entry(label.into()).or_insert(0) += 1;
        }
        if status > 0 {
            *i.status_codes.entry(status).or_insert(0) += 1;
        }
    }

    fn summary(&self) -> Summary {
        let i = self.inner.lock().unwrap();
        let mut v: Vec<f64> = i.latencies.iter().copied().collect();
        v.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());
        let n = v.len();
        let avg = if n > 0 { v.iter().sum::<f64>() / n as f64 } else { 0.0 };
        let elapsed = self.start.elapsed().as_secs_f64();
        let rps = if elapsed > 0.0 { i.sent as f64 / elapsed } else { 0.0 };

        let pct = |p: f64| -> f64 {
            if v.is_empty() { return 0.0; }
            let idx = ((v.len() as f64 * p / 100.0) - 1.0).max(0.0) as usize;
            v[idx.min(v.len() - 1)]
        };

        Summary {
            sent: i.sent,
            success: i.success,
            fail: i.fail,
            avg_ms: (avg * 100.0).round() / 100.0,
            p50_ms: (pct(50.0) * 100.0).round() / 100.0,
            p95_ms: (pct(95.0) * 100.0).round() / 100.0,
            p99_ms: (pct(99.0) * 100.0).round() / 100.0,
            min_ms: if n > 0 { (v[0] * 100.0).round() / 100.0 } else { 0.0 },
            max_ms: if n > 0 { (v[n - 1] * 100.0).round() / 100.0 } else { 0.0 },
            rps: (rps * 100.0).round() / 100.0,
            errors: i.errors.clone(),
            status_codes: i.status_codes.clone(),
        }
    }
}

async fn run_http(
    id: usize,
    url: String,
    method: String,
    headers: reqwest::header::HeaderMap,
    body: Option<String>,
    rpm: f64,
    dur: f64,
    to: f64,
    verbose: bool,
    stats: Arc<SharedStats>,
    stop: Arc<tokio::sync::Notify>,
    proxies: Vec<String>,
    proxy_rotate: bool,
) {
    let interval = Duration::from_secs_f64(60.0 / rpm);
    let deadline = Instant::now() + Duration::from_secs_f64(dur);

    let make_client = |proxy_url: Option<&str>| {
        let mut builder = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs_f64(to))
            .default_headers(headers.clone());
        if let Some(p) = proxy_url {
            builder = builder.proxy(reqwest::Proxy::all(p).expect("invalid proxy URL"));
        }
        builder.build().unwrap()
    };

    let clients: Vec<reqwest::Client> = if proxies.is_empty() {
        vec![make_client(None)]
    } else if proxy_rotate {
        proxies.iter().map(|p| make_client(Some(p))).collect()
    } else {
        let idx = (id - 1) % proxies.len();
        vec![make_client(Some(&proxies[idx]))]
    };

    let req_idx = Arc::new(AtomicUsize::new(0));

    loop {
        if Instant::now() >= deadline || stop.notified().now_or_never().is_some() {
            break;
        }

        let m = match method.to_uppercase().as_str() {
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            "PUT" => reqwest::Method::PUT,
            "DELETE" => reqwest::Method::DELETE,
            "PATCH" => reqwest::Method::PATCH,
            "HEAD" => reqwest::Method::HEAD,
            "OPTIONS" => reqwest::Method::OPTIONS,
            _ => {
                stats.record(false, 0.0, "BadMethod", 0);
                tokio::time::sleep(interval).await;
                continue;
            }
        };

        let t0 = Instant::now();
        let client = if clients.len() == 1 {
            &clients[0]
        } else {
            let idx = req_idx.fetch_add(1, Ordering::Relaxed) % clients.len();
            &clients[idx]
        };
        let req = client.request(m, &url);
        let req = if let Some(ref b) = body { req.body(b.clone()) } else { req };

        let (ok, label, status) = match req.send().await {
            Ok(r) => {
                let s = r.status().as_u16();
                let ok = (200..400).contains(&s);
                let _ = r.bytes().await;
                (ok, if ok { String::new() } else { format!("HTTP {s}") }, s)
            }
            Err(e) => {
                let lbl = if e.is_timeout() { "Timeout" }
                    else if e.is_connect() { "ConnErr" }
                    else if e.is_request() { "ReqErr" }
                    else { "HttpErr" };
                (false, lbl.to_string(), 0u16)
            }
        };

        let lat = t0.elapsed().as_secs_f64() * 1000.0;
        stats.record(ok, lat, &label, status);

        if verbose {
            let marker = if ok { c(GREEN, "\u{2713}") } else { c(RED, "\u{2717}") };
            let suffix = if label.is_empty() { status.to_string() } else { label };
            println!("  [{id:02}] {marker}  {lat:7.1}ms  {suffix}");
        }

        let slept = t0.elapsed();
        if slept < interval {
            tokio::time::sleep(interval - slept).await;
        }
    }
}

async fn run_ws(
    id: usize,
    url: String,
    msg: String,
    headers: Vec<(String, String)>,
    rpm: f64,
    dur: f64,
    to: f64,
    verbose: bool,
    persistent: bool,
    stats: Arc<SharedStats>,
    stop: Arc<tokio::sync::Notify>,
    _proxies: Vec<String>,
    _proxy_rotate: bool,
) {
    let interval = Duration::from_secs_f64(60.0 / rpm);
    let deadline = Instant::now() + Duration::from_secs_f64(dur);

    async fn connect(
        url: &str,
        headers: &[(String, String)],
    ) -> Result<tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >, String> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut req = url.into_client_request().map_err(|e| format!("{e}"))?;
        for (k, v) in headers {
            req.headers_mut().insert(
                http::HeaderName::from_bytes(k.as_bytes()).map_err(|e| format!("{e}"))?,
                http::HeaderValue::from_str(v).map_err(|e| format!("{e}"))?,
            );
        }
        let (ws, _) = tokio_tungstenite::connect_async(req).await.map_err(|e| format!("{e}"))?;
        Ok(ws)
    }

    async fn send_recv(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        msg: &str,
        to: f64,
    ) -> Result<f64, String> {
        use futures_util::SinkExt;
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        let t0 = Instant::now();
        ws.send(Message::Text(msg.into())).await.map_err(|e| format!("SendErr({e})"))?;
        match tokio::time::timeout(Duration::from_secs_f64(to), ws.next()).await {
            Ok(Some(Ok(_))) => Ok(t0.elapsed().as_secs_f64() * 1000.0),
            Ok(Some(Err(e))) => Err(format!("WS Closed({e})")),
            Ok(None) => Err("WS Closed".into()),
            Err(_) => Err("Timeout".into()),
        }
    }

    if persistent {
        while Instant::now() < deadline && stop.notified().now_or_never().is_none() {
            match connect(&url, &headers).await {
                Ok(mut ws) => {
                    while Instant::now() < deadline && stop.notified().now_or_never().is_none() {
                        let t0 = Instant::now();
                        match send_recv(&mut ws, &msg, to).await {
                            Ok(lat) => {
                                stats.record(true, lat, "", 0);
                                if verbose { println!("  [{id:02}] {}  {lat:7.1}ms  ws ok", c(GREEN, "\u{2713}")); }
                            }
                            Err(lbl) => {
                                stats.record(false, 0.0, &lbl, 0);
                                if verbose { println!("  [{id:02}] {}  {}ms  ws {lbl}", c(RED, "\u{2717}"), 0.0); }
                                break;
                            }
                        }
                        let slept = t0.elapsed();
                        if slept < interval { tokio::time::sleep(interval - slept).await; }
                    }
                    let _ = ws.close(None).await;
                }
                Err(e) => {
                    stats.record(false, 0.0, &format!("WS {e}"), 0);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    } else {
        while Instant::now() < deadline && stop.notified().now_or_never().is_none() {
            let t0 = Instant::now();
            match connect(&url, &headers).await {
                Ok(mut ws) => {
                    match send_recv(&mut ws, &msg, to).await {
                        Ok(lat) => {
                            stats.record(true, lat, "", 0);
                            if verbose { println!("  [{id:02}] {}  {lat:7.1}ms  ws ok", c(GREEN, "\u{2713}")); }
                        }
                        Err(lbl) => {
                            stats.record(false, 0.0, &lbl, 0);
                            if verbose { println!("  [{id:02}] {}  {}ms  ws {lbl}", c(RED, "\u{2717}"), 0.0); }
                        }
                    }
                    let _ = ws.close(None).await;
                }
                Err(e) => {
                    stats.record(false, 0.0, &format!("WS {e}"), 0);
                    if verbose { println!("  [{id:02}] {}  {}ms  ws WS {e}", c(RED, "\u{2717}"), 0.0); }
                }
            }
            let slept = t0.elapsed();
            if slept < interval { tokio::time::sleep(interval - slept).await; }
        }
    }
}

fn bar(pct: f64, w: usize) -> String {
    let filled = (w as f64 * pct.min(1.0)) as usize;
    format!("{}{}", c(GREEN, "\u{2588}".repeat(filled)), c(DIM, "\u{2591}".repeat(w - filled)))
}

async fn live_display(stats: Arc<SharedStats>, dur: f64) {
    let start = Instant::now();
    loop {
        let elapsed = start.elapsed().as_secs_f64().min(dur);
        let remaining = (dur - elapsed).max(0.0);
        let s = stats.summary();
        let total = s.sent;
        let succ_rate = if total > 0 { s.success as f64 / total as f64 * 100.0 } else { 0.0 };

        let mut lines = vec![
            String::new(),
            format!("  {}{}", c(&format!("{BOLD}{CYAN}"), "\u{26a1} BLITZ"), c(DIM, "\u{2500}".repeat(50))),
            format!("  {}  {} / {:.0}s  ({} left)", bar(elapsed / dur, 32),
                c(BOLD, format!("{elapsed:.1}s")), dur, c(YELLOW, format!("{remaining:.1}s"))),
            String::new(),
            format!("  {:<12}  sent={}  ok={}  fail={}  rate={}",
                c(BOLD, "Requests"), c(CYAN, total), c(GREEN, s.success),
                if s.fail > 0 { c(RED, s.fail) } else { c(DIM, s.fail) },
                c(MAGENTA, format!("{succ_rate:.1}%"))),
            format!("  {:<12}  {}  ({:.0} rpm)",
                c(BOLD, "Throughput"), c(YELLOW, format!("{:.2} req/s", s.rps)), s.rps * 60.0),
            String::new(),
            format!("  {:<12}  avg={}  p50={}  p95={}  p99={}",
                c(BOLD, "Latency"), c(CYAN, format!("{:.1}ms", s.avg_ms)),
                c(CYAN, format!("{:.1}ms", s.p50_ms)),
                c(YELLOW, format!("{:.1}ms", s.p95_ms)), c(RED, format!("{:.1}ms", s.p99_ms))),
            format!("  {:<12}  min={:.1}ms  max={:.1}ms", c(BOLD, "Range"), s.min_ms, s.max_ms),
        ];

        if !s.status_codes.is_empty() {
            let mut v: Vec<_> = s.status_codes.iter().collect();
            v.sort_by_key(|(k, _)| **k);
            let codes = v.iter().map(|(&k, &v)| {
                let col = if (200..400).contains(&k) { GREEN } else { RED };
                format!("{col}{k}{RESET}={v}")
            }).collect::<Vec<_>>().join("  ");
            lines.push(format!("  {:<12}  {}", c(BOLD, "HTTP codes"), codes));
        }
        if !s.errors.is_empty() {
            let mut v: Vec<_> = s.errors.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            let errs = v.iter().map(|(k, &v)| format!("{RED}{k}{RESET}={v}")).collect::<Vec<_>>().join("  ");
            lines.push(format!("  {:<12}  {}", c(BOLD, "Errors"), errs));
        }
        lines.push(c(DIM, format!("  {}", "\u{2500}".repeat(50))));

        print!("\x1b[H\x1b[J{}", lines.join("\n"));

        if elapsed >= dur { break; }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn print_report(test: &TestConfig, s: &Summary, mode: &str) {
    let total = s.sent;
    let succ_rate = if total > 0 { s.success as f64 / total as f64 * 100.0 } else { 0.0 };
    println!();
    println!("{}", c(&format!("{BOLD}{CYAN}"), "\u{2501}\u{2501}\u{2501}  BLITZ FINAL REPORT  \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}"));
    if let Some(ref n) = test.name { println!("  Test       {}", c(BOLD, n)); }
    println!("  Target     {}", test.url);
    println!("  Mode       {}", mode.to_uppercase());
    println!("  Workers    {}", test.workers);
    println!("  RPM/worker {}   \u{2192}  total target RPM {}", test.rpm, test.rpm * test.workers as f64);
    println!("  Duration   {:.0}s", test.duration);
    println!();
    println!("{}", c(BOLD, "  Results"));
    println!("    Total sent   : {}", c(BOLD, total));
    println!("    Success      : {}  ({succ_rate:.2}%)", c(GREEN, s.success));
    let fail_col = if s.fail > 0 { RED } else { DIM };
    println!("    Failed       : {}", c(fail_col, s.fail));
    println!("    Actual RPS   : {}", c(YELLOW, s.rps));
    println!("    Actual RPM   : {:.1}", s.rps * 60.0);
    println!();
    println!("{}", c(BOLD, "  Latency"));
    println!("    min  : {:.2} ms", s.min_ms);
    println!("    avg  : {:.2} ms", s.avg_ms);
    println!("    p50  : {:.2} ms", s.p50_ms);
    println!("    p95  : {:.2} ms", s.p95_ms);
    println!("    p99  : {:.2} ms", s.p99_ms);
    println!("    max  : {:.2} ms", s.max_ms);
    if !s.status_codes.is_empty() {
        println!();
        println!("{}", c(BOLD, "  HTTP Status Codes"));
        let mut codes: Vec<_> = s.status_codes.iter().collect();
        codes.sort_by_key(|(k, _)| **k);
        for (&code, &count) in &codes {
            let col = if (200..400).contains(&code) { GREEN } else { RED };
            println!("    {} : {}", c(col, code), count);
        }
    }
    if !s.errors.is_empty() {
        println!();
        println!("{}", c(BOLD, "  Error Breakdown"));
        let mut errs: Vec<_> = s.errors.iter().collect();
        errs.sort_by(|a, b| b.1.cmp(a.1));
        for (err, count) in &errs { println!("    {:<28} : {}", c(RED, err), count); }
    }
    if let Some(ref path) = test.output {
        let out = serde_json::json!({
            "config": { "url": test.url, "mode": mode, "workers": test.workers,
                "rpm": test.rpm, "duration": test.duration, "timeout": test.timeout },
            "stats": s,
        });
        if let Ok(f) = std::fs::File::create(path) {
            serde_json::to_writer_pretty(f, &out).ok();
            println!();
            println!("  {} JSON report saved to {}", c(GREEN, "\u{2713}"), c(CYAN, path));
        }
    }
    println!("{}", c(DIM, "\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}"));
}

fn print_summary(results: &[(String, Summary)]) {
    println!();
    println!("{}", c(&format!("{BOLD}{CYAN}"), "\u{2501}\u{2501}\u{2501}  BLITZ SUMMARY  \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}"));
    println!("  {:<20}  {:<8}  {:>5}  {:>5}  {:>5}  {:>8}", "Test", "Status", "Sent", "OK", "Fail", "P95");
    println!("  {}", c(DIM, "\u{2500}".repeat(60)));
    for (name, s) in results {
        let pass = s.fail == 0;
        let status = if pass { c(GREEN, "\u{2713} PASS") } else { c(RED, "\u{2717} FAIL") };
        let p95 = if s.sent > 0 { format!("{:.0}ms", s.p95_ms) } else { "-".into() };
        println!("  {:<20}  {:<8}  {:>5}  {:>5}  {:>5}  {:>8}", name, status, s.sent, s.success, s.fail, p95);
    }
    println!("  {}", c(DIM, "\u{2500}".repeat(60)));
    let total_sent: u64 = results.iter().map(|r| r.1.sent).sum();
    let total_ok: u64 = results.iter().map(|r| r.1.success).sum();
    let total_fail: u64 = results.iter().map(|r| r.1.fail).sum();
    println!("  {:<20}  {:<8}  {:>5}  {:>5}  {:>5}", "TOTAL", "", total_sent, total_ok, total_fail);
    println!("{}", c(DIM, "\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}"));
}

async fn run_single_test(test: TestConfig, global_stop: Arc<tokio::sync::Notify>) -> Summary {
    let mode = test.mode.clone()
        .unwrap_or_else(|| if test.url.starts_with("ws") { "ws".into() } else { "http".into() });

    let mut http_headers = reqwest::header::HeaderMap::new();
    let mut ws_headers: Vec<(String, String)> = Vec::new();

    if mode == "http" {
        for (k, v) in &test.headers {
            http_headers.insert(
                reqwest::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                reqwest::header::HeaderValue::from_str(v).unwrap(),
            );
            ws_headers.push((k.clone(), v.clone()));
        }
    } else {
        for (k, v) in &test.headers {
            ws_headers.push((k.clone(), v.clone()));
        }
    }

    let stats = SharedStats::new();
    let stop = Arc::new(tokio::sync::Notify::new());

    let name = test.name.clone().unwrap_or_else(|| test.url.clone());
    println!("{} {}{}",
        c(&format!("{BOLD}{CYAN}"), "\u{26a1}"),
        c(BOLD, &name),
        c(DIM, format!("  ({})", mode.to_uppercase())));
    println!("   target={}  workers={}  rpm/worker={}  total-rpm={}  duration={}s  timeout={}s",
        c(CYAN, &test.url),
        c(CYAN, test.workers.to_string()),
        c(CYAN, test.rpm.to_string()),
        c(CYAN, (test.rpm * test.workers as f64).to_string()),
        c(CYAN, (test.duration as u64).to_string()),
        c(DIM, test.timeout.to_string()),
    );
    if !test.proxies.is_empty() {
        let strat = if test.proxy_rotate { "per-request" } else { "per-worker" };
        println!("   proxies={}  strategy={}", c(MAGENTA, test.proxies.join(", ")), c(YELLOW, strat));
    }
    println!();

    let mut handles = vec![];
    for i in 0..test.workers {
        let stats = stats.clone();
        let stop = stop.clone();
        let url = test.url.clone();
        let method = test.method.clone();
        let body = test.body.clone();
        let ws_msg = test.ws_message.clone();
        let hdrs = http_headers.clone();
        let wshdrs = ws_headers.clone();
        let m = mode.clone();

        if m == "http" {
            handles.push(tokio::spawn(run_http(i + 1, url, method, hdrs, body,
                test.rpm, test.duration, test.timeout, test.verbose, stats, stop,
                test.proxies.clone(), test.proxy_rotate)));
        } else {
            handles.push(tokio::spawn(run_ws(i + 1, url, ws_msg, wshdrs,
                test.rpm, test.duration, test.timeout, test.verbose, test.ws_persistent, stats, stop,
                test.proxies.clone(), test.proxy_rotate)));
        }
    }

    let dash = if !test.no_dashboard && !test.verbose {
        let stats = stats.clone();
        Some(tokio::spawn(live_display(stats, test.duration)))
    } else { None };

    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs_f64(test.duration)) => {},
        _ = global_stop.notified() => {
            println!("{}", c(YELLOW, "\n[blitz] Interrupted \u{2014} wrapping up ..."));
        }
    }

    stop.notify_waiters();
    tokio::time::sleep(Duration::from_millis(200)).await;

    for h in &handles { h.abort(); }
    if let Some(ref h) = dash { h.abort(); }
    for h in handles { let _ = h.await; }
    if let Some(h) = dash { let _ = h.await; }

    let s = stats.summary();
    print_report(&test, &s, &mode);
    s
}

fn tor_warning() {
    println!();
    println!("{}", c(&format!("{BOLD}{YELLOW}"), "\u{26a0}\u{fe0f}  TOR / ONION ROUTING"));
    println!("{}", c(DIM, "Routing traffic through the Tor network has significant implications."));
    println!();
    println!("{}", c(BOLD, "  Side effects to be aware of:"));
    println!("  {} Unstable latency  \u{2014} p95/p99 numbers become meaningless because Tor", c(RED, "\u{2716}"));
    println!("                       routing changes constantly.");
    println!("  {} Variable bandwidth \u{2014} bottleneck is often the Tor network, not your API.", c(RED, "\u{2716}"));
    println!("  {} Shared exit nodes  \u{2014} noisy neighbors affect results.", c(RED, "\u{2716}"));
    println!("  {} Rate limits/blocks \u{2014} many APIs, CDNs, and WAFs block Tor exits.", c(RED, "\u{2716}"));
    println!("  {} WebSockets         \u{2014} long-lived connections can be unreliable over Tor.", c(RED, "\u{2716}"));
    println!("  {} Not reproducible   \u{2014} same test today vs tomorrow can behave very differently.", c(RED, "\u{2716}"));
    println!();
    println!("{}", c(BOLD, "  When it is useful:"));
    println!("  {} Test how your API behaves under real Tor/anonymized traffic.", c(GREEN, "\u{2714}"));
    println!("  {} Verify rate-limiting and blocking logic against Tor exit nodes.", c(GREEN, "\u{2714}"));
    println!("  {} Simulate users connecting from diverse, unpredictable IPs.", c(GREEN, "\u{2714}"));
    println!("  {} Validate anonymity/privacy requirements for your service.", c(GREEN, "\u{2714}"));
    println!();
}

fn check_tor_running() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:9050".parse().unwrap(),
        Duration::from_secs(2),
    ).is_ok()
}

fn install_tor(yes: bool) {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    println!("{} Detected: {os}/{arch}", c(&format!("{BOLD}{CYAN}"), "\u{1f310}"));

    let cmds: Vec<(&str, &str, &str)> = if os == "linux" {
        let id = std::process::Command::new("sh")
            .args(["-c", "cat /etc/os-release 2>/dev/null | grep -oP '(?<=^ID=).*' | tr -d '\"' || echo unknown"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default()
            .trim()
            .to_string();

        match id.as_str() {
            "debian" | "ubuntu" | "pop" | "mint" | "kali" | "elementary" =>
                vec![("apt-get update (refresh package index)", "apt",
                       "apt-get update -qq"),
                     ("apt-get install -y tor torsocks", "apt",
                       "apt-get install -y tor torsocks")],
            "fedora" | "rhel" | "centos" | "rocky" | "alma" =>
                vec![("dnf install -y tor torsocks", "dnf",
                       "dnf install -y tor torsocks")],
            "arch" | "manjaro" | "endeavouros" =>
                vec![("pacman -S --noconfirm tor torsocks", "pacman",
                       "pacman -S --noconfirm tor torsocks")],
            "alpine" =>
                vec![("apk add tor torsocks", "apk",
                       "apk add tor torsocks")],
            "opensuse" | "suse" =>
                vec![("zypper install -y tor torsocks", "zypper",
                       "zypper install -y tor torsocks")],
            "void" =>
                vec![("xbps-install -y tor torsocks", "xbps-install",
                       "xbps-install -y tor torsocks")],
            "gentoo" =>
                vec![("emerge net-vpn/tor net-proxy/torsocks", "emerge",
                       "emerge net-vpn/tor net-proxy/torsocks")],
            _ => vec![],
        }
    } else if os == "macos" {
        vec![("brew install tor torsocks", "brew", "brew install tor torsocks")]
    } else {
        vec![]
    };

    if cmds.is_empty() {
        eprintln!("{} Unsupported OS: {os}", c(RED, "\u{2717}"));
        eprintln!("  Install Tor manually: https://www.torproject.org/download/");
        std::process::exit(1);
    }

    println!();
    println!("{}", c(BOLD, "  The following commands will be executed:"));
    for (desc, _, _) in &cmds {
        println!("    {}", c(YELLOW, desc));
    }
    println!();

    if !yes {
        let mut input = String::new();
        print!("{} Continue? [Y/n] ", c(BOLD, "?"));
        use std::io::Write;
        std::io::stdout().flush().ok();
        if let Ok(n) = std::io::stdin().read_line(&mut input) {
            let trimmed = input.trim().to_lowercase();
            if n > 0 && !trimmed.is_empty() && trimmed != "y" && trimmed != "yes" {
                println!("{}", c(YELLOW, "Install cancelled."));
                std::process::exit(0);
            }
        }
    }

    for (_, bin, cmd) in &cmds {
        println!("  {} Running: {cmd}", c(CYAN, "\u{21b3}"));
        let status = std::process::Command::new("sh")
            .args(["-c", cmd])
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("  {} {} installed successfully", c(GREEN, "\u{2713}"), bin);
            }
            Ok(s) => {
                eprintln!("  {} {} failed with exit code {:?}", c(RED, "\u{2717}"), bin, s.code());
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("  {} Failed to run {bin}: {e}", c(RED, "\u{2717}"));
                std::process::exit(1);
            }
        }
    }

    println!();
    println!("{} Tor + torsocks installed.", c(GREEN, "\u{2713}"));
    println!("  Start Tor with: {}", c(YELLOW, "sudo systemctl start tor  (or: tor &)"));
    println!("  Then run:        {}", c(YELLOW, "blitz run --tor -u <url>"));
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    match cli {
        Cli::Run(args) => {
            if args.tor {
                tor_warning();
                if !args.yes {
                    let mut input = String::new();
                    print!("{} Continue with Tor routing? [y/N] ", c(BOLD, "?"));
                    use std::io::Write;
                    std::io::stdout().flush().ok();
                    std::io::stdin().read_line(&mut input).ok();
                    if input.trim().to_lowercase() != "y" && input.trim().to_lowercase() != "yes" {
                        println!("{}", c(YELLOW, "Tor routing cancelled."));
                        std::process::exit(0);
                    }
                }

                if !check_tor_running() {
                    eprintln!("{} Tor does not appear to be running on 127.0.0.1:9050", c(RED, "\u{2717}"));
                    eprintln!("  Install Tor: {}", c(YELLOW, "blitz install tor"));
                    eprintln!("  Start Tor:   {}", c(YELLOW, "sudo systemctl start tor  (or: tor &)"));
                    std::process::exit(1);
                }
                println!("{} Tor SOCKS proxy detected on 127.0.0.1:9050", c(GREEN, "\u{2713}"));
            }

            let global_stop = Arc::new(tokio::sync::Notify::new());
            let global_stop_clone = global_stop.clone();

            tokio::spawn(async move {
                tokio::signal::ctrl_c().await.ok();
                global_stop_clone.notify_waiters();
            });

            let mut results: Vec<(String, Summary)> = Vec::new();
            let proxies = if args.tor {
                let mut p = args.proxy.clone();
                p.push("socks5://127.0.0.1:9050".into());
                p
            } else {
                args.proxy.clone()
            };

            if let Some(config_path) = &args.config {
                let content = match std::fs::read_to_string(config_path) {
                    Ok(c) => c,
                    Err(e) => { eprintln!("[blitz] Cannot read config: {e}"); std::process::exit(1); }
                };
                let cfg: ConfigFile = match serde_yaml::from_str(&content) {
                    Ok(c) => c,
                    Err(e) => { eprintln!("[blitz] Invalid config: {e}"); std::process::exit(1); }
                };

                if cfg.tests.is_empty() {
                    eprintln!("[blitz] No tests defined in config");
                    std::process::exit(1);
                }

                for test in &cfg.tests {
                    if global_stop.notified().now_or_never().is_some() { break; }
                    let mut test = test.clone();
                    let name = test.name.clone().unwrap_or_else(|| test.url.clone());
                    if args.tor {
                        test.proxies.push("socks5://127.0.0.1:9050".into());
                    }
                    let s = run_single_test(test, global_stop.clone()).await;
                    results.push((name, s));
                    if cfg.exit_on_failure && results.last().map(|r| r.1.fail > 0).unwrap_or(false) {
                        println!("{}", c(RED, "\n[blitz] Test failed — exiting pipeline (exit_on_failure)"));
                        break;
                    }
                }
            } else if !args.url.is_empty() {
                for url in &args.url {
                    if global_stop.notified().now_or_never().is_some() { break; }
                    let test = TestConfig {
                        url: url.clone(),
                        name: Some(url.clone()),
                        rpm: args.rpm.unwrap_or(DFLT_RPM),
                        duration: args.duration.unwrap_or(DFLT_DUR),
                        workers: args.workers.unwrap_or(DFLT_WORKERS),
                        method: args.method.clone().unwrap_or_else(|| DFLT_METHOD.into()),
                        body: args.body.clone(),
                        headers: {
                            let mut h = HashMap::new();
                            for header in &args.header {
                                if let Some((k, v)) = header.split_once(':') {
                                    h.insert(k.trim().to_string(), v.trim().to_string());
                                } else {
                                    eprintln!("[blitz] Bad header (missing colon): {header}");
                                    std::process::exit(1);
                                }
                            }
                            h
                        },
                        mode: args.mode.clone(),
                        ws_message: args.ws_message.clone().unwrap_or_else(|| DFLT_WS_MSG.into()),
                        ws_persistent: args.ws_persistent,
                        timeout: args.timeout.unwrap_or(DFLT_TIMEOUT),
                        verbose: args.verbose,
                        no_dashboard: args.no_dashboard || args.url.len() > 1,
                        output: args.output.clone(),
                        proxies: proxies.clone(),
                        proxy_rotate: args.proxy_rotate,
                    };
                    let s = run_single_test(test, global_stop.clone()).await;
                    results.push((url.clone(), s));
                }
            } else {
                eprintln!("[blitz] Provide at least one --url or a --config file");
                std::process::exit(1);
            }

            if results.len() > 1 {
                print_summary(&results);
            }
        }
        Cli::Install(install) => {
            match install.package.to_lowercase().as_str() {
                "tor" | "torsocks" => install_tor(install.yes),
                other => {
                    eprintln!("{} Unknown package: {other}", c(RED, "\u{2717}"));
                    eprintln!("  Available: {}", c(YELLOW, "tor"));
                    std::process::exit(1);
                }
            }
        }
    }
}
