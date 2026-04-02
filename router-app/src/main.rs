use std::{
    net::SocketAddr,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{anyhow, Context, Result};
use axum::{
    extract::State,
    http::HeaderMap,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_http::{services::ServeDir, trace::TraceLayer};

#[derive(Clone)]
struct AppState {
    log_dir: String,
    runtime: Arc<Mutex<RuntimeState>>,
    admin_password: String,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    timestamp_utc: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct DnsProfile {
    name: &'static str,
    doh_url: &'static str,
    blocks_ads: bool,
    security_score: u8,
    speed_score: u8,
}

#[derive(Debug, Deserialize)]
struct SetDnsRequest {
    profile: String,
}

#[derive(Debug, Serialize)]
struct ActionResponse {
    ok: bool,
    message: String,
}

#[derive(Debug, Serialize)]
struct DnsStatusResponse {
    active_profile: String,
    rotations: u64,
    last_rotated_at_utc: Option<DateTime<Utc>>,
    security_score: u8,
    speed_score: u8,
    recommendation: String,
}

#[derive(Debug, Serialize, Clone)]
struct DnsRotationEvent {
    from_profile: String,
    to_profile: String,
    reason: String,
    timestamp_utc: DateTime<Utc>,
}

#[derive(Debug, Serialize, Clone)]
struct ConnectedDevice {
    ip: String,
    mac: Option<String>,
    hostname: Option<String>,
    source: String,
}

#[derive(Debug, Serialize, Clone)]
struct WifiStatusResponse {
    current_channel: u16,
    rotations: u64,
    last_rotated_at_utc: Option<DateTime<Utc>>,
    recommendation: u16,
    quality_note: String,
}

#[derive(Debug, Serialize, Clone)]
struct WifiRotationEvent {
    from_channel: u16,
    to_channel: u16,
    issue_type: String,
    timestamp_utc: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct AutoOptimizeResponse {
    ok: bool,
    actions: Vec<String>,
    timestamp_utc: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
struct LoginRequest {
    password: String,
}

#[derive(Debug, Serialize)]
struct NetworkDiagnostics {
    target: String,
    avg_latency_ms: Option<f32>,
    packet_loss_percent: Option<f32>,
    jitter_ms: Option<f32>,
    note: String,
}

#[derive(Debug, Serialize)]
struct SecurityStatus {
    admin_password_set: bool,
    dns_blocks_ads: bool,
    tls_recommendation: String,
    hardening_note: String,
}

#[derive(Debug, Clone)]
struct RuntimeState {
    active_dns_profile: String,
    dns_rotations: u64,
    dns_history: Vec<DnsRotationEvent>,
    last_dns_rotated_at_utc: Option<DateTime<Utc>>,
    current_wifi_channel: u16,
    wifi_rotations: u64,
    wifi_history: Vec<WifiRotationEvent>,
    last_wifi_rotated_at_utc: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
struct WifiRecommendation {
    band: String,
    current_channel: u16,
    recommended_channel: u16,
    reason: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let state = AppState {
        log_dir: "/tmp/router-app".to_string(),
        admin_password: std::env::var("ROUTER_APP_ADMIN_PASSWORD")
            .unwrap_or_else(|_| "changeme".to_string()),
        runtime: Arc::new(Mutex::new(RuntimeState {
            active_dns_profile: "cloudflare".to_string(),
            dns_rotations: 0,
            dns_history: Vec::new(),
            last_dns_rotated_at_utc: None,
            current_wifi_channel: 6,
            wifi_rotations: 0,
            wifi_history: Vec::new(),
            last_wifi_rotated_at_utc: None,
        })),
    };

    ensure_runtime_dirs(&state.log_dir)?;
    start_log_prune_scheduler(state.log_dir.clone());

    let static_dir = if Path::new("/opt/router-app-static").exists() {
        "/opt/router-app-static"
    } else {
        "static"
    };

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/admin/login", post(admin_login))
        .route("/api/dns/profiles", get(dns_profiles))
        .route("/api/dns/set", post(set_dns_profile))
        .route("/api/dns/status", get(dns_status))
        .route("/api/network/devices", get(connected_devices))
        .route("/api/network/diagnostics", get(network_diagnostics))
        .route("/api/security/status", get(security_status))
        .route("/api/wifi/recommend", get(wifi_recommendation))
        .route("/api/wifi/status", get(wifi_status))
        .route("/api/optimize/auto", post(auto_optimize))
        .route("/api/retention/prune", post(prune_logs))
        .with_state(state)
        .nest_service("/", ServeDir::new(static_dir))
        .layer(TraceLayer::new_for_http());

    let addr = SocketAddr::from(([0, 0, 0, 0], 8080));
    println!("router-app listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn start_log_prune_scheduler(log_dir: String) {
    tokio::spawn(async move {
        loop {
            match prune_older_than_24h(&log_dir) {
                Ok(removed) => println!("log-retention: removed {removed} file(s)"),
                Err(err) => eprintln!("log-retention: prune failed: {err}"),
            }
            tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
        }
    });
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        timestamp_utc: Utc::now(),
    })
}

async fn admin_login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> impl IntoResponse {
    if req.password == state.admin_password {
        return (
            StatusCode::OK,
            Json(ActionResponse {
                ok: true,
                message: "Admin session accepted".to_string(),
            }),
        );
    }
    (
        StatusCode::UNAUTHORIZED,
        Json(ActionResponse {
            ok: false,
            message: "Invalid admin password".to_string(),
        }),
    )
}

async fn dns_profiles() -> Json<Vec<DnsProfile>> {
    Json(vec![
        DnsProfile {
            name: "cloudflare",
            doh_url: "https://cloudflare-dns.com/dns-query",
            blocks_ads: false,
            security_score: 84,
            speed_score: 94,
        },
        DnsProfile {
            name: "quad9",
            doh_url: "https://dns.quad9.net/dns-query",
            blocks_ads: false,
            security_score: 92,
            speed_score: 80,
        },
        DnsProfile {
            name: "google",
            doh_url: "https://dns.google/dns-query",
            blocks_ads: false,
            security_score: 72,
            speed_score: 90,
        },
        DnsProfile {
            name: "adguard",
            doh_url: "https://dns.adguard-dns.com/dns-query",
            blocks_ads: true,
            security_score: 95,
            speed_score: 88,
        },
    ])
}

async fn set_dns_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SetDnsRequest>,
) -> impl IntoResponse {
    if let Err(resp) = require_admin(&state, &headers) {
        return resp;
    }
    // This is a safe starter implementation: validation + shape for UCI/AdGuard calls.
    let supported = ["cloudflare", "quad9", "google", "adguard"];
    if !supported.contains(&req.profile.as_str()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ActionResponse {
                ok: false,
                message: format!("Unsupported profile: {}", req.profile),
            }),
        );
    }

    let mut runtime = match state.runtime.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ActionResponse {
                    ok: false,
                    message: "Runtime lock poisoned".to_string(),
                }),
            )
        }
    };
    let from = runtime.active_dns_profile.clone();
    runtime.active_dns_profile = req.profile.clone();
    runtime.dns_rotations += 1;
    runtime.last_dns_rotated_at_utc = Some(Utc::now());
    runtime.dns_history.push(DnsRotationEvent {
        from_profile: from,
        to_profile: req.profile.clone(),
        reason: "manual set".to_string(),
        timestamp_utc: Utc::now(),
    });
    if runtime.dns_history.len() > 20 {
        runtime.dns_history.remove(0);
    }

    let msg = format!("DNS profile set to {}", req.profile);
    (StatusCode::OK, Json(ActionResponse { ok: true, message: msg }))
}

async fn dns_status(State(state): State<AppState>) -> impl IntoResponse {
    let runtime = match state.runtime.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(DnsStatusResponse {
                    active_profile: "unknown".to_string(),
                    rotations: 0,
                    last_rotated_at_utc: None,
                    security_score: 0,
                    speed_score: 0,
                    recommendation: "Runtime lock poisoned".to_string(),
                }),
            )
        }
    };
    let (security_score, speed_score) = dns_profile_scores(&runtime.active_dns_profile);
    (
        StatusCode::OK,
        Json(DnsStatusResponse {
            active_profile: runtime.active_dns_profile.clone(),
            rotations: runtime.dns_rotations,
            last_rotated_at_utc: runtime.last_dns_rotated_at_utc,
            security_score,
            speed_score,
            recommendation:
                "Auto policy prioritizes AdGuard for ad blocking and security, then rotates if needed."
                    .to_string(),
        }),
    )
}

async fn connected_devices() -> impl IntoResponse {
    match detect_connected_devices() {
        Ok(devices) => (StatusCode::OK, Json(devices)),
        Err(err) => {
            let fallback = vec![ConnectedDevice {
                ip: "unavailable".to_string(),
                mac: None,
                hostname: None,
                source: format!("device-scan-failed: {err}"),
            }];
            (StatusCode::OK, Json(fallback))
        }
    }
}

async fn network_diagnostics() -> impl IntoResponse {
    let targets = ["1.1.1.1", "8.8.8.8"];
    let mut reports = Vec::new();
    for target in targets {
        reports.push(run_ping_diagnostics(target));
    }
    (StatusCode::OK, Json(reports))
}

async fn security_status(State(state): State<AppState>) -> impl IntoResponse {
    let runtime = match state.runtime.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(SecurityStatus {
                    admin_password_set: false,
                    dns_blocks_ads: false,
                    tls_recommendation: "n/a".to_string(),
                    hardening_note: "Runtime lock poisoned".to_string(),
                }),
            )
        }
    };
    (
        StatusCode::OK,
        Json(SecurityStatus {
            admin_password_set: state.admin_password != "changeme",
            dns_blocks_ads: runtime.active_dns_profile == "adguard",
            tls_recommendation:
                "Keep UI local on LAN; use HTTPS/TLS only on WAN-facing access to avoid plain HTTP exposure."
                    .to_string(),
            hardening_note:
                "Disable remote admin from WAN, keep firmware updated, use strong WPA2/WPA3 passphrase."
                    .to_string(),
        }),
    )
}

async fn wifi_recommendation(State(state): State<AppState>) -> Json<WifiRecommendation> {
    let current_channel = state
        .runtime
        .lock()
        .map(|r| r.current_wifi_channel)
        .unwrap_or(6);
    let recommended = recommend_next_channel(current_channel);
    Json(WifiRecommendation {
        band: "2.4GHz".to_string(),
        current_channel,
        recommended_channel: recommended,
        reason: "Auto policy prefers non-overlapping channels 1/6/11 and rotates when quality degrades."
            .to_string(),
    })
}

async fn wifi_status(State(state): State<AppState>) -> impl IntoResponse {
    let runtime = match state.runtime.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(WifiStatusResponse {
                    current_channel: 0,
                    rotations: 0,
                    last_rotated_at_utc: None,
                    recommendation: 1,
                    quality_note: "Runtime lock poisoned".to_string(),
                }),
            )
        }
    };
    (
        StatusCode::OK,
        Json(WifiStatusResponse {
            current_channel: runtime.current_wifi_channel,
            rotations: runtime.wifi_rotations,
            last_rotated_at_utc: runtime.last_wifi_rotated_at_utc,
            recommendation: recommend_next_channel(runtime.current_wifi_channel),
            quality_note:
                "Rotate if clients report packet loss, high latency, or unstable RSSI.".to_string(),
        }),
    )
}

async fn rotate_wifi_channel_auto(state: &AppState, issue_type: String) -> Result<String> {
    let mut runtime = match state.runtime.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return Err(anyhow!("Runtime lock poisoned"));
        }
    };
    let from = runtime.current_wifi_channel;
    let to = recommend_next_channel(from);
    runtime.current_wifi_channel = to;
    runtime.wifi_rotations += 1;
    runtime.last_wifi_rotated_at_utc = Some(Utc::now());
    runtime.wifi_history.push(WifiRotationEvent {
        from_channel: from,
        to_channel: to,
        issue_type,
        timestamp_utc: Utc::now(),
    });
    if runtime.wifi_history.len() > 20 {
        runtime.wifi_history.remove(0);
    }

    Ok(format!("Wi-Fi channel auto-rotation planned: {from} -> {to}"))
}

async fn auto_optimize(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_req): Json<serde_json::Value>,
) -> Response {
    if let Err(resp) = require_admin(&state, &headers) {
        return resp.into_response();
    }
    let mut actions = Vec::new();

    match auto_rotate_dns_if_needed(&state, "automatic optimize cycle".to_string()) {
        Ok(Some(msg)) => actions.push(msg),
        Ok(None) => {}
        Err(err) => actions.push(format!("DNS optimize skipped: {err}")),
    }

    match should_rotate_channel_for_collision(&state) {
        Ok(true) => match rotate_wifi_channel_auto(&state, "neighbor channel collision".to_string()).await
        {
            Ok(msg) => actions.push(msg),
            Err(err) => actions.push(format!("Wi-Fi rotation failed: {err}")),
        },
        Ok(false) => {}
        Err(err) => actions.push(format!("Wi-Fi scan unavailable: {err}")),
    }

    if actions.is_empty() {
        actions.push("No changes needed. DNS and Wi-Fi channel already optimal.".to_string());
    }

    (
        StatusCode::OK,
        Json(AutoOptimizeResponse {
            ok: true,
            actions,
            timestamp_utc: Utc::now(),
        }),
    )
        .into_response()
}

async fn prune_logs(State(state): State<AppState>) -> impl IntoResponse {
    match prune_older_than_24h(&state.log_dir) {
        Ok(removed) => (
            StatusCode::OK,
            Json(ActionResponse {
                ok: true,
                message: format!("Removed {removed} old log files"),
            }),
        ),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ActionResponse {
                ok: false,
                message: err.to_string(),
            }),
        ),
    }
}

fn require_admin(
    state: &AppState,
    headers: &HeaderMap,
) -> std::result::Result<(), (StatusCode, Json<ActionResponse>)> {
    let supplied = headers
        .get("x-admin-password")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if supplied == state.admin_password {
        return Ok(());
    }
    Err((
        StatusCode::UNAUTHORIZED,
        Json(ActionResponse {
            ok: false,
            message: "Admin password required".to_string(),
        }),
    ))
}

fn ensure_runtime_dirs(log_dir: &str) -> Result<()> {
    std::fs::create_dir_all(log_dir).with_context(|| format!("cannot create {log_dir}"))?;
    Ok(())
}

fn dns_profile_scores(profile: &str) -> (u8, u8) {
    match profile {
        "quad9" => (92, 80),
        "cloudflare" => (84, 94),
        "google" => (72, 90),
        "adguard" => (95, 88),
        _ => (60, 60),
    }
}

fn auto_rotate_dns_if_needed(state: &AppState, reason: String) -> Result<Option<String>> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| anyhow!("Runtime lock poisoned"))?;
    if runtime.active_dns_profile == "adguard" {
        return Ok(None);
    }
    let from = runtime.active_dns_profile.clone();
    let next = "adguard".to_string();
    runtime.active_dns_profile = next.clone();
    runtime.dns_rotations += 1;
    runtime.last_dns_rotated_at_utc = Some(Utc::now());
    runtime.dns_history.push(DnsRotationEvent {
        from_profile: from.clone(),
        to_profile: next.clone(),
        reason,
        timestamp_utc: Utc::now(),
    });
    if runtime.dns_history.len() > 20 {
        runtime.dns_history.remove(0);
    }
    Ok(Some(format!(
        "DNS auto-rotation applied: {from} -> {next} (ads blocking + performance policy)"
    )))
}

fn recommend_next_channel(current: u16) -> u16 {
    match current {
        1 => 6,
        6 => 11,
        _ => 1,
    }
}

fn should_rotate_channel_for_collision(state: &AppState) -> Result<bool> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| anyhow!("Runtime lock poisoned"))?;
    let current = runtime.current_wifi_channel.to_string();
    drop(runtime);

    let scan = run_cmd(
        "sh",
        &[
            "-c",
            "iw dev 2>/dev/null | awk '/Interface/ {print $2; exit}' | tr -d '\\n'",
        ],
    )?;
    let iface = scan.trim().to_string();
    if iface.is_empty() {
        return Err(anyhow!("No wireless interface found"));
    }

    let cmd = format!("iw dev {iface} scan 2>/dev/null");
    let output = run_cmd("sh", &["-c", &cmd])?;
    let needle = format!("DS Parameter set: channel {current}");
    let collisions = output.lines().filter(|line| line.contains(&needle)).count();
    Ok(collisions >= 4)
}

fn detect_connected_devices() -> Result<Vec<ConnectedDevice>> {
    let output = run_cmd("ip", &["neigh", "show"]).or_else(|_| run_cmd("arp", &["-a"]))?;
    let mut devices = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.contains(" lladdr ") {
            // OpenWrt/Linux format: "192.168.1.10 dev br-lan lladdr aa:bb:cc:dd:ee:ff REACHABLE"
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 5 {
                devices.push(ConnectedDevice {
                    ip: parts[0].to_string(),
                    mac: Some(parts[4].to_string()),
                    hostname: None,
                    source: "ip-neigh".to_string(),
                });
            }
            continue;
        }
        if line.contains(" at ") {
            // macOS/BSD format: "? (192.168.1.1) at aa:bb:cc:dd:ee:ff on en0 ifscope [ethernet]"
            let host = line
                .split('(')
                .nth(1)
                .and_then(|rest| rest.split(')').next())
                .unwrap_or("unknown");
            let mac = line
                .split(" at ")
                .nth(1)
                .and_then(|rest| rest.split(' ').next())
                .map(|s| s.to_string());
            let hostname = line.split(" (").next().map(|s| s.trim().to_string());
            devices.push(ConnectedDevice {
                ip: host.to_string(),
                mac,
                hostname,
                source: "arp-a".to_string(),
            });
        }
    }
    devices.retain(|d| {
        let ip = d.ip.as_str();
        if ip.starts_with("224.") || ip.starts_with("239.") || ip.ends_with(".255") {
            return false;
        }
        match d.mac.as_deref() {
            Some("ff:ff:ff:ff:ff:ff") | Some("(incomplete)") => false,
            _ => true,
        }
    });
    Ok(devices)
}

fn run_ping_diagnostics(target: &str) -> NetworkDiagnostics {
    let output = run_cmd("ping", &["-c", "4", target]);
    match output {
        Ok(stdout) => {
            let mut avg_latency_ms = None;
            let mut packet_loss_percent = None;
            let mut jitter_ms = None;
            for line in stdout.lines() {
                if line.contains("packet loss") {
                    let token = line.split(',').find(|p| p.contains("packet loss")).unwrap_or("");
                    let pct = token.trim().split('%').next().unwrap_or("").trim();
                    packet_loss_percent = pct.parse::<f32>().ok();
                }
                if line.contains("min/avg/max") || line.contains("round-trip min/avg/max") {
                    let rhs = line.split('=').nth(1).unwrap_or("").trim();
                    let stats: Vec<&str> = rhs.split('/').collect();
                    if stats.len() >= 4 {
                        avg_latency_ms = stats[1].trim().parse::<f32>().ok();
                        jitter_ms = stats[3].split(' ').next().unwrap_or("").parse::<f32>().ok();
                    }
                }
            }
            NetworkDiagnostics {
                target: target.to_string(),
                avg_latency_ms,
                packet_loss_percent,
                jitter_ms,
                note: "Diagnostics collected from ICMP probes".to_string(),
            }
        }
        Err(err) => NetworkDiagnostics {
            target: target.to_string(),
            avg_latency_ms: None,
            packet_loss_percent: None,
            jitter_ms: None,
            note: format!("Diagnostics unavailable: {err}"),
        },
    }
}

fn prune_older_than_24h(log_dir: &str) -> Result<usize> {
    if !Path::new(log_dir).exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in std::fs::read_dir(log_dir)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        let modified = metadata.modified()?;
        let age = modified.elapsed().map_err(|_| anyhow!("failed to compute age"))?;
        if age.as_secs() > 24 * 60 * 60 {
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[allow(dead_code)]
fn run_cmd(command: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(command).args(args).output()?;
    if !output.status.success() {
        return Err(anyhow!(
            "Command failed: {} {:?}: {}",
            command,
            args,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
