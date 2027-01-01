//! Local LAN bridge for Terminal Harbor Mobile (QR pairing + REST API).

use crate::harbor_workspace::{self, WorkspaceActivity};
use crate::termwindow::TermWindowNotif;
use crate::{harbor_plan, harbor_transcript};
use anyhow::{anyhow, Context};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use config::keyassignment::SpawnTabDomain;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use http_req::request::{Method, Request};
use http_req::uri::Uri;
use mdns_sd::{ServiceDaemon, ServiceInfo};
use mux::pane::CachePolicy;
use mux::renderable::{RenderableDimensions, StableCursorPosition};
use mux::Mux;
use parking_lot::Mutex;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::convert::TryFrom;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, thread};
use termwiz::surface::CursorVisibility;
use uuid::Uuid;
use walkdir::{DirEntry, WalkDir};
use wezterm_term::color::{ColorAttribute, ColorPalette, SrgbaTuple};
use wezterm_term::{Intensity, KeyCode, KeyModifiers, Line, StableRowIndex};
use window::WindowOps;

pub const DEFAULT_PORT: u16 = 7780;
const PAIR_TOKEN_TTL: Duration = Duration::from_secs(5 * 60);
const API_VERSION: &str = "1.14.0";
pub(crate) const AUTH_VERSION: &str = "hmac-sha256-v1";
pub(crate) const PAIRING_CLIENT_NONCE_LEN: usize = 32;
const AUTH_CLOCK_SKEW_SECS: u64 = 5 * 60;
const REPLAY_TTL_SECS: u64 = 10 * 60;
const MAX_VOICE_TRANSCRIPT_CHARS: usize = 512;
const G2_LIVE_LINES: usize = 60;
const G2_CONTEXT_LINES: usize = 2_000;
const G2_CONTEXT_MAX_BYTES: usize = 64 * 1_024;
const G2_STABLE_FOR: Duration = Duration::from_secs(2);
const G2_MODEL_RETRY_AFTER: Duration = Duration::from_secs(30);
// Safety-valve cap only; the model is already instructed to keep summaries to
// "about two small glasses screens". A summary this long has ignored that
// instruction, so we still cut it, but visibly and on a sentence boundary
// instead of silently mid-word (see truncate_g2_summary).
const G2_SUMMARY_MAX_CHARS: usize = 3_600;
const G2_SUMMARY_TRUNCATION_MARK: &str = "…（省略。続きはTerminal Harborの画面で確認してください）";

fn new_client_id() -> String {
    Uuid::new_v4().to_string()
}

fn default_auth_version() -> u8 {
    1
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct DeviceRecord {
    #[serde(default)]
    client_id: String,
    token: String,
    name: String,
    created_at: u64,
    #[serde(default = "default_auth_version")]
    auth_version: u8,
    /// Tailscale node id when the pairing was created by the no-code tailnet
    /// flow. Used to replace a peer's credential instead of stacking copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tailscale_id: Option<String>,
    /// The owner of this computer lets this peer act as them. Only honored for
    /// peers whose identity Tailscale vouched for; see `granted_full_access`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    full_access: bool,
    /// When this device last signed a request, to within
    /// `LAST_USED_GRANULARITY_SECS`. Absent until it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_used: Option<u64>,
}

/// Phones poll every few seconds, so the last use is saved this coarsely to
/// keep polling from rewriting the device file.
const LAST_USED_GRANULARITY_SECS: u64 = 600;

impl DeviceRecord {
    /// Note a use, and say whether the record changed.
    fn mark_used(&mut self, now: u64) -> bool {
        let stale = self
            .last_used
            .map(|used| now.abs_diff(used) >= LAST_USED_GRANULARITY_SECS)
            .unwrap_or(true);
        if stale {
            self.last_used = Some(now);
        }
        stale
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PersistedBridgeState {
    #[serde(default)]
    server_id: String,
    devices: Vec<DeviceRecord>,
}

#[derive(Clone, Debug, Serialize)]
struct Endpoint {
    kind: &'static str,
    url: String,
}

#[derive(Clone, Debug)]
struct PairOffer {
    token: String,
    expires_at: Instant,
}

#[derive(Clone, Debug)]
pub struct PairingView {
    pub uri: String,
    pub expires_in_sec: u64,
}

struct BridgeInner {
    server_id: String,
    port: u16,
    host: String,
    pair_offer: Option<PairOffer>,
    devices: HashMap<String, DeviceRecord>,
    /// Set once the user starts mobile pairing from the menu; until then no
    /// pair offer or QR code exists.
    pairing_active: bool,
    /// PNG rendered for the current offer: (token, path).
    qr_png: Option<(String, PathBuf)>,
    replay_nonces: VecDeque<(String, String, u64)>,
}

#[derive(Clone, Debug)]
struct G2SummaryView {
    summary: String,
    question: String,
    options: Vec<String>,
}

#[derive(Clone, Debug)]
enum G2Analysis {
    NotWaiting,
    Summary(G2SummaryView),
    Failed { retry_at: Instant },
}

#[derive(Clone, Debug)]
struct G2ViewState {
    fingerprint: String,
    changed_at: Instant,
    analysis: Option<G2Analysis>,
}

lazy_static::lazy_static! {
    static ref SPEECH_TERM_RE: Regex = Regex::new(
        r"(?:[A-Za-z0-9_@.+-]+/)+[A-Za-z0-9_@.+-]+|[A-Za-z][A-Za-z0-9_@.+/-]{2,}"
    ).expect("valid speech term regex");
    static ref QUOTED_SPEECH_TERM_RE: Regex = Regex::new(
        r#"[`\"']([^`\"'\r\n]{2,64})[`\"']"#
    ).expect("valid quoted speech term regex");
    static ref INNER: Mutex<BridgeInner> = Mutex::new(BridgeInner {
        server_id: String::new(),
        port: DEFAULT_PORT,
        host: String::new(),
        pair_offer: None,
        devices: HashMap::new(),
        pairing_active: false,
        qr_png: None,
        replay_nonces: VecDeque::new(),
    });
    static ref G2_VIEW_STATES: Mutex<HashMap<String, G2ViewState>> = Mutex::new(HashMap::new());
}

static SERVER_STARTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn state_dir() -> PathBuf {
    dirs_next::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("terminal-harbor")
}

fn devices_path() -> PathBuf {
    state_dir().join("mobile-devices.json")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_token() -> String {
    format!("{}", Uuid::new_v4().simple())
}

fn guess_lan_ip() -> String {
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

fn endpoint(kind: &'static str, url: String) -> Endpoint {
    Endpoint { kind, url }
}

pub(crate) fn is_tailscale_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 100 && (64..=127).contains(&octets[1])
}

fn is_tailscale_ipv6(ip: std::net::Ipv6Addr) -> bool {
    // Tailscale hands out unique-local addresses from fc00::/7, so a packet
    // from that range arrived over the tailnet interface.
    (ip.octets()[0] & 0xfe) == 0xfc
}

fn is_tailscale_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => is_tailscale_ipv4(ip),
        std::net::IpAddr::V6(ip) => {
            is_tailscale_ipv6(ip) || ip.to_ipv4_mapped().map(is_tailscale_ipv4).unwrap_or(false)
        }
    }
}

fn is_tailscale_addr(peer: Option<SocketAddr>) -> bool {
    peer.map(|peer| is_tailscale_ip(peer.ip())).unwrap_or(false)
}

#[cfg(unix)]
fn local_tailscale_ipv4() -> Option<std::net::Ipv4Addr> {
    let mut addresses = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut addresses) } != 0 {
        return None;
    }
    let mut current = addresses;
    let mut result = None;
    while !current.is_null() {
        let address = unsafe { (*current).ifa_addr };
        if !address.is_null() && unsafe { (*address).sa_family as i32 } == libc::AF_INET {
            let socket_address = unsafe { &*(address as *const libc::sockaddr_in) };
            let ip = std::net::Ipv4Addr::from(socket_address.sin_addr.s_addr.to_ne_bytes());
            if is_tailscale_ipv4(ip) {
                result = Some(ip);
                break;
            }
        }
        current = unsafe { (*current).ifa_next };
    }
    unsafe { libc::freeifaddrs(addresses) };
    result
}

#[cfg(not(unix))]
fn local_tailscale_ipv4() -> Option<std::net::Ipv4Addr> {
    None
}

fn tailscale_output(args: &[&str]) -> Option<Vec<u8>> {
    let candidates = [
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "C:/Program Files/Tailscale/tailscale.exe",
        "tailscale",
    ];
    let mut child = candidates.iter().find_map(|executable| {
        std::process::Command::new(executable)
            .args(args)
            // A GUI-launched process inherits an application XPC identity.
            // Tailscale's CLI aborts when it mistakes that identity for its own
            // GUI launch context, so invoke it with a normal CLI environment.
            .env_remove("__CFBundleIdentifier")
            .env_remove("XPC_SERVICE_NAME")
            .env_remove("XPC_FLAGS")
            // The bundled macOS executable also serves as the GUI entry point.
            .env("TAILSCALE_BE_CLI", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()
    })?;
    // Drain stdout while the process is running. `tailscale status --json` can
    // exceed the OS pipe capacity on tailnets with enough peers; waiting for
    // the child to exit before reading would then deadlock until our timeout.
    let mut stdout = child.stdout.take()?;
    let output_reader = thread::spawn(move || {
        let mut output = Vec::new();
        stdout.read_to_end(&mut output).ok()?;
        Some(output)
    });
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return output_reader.join().ok().flatten();
            }
            Ok(Some(_)) | Err(_) => {
                let _ = output_reader.join();
                return None;
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = output_reader.join();
                return None;
            }
        }
    }
}

fn connection_endpoints(host: &str, port: u16) -> Vec<Endpoint> {
    let mut endpoints = Vec::new();
    if let Some(snapshot) = tailscale_snapshot() {
        if let Some(self_node) = snapshot.self_node.as_ref() {
            let serve_enabled = tailscale_output(&["serve", "status", "--json"])
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .map(|text| {
                    text.contains("127.0.0.1:7780")
                        || text.contains("localhost:7780")
                        || text.contains("http://127.0.0.1:7780")
                })
                .unwrap_or(false);
            if serve_enabled && !self_node.dns_name.is_empty() {
                endpoints.push(endpoint(
                    "tailscale_https",
                    format!("https://{}", self_node.dns_name),
                ));
            }
            if !self_node.dns_name.is_empty() {
                endpoints.push(endpoint(
                    "tailscale_direct",
                    format!("http://{}:{}", self_node.dns_name, port),
                ));
            }
            for ip in &self_node.ips {
                let authority = if ip.contains(':') {
                    format!("[{ip}]")
                } else {
                    ip.clone()
                };
                endpoints.push(endpoint(
                    "tailscale_direct",
                    format!("http://{authority}:{port}"),
                ));
            }
        }
    }
    // The full status document can be unavailable or unusually large in a GUI
    // launch environment. Fall back to the small, purpose-built IP command so
    // a remote phone still receives a directly reachable Tailscale endpoint.
    if !endpoints
        .iter()
        .any(|endpoint| endpoint.kind == "tailscale_direct")
    {
        if let Some(ip) = own_tailscale_ipv4() {
            endpoints.push(endpoint("tailscale_direct", format!("http://{ip}:{port}")));
        }
    }
    endpoints.push(endpoint("lan", format!("http://{host}:{port}")));
    endpoints
}

/// A node in the local Tailscale status document, reduced to the fields Harbor
/// uses to address and authorize a peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TailscaleNode {
    pub(crate) id: String,
    pub(crate) host_name: String,
    pub(crate) dns_name: String,
    pub(crate) user_id: String,
    pub(crate) ips: Vec<String>,
}

/// What this machine's Tailscale client currently reports about its tailnet.
#[derive(Clone, Debug, Default)]
pub(crate) struct TailscaleSnapshot {
    pub(crate) self_user_id: String,
    pub(crate) self_node: Option<TailscaleNode>,
    pub(crate) peers: Vec<TailscaleNode>,
    /// MagicDNS zone of the tailnet, empty when MagicDNS is off.
    pub(crate) magic_dns_suffix: String,
}

impl TailscaleSnapshot {
    fn node_for_ip(&self, ip: std::net::IpAddr) -> Option<&TailscaleNode> {
        let text = ip.to_string();
        self.self_node
            .iter()
            .chain(self.peers.iter())
            .find(|node| node.ips.iter().any(|candidate| candidate == &text))
    }
}

fn json_id_field(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(value) => {
            if let Some(text) = value.as_str() {
                text.trim().to_string()
            } else {
                // Tailnet user IDs arrive as JSON numbers, not strings.
                value
                    .as_u64()
                    .map(|number| number.to_string())
                    .unwrap_or_default()
            }
        }
        None => String::new(),
    }
}

fn tailscale_ips(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str())
        .map(|ip| {
            ip.trim_end_matches("/32")
                .trim_end_matches("/128")
                .to_string()
        })
        .collect()
}

fn tailscale_node_from(value: &serde_json::Value) -> Option<TailscaleNode> {
    let id = json_id_field(value.get("ID"));
    if id.is_empty() {
        return None;
    }
    Some(TailscaleNode {
        id,
        host_name: value
            .get("HostName")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .trim()
            .to_string(),
        dns_name: value
            .get("DNSName")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .trim()
            .trim_end_matches('.')
            .to_string(),
        user_id: json_id_field(value.get("UserID")),
        ips: tailscale_ips(value.get("TailscaleIPs")?),
    })
}

/// Split out of the CLI call so the same-user policy is unit-testable against a
/// fixture status document.
pub(crate) fn tailscale_snapshot_from_status(status: &serde_json::Value) -> TailscaleSnapshot {
    let running = status
        .get("BackendState")
        .and_then(|value| value.as_str())
        .map(|value| value.eq_ignore_ascii_case("running"))
        .unwrap_or(false);
    if !running {
        return TailscaleSnapshot::default();
    }
    let self_node = status
        .get("Self")
        .and_then(tailscale_node_from)
        .filter(|node| !node.ips.is_empty());
    let peers = status
        .get("Peer")
        .and_then(|value| value.as_object())
        .map(|map| {
            map.values()
                .filter_map(tailscale_node_from)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let self_user_id = self_node
        .as_ref()
        .map(|node| node.user_id.clone())
        .unwrap_or_default();
    let magic_dns_suffix = status
        .get("MagicDNSSuffix")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().trim_end_matches('.').to_string())
        .unwrap_or_default();
    TailscaleSnapshot {
        self_user_id,
        self_node,
        peers,
        magic_dns_suffix,
    }
}

pub(crate) fn tailscale_snapshot() -> Option<TailscaleSnapshot> {
    let bytes = tailscale_output(&["status", "--json"])?;
    let status = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    let snapshot = tailscale_snapshot_from_status(&status);
    (snapshot.self_node.is_some() || !snapshot.peers.is_empty()).then_some(snapshot)
}

/// `tailscale whois` is the fallback when the status document is unavailable or
/// too large for the GUI launch environment. It reports the node that owns an
/// address straight from the tailnet's coordination data.
fn tailscale_whois_node(ip: std::net::IpAddr) -> Option<TailscaleNode> {
    let bare = ip.to_string();
    let bracketed = format!("[{bare}]");
    let args: Vec<&str> = if ip.is_ipv6() {
        vec!["whois", "--json", bracketed.as_str()]
    } else {
        vec!["whois", "--json", bare.as_str()]
    };
    let bytes = tailscale_output(&args).or_else(|| {
        if ip.is_ipv6() {
            tailscale_output(&["whois", "--json", bare.as_str()])
        } else {
            None
        }
    })?;
    let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    let node = value.get("Node")?;
    let id = json_id_field(node.get("StableID"));
    if id.is_empty() {
        return None;
    }
    Some(TailscaleNode {
        id,
        host_name: node
            .get("Name")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .split('.')
            .next()
            .unwrap_or_default()
            .to_string(),
        dns_name: node
            .get("Name")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .trim()
            .trim_end_matches('.')
            .to_string(),
        user_id: json_id_field(node.get("User")),
        ips: node.get("Addresses").map(tailscale_ips).unwrap_or_default(),
    })
}

/// The tailnet relationship of an inbound source address, which is the whole
/// authority for a no-code pairing.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TailnetAccess {
    /// Another node owned by this machine's own tailnet user.
    SameUser(TailscaleNode),
    SelfNode,
    DifferentUser,
    /// The address is a Tailscale address but no identity source knows it.
    Unknown,
    NotTailnet,
}

/// The same tailnet user owns both ends of a no-code pairing. Compared on the
/// numeric tailnet user ID rather than a display name, which can be empty.
fn tailnet_user_is_self(self_user_id: &str, node: &TailscaleNode) -> bool {
    !self_user_id.is_empty() && !node.user_id.is_empty() && node.user_id == self_user_id
}

fn access_for_node(self_user_id: &str, self_node_id: &str, node: &TailscaleNode) -> TailnetAccess {
    if !self_node_id.is_empty() && node.id == self_node_id {
        return TailnetAccess::SelfNode;
    }
    if tailnet_user_is_self(self_user_id, node) {
        return TailnetAccess::SameUser(node.clone());
    }
    TailnetAccess::DifferentUser
}

/// Decide from the status document. `None` means the document does not list the
/// address, so the caller should try `whois`.
fn decide_tailnet_access(
    snapshot: &TailscaleSnapshot,
    source: std::net::IpAddr,
) -> Option<TailnetAccess> {
    let node = snapshot.node_for_ip(source)?;
    let self_node_id = snapshot
        .self_node
        .as_ref()
        .map(|node| node.id.clone())
        .unwrap_or_default();
    Some(access_for_node(&snapshot.self_user_id, &self_node_id, node))
}

fn own_tailscale_ipv4() -> Option<std::net::Ipv4Addr> {
    local_tailscale_ipv4().or_else(|| {
        tailscale_output(&["ip", "-4"])
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| text.trim().to_string())
            .and_then(|text| text.parse::<std::net::Ipv4Addr>().ok())
    })
}

/// Our own tailnet identity when the status document could not be read.
fn own_identity_from_whois() -> (String, String) {
    let own_ip = own_tailscale_ipv4().map(std::net::IpAddr::V4);
    match own_ip.and_then(tailscale_whois_node) {
        Some(node) => (node.user_id, node.id),
        None => (String::new(), String::new()),
    }
}

fn authorize_tailnet_source(source: std::net::IpAddr) -> TailnetAccess {
    if !is_tailscale_ip(source) {
        return TailnetAccess::NotTailnet;
    }
    let snapshot = tailscale_snapshot();
    if let Some(snapshot) = snapshot.as_ref() {
        if let Some(access) = decide_tailnet_access(snapshot, source) {
            return access;
        }
    }
    let Some(node) = tailscale_whois_node(source) else {
        return TailnetAccess::Unknown;
    };
    let (self_user_id, self_node_id) = match snapshot.as_ref() {
        Some(snapshot) if !snapshot.self_user_id.is_empty() => (
            snapshot.self_user_id.clone(),
            snapshot
                .self_node
                .as_ref()
                .map(|node| node.id.clone())
                .unwrap_or_default(),
        ),
        _ => own_identity_from_whois(),
    };
    access_for_node(&self_user_id, &self_node_id, &node)
}

fn start_dns_sd(server_id: &str, port: u16) -> anyhow::Result<ServiceDaemon> {
    let daemon = ServiceDaemon::new().context("start DNS-SD daemon")?;
    daemon
        .set_service_name_len_max(20)
        .context("allow Terminal Harbor DNS-SD service name")?;
    let instance = device_name();
    let mut hostname = host_name().trim_end_matches('.').to_string();
    if !hostname.ends_with(".local") {
        hostname.push_str(".local");
    }
    hostname.push('.');
    let properties = [
        ("sid", server_id),
        ("api", API_VERSION),
        ("auth", AUTH_VERSION),
    ];
    let info = ServiceInfo::new(
        "_terminal-harbor._tcp.local.",
        &instance,
        &hostname,
        "",
        port,
        &properties[..],
    )?
    .enable_addr_auto();
    daemon.register(info).context("register DNS-SD service")?;
    Ok(daemon)
}

fn load_devices(inner: &mut BridgeInner) {
    let path = devices_path();
    let Ok(data) = fs::read(&path) else {
        inner.server_id = Uuid::new_v4().to_string();
        if let Err(err) = save_devices(inner) {
            log::error!("initializing mobile bridge identity: {err:#}");
        }
        return;
    };
    if let Ok(mut state) = serde_json::from_slice::<PersistedBridgeState>(&data) {
        let mut migrated = false;
        if state.server_id.is_empty() {
            state.server_id = Uuid::new_v4().to_string();
            migrated = true;
        }
        for device in &mut state.devices {
            if device.client_id.is_empty() {
                device.client_id = new_client_id();
                migrated = true;
            }
        }
        inner.server_id = state.server_id;
        inner.devices = state
            .devices
            .into_iter()
            .map(|d| (d.token.clone(), d))
            .collect();
        if migrated {
            if let Err(err) = save_devices(inner) {
                log::error!("migrating mobile bridge identity: {err:#}");
            }
        }
    } else {
        inner.server_id = Uuid::new_v4().to_string();
    }
}

fn save_devices(inner: &BridgeInner) -> anyhow::Result<()> {
    let dir = state_dir();
    fs::create_dir_all(&dir)?;
    let state = PersistedBridgeState {
        server_id: inner.server_id.clone(),
        devices: inner.devices.values().cloned().collect(),
    };
    let temp = dir.join("mobile-devices.json.tmp");
    fs::write(&temp, serde_json::to_vec_pretty(&state)?)?;
    fs::rename(temp, devices_path())?;
    Ok(())
}

fn activity_str(activity: WorkspaceActivity) -> &'static str {
    match activity {
        WorkspaceActivity::Error => "error",
        WorkspaceActivity::Waiting => "waiting",
        WorkspaceActivity::Running => "running",
        WorkspaceActivity::Unread => "unread",
        WorkspaceActivity::Done => "done",
        WorkspaceActivity::Idle => "idle",
    }
}

/// Render the pairing URI as a square PNG with a quiet zone.
/// Text-cell rendering distorts module aspect ratio, so phones cannot scan it;
/// a real image is required for reliable pairing.
fn write_pair_qr_png(uri: &str) -> anyhow::Result<PathBuf> {
    let code = qrcode::QrCode::new(uri.as_bytes()).context("QR encode")?;
    let img = code
        .render::<image023::Luma<u8>>()
        .quiet_zone(true)
        .min_dimensions(360, 360)
        .module_dimensions(8, 8)
        .build();
    let (width, height) = (img.width(), img.height());
    let raw = img.into_raw();
    let dir = state_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join("pair-qr.png");
    image::save_buffer(&path, &raw, width, height, image::ColorType::L8)
        .map_err(|err| anyhow!("saving pair QR PNG: {err}"))?;
    Ok(path)
}

fn build_pair_uri(host: &str, port: u16, token: &str, server_id: &str) -> String {
    let endpoints = connection_endpoints(host, port);
    let mut uri = format!(
        "harbor://pair?v=1&host={host}&port={port}&tls=0&token={token}&sid={server_id}&auth={AUTH_VERSION}"
    );
    for endpoint in endpoints {
        let value = format!("{},{}", endpoint.kind, endpoint.url);
        uri.push_str("&endpoint=");
        uri.push_str(&utf8_percent_encode(&value, NON_ALPHANUMERIC).to_string());
    }
    uri
}

/// Start the LAN bridge once (idempotent). Safe to call from the GUI thread.
pub fn ensure_running() {
    if SERVER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }

    {
        let mut inner = INNER.lock();
        load_devices(&mut inner);
        if inner.host.is_empty() {
            inner.host = guess_lan_ip();
        }
    }

    thread::Builder::new()
        .name("harbor-mobile-bridge".into())
        .spawn(|| {
            if let Err(err) = run_server() {
                log::error!("harbor mobile bridge stopped: {err:#}");
                SERVER_STARTED.store(false, Ordering::SeqCst);
            }
        })
        .expect("spawn harbor mobile bridge");
}

fn run_server() -> anyhow::Result<()> {
    let (port, server_id) = {
        let inner = INNER.lock();
        (inner.port, inner.server_id.clone())
    };
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener =
        TcpListener::bind(addr).with_context(|| format!("bind mobile bridge on {addr}"))?;
    listener.set_nonblocking(false)?;
    log::info!("Terminal Harbor mobile bridge listening on http://0.0.0.0:{port}");
    let _dns_sd = match start_dns_sd(&server_id, port) {
        Ok(daemon) => Some(daemon),
        Err(err) => {
            log::warn!("Terminal Harbor DNS-SD unavailable: {err:#}");
            None
        }
    };

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(move || {
                    if let Err(err) = handle_client(stream) {
                        log::debug!("mobile bridge client error: {err:#}");
                    }
                });
            }
            Err(err) => {
                log::warn!("mobile bridge accept error: {err:#}");
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    body: String,
    headers: Vec<(String, String)>,
}

#[derive(Clone)]
struct HmacResponseAuth {
    key: Vec<u8>,
    request_nonce: String,
}

enum RequestAuth {
    Legacy {
        client_id: String,
    },
    Hmac {
        client_id: String,
        response: HmacResponseAuth,
    },
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn canonical_request(
    method: &str,
    path: &str,
    timestamp: &str,
    nonce: &str,
    body: &[u8],
) -> String {
    format!(
        "TH-HMAC-V1\n{}\n{}\n{}\n{}\n{}",
        method.to_ascii_uppercase(),
        path,
        timestamp,
        nonce,
        sha256_hex(body)
    )
}

pub(crate) fn hmac_value(key: &[u8], value: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key size");
    mac.update(value);
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

fn device_key(record: &DeviceRecord) -> Option<Vec<u8>> {
    if record.auth_version >= 2 {
        URL_SAFE_NO_PAD.decode(record.token.as_bytes()).ok()
    } else {
        Some(record.token.as_bytes().to_vec())
    }
}

fn signed_response(status: u16, body: String, auth: Option<HmacResponseAuth>) -> HttpResponse {
    let mut headers = Vec::new();
    if let Some(auth) = auth {
        let canonical = format!(
            "TH-HMAC-V1-RESPONSE\n{}\n{}\n{}",
            auth.request_nonce,
            status,
            sha256_hex(body.as_bytes())
        );
        headers.push((
            "X-Harbor-Response-Signature".to_string(),
            hmac_value(&auth.key, canonical.as_bytes()),
        ));
    }
    HttpResponse {
        status,
        body,
        headers,
    }
}

fn authenticate_hmac(
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> Option<RequestAuth> {
    let client_id = headers.get("x-harbor-client-id")?.to_string();
    let timestamp = headers.get("x-harbor-timestamp")?;
    let timestamp_value = timestamp.parse::<u64>().ok()?;
    let nonce = headers.get("x-harbor-nonce")?.to_string();
    let signature = URL_SAFE_NO_PAD
        .decode(headers.get("x-harbor-signature")?.as_bytes())
        .ok()?;
    let now = now_unix();
    if now.abs_diff(timestamp_value) > AUTH_CLOCK_SKEW_SECS || nonce.len() < 16 {
        return None;
    }

    let mut inner = INNER.lock();
    let record = inner
        .devices
        .values()
        .find(|record| record.client_id == client_id)?;
    let token = record.token.clone();
    let key = device_key(record)?;
    let canonical = canonical_request(method, path, timestamp, &nonce, body);
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).ok()?;
    mac.update(canonical.as_bytes());
    if mac.verify_slice(&signature).is_err() {
        return None;
    }
    while inner
        .replay_nonces
        .front()
        .map(|(_, _, seen)| now.saturating_sub(*seen) > REPLAY_TTL_SECS)
        .unwrap_or(false)
    {
        inner.replay_nonces.pop_front();
    }
    if inner
        .replay_nonces
        .iter()
        .any(|(seen_client, seen_nonce, _)| seen_client == &client_id && seen_nonce == &nonce)
    {
        return None;
    }
    inner
        .replay_nonces
        .push_back((client_id.clone(), nonce.clone(), now));
    while inner.replay_nonces.len() > 4096 {
        inner.replay_nonces.pop_front();
    }
    note_device_use(&mut inner, &token);
    Some(RequestAuth::Hmac {
        client_id,
        response: HmacResponseAuth {
            key,
            request_nonce: nonce,
        },
    })
}

fn authenticate(
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> Option<RequestAuth> {
    if let Some(auth) = authenticate_hmac(method, path, headers, body) {
        return Some(auth);
    }
    let token = headers
        .get("authorization")
        .and_then(|value| {
            value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))
        })?
        .trim();
    let mut inner = INNER.lock();
    let client_id = inner.devices.get(token)?.client_id.clone();
    note_device_use(&mut inner, token);
    Some(RequestAuth::Legacy { client_id })
}

fn note_device_use(inner: &mut BridgeInner, token: &str) {
    let changed = inner
        .devices
        .get_mut(token)
        .map(|device| device.mark_used(now_unix()))
        .unwrap_or(false);
    if changed {
        if let Err(err) = save_devices(inner) {
            log::error!("saving the last use of a paired device: {err:#}");
        }
    }
}

fn handle_client(mut stream: TcpStream) -> anyhow::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(15)))?;

    let mut buf = vec![0u8; 64 * 1024];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req_text = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let mut content_length = 0usize;
    let mut headers = HashMap::new();
    for line in lines.by_ref() {
        if line.is_empty() {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        } else if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    #[cfg(target_os = "macos")]
    if path == wezterm_gui_subcommands::harbor_work::ROUTE
        && content_length > wezterm_gui_subcommands::harbor_work::MAX_FRAME
    {
        return write_response(
            &mut stream,
            signed_response(400, json_error("work request too large"), None),
        );
    }

    let header_end = req_text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(n);
    let mut body = Vec::new();
    if header_end < n {
        body.extend_from_slice(&buf[header_end..n]);
    }
    while body.len() < content_length {
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
        if body.len() >= content_length {
            body.truncate(content_length);
            break;
        }
    }

    let peer = stream.peer_addr().ok();
    let response = dispatch(&method, &path, &headers, &body, peer);
    write_response(&mut stream, response)?;
    Ok(())
}

fn is_loopback_addr(peer: Option<SocketAddr>) -> bool {
    match peer {
        Some(SocketAddr::V4(addr)) => addr.ip().is_loopback(),
        Some(SocketAddr::V6(addr)) => {
            let ip = addr.ip();
            ip.is_loopback()
                || ip
                    .to_ipv4_mapped()
                    .map(|v4| v4.is_loopback())
                    .unwrap_or(false)
        }
        None => false,
    }
}

fn write_response(stream: &mut TcpStream, response: HttpResponse) -> anyhow::Result<()> {
    let status = response.status;
    let reason = match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        500 => "Internal Server Error",
        _ => "Error",
    };
    let extra_headers = response
        .headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect::<String>();
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Headers: Authorization, Content-Type, X-Harbor-Client-Id, X-Harbor-Timestamp, X-Harbor-Nonce, X-Harbor-Signature\r\n\
         Access-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\n\
         {extra_headers}Connection: close\r\n\r\n",
        response.body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(response.body.as_bytes())?;
    Ok(())
}

fn json_error(msg: &str) -> String {
    serde_json::json!({ "error": msg }).to_string()
}

fn confirmed_destructive_request(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value.get("confirm").and_then(|confirm| confirm.as_bool()))
        == Some(true)
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            Some(v)
        } else {
            None
        }
    })
}

fn host_name() -> String {
    hostname::get()
        .ok()
        .and_then(|name| name.into_string().ok())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "terminal-harbor".into())
}

#[cfg(target_os = "macos")]
pub(crate) fn device_name() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(host_name)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn device_name() -> String {
    host_name()
}

fn dispatch(
    method: &str,
    raw_path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
    peer: Option<SocketAddr>,
) -> HttpResponse {
    if method == "OPTIONS" {
        return signed_response(200, String::new(), None);
    }
    let (path, query) = match raw_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_path, ""),
    };

    if method == "POST" && path == "/v1/pair" {
        return pair(raw_path, headers, body);
    }
    if method == "POST" && path == "/v1/pair/local" {
        return pair_local(headers, body, peer);
    }
    if method == "POST" && path == "/v1/pair/tailnet" {
        return pair_tailnet(headers, body, peer);
    }

    let auth = authenticate(method, raw_path, headers, body);
    if method == "GET" && path == "/v1/identity" && auth.is_none() {
        let inner = INNER.lock();
        return signed_response(
            200,
            serde_json::json!({
                "server_id": inner.server_id,
                "version": API_VERSION,
                "auth_versions": [AUTH_VERSION],
            })
            .to_string(),
            None,
        );
    }
    let auth = match auth {
        Some(auth) => auth,
        None => return signed_response(401, json_error("unauthorized"), None),
    };
    let (client_id, response_auth) = match &auth {
        RequestAuth::Legacy { client_id } => (client_id.clone(), None),
        RequestAuth::Hmac {
            client_id,
            response,
        } => (client_id.clone(), Some(response.clone())),
    };

    let finish = |status, body| signed_response(status, body, response_auth.clone());
    #[cfg(target_os = "macos")]
    if method == "POST" && path == wezterm_gui_subcommands::harbor_work::ROUTE {
        use wezterm_gui_subcommands::harbor_work::Reply;
        let reply = if !matches!(&auth, RequestAuth::Hmac { .. }) || !is_tailscale_addr(peer) {
            Reply::error(
                "forbidden",
                "Harbor work requires a paired Tailscale desktop.",
            )
        } else {
            match serde_json::from_slice(body) {
                Ok(call) => crate::harbor_work::dispatch(&client_id, call),
                Err(_) => Reply::error("invalid_request", "Invalid Harbor work request."),
            }
        };
        return finish(
            200,
            serde_json::to_string(&reply).expect("serializable work reply"),
        );
    }
    let workspace_error = |err: anyhow::Error| {
        let message = format!("{err:#}");
        let status = if message.contains("last tab") {
            409
        } else if message.contains("not found")
            || message.contains("invalid workspace id")
            || message.contains("invalid tab id")
        {
            404
        } else {
            500
        };
        finish(status, json_error(&message))
    };

    if method == "GET" && path == "/v1/identity" {
        let inner = INNER.lock();
        return finish(
            200,
            serde_json::json!({
                "server_id": inner.server_id,
                "version": API_VERSION,
                "auth_versions": [AUTH_VERSION],
            })
            .to_string(),
        );
    }

    if method == "GET" && path == "/v1/session" {
        let (server_id, host, port) = {
            let inner = INNER.lock();
            (inner.server_id.clone(), inner.host.clone(), inner.port)
        };
        let endpoints = connection_endpoints(&host, port);
        return finish(
            200,
            serde_json::json!({
                "ok": true,
                "version": API_VERSION,
                "device_name": device_name(),
                "host_name": host_name(),
                "server_id": server_id,
                "client_id": client_id,
                "auth_versions": [AUTH_VERSION],
                "endpoints": endpoints,
            })
            .to_string(),
        );
    }

    if method == "POST" && path == "/v1/voice/intent" {
        #[derive(Deserialize)]
        struct VoiceIntentBody {
            text: String,
        }
        let parsed: VoiceIntentBody = match serde_json::from_slice(body) {
            Ok(value) => value,
            Err(_) => return finish(400, json_error("invalid json body")),
        };
        let text = parsed.text.trim();
        if text.is_empty() || text.chars().count() > MAX_VOICE_TRANSCRIPT_CHARS {
            return finish(
                400,
                json_error("voice transcript must contain 1..512 characters"),
            );
        }
        return match handle_voice_intent(text) {
            Ok(body) => finish(200, body),
            Err(err) => finish(500, json_error(&format!("voice intent failed: {err:#}"))),
        };
    }

    if method == "GET" && path == "/v1/workspaces" {
        return match run_on_main(list_workspaces_json) {
            Ok(json) => finish(200, json),
            Err(err) => finish(500, json_error(&format!("{err:#}"))),
        };
    }

    if method == "POST" && path == "/v1/workspaces" {
        #[derive(Deserialize)]
        struct CreateWorkspaceBody {
            root: Option<String>,
        }
        let parsed: CreateWorkspaceBody = match serde_json::from_slice(body) {
            Ok(value) => value,
            Err(_) => return finish(400, json_error("invalid json body")),
        };
        return match run_on_main(move || create_workspace(parsed.root)) {
            Ok(json) => finish(201, json),
            Err(err) => finish(400, json_error(&format!("{err:#}"))),
        };
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/tabs"))
    {
        let id = id.to_string();
        if method == "GET" {
            return match run_on_main(move || list_tabs_json(&id)) {
                Ok(json) => finish(200, json),
                Err(err) => workspace_error(err),
            };
        }
        if method == "POST" {
            return match run_on_main(move || create_tab(&id)) {
                Ok(()) => finish(202, serde_json::json!({"ok": true}).to_string()),
                Err(err) => workspace_error(err),
            };
        }
    }

    if let Some((workspace_id, tab_action)) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.split_once("/tabs/"))
    {
        let (tab_id, activate) = match tab_action.strip_suffix("/activate") {
            Some(tab_id) => (tab_id, true),
            None => (tab_action, false),
        };
        let workspace_id = workspace_id.to_string();
        let tab_id = tab_id.to_string();
        if method == "POST" && activate {
            return match run_on_main(move || activate_tab(&workspace_id, &tab_id)) {
                Ok(()) => finish(200, serde_json::json!({"ok": true}).to_string()),
                Err(err) => workspace_error(err),
            };
        }
        if method == "DELETE" && !activate {
            if !confirmed_destructive_request(body) {
                return finish(400, json_error("explicit confirmation is required"));
            }
            return match run_on_main(move || close_tab(&workspace_id, &tab_id)) {
                Ok(()) => finish(200, serde_json::json!({"ok": true}).to_string()),
                Err(err) => workspace_error(err),
            };
        }
    }

    if method == "DELETE" {
        if let Some(id) = path.strip_prefix("/v1/workspaces/") {
            if !id.contains('/') {
                if !confirmed_destructive_request(body) {
                    return finish(400, json_error("explicit confirmation is required"));
                }
                let id = id.to_string();
                return match run_on_main(move || close_workspace(&id)) {
                    Ok(()) => finish(200, serde_json::json!({"ok": true}).to_string()),
                    Err(err) => workspace_error(err),
                };
            }
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/activate"))
    {
        if method == "POST" {
            let id = id.to_string();
            return match run_on_main(move || activate_workspace(&id)) {
                Ok(()) => finish(200, serde_json::json!({"ok": true}).to_string()),
                Err(err) => {
                    let msg = format!("{err:#}");
                    if msg.contains("not found") {
                        finish(404, json_error(&msg))
                    } else {
                        finish(500, json_error(&msg))
                    }
                }
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/key"))
    {
        if method == "POST" {
            #[derive(Deserialize)]
            struct KeyBody {
                key: String,
            }
            let parsed: KeyBody = match serde_json::from_slice(body) {
                Ok(value) => value,
                Err(_) => return finish(400, json_error("invalid json body")),
            };
            let (key, mods) = match terminal_key_code(&parsed.key) {
                Some(mapping) => mapping,
                None => return finish(400, json_error("unsupported terminal key")),
            };
            let id = id.to_string();
            return match run_on_main(move || send_terminal_key(&id, key, mods)) {
                Ok(()) => finish(200, serde_json::json!({"ok": true}).to_string()),
                Err(err) => workspace_error(err),
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/instruction"))
    {
        if method == "POST" {
            #[derive(Deserialize)]
            struct InstructionBody {
                text: String,
                #[serde(default = "default_true")]
                submit: bool,
            }
            fn default_true() -> bool {
                true
            }
            let parsed: InstructionBody = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(_) => return finish(400, json_error("invalid json body")),
            };
            let id = id.to_string();
            return match run_on_main(move || send_instruction(&id, &parsed.text, parsed.submit)) {
                Ok(()) => finish(200, serde_json::json!({"ok": true}).to_string()),
                Err(err) => {
                    let msg = format!("{err:#}");
                    if msg.contains("not found") {
                        finish(404, json_error(&msg))
                    } else {
                        finish(500, json_error(&msg))
                    }
                }
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/speech/hints"))
    {
        if method == "GET" {
            let id = id.to_string();
            return match run_on_main(move || speech_hint_context(&id)) {
                Ok(context) => finish(200, speech_hints_json(context)),
                Err(err) => workspace_error(err),
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/g2-view"))
    {
        if method == "POST" {
            let id = id.to_string();
            return match run_on_main({
                let id = id.clone();
                move || g2_screen_context(&id)
            }) {
                Ok(context) => finish(200, g2_view_json(&id, context)),
                Err(err) => workspace_error(err),
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/plan"))
    {
        if method == "GET" {
            let id = id.to_string();
            // No fallback to /screen when the plan is unavailable: a screen
            // snapshot is not the agent's plan and must be requested (and
            // labelled) by the caller.
            return match run_on_main(move || plan_target(&id)).and_then(|target| {
                harbor_plan::resolve(
                    &target.workspace_id,
                    target.agent.as_deref(),
                    target.pane_id,
                    &harbor_plan::PlanEnv::from_system(),
                )
            }) {
                Ok(reply) => finish(reply.status, reply.body),
                Err(err) => workspace_error(err),
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/transcript"))
    {
        if method == "GET" {
            let limit = query_param(query, "limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(harbor_transcript::DEFAULT_LIMIT)
                .clamp(1, harbor_transcript::MAX_LIMIT);
            let before = query_param(query, "before").map(|v| v.to_string());
            let id = id.to_string();
            // As with /plan, an unavailable conversation is never answered with
            // screen rows: the screen holds one repaint of the agent's UI, not
            // the exchange the caller asked for.
            return match run_on_main(move || plan_target(&id)).and_then(|target| {
                harbor_transcript::resolve(
                    &target.workspace_id,
                    target.agent.as_deref(),
                    &harbor_transcript::Target {
                        pane_id: target.pane_id,
                        cwd: target.cwd.clone(),
                    },
                    limit,
                    before.as_deref(),
                    &harbor_transcript::TranscriptEnv::from_system(),
                )
            }) {
                Ok(reply) => finish(reply.status, reply.body),
                Err(err) => workspace_error(err),
            };
        }
    }

    if let Some(id) = path
        .strip_prefix("/v1/workspaces/")
        .and_then(|rest| rest.strip_suffix("/screen"))
    {
        if method == "GET" {
            let lines = query_param(query, "lines")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(60)
                .clamp(1, 20000);
            let id = id.to_string();
            return match run_on_main(move || screen_pane(&id))
                .and_then(|pane| screen_text(&pane, lines))
            {
                Ok(json) => finish(200, json),
                Err(err) => {
                    let msg = format!("{err:#}");
                    if msg.contains("not found") {
                        finish(404, json_error(&msg))
                    } else {
                        finish(500, json_error(&msg))
                    }
                }
            };
        }
    }

    if method != "GET" && method != "POST" && method != "DELETE" {
        return finish(405, json_error("method not allowed"));
    }
    finish(404, json_error("not found"))
}

#[cfg(target_os = "macos")]
pub(crate) fn work_incoming_peers() -> serde_json::Value {
    let inner = INNER.lock();
    let peers: Vec<_> = inner
        .devices
        .values()
        .filter(|device| device.auth_version == 2)
        .map(|device| {
            serde_json::json!({
                "client_id": device.client_id,
                "name": device.name,
                "tailscale": device.tailscale_id.is_some(),
                "full_access": granted_full_access(inner.devices.values(), &device.client_id),
            })
        })
        .collect();
    serde_json::json!({ "peers": peers })
}

/// A Harbor that paired with this computer over Tailscale.
pub(crate) struct IncomingDesktop {
    pub client_id: String,
    pub name: String,
    pub full_access: bool,
}

/// The one record that may hold full access under this client id. Peers choose
/// their own client id, so a second record with the same id could belong to
/// another device; that makes the id ambiguous and nobody gets access.
fn full_access_candidate<'a>(
    devices: impl Iterator<Item = &'a DeviceRecord>,
    client_id: &str,
) -> Option<&'a DeviceRecord> {
    let mut matching = devices.filter(|device| device.client_id == client_id);
    let device = matching.next()?;
    (matching.next().is_none()
        && !client_id.is_empty()
        && device.auth_version == 2
        && device.tailscale_id.is_some())
    .then_some(device)
}

fn granted_full_access<'a>(
    devices: impl Iterator<Item = &'a DeviceRecord>,
    client_id: &str,
) -> bool {
    full_access_candidate(devices, client_id)
        .map(|device| device.full_access)
        .unwrap_or(false)
}

pub(crate) fn has_full_access(client_id: &str) -> bool {
    granted_full_access(INNER.lock().devices.values(), client_id)
}

pub(crate) fn incoming_desktops() -> Vec<IncomingDesktop> {
    let inner = INNER.lock();
    let mut peers: Vec<_> = inner
        .devices
        .values()
        .filter_map(|device| full_access_candidate(inner.devices.values(), &device.client_id))
        .map(|device| IncomingDesktop {
            client_id: device.client_id.clone(),
            name: device.name.chars().filter(|c| !c.is_control()).collect(),
            full_access: device.full_access,
        })
        .collect();
    peers.sort_by(|a, b| (&a.name, &a.client_id).cmp(&(&b.name, &b.client_id)));
    peers
}

/// A device that holds a credential for this computer.
#[derive(Clone, Debug)]
pub(crate) struct PairedDevice {
    /// Names the record without exposing its credential. Client ids are chosen
    /// by the devices, so they may repeat.
    pub key: String,
    pub name: String,
    pub created_at: u64,
    pub last_used: Option<u64>,
    pub tailscale: bool,
    /// Signs in with the bearer token that older apps used.
    pub legacy: bool,
    pub full_access: bool,
}

/// Every pairing, the most recently used or paired first.
pub(crate) fn paired_devices() -> Vec<PairedDevice> {
    let inner = INNER.lock();
    let mut devices: Vec<_> = inner
        .devices
        .iter()
        .map(|(token, device)| PairedDevice {
            key: sha256_hex(token.as_bytes()),
            name: device.name.chars().filter(|c| !c.is_control()).collect(),
            created_at: device.created_at,
            last_used: device.last_used,
            tailscale: device.tailscale_id.is_some(),
            legacy: device.auth_version < 2,
            full_access: granted_full_access(inner.devices.values(), &device.client_id),
        })
        .collect();
    devices.sort_by(|a, b| {
        (b.last_used, b.created_at, &b.key).cmp(&(a.last_used, a.created_at, &a.key))
    });
    devices
}

/// Take the named records out and return them. `only_unused` spares a device
/// that connected after the list was drawn.
fn take_devices(
    devices: &mut HashMap<String, DeviceRecord>,
    keys: &[String],
    only_unused: bool,
) -> Vec<DeviceRecord> {
    let tokens: Vec<String> = devices
        .iter()
        .filter(|(token, device)| {
            keys.contains(&sha256_hex(token.as_bytes()))
                && !(only_unused && device.last_used.is_some())
        })
        .map(|(token, _)| token.clone())
        .collect();
    tokens
        .iter()
        .filter_map(|token| devices.remove(token))
        .collect()
}

/// Revoke pairings and return how many went. They stop working at once even if
/// saving fails; the error says that a restart would bring them back.
pub(crate) fn remove_paired_devices(keys: &[String], only_unused: bool) -> anyhow::Result<usize> {
    let (removed, saved) = {
        let mut inner = INNER.lock();
        let removed = take_devices(&mut inner.devices, keys, only_unused);
        let saved = save_devices(&inner);
        (removed, saved)
    };
    #[cfg(target_os = "macos")]
    for device in &removed {
        crate::harbor_work::pairing_removed(&device.client_id);
    }
    // The menu lists each desktop that can be given Full Access.
    promise::spawn::spawn_into_main_thread(async {
        crate::commands::CommandDef::recreate_menubar(&config::configuration());
    })
    .detach();
    saved.map(|()| removed.len())
}

/// Flip full access for one peer and return the new state. A grant that could
/// not be saved is undone; a revocation applies at once even if saving failed,
/// and the error tells the owner that a restart would bring the grant back.
pub(crate) fn toggle_full_access(client_id: &str) -> anyhow::Result<bool> {
    let mut inner = INNER.lock();
    anyhow::ensure!(
        full_access_candidate(inner.devices.values(), client_id).is_some(),
        "this Harbor did not pair over Tailscale"
    );
    let device = inner
        .devices
        .values_mut()
        .find(|device| device.client_id == client_id)
        .context("unknown device")?;
    device.full_access = !device.full_access;
    let enabled = device.full_access;
    if let Err(err) = save_devices(&inner) {
        if enabled {
            for device in inner.devices.values_mut() {
                if device.client_id == client_id {
                    device.full_access = false;
                }
            }
        }
        return Err(err);
    }
    Ok(enabled)
}

pub(crate) fn derive_device_key(
    pair_token: &str,
    server_id: &str,
    client_id: &str,
    nonce: &[u8],
) -> Vec<u8> {
    let hk = Hkdf::<Sha256>::new(Some(server_id.as_bytes()), pair_token.as_bytes());
    let mut info = b"terminal-harbor/device/v2\0".to_vec();
    info.extend_from_slice(client_id.as_bytes());
    info.push(0);
    info.extend_from_slice(nonce);
    let mut key = vec![0u8; 32];
    hk.expand(&info, &mut key)
        .expect("valid HKDF output length");
    key
}

/// A pairing request that carries no shared secret: the host mints the device
/// credential and returns it over a channel it already trusts (loopback today,
/// Tailscale for same-user desktop peers).
#[derive(Debug)]
struct MintedPairRequest {
    client_id: String,
    client_nonce: Vec<u8>,
    device_name: Option<String>,
    request_nonce: String,
}

fn parse_minted_pair_request(
    headers: &HashMap<String, String>,
    body: &[u8],
) -> Result<MintedPairRequest, HttpResponse> {
    #[derive(Deserialize)]
    struct MintedPairBody {
        auth_version: String,
        client_id: String,
        client_nonce: String,
        #[serde(default)]
        device_name: Option<String>,
    }
    let parsed: MintedPairBody = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => return Err(signed_response(400, json_error("invalid json body"), None)),
    };
    if parsed.auth_version != AUTH_VERSION {
        return Err(signed_response(
            400,
            json_error("unsupported auth_version"),
            None,
        ));
    }
    if Uuid::parse_str(&parsed.client_id).is_err() {
        return Err(signed_response(400, json_error("invalid client_id"), None));
    }
    let client_nonce = match URL_SAFE_NO_PAD
        .decode(parsed.client_nonce.as_bytes())
        .ok()
        .filter(|value| value.len() == PAIRING_CLIENT_NONCE_LEN)
    {
        Some(value) => value,
        None => {
            return Err(signed_response(
                400,
                json_error("invalid client_nonce"),
                None,
            ))
        }
    };
    let request_nonce = match headers.get("x-harbor-nonce") {
        Some(value) if value.len() >= 16 => value.clone(),
        _ => {
            return Err(signed_response(
                400,
                json_error("missing pairing nonce"),
                None,
            ))
        }
    };
    Ok(MintedPairRequest {
        client_id: parsed.client_id,
        client_nonce,
        device_name: parsed.device_name,
        request_nonce,
    })
}

struct MintedCredential {
    key: Vec<u8>,
    pair_token: String,
    server_id: String,
    host: String,
    port: u16,
}

fn mint_device_credential(
    request: &MintedPairRequest,
    default_name: &str,
    tailscale_id: Option<&str>,
) -> MintedCredential {
    let pair_token = random_token();
    let mut inner = INNER.lock();
    let key = derive_device_key(
        &pair_token,
        &inner.server_id,
        &request.client_id,
        &request.client_nonce,
    );
    let stored_secret = URL_SAFE_NO_PAD.encode(&key);
    let record = DeviceRecord {
        client_id: request.client_id.clone(),
        token: stored_secret.clone(),
        name: request
            .device_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(default_name)
            .to_string(),
        created_at: now_unix(),
        auth_version: 2,
        tailscale_id: tailscale_id.map(str::to_string),
        full_access: false,
        last_used: None,
    };
    if let Some(node_id) = tailscale_id {
        // Re-pairing the same tailnet node replaces its credential instead of
        // stacking duplicates that all show up as controllable devices.
        let stale: Vec<String> = inner
            .devices
            .iter()
            .filter(|(_, record)| record.tailscale_id.as_deref() == Some(node_id))
            .map(|(token, _)| token.clone())
            .collect();
        for token in stale {
            inner.devices.remove(&token);
        }
    }
    inner.devices.insert(stored_secret, record);
    if let Err(err) = save_devices(&inner) {
        log::error!("saving mobile devices: {err:#}");
    }
    MintedCredential {
        key,
        pair_token,
        server_id: inner.server_id.clone(),
        host: inner.host.clone(),
        port: inner.port,
    }
}

fn pair_local(
    headers: &HashMap<String, String>,
    body: &[u8],
    peer: Option<SocketAddr>,
) -> HttpResponse {
    if !is_loopback_addr(peer) {
        return signed_response(403, json_error("local pairing is loopback-only"), None);
    }
    let request = match parse_minted_pair_request(headers, body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let minted = mint_device_credential(&request, "Handy", None);
    let endpoints = connection_endpoints(&minted.host, minted.port);
    let loopback_base = format!("http://127.0.0.1:{}", minted.port);
    signed_response(
        200,
        serde_json::json!({
            "base_url": loopback_base,
            "server_id": minted.server_id,
            "client_id": request.client_id,
            "local_pair_token": minted.pair_token,
            "auth_versions": [AUTH_VERSION],
            "endpoints": endpoints,
        })
        .to_string(),
        Some(HmacResponseAuth {
            key: minted.key,
            request_nonce: request.request_nonce,
        }),
    )
}

fn pair_tailnet(
    headers: &HashMap<String, String>,
    body: &[u8],
    peer: Option<SocketAddr>,
) -> HttpResponse {
    if !crate::harbor_settings::allow_tailnet_pairing() {
        return signed_response(403, json_error("tailnet pairing is disabled"), None);
    }
    // Reject LAN and loopback sources before touching the Tailscale CLI, so a
    // disabled-by-network request also costs no subprocess.
    if !is_tailscale_addr(peer) {
        return signed_response(
            403,
            json_error("tailnet pairing needs a tailscale peer"),
            None,
        );
    }
    let Some(peer_addr) = peer else {
        return signed_response(
            403,
            json_error("tailnet pairing needs a tailscale peer"),
            None,
        );
    };
    let node = match authorize_tailnet_source(peer_addr.ip()) {
        TailnetAccess::SameUser(node) => node,
        TailnetAccess::SelfNode => {
            return signed_response(
                403,
                json_error("tailnet pairing cannot pair a host with itself"),
                None,
            )
        }
        TailnetAccess::DifferentUser => {
            return signed_response(
                403,
                json_error("tailscale peer belongs to a different user"),
                None,
            )
        }
        TailnetAccess::Unknown => {
            return signed_response(403, json_error("tailscale peer is not a known node"), None)
        }
        TailnetAccess::NotTailnet => {
            return signed_response(
                403,
                json_error("tailnet pairing needs a tailscale peer"),
                None,
            )
        }
    };
    let request = match parse_minted_pair_request(headers, body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let minted = mint_device_credential(&request, "Harbor peer", Some(&node.id));
    crate::harbor_peer::notify_sidebar();
    let endpoints = connection_endpoints(&minted.host, minted.port);
    signed_response(
        200,
        serde_json::json!({
            "base_url": format!("http://{}:{}", minted.host, minted.port),
            "server_id": minted.server_id,
            "client_id": request.client_id,
            "tailnet_pair_token": minted.pair_token,
            "auth_versions": [AUTH_VERSION],
            "endpoints": endpoints,
        })
        .to_string(),
        Some(HmacResponseAuth {
            key: minted.key,
            request_nonce: request.request_nonce,
        }),
    )
}

fn pair(raw_path: &str, headers: &HashMap<String, String>, body: &[u8]) -> HttpResponse {
    #[derive(Deserialize)]
    struct PairBody {
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        device_name: Option<String>,
        #[serde(default)]
        auth_version: Option<String>,
        #[serde(default)]
        client_id: Option<String>,
        #[serde(default)]
        client_nonce: Option<String>,
    }
    let parsed: PairBody = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => return signed_response(400, json_error("invalid json body"), None),
    };

    let mut inner = INNER.lock();
    let offer = match inner.pair_offer.clone() {
        Some(o) => o,
        None => return signed_response(401, json_error("no active pairing offer"), None),
    };
    if Instant::now() > offer.expires_at {
        inner.pair_offer = None;
        return signed_response(401, json_error("pairing token expired"), None);
    }

    let hmac_pairing = parsed.auth_version.as_deref() == Some(AUTH_VERSION);
    let (client_id, stored_secret, response_key, auth_version) = if hmac_pairing {
        let client_id = match parsed.client_id.filter(|id| Uuid::parse_str(id).is_ok()) {
            Some(id) => id,
            None => return signed_response(400, json_error("invalid client_id"), None),
        };
        let nonce = match parsed
            .client_nonce
            .as_deref()
            .and_then(|value| URL_SAFE_NO_PAD.decode(value.as_bytes()).ok())
            .filter(|value| value.len() == PAIRING_CLIENT_NONCE_LEN)
        {
            Some(value) => value,
            None => return signed_response(400, json_error("invalid client_nonce"), None),
        };
        let timestamp = match headers.get("x-harbor-timestamp") {
            Some(value) => value,
            None => return signed_response(401, json_error("missing pairing signature"), None),
        };
        let request_nonce = match headers.get("x-harbor-nonce") {
            Some(value) if value.len() >= 16 => value,
            _ => return signed_response(401, json_error("invalid pairing nonce"), None),
        };
        let timestamp_value = match timestamp.parse::<u64>() {
            Ok(value) if now_unix().abs_diff(value) <= AUTH_CLOCK_SKEW_SECS => value,
            _ => return signed_response(401, json_error("expired pairing signature"), None),
        };
        let _ = timestamp_value;
        let signature = match headers
            .get("x-harbor-signature")
            .and_then(|value| URL_SAFE_NO_PAD.decode(value.as_bytes()).ok())
        {
            Some(value) => value,
            None => return signed_response(401, json_error("invalid pairing signature"), None),
        };
        let canonical = canonical_request("POST", raw_path, timestamp, request_nonce, body);
        let mut mac = Hmac::<Sha256>::new_from_slice(offer.token.as_bytes()).unwrap();
        mac.update(canonical.as_bytes());
        if mac.verify_slice(&signature).is_err() {
            return signed_response(401, json_error("invalid pairing signature"), None);
        }
        let key = derive_device_key(&offer.token, &inner.server_id, &client_id, &nonce);
        (client_id, URL_SAFE_NO_PAD.encode(&key), Some(key), 2)
    } else {
        if parsed.token.as_deref() != Some(offer.token.as_str()) {
            return signed_response(401, json_error("invalid pairing token"), None);
        }
        (new_client_id(), random_token(), None, 1)
    };

    inner.pair_offer = None;
    let record = DeviceRecord {
        client_id: client_id.clone(),
        token: stored_secret.clone(),
        name: parsed.device_name.unwrap_or_else(|| "Mobile".to_string()),
        created_at: now_unix(),
        auth_version,
        tailscale_id: None,
        full_access: false,
        last_used: None,
    };
    inner.devices.insert(stored_secret.clone(), record);
    if let Err(err) = save_devices(&inner) {
        log::error!("saving mobile devices: {err:#}");
    }

    let host = inner.host.clone();
    let port = inner.port;
    let server_id = inner.server_id.clone();
    let base_url = format!("http://{host}:{port}");
    let response_nonce = headers.get("x-harbor-nonce").cloned().unwrap_or_default();
    let response_auth = response_key.map(|key| HmacResponseAuth {
        key,
        request_nonce: response_nonce,
    });
    drop(inner);
    let endpoints = connection_endpoints(&host, port);
    signed_response(
        200,
        serde_json::json!({
            "device_token": if auth_version == 1 { Some(stored_secret) } else { None },
            "base_url": base_url,
            "server_id": server_id,
            "client_id": client_id,
            "auth_versions": [AUTH_VERSION],
            "endpoints": endpoints,
        })
        .to_string(),
        response_auth,
    )
}

fn run_on_main<T, F>(f: F) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    promise::spawn::spawn_into_main_thread(async move {
        let result = f();
        let _ = tx.send(result);
    })
    .detach();
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| anyhow!("timed out waiting for GUI thread"))?
}

fn list_workspaces_json() -> anyhow::Result<String> {
    harbor_workspace::poll_described_panes();
    let rows = harbor_workspace::rows();
    let workspaces: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "id": row.workspace.id,
                "name": row.workspace.name,
                "directory": row.directory,
                "root": row.workspace.root.as_ref().map(|p| p.display().to_string()),
                "mux_workspace": row.workspace.mux_workspace,
                "activity": activity_str(row.activity),
                "process": row.process,
                "message": row.message,
                "agent": row.agent,
                "summary": row.summary,
                "selected": row.selected,
            })
        })
        .collect();
    Ok(serde_json::json!({ "workspaces": workspaces }).to_string())
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
struct VoiceWorkspace {
    id: Uuid,
    name: String,
    directory: String,
    agent: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModelVoiceIntent {
    intent: String,
    /// Absent whenever the model answers `unsupported`, which is most replies.
    /// Without a default that omission fails the whole parse and the command is
    /// reported as an unavailable model instead of an unsupported request.
    #[serde(default)]
    target: String,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModelG2View {
    waiting_for_user: bool,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    question_lines: Vec<usize>,
    #[serde(default)]
    option_lines: Vec<usize>,
}

fn voice_workspaces() -> anyhow::Result<Vec<VoiceWorkspace>> {
    Ok(harbor_workspace::rows()
        .into_iter()
        .map(|row| VoiceWorkspace {
            id: row.workspace.id,
            name: row.workspace.name,
            directory: row.directory,
            agent: row.agent,
        })
        .collect())
}

fn voice_result(
    outcome: &str,
    message: impl Into<String>,
    workspace: Option<&VoiceWorkspace>,
) -> String {
    serde_json::json!({
        "outcome": outcome,
        "message": message.into(),
        "workspace": workspace,
    })
    .to_string()
}

fn openrouter_chat_url(base_url: &str) -> anyhow::Result<String> {
    let base = base_url.trim().trim_end_matches('/');
    if base != "https://openrouter.ai/api/v1" {
        anyhow::bail!("voice model URL must be the OpenRouter API");
    }
    Ok(format!("{base}/chat/completions"))
}

fn voice_model_unavailable_message(err: &anyhow::Error) -> String {
    let detail = err.to_string();
    let reason = if detail.contains("API key is not configured") {
        "API キー未設定".to_string()
    } else if let Some(status) = detail.strip_prefix("OpenRouter returned HTTP ") {
        format!("HTTP {status}")
    } else if detail.to_ascii_lowercase().contains("timed out")
        || detail.to_ascii_lowercase().contains("timeout")
    {
        "タイムアウト".to_string()
    } else if detail.contains("request failed") {
        "接続失敗".to_string()
    } else if detail.contains("parsing") {
        "応答を解析できません".to_string()
    } else {
        "応答なし".to_string()
    };
    format!("意図解析モデル（OpenRouter）が応答しませんでした（{reason}）")
}

fn parse_intent_content(content: &str) -> anyhow::Result<ModelVoiceIntent> {
    let trimmed = content.trim();
    if let Ok(intent) = serde_json::from_str::<ModelVoiceIntent>(trimmed) {
        return Ok(intent);
    }
    let Some(start) = trimmed.find('{') else {
        anyhow::bail!("parsing constrained voice intent");
    };
    let Some(end) = trimmed.rfind('}') else {
        anyhow::bail!("parsing constrained voice intent");
    };
    if end <= start {
        anyhow::bail!("parsing constrained voice intent");
    }
    serde_json::from_str(&trimmed[start..=end]).context("parsing constrained voice intent")
}

fn infer_voice_intent(
    transcript: &str,
    workspaces: &[VoiceWorkspace],
) -> anyhow::Result<ModelVoiceIntent> {
    let settings = crate::harbor_settings::voice_model_settings();
    if settings.api_key.is_empty() {
        anyhow::bail!("OpenRouter API key is not configured");
    }
    let url = openrouter_chat_url(&settings.base_url)?;
    let uri =
        Uri::try_from(url.as_str()).map_err(|err| anyhow!("invalid OpenRouter URL: {err}"))?;
    let candidates: Vec<serde_json::Value> = workspaces
        .iter()
        .map(|workspace| {
            serde_json::json!({
                "id": workspace.id,
                "name": workspace.name,
                "directory": workspace.directory,
                "agent": workspace.agent,
            })
        })
        .collect();
    let system = format!(
        "You classify Terminal Harbor voice commands. Only switch_workspace is supported. \
Return unsupported for every other request. When switching, set target to the matching \
workspace directory, name, or id from the list. Do not invent a workspace. Spoken Japanese \
may match English directory names. Codex may be spoken as コーデックス and Claude as クロード. \
Reply with JSON only: {{\"intent\":\"switch_workspace\"|\"unsupported\",\"target\":\"...\"}}. \
Set target to an empty string when the intent is unsupported. \
Current public workspaces: {}",
        serde_json::to_string(&candidates)?
    );
    let request_body = serde_json::to_vec(&serde_json::json!({
        "model": settings.model,
        "stream": false,
        "temperature": 0,
        "response_format": {"type": "json_object"},
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": transcript}
        ]
    }))?;
    let auth = format!("Bearer {}", settings.api_key);
    let content_len = request_body.len().to_string();
    let mut response_body = Vec::new();
    let response = Request::new(&uri)
        .method(Method::POST)
        .timeout(Duration::from_millis(settings.timeout_ms))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("Content-Length", &content_len)
        .header("Authorization", auth.as_str())
        .header("User-Agent", "Terminal Harbor")
        .header("HTTP-Referer", "https://github.com/wezterm/wezterm")
        .header("X-Title", "Terminal Harbor")
        .body(&request_body)
        .send(&mut response_body)
        .map_err(|err| anyhow!("OpenRouter request failed: {err}"))?;
    if u16::from(response.status_code()) != 200 {
        anyhow::bail!(
            "OpenRouter returned HTTP {}",
            u16::from(response.status_code())
        );
    }
    let response: ChatCompletionResponse =
        serde_json::from_slice(&response_body).context("parsing OpenRouter response")?;
    let content = response
        .choices
        .first()
        .and_then(|choice| choice.message.content.as_deref())
        .ok_or_else(|| anyhow!("OpenRouter response missing content"))?;
    parse_intent_content(content)
}

fn normalize_voice_target(value: &str) -> String {
    value
        .to_lowercase()
        .replace("コーデックス", "codex")
        .replace("クロード", "claude")
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn voice_field_variants(value: &str) -> Vec<String> {
    let mut variants = Vec::new();
    let push = |out: &mut Vec<String>, raw: &str| {
        let normalized = normalize_voice_target(raw);
        if !normalized.is_empty() && !out.iter().any(|existing| existing == &normalized) {
            out.push(normalized);
        }
    };
    push(&mut variants, value);
    // "terminal-harbor" / "terminal_harbor" also match spoken "terminal harbor".
    if value.contains('-') || value.contains('_') {
        push(&mut variants, &value.replace(['-', '_'], " "));
    }
    variants
}

fn target_score(target: &str, workspace: &VoiceWorkspace) -> u8 {
    let target = normalize_voice_target(target);
    if target.is_empty() {
        return 0;
    }
    let fields = [
        workspace.id.to_string(),
        workspace.name.clone(),
        workspace.directory.clone(),
        workspace.agent.clone().unwrap_or_default(),
    ];
    fields
        .iter()
        .flat_map(|field| voice_field_variants(field))
        .map(|field| {
            if field == target {
                100
            } else if !field.is_empty() && (field.contains(&target) || target.contains(&field)) {
                // Prefer longer directory hits over tiny substrings.
                let shorter = field.len().min(target.len()) as u8;
                50u8.saturating_add(shorter.min(40))
            } else {
                0
            }
        })
        .max()
        .unwrap_or(0)
}

fn resolve_voice_workspace<'a>(
    target: &str,
    workspaces: &'a [VoiceWorkspace],
) -> Result<&'a VoiceWorkspace, &'static str> {
    let mut scored: Vec<(u8, &VoiceWorkspace)> = workspaces
        .iter()
        .map(|workspace| (target_score(target, workspace), workspace))
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let Some((best_score, best)) = scored.first().copied() else {
        return Err("unknown");
    };
    if scored.get(1).map(|(score, _)| *score == best_score) == Some(true) {
        return Err("ambiguous");
    }
    Ok(best)
}

/// How much an utterance may exceed the workspace name it matched and still read as a
/// switch request. "terminal-harbor に移動" is the name plus a short verb; an instruction
/// that merely mentions the name runs far past it.
const VOICE_DIRECT_MAX_EXTRA_CHARS: usize = 12;

/// Length of the longest normalized field of `workspace` that overlaps `spoken`, capped at
/// the utterance length so a short utterance naming part of a long directory still counts.
fn matched_field_chars(spoken: &str, workspace: &VoiceWorkspace) -> usize {
    let spoken_chars = spoken.chars().count();
    [
        workspace.id.to_string(),
        workspace.name.clone(),
        workspace.directory.clone(),
        workspace.agent.clone().unwrap_or_default(),
    ]
    .iter()
    .flat_map(|field| voice_field_variants(field))
    .filter(|field| !field.is_empty() && (spoken.contains(field) || field.contains(spoken)))
    .map(|field| field.chars().count().min(spoken_chars))
    .max()
    .unwrap_or(0)
}

/// The raw-transcript match, narrowed to utterances that are essentially the workspace
/// name. [`resolve_voice_workspace`] alone also hits any instruction that happens to name
/// a workspace, which would turn the instruction into a switch and discard it.
fn direct_switch_candidate<'a>(
    transcript: &str,
    workspaces: &'a [VoiceWorkspace],
) -> Result<&'a VoiceWorkspace, &'static str> {
    let workspace = resolve_voice_workspace(transcript, workspaces)?;
    let spoken = normalize_voice_target(transcript);
    let matched = matched_field_chars(&spoken, workspace);
    if matched == 0 || spoken.chars().count() > matched + VOICE_DIRECT_MAX_EXTRA_CHARS {
        return Err("not-a-switch");
    }
    Ok(workspace)
}

fn handle_voice_intent(transcript: &str) -> anyhow::Result<String> {
    let workspaces = run_on_main(voice_workspaces)?;
    if workspaces.is_empty() {
        return Ok(voice_result(
            "failed",
            "切り替え可能なワークスペースがありません",
            None,
        ));
    }
    // Prefer a unique directory/agent hit in the raw transcript so spoken folder
    // names work even when the classifier is slow or returns a weak target. Narrowed to
    // utterances that are essentially the name, so an instruction that mentions a
    // workspace is never mistaken for a request to switch to it.
    let direct = direct_switch_candidate(transcript, &workspaces);
    let intent = match infer_voice_intent(transcript, &workspaces) {
        Ok(intent) => intent,
        Err(err) => {
            if let Ok(workspace) = direct {
                let id = workspace.id.to_string();
                let chosen = workspace.clone();
                run_on_main(move || activate_workspace_and_focus(&id))?;
                return Ok(voice_result(
                    "executed",
                    format!("{} に切り替えました", chosen.directory),
                    Some(&chosen),
                ));
            }
            log::warn!("voice intent model unavailable: {err:#}");
            return Ok(voice_result(
                "model_unavailable",
                voice_model_unavailable_message(&err),
                None,
            ));
        }
    };
    let workspace = if intent.intent == "switch_workspace" {
        match resolve_voice_workspace(&intent.target, &workspaces) {
            Ok(workspace) => workspace.clone(),
            Err("ambiguous") => {
                return Ok(voice_result(
                    "ambiguous",
                    "対象のワークスペースを一意に特定できません",
                    None,
                ))
            }
            Err(_) => match direct {
                Ok(workspace) => workspace.clone(),
                Err("ambiguous") => {
                    return Ok(voice_result(
                        "ambiguous",
                        "対象のワークスペースを一意に特定できません",
                        None,
                    ))
                }
                Err(_) => {
                    return Ok(voice_result(
                        "unsupported",
                        "指定されたワークスペースが見つかりません",
                        None,
                    ))
                }
            },
        }
    } else {
        // An explicit `unsupported` is the classifier's confident answer, so the raw
        // transcript match must not override it. Instructions routinely name a
        // workspace in passing ("voice-harness-even-g2 と terminal-harbor を整理して
        // コミットして"); switching on that silently discards the instruction the user
        // already confirmed and moves their terminal out from under them.
        return Ok(voice_result(
            "unsupported",
            "この操作はまだ対応していません",
            None,
        ));
    };
    let id = workspace.id.to_string();
    run_on_main(move || activate_workspace_and_focus(&id))?;
    Ok(voice_result(
        "executed",
        format!("{} に切り替えました", workspace.directory),
        Some(&workspace),
    ))
}

fn workspace_root(
    requested: Option<&str>,
    selected: impl FnOnce() -> Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    match requested.map(str::trim).filter(|root| !root.is_empty()) {
        Some("~") => dirs_next::home_dir(),
        Some(root) => Some(PathBuf::from(root)),
        None => selected().or_else(dirs_next::home_dir),
    }
    .ok_or_else(|| anyhow!("no default workspace directory is available"))
}

fn create_workspace(requested_root: Option<String>) -> anyhow::Result<String> {
    let root = workspace_root(requested_root.as_deref(), || {
        harbor_workspace::rows()
            .into_iter()
            .find(|row| row.selected)
            .and_then(|row| row.workspace.root)
    })?;
    if !root.is_absolute() {
        anyhow::bail!("workspace directory must be an absolute path");
    }
    let root = fs::canonicalize(&root)
        .with_context(|| format!("workspace directory is unavailable: {}", root.display()))?;
    if !root.is_dir() {
        anyhow::bail!("workspace directory is not a directory: {}", root.display());
    }

    let workspace = harbor_workspace::create_from_path(root);
    activate_workspace(&workspace.id.to_string())?;
    let directory = workspace
        .root
        .as_ref()
        .and_then(|root| root.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or(&workspace.name)
        .to_string();
    Ok(serde_json::json!({
        "id": workspace.id,
        "name": workspace.name,
        "directory": directory,
        "root": workspace.root.as_ref().map(|path| path.display().to_string()),
        "mux_workspace": workspace.mux_workspace,
        "activity": "idle",
        "process": null,
        "message": null,
        "agent": null,
        "summary": null,
        "selected": true,
    })
    .to_string())
}

fn list_tabs_json(workspace_id: &str) -> anyhow::Result<String> {
    let workspace = find_workspace(workspace_id)?;
    let mux = Mux::get();
    let mut tabs = Vec::new();
    let mut index = 0usize;
    for window_id in mux.iter_windows_in_workspace(&workspace.mux_workspace) {
        let Some(window) = mux.get_window(window_id) else {
            continue;
        };
        let active_id = window.get_active().map(|tab| tab.tab_id());
        for tab in window.iter() {
            index += 1;
            let title = match tab.get_title().trim() {
                "" => tab
                    .get_active_pane()
                    .map(|pane| pane.get_title())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| format!("Tab {index}")),
                title => title.to_string(),
            };
            tabs.push(serde_json::json!({
                "id": tab.tab_id().to_string(),
                "title": title,
                "selected": active_id == Some(tab.tab_id()),
                "pane_count": tab.iter_panes().len(),
            }));
        }
    }
    Ok(serde_json::json!({"tabs": tabs}).to_string())
}

fn find_workspace_tab(
    workspace_id: &str,
    tab_id: &str,
) -> anyhow::Result<(harbor_workspace::HarborWorkspace, usize, usize)> {
    let workspace = find_workspace(workspace_id)?;
    let tab_id = tab_id
        .parse::<usize>()
        .map_err(|_| anyhow!("invalid tab id"))?;
    let mux = Mux::get();
    for window_id in mux.iter_windows_in_workspace(&workspace.mux_workspace) {
        let Some(window) = mux.get_window(window_id) else {
            continue;
        };
        if window.iter().any(|tab| tab.tab_id() == tab_id) {
            return Ok((workspace, window_id, tab_id));
        }
    }
    Err(anyhow!("tab not found"))
}

fn create_tab(workspace_id: &str) -> anyhow::Result<()> {
    let workspace = find_workspace(workspace_id)?;
    let mux = Mux::get();
    let window_id = mux
        .iter_windows_in_workspace(&workspace.mux_workspace)
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("workspace has no active window"))?;
    let tab = mux
        .get_active_tab_for_window(window_id)
        .ok_or_else(|| anyhow!("workspace has no active tab"))?;
    let pane_id = tab.get_active_pane().map(|pane| pane.pane_id());
    let size = tab.get_size();
    let workspace_name = workspace.mux_workspace;
    promise::spawn::spawn(async move {
        if let Err(err) = mux
            .spawn_tab_or_window(
                Some(window_id),
                SpawnTabDomain::CurrentPaneDomain,
                None,
                None,
                size,
                pane_id,
                workspace_name,
                None,
            )
            .await
        {
            log::error!("mobile create tab: {err:#}");
        }
    })
    .detach();
    Ok(())
}

fn activate_tab(workspace_id: &str, tab_id: &str) -> anyhow::Result<()> {
    let (workspace, window_id, tab_id) = find_workspace_tab(workspace_id, tab_id)?;
    let mux = Mux::get();
    let mut window = mux
        .get_window_mut(window_id)
        .ok_or_else(|| anyhow!("workspace window not found"))?;
    let tab_index = window
        .idx_by_id(tab_id)
        .ok_or_else(|| anyhow!("tab not found"))?;
    window.save_and_then_set_active(tab_index);
    drop(window);
    let frontend =
        crate::frontend::try_front_end().ok_or_else(|| anyhow!("frontend unavailable"))?;
    if frontend.active_workspace() != workspace.mux_workspace {
        frontend.switch_workspace(&workspace.mux_workspace);
    }
    Ok(())
}

fn close_tab(workspace_id: &str, tab_id: &str) -> anyhow::Result<()> {
    let (workspace, _, tab_id) = find_workspace_tab(workspace_id, tab_id)?;
    let mux = Mux::get();
    let tab_count = mux
        .iter_windows_in_workspace(&workspace.mux_workspace)
        .into_iter()
        .filter_map(|window_id| mux.get_window(window_id))
        .map(|window| window.len())
        .sum::<usize>();
    if tab_count <= 1 {
        anyhow::bail!("cannot close the last tab; close the workspace instead");
    }
    mux.remove_tab(tab_id);
    Ok(())
}

fn close_workspace(workspace_id: &str) -> anyhow::Result<()> {
    let workspace = find_workspace(workspace_id)?;
    let mux = Mux::get();
    let tab_ids = mux
        .iter_windows_in_workspace(&workspace.mux_workspace)
        .into_iter()
        .filter_map(|window_id| mux.get_window(window_id))
        .flat_map(|window| window.iter().map(|tab| tab.tab_id()).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let was_active = crate::frontend::try_front_end()
        .map(|frontend| frontend.active_workspace() == workspace.mux_workspace)
        .unwrap_or(false);
    let next = harbor_workspace::remove_workspace(&workspace.mux_workspace);
    if was_active {
        if let Some(next) = next {
            activate_workspace(&next.id.to_string())?;
        }
    }
    for tab_id in tab_ids {
        mux.remove_tab(tab_id);
    }
    Ok(())
}

fn find_workspace(id: &str) -> anyhow::Result<harbor_workspace::HarborWorkspace> {
    let uuid = Uuid::parse_str(id).context("invalid workspace id")?;
    harbor_workspace::workspaces()
        .into_iter()
        .find(|w| w.id == uuid)
        .ok_or_else(|| anyhow!("workspace not found"))
}

fn activate_workspace(id: &str) -> anyhow::Result<()> {
    let workspace = find_workspace(id)?;
    let mux = Mux::get();
    if !mux
        .iter_windows_in_workspace(&workspace.mux_workspace)
        .is_empty()
    {
        if let Some(fe) = crate::frontend::try_front_end() {
            fe.switch_workspace(&workspace.mux_workspace);
            return Ok(());
        }
        return Err(anyhow!("frontend unavailable"));
    }

    // Need a TermWindow to spawn into an empty workspace.
    // Fire-and-forget: we are already on the GUI thread via run_on_main, so
    // blocking on Apply would deadlock the event loop.
    let fe = crate::frontend::try_front_end().ok_or_else(|| anyhow!("frontend unavailable"))?;
    let window = fe
        .first_window()
        .ok_or_else(|| anyhow!("no desktop window available"))?;
    let ws = workspace.clone();
    window.notify(TermWindowNotif::Apply(Box::new(move |term_window| {
        if let Err(err) = term_window.harbor_activate_workspace(ws) {
            log::error!("mobile activate workspace: {err:#}");
        }
    })));
    Ok(())
}

fn activate_workspace_and_focus(id: &str) -> anyhow::Result<()> {
    activate_workspace(id)?;
    let front_end =
        crate::frontend::try_front_end().ok_or_else(|| anyhow!("frontend unavailable"))?;
    if let Some(window) = front_end.first_window() {
        window.show();
        window.focus();
    }
    Ok(())
}

fn workspace_active_pane(
    workspace: &harbor_workspace::HarborWorkspace,
) -> anyhow::Result<std::sync::Arc<dyn mux::pane::Pane>> {
    let mux = Mux::get();
    let mut target = None;
    for window_id in mux.iter_windows_in_workspace(&workspace.mux_workspace) {
        if let Some(tab) = mux.get_active_tab_for_window(window_id) {
            if let Some(pane) = tab.get_active_pane() {
                target = Some(pane);
                break;
            }
        }
    }
    target.ok_or_else(|| anyhow!("workspace not found or has no panes"))
}

struct PlanTarget {
    workspace_id: String,
    agent: Option<String>,
    /// The mux server's pane id, which is what an agent's hook sees in
    /// `WEZTERM_PANE` and therefore what the session registry is keyed by.
    pane_id: u64,
    /// The pane's working directory, for agents that register nothing and can
    /// only be matched to a session by where it was started.
    cwd: Option<PathBuf>,
}

/// Identify the agent and registry key for the pane `/screen` would mirror, so
/// the two endpoints always describe the same pane.
fn plan_target(id: &str) -> anyhow::Result<PlanTarget> {
    let workspace = find_workspace(id)?;
    let pane = workspace_active_pane(&workspace)?;
    let vars = pane.copy_user_vars();
    let process = harbor_workspace::pane_process_name(&pane, &vars);
    let pane_id = match pane.downcast_ref::<wezterm_client::pane::ClientPane>() {
        Some(client_pane) => client_pane.remote_pane_id,
        None => pane.pane_id(),
    };
    let pane_id = pane_id as u64;
    Ok(PlanTarget {
        workspace_id: workspace.id.to_string(),
        // Detection first, then the pane's own registration: after a
        // session-preserving restart the GUI cannot see an agent process, and
        // answering "no agent" for a pane an agent registered itself in is
        // wrong in a way the caller cannot tell from a genuine shell.
        agent: harbor_workspace::pane_agent_label(&vars, process.as_deref()).or_else(|| {
            harbor_workspace::registered_agent_label(
                &wezterm_gui_subcommands::harbor_agent_session::default_registry_dir(),
                pane_id,
            )
        }),
        pane_id,
        cwd: pane
            .get_current_working_dir(CachePolicy::AllowStale)
            .and_then(|url| url.to_file_path().ok()),
    })
}

fn send_instruction(id: &str, text: &str, submit: bool) -> anyhow::Result<()> {
    let workspace = find_workspace(id)?;
    let pane = workspace_active_pane(&workspace)?;
    if !text.is_empty() {
        pane.send_paste(text)?;
    }
    if submit {
        // Let the terminal encode Enter for its current keyboard mode. Writing
        // a fixed CR bypasses CSI-u/Kitty keyboard encoding and can therefore
        // be ignored by applications that enabled an extended key protocol.
        pane.key_down(KeyCode::Enter, KeyModifiers::NONE)?;
    }
    Ok(())
}

fn terminal_key_code(key: &str) -> Option<(KeyCode, KeyModifiers)> {
    match key {
        "left" => Some((KeyCode::LeftArrow, KeyModifiers::NONE)),
        "right" => Some((KeyCode::RightArrow, KeyModifiers::NONE)),
        "up" => Some((KeyCode::UpArrow, KeyModifiers::NONE)),
        "down" => Some((KeyCode::DownArrow, KeyModifiers::NONE)),
        // Prefer key_down(Enter) over pasting a fixed CR so CSI-u/Kitty
        // keyboard modes still receive the encoded Enter sequence.
        "enter" | "return" => Some((KeyCode::Enter, KeyModifiers::NONE)),
        // KeyCode has no Escape variant; it is spelled as the raw control byte
        // so the terminal can encode it for its active keyboard protocol.
        "escape" => Some((KeyCode::Char('\u{1b}'), KeyModifiers::NONE)),
        // Send the letter with CTRL held rather than a pre-encoded 0x03 so the
        // terminal derives the right sequence under CSI-u/Kitty keyboards too.
        "ctrl-c" => Some((KeyCode::Char('c'), KeyModifiers::CTRL)),
        "space" => Some((KeyCode::Char(' '), KeyModifiers::NONE)),
        "tab" => Some((KeyCode::Tab, KeyModifiers::NONE)),
        "shift-tab" => Some((KeyCode::Tab, KeyModifiers::SHIFT)),
        "backspace" => Some((KeyCode::Backspace, KeyModifiers::NONE)),
        _ => None,
    }
}

fn send_terminal_key(id: &str, key: KeyCode, mods: KeyModifiers) -> anyhow::Result<()> {
    let workspace = find_workspace(id)?;
    workspace_active_pane(&workspace)?.key_down(key, mods)?;
    Ok(())
}

#[derive(Debug)]
struct SpeechHintContext {
    workspace_name: String,
    root: Option<PathBuf>,
    cwd: Option<PathBuf>,
    agent_name: Option<String>,
    conversation: String,
}

fn speech_hint_context(id: &str) -> anyhow::Result<SpeechHintContext> {
    let workspace = find_workspace(id)?;
    let pane = workspace_active_pane(&workspace)?;
    let vars = pane.copy_user_vars();
    let cwd = pane
        .get_current_working_dir(CachePolicy::AllowStale)
        .and_then(|url| url.to_file_path().ok());
    let agent_name = vars
        .get("TH_AGENT_NAME")
        .cloned()
        .or_else(|| crate::harbor_workspace::pane_process_name(&pane, &vars));
    Ok(SpeechHintContext {
        workspace_name: workspace.name,
        root: workspace.root,
        cwd,
        agent_name,
        conversation: pane_text(&pane, 160),
    })
}

fn speech_hints_json(context: SpeechHintContext) -> String {
    let mut scores = HashMap::<String, i32>::new();
    add_speech_candidate(&mut scores, &context.workspace_name, 100, false);
    if let Some(agent) = &context.agent_name {
        add_speech_candidate(&mut scores, agent, 110, false);
    }
    if let Some(root) = &context.root {
        add_path_components(&mut scores, root, 85);
        collect_directory_candidates(&mut scores, root);
    }
    if let Some(cwd) = &context.cwd {
        add_path_components(&mut scores, cwd, 95);
    }
    collect_conversation_candidates(&mut scores, &context.conversation);

    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_by(|(left_term, left_score), (right_term, right_score)| {
        right_score
            .cmp(left_score)
            .then_with(|| left_term.to_lowercase().cmp(&right_term.to_lowercase()))
    });

    let mut hints = Vec::new();
    let mut seen = HashSet::new();
    for (term, _) in ranked {
        push_unique_hint(&mut hints, &mut seen, term.clone());
        if let Some(spoken) = spoken_form(&term) {
            push_unique_hint(&mut hints, &mut seen, spoken);
        }
        if let Some(alias) = fixed_spoken_alias(&term) {
            push_unique_hint(&mut hints, &mut seen, alias.to_string());
        }
        if hints.len() >= 96 {
            hints.truncate(96);
            break;
        }
    }

    serde_json::json!({
        "hints": hints,
        "source": "workspace_context_v1",
    })
    .to_string()
}

fn push_unique_hint(hints: &mut Vec<String>, seen: &mut HashSet<String>, hint: String) {
    let normalized = hint.trim().to_string();
    if normalized.len() < 2 || normalized.len() > 64 {
        return;
    }
    if seen.insert(normalized.to_lowercase()) {
        hints.push(normalized);
    }
}

fn add_path_components(scores: &mut HashMap<String, i32>, path: &Path, score: i32) {
    for component in path.components().rev().take(3) {
        add_speech_candidate(
            scores,
            &component.as_os_str().to_string_lossy(),
            score,
            false,
        );
    }
}

fn include_directory_entry(entry: &DirEntry) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    let name = entry.file_name().to_string_lossy();
    !name.starts_with('.')
        && !matches!(
            name.as_ref(),
            "build" | "node_modules" | "target" | "vendor" | "Pods" | "ephemeral" | "DerivedData"
        )
}

fn collect_directory_candidates(scores: &mut HashMap<String, i32>, root: &Path) {
    for entry in WalkDir::new(root)
        .max_depth(3)
        .follow_links(false)
        .into_iter()
        .filter_entry(include_directory_entry)
        .filter_map(Result::ok)
        .skip(1)
        .take(400)
    {
        let score = 55 - (entry.depth() as i32 * 6);
        add_speech_candidate(scores, &entry.file_name().to_string_lossy(), score, false);
    }
}

fn collect_conversation_candidates(scores: &mut HashMap<String, i32>, conversation: &str) {
    for (line_index, line) in conversation.lines().rev().take(160).enumerate() {
        let recency = 60 - (line_index as i32 / 8).min(20);
        for captures in QUOTED_SPEECH_TERM_RE.captures_iter(line) {
            if let Some(term) = captures.get(1) {
                add_speech_candidate(scores, term.as_str(), recency + 15, true);
            }
        }
        for term in SPEECH_TERM_RE.find_iter(line) {
            add_speech_candidate(scores, term.as_str(), recency, true);
        }
    }
}

fn add_speech_candidate(
    scores: &mut HashMap<String, i32>,
    raw: &str,
    score: i32,
    require_technical_shape: bool,
) {
    let raw = raw
        .trim_matches(|ch: char| ch.is_whitespace() || ",:;()[]{}<>!?".contains(ch))
        .trim();
    // Paths can reveal private topology and are poor spoken phrases. Keep only
    // the final component; the directory walk adds nearby names independently.
    let term = raw
        .rsplit('/')
        .find(|component| !component.is_empty())
        .unwrap_or(raw);
    if term.len() < 2
        || term.len() > 64
        || is_sensitive_speech_candidate(term)
        || (require_technical_shape && !has_technical_shape(term))
    {
        return;
    }
    *scores.entry(term.to_string()).or_default() += score;
}

fn has_technical_shape(term: &str) -> bool {
    let mut saw_lower = false;
    let mut saw_upper_after_lower = false;
    for ch in term.chars() {
        if ch.is_ascii_lowercase() {
            saw_lower = true;
        } else if saw_lower && ch.is_ascii_uppercase() {
            saw_upper_after_lower = true;
        }
    }
    saw_upper_after_lower
        || term.chars().any(|ch| ch.is_ascii_digit())
        || term.contains(['_', '-', '.', '/', '+', '@'])
        || matches!(
            term.to_ascii_lowercase().as_str(),
            "codex"
                | "claude"
                | "flutter"
                | "dart"
                | "rust"
                | "cargo"
                | "git"
                | "adb"
                | "tailscale"
                | "openrouter"
        )
}

fn is_sensitive_speech_candidate(term: &str) -> bool {
    let lower = term.to_ascii_lowercase();
    if lower.contains("sk-")
        || lower.starts_with("ghp_")
        || lower.contains("bearer")
        || lower.contains("harbor://pair")
        || term.parse::<std::net::IpAddr>().is_ok()
    {
        return true;
    }
    let compact: String = term
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if compact.len() >= 24 && compact.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return true;
    }
    (compact.len() >= 32
        && compact.chars().any(|ch| ch.is_ascii_digit())
        && compact.chars().any(|ch| ch.is_ascii_alphabetic()))
        || compact.len() >= 40
}

fn spoken_form(term: &str) -> Option<String> {
    let mut result = String::new();
    let chars: Vec<_> = term.chars().collect();
    for (index, ch) in chars.iter().copied().enumerate() {
        let separator = matches!(ch, '_' | '-' | '.' | '/' | '+');
        let camel_boundary =
            index > 0 && ch.is_ascii_uppercase() && chars[index - 1].is_ascii_lowercase();
        if separator || camel_boundary {
            if !result.ends_with(' ') && !result.is_empty() {
                result.push(' ');
            }
            if separator {
                continue;
            }
        }
        result.push(ch);
    }
    let spoken = result.split_whitespace().collect::<Vec<_>>().join(" ");
    (spoken != term && spoken.len() >= 2).then_some(spoken)
}

fn fixed_spoken_alias(term: &str) -> Option<&'static str> {
    match term.to_ascii_lowercase().as_str() {
        "codex" => Some("コーデックス"),
        "flutter" => Some("フラッター"),
        "tailscale" => Some("テールスケール"),
        "openrouter" => Some("オープンルーター"),
        "terminal-harbor" | "terminal harbor" => Some("ターミナルハーバー"),
        _ => None,
    }
}

/// Join already right-trimmed terminal rows, dropping the blank rows at both
/// ends. Full-screen programs repaint by clearing rows, so a requested window
/// can begin with a long run of empty rows; mirroring those verbatim makes the
/// mobile pane look blank until the reader scrolls past them.
fn join_pane_rows(rows: &[String]) -> String {
    let start = rows.iter().position(|row| !row.is_empty());
    let Some(start) = start else {
        return String::new();
    };
    let end = rows
        .iter()
        .rposition(|row| !row.is_empty())
        .map_or(start, |last| last + 1);
    rows[start..end].join("\n")
}

/// One run of resolved cell color covering `n` Unicode scalars of `text`.
/// `fg`/`bg` are omitted when they match the pane's default palette colors.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ColorRun {
    n: usize,
    fg: Option<String>,
    bg: Option<String>,
}

fn srgba_to_hex(color: SrgbaTuple) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (color.0 * 255.0).round() as u8,
        (color.1 * 255.0).round() as u8,
        (color.2 * 255.0).round() as u8
    )
}

fn hex_if_not_default(color: SrgbaTuple, default: SrgbaTuple) -> Option<String> {
    if color == default {
        None
    } else {
        Some(srgba_to_hex(color))
    }
}

/// Resolve a cell the way the Mac renderer does for color: bold ANSI 0–7
/// become the bright indices 8–15, then reverse swaps the resolved pair.
fn resolve_cell_colors(
    attrs: &wezterm_term::CellAttributes,
    palette: &ColorPalette,
) -> (SrgbaTuple, SrgbaTuple) {
    let mut fg_attr = attrs.foreground();
    if let ColorAttribute::PaletteIndex(idx) = fg_attr {
        if idx < 8 && attrs.intensity() == Intensity::Bold {
            fg_attr = ColorAttribute::PaletteIndex(idx + 8);
        }
    }
    let mut fg = palette.resolve_fg(fg_attr);
    let mut bg = palette.resolve_bg(attrs.background());
    if attrs.reverse() {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}

fn push_or_merge_run(runs: &mut Vec<ColorRun>, run: ColorRun) {
    if run.n == 0 {
        return;
    }
    if let Some(last) = runs.last_mut() {
        if last.fg == run.fg && last.bg == run.bg {
            last.n += run.n;
            return;
        }
    }
    runs.push(run);
}

fn trim_end_styled(text: &mut String, runs: &mut Vec<ColorRun>) {
    let trimmed_chars = text.trim_end().chars().count();
    let mut leftover = text.chars().count().saturating_sub(trimmed_chars);
    while leftover > 0 {
        let Some(last) = runs.last_mut() else {
            break;
        };
        if last.n <= leftover {
            leftover -= last.n;
            runs.pop();
        } else {
            last.n -= leftover;
            leftover = 0;
        }
    }
    *text = text.trim_end().to_string();
}

fn styled_row_from_line(line: &Line, palette: &ColorPalette) -> (String, Vec<ColorRun>) {
    let default_fg = palette.foreground;
    let default_bg = palette.background;
    let mut text = String::new();
    let mut runs = Vec::new();
    for cell in line.visible_cells() {
        let grapheme = cell.str();
        if grapheme.is_empty() {
            continue;
        }
        let (fg, bg) = resolve_cell_colors(cell.attrs(), palette);
        push_or_merge_run(
            &mut runs,
            ColorRun {
                n: grapheme.chars().count(),
                fg: hex_if_not_default(fg, default_fg),
                bg: hex_if_not_default(bg, default_bg),
            },
        );
        text.push_str(grapheme);
    }
    trim_end_styled(&mut text, &mut runs);
    (text, runs)
}

fn join_styled_rows(rows: &[(String, Vec<ColorRun>)]) -> (String, Vec<ColorRun>) {
    let start = rows.iter().position(|(text, _)| !text.is_empty());
    let Some(start) = start else {
        return (String::new(), Vec::new());
    };
    let end = rows
        .iter()
        .rposition(|(text, _)| !text.is_empty())
        .map_or(start, |last| last + 1);
    let mut text = String::new();
    let mut runs = Vec::new();
    for (index, (row_text, row_runs)) in rows[start..end].iter().enumerate() {
        if index > 0 {
            text.push('\n');
            push_or_merge_run(
                &mut runs,
                ColorRun {
                    n: 1,
                    fg: None,
                    bg: None,
                },
            );
        }
        text.push_str(row_text);
        for run in row_runs {
            push_or_merge_run(&mut runs, run.clone());
        }
    }
    (text, runs)
}

fn color_run_json(run: &ColorRun) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("n".to_string(), serde_json::json!(run.n));
    if let Some(fg) = &run.fg {
        map.insert("fg".to_string(), serde_json::json!(fg));
    }
    if let Some(bg) = &run.bg {
        map.insert("bg".to_string(), serde_json::json!(bg));
    }
    serde_json::Value::Object(map)
}

fn pane_text(pane: &std::sync::Arc<dyn mux::pane::Pane>, nlines: usize) -> String {
    let dims = pane.get_dimensions();
    let bottom_row = dims.physical_top + dims.viewport_rows as isize;
    let top_row = bottom_row.saturating_sub(nlines as isize);
    let (_first_row, lines) = pane.get_lines(top_row..bottom_row);

    let rows: Vec<String> = lines
        .iter()
        .map(|line| line.as_str().trim_end().to_string())
        .collect();
    join_pane_rows(&rows)
}

fn screen_row_range(
    dims: &RenderableDimensions,
    nlines: usize,
) -> (std::ops::Range<StableRowIndex>, bool) {
    let bottom_row = dims.physical_top + dims.viewport_rows as StableRowIndex;
    let requested_top = bottom_row.saturating_sub(nlines as StableRowIndex);
    let top_row = requested_top.max(dims.scrollback_top);
    (top_row..bottom_row, top_row > dims.scrollback_top)
}

fn fetched_pane_lines(
    pane: &std::sync::Arc<dyn mux::pane::Pane>,
    rows: std::ops::Range<StableRowIndex>,
) -> anyhow::Result<Vec<Line>> {
    if let Some(client_pane) = pane.downcast_ref::<wezterm_client::pane::ClientPane>() {
        let indexed = promise::spawn::block_on(client_pane.get_lines_from_mux(rows.clone()))?;
        if indexed.len() != rows.len()
            || indexed
                .iter()
                .zip(rows.clone())
                .any(|((actual, _), expected)| *actual != expected)
        {
            return Err(anyhow!(
                "mux returned an incomplete screen snapshot for rows {}..{}",
                rows.start,
                rows.end
            ));
        }
        return Ok(indexed.into_iter().map(|(_, line)| line).collect());
    }

    let (first_row, lines) = pane.get_lines(rows.clone());
    if first_row != rows.start || lines.len() != rows.len() {
        return Err(anyhow!(
            "pane returned an incomplete screen snapshot for rows {}..{}",
            rows.start,
            rows.end
        ));
    }
    Ok(lines)
}

/// Cursor position relative to the first line of the mirrored `text`.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct MirrorCursor {
    row: usize,
    col: usize,
    visible: bool,
}

/// `join_styled_rows` drops leading blank rows, so the row must be shifted by
/// the same amount. A cursor above the first remaining line has no position in
/// `text` and is omitted; one below the last line is kept.
fn mirror_cursor(
    cursor: &StableCursorPosition,
    range: &std::ops::Range<StableRowIndex>,
    rows: &[(String, Vec<ColorRun>)],
) -> Option<MirrorCursor> {
    if !range.contains(&cursor.y) {
        return None;
    }
    let row = (cursor.y - range.start) as usize;
    let row = match rows.iter().position(|(text, _)| !text.is_empty()) {
        Some(dropped) => row.checked_sub(dropped)?,
        // Every row is blank and `text` is empty, so there is nothing to align to.
        None => 0,
    };
    Some(MirrorCursor {
        row,
        col: cursor.x,
        visible: cursor.visibility == CursorVisibility::Visible,
    })
}

struct PaneMirror {
    text: String,
    runs: Vec<ColorRun>,
    foreground: String,
    background: String,
    truncated: bool,
    cursor: Option<MirrorCursor>,
}

fn pane_mirror(
    pane: &std::sync::Arc<dyn mux::pane::Pane>,
    nlines: usize,
) -> anyhow::Result<PaneMirror> {
    let palette = pane.palette();
    let dims = pane.get_dimensions();
    let cursor = pane.get_cursor_position();
    let (range, truncated) = screen_row_range(&dims, nlines);
    let lines = fetched_pane_lines(pane, range.clone())?;
    let rows: Vec<(String, Vec<ColorRun>)> = lines
        .iter()
        .map(|line| styled_row_from_line(line, &palette))
        .collect();
    let (text, runs) = join_styled_rows(&rows);
    Ok(PaneMirror {
        text,
        runs,
        foreground: srgba_to_hex(palette.foreground),
        background: srgba_to_hex(palette.background),
        truncated,
        cursor: mirror_cursor(&cursor, &range, &rows),
    })
}

#[derive(Debug)]
struct G2ScreenContext {
    live_text: String,
    model_text: String,
    model_lines: Vec<String>,
    agent_detected: bool,
}

fn is_g2_separator_line(line: &str) -> bool {
    const SEPARATORS: &str = "-_.=~‐‑‒–—―·•⋅⋯…─━│┃┄┅┆┇┈┉┊┋╌╍╎╏┌┐└┘├┤┬┴┼╭╮╰╯";
    let trimmed = line.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|ch| ch.is_whitespace() || SEPARATORS.contains(ch))
}

fn filter_g2_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty() && !is_g2_separator_line(line))
        .map(str::to_string)
        .collect()
}

fn tail_utf8_bytes(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut start = value.len() - max_bytes;
    while !value.is_char_boundary(start) {
        start += 1;
    }
    &value[start..]
}

fn g2_screen_context(id: &str) -> anyhow::Result<G2ScreenContext> {
    let workspace = find_workspace(id)?;
    let pane = workspace_active_pane(&workspace)?;
    let live_lines = filter_g2_lines(&pane_text(&pane, G2_LIVE_LINES));
    let context_lines = filter_g2_lines(&pane_text(&pane, G2_CONTEXT_LINES));
    let joined = context_lines.join("\n");
    let bounded = tail_utf8_bytes(&joined, G2_CONTEXT_MAX_BYTES);
    let model_lines: Vec<String> = bounded.lines().map(str::to_string).collect();
    let model_text = model_lines
        .iter()
        .enumerate()
        .map(|(index, line)| format!("{}: {line}", index + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let agent_detected = harbor_workspace::rows()
        .into_iter()
        .find(|row| row.workspace.id.to_string() == id)
        .and_then(|row| row.agent)
        .is_some();
    Ok(G2ScreenContext {
        live_text: live_lines.join("\n"),
        model_text,
        model_lines,
        agent_detected,
    })
}

fn g2_live_json(text: &str) -> String {
    serde_json::json!({"view": "live", "text": text}).to_string()
}

fn g2_summary_json(view: &G2SummaryView) -> String {
    serde_json::json!({
        "view": "summary",
        "summary": view.summary,
        "question": view.question,
        "options": view.options,
    })
    .to_string()
}

fn g2_view_json(id: &str, context: G2ScreenContext) -> String {
    let live = || g2_live_json(&context.live_text);
    if context.model_text.is_empty() || !context.agent_detected {
        return live();
    }
    let fingerprint = sha256_hex(context.model_text.as_bytes());
    let now = Instant::now();
    {
        let mut states = G2_VIEW_STATES.lock();
        let state = states.entry(id.to_string()).or_insert_with(|| G2ViewState {
            fingerprint: fingerprint.clone(),
            changed_at: now,
            analysis: None,
        });
        if state.fingerprint != fingerprint {
            state.fingerprint = fingerprint.clone();
            state.changed_at = now;
            state.analysis = None;
            return live();
        }
        if now.duration_since(state.changed_at) < G2_STABLE_FOR {
            return live();
        }
        match &state.analysis {
            Some(G2Analysis::NotWaiting) => return live(),
            Some(G2Analysis::Summary(view)) => return g2_summary_json(view),
            Some(G2Analysis::Failed { retry_at }) if now < *retry_at => return live(),
            _ => {}
        }
    }

    let analysis = match infer_g2_view(&context.model_text) {
        Ok(model) => match g2_summary_from_model(model, &context.model_lines) {
            Some(view) => G2Analysis::Summary(view),
            None => G2Analysis::NotWaiting,
        },
        Err(err) => {
            log::warn!("G2 view model unavailable: {err:#}");
            G2Analysis::Failed {
                retry_at: Instant::now() + G2_MODEL_RETRY_AFTER,
            }
        }
    };
    let response = match &analysis {
        G2Analysis::Summary(view) => g2_summary_json(view),
        _ => live(),
    };
    let mut states = G2_VIEW_STATES.lock();
    if let Some(state) = states.get_mut(id) {
        if state.fingerprint == fingerprint {
            state.analysis = Some(analysis);
        }
    }
    response
}

fn parse_g2_model_content(content: &str) -> anyhow::Result<ModelG2View> {
    let trimmed = content.trim();
    if let Ok(value) = serde_json::from_str::<ModelG2View>(trimmed) {
        return Ok(value);
    }
    let start = trimmed.find('{').context("parsing G2 view JSON")?;
    let end = trimmed.rfind('}').context("parsing G2 view JSON")?;
    if end <= start {
        anyhow::bail!("parsing G2 view JSON");
    }
    serde_json::from_str(&trimmed[start..=end]).context("parsing G2 view JSON")
}

fn infer_g2_view(screen: &str) -> anyhow::Result<ModelG2View> {
    let settings = crate::harbor_settings::voice_model_settings();
    if settings.api_key.is_empty() {
        anyhow::bail!("OpenRouter API key is not configured");
    }
    let url = openrouter_chat_url(&settings.base_url)?;
    let uri =
        Uri::try_from(url.as_str()).map_err(|err| anyhow!("invalid OpenRouter URL: {err}"))?;
    let system = "You inspect the current Terminal Harbor screen for an AI coding agent. \
Return waiting_for_user=true only when the latest visible state explicitly asks the user for a \
new instruction, confirmation, permission, answer, or a choice. A quiet progress screen, spinner, \
ongoing reasoning, completed command without an input prompt, or ordinary shell prompt is not \
waiting. When waiting, identify the latest user prompt in the numbered transcript and summarize in \
concise Japanese everything performed after that prompt. Preserve filenames, commands, test results, \
errors, and numbers. The summary must fit about two small glasses screens. Put no question or choices \
inside summary. Return question_lines and option_lines as 1-based source line numbers so the server can \
copy those lines verbatim. Use only valid line numbers. Reply with JSON only: \
{\"waiting_for_user\":boolean,\"summary\":\"...\",\"question_lines\":[1],\"option_lines\":[2,3]}.";
    let request_body = serde_json::to_vec(&serde_json::json!({
        "model": settings.model,
        "stream": false,
        "temperature": 0,
        "max_tokens": 2_000,
        "response_format": {"type": "json_object"},
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": screen}
        ]
    }))?;
    let auth = format!("Bearer {}", settings.api_key);
    let content_len = request_body.len().to_string();
    let mut response_body = Vec::new();
    let response = Request::new(&uri)
        .method(Method::POST)
        .timeout(Duration::from_millis(settings.timeout_ms))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("Content-Length", &content_len)
        .header("Authorization", auth.as_str())
        .header("User-Agent", "Terminal Harbor")
        .header("HTTP-Referer", "https://github.com/wezterm/wezterm")
        .header("X-Title", "Terminal Harbor")
        .body(&request_body)
        .send(&mut response_body)
        .map_err(|err| anyhow!("OpenRouter request failed: {err}"))?;
    if u16::from(response.status_code()) != 200 {
        anyhow::bail!(
            "OpenRouter returned HTTP {}",
            u16::from(response.status_code())
        );
    }
    let response: ChatCompletionResponse =
        serde_json::from_slice(&response_body).context("parsing OpenRouter response")?;
    let content = response
        .choices
        .first()
        .and_then(|choice| choice.message.content.as_deref())
        .ok_or_else(|| anyhow!("OpenRouter response missing content"))?;
    parse_g2_model_content(content)
}

fn selected_g2_lines(indices: &[usize], lines: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    indices
        .iter()
        .filter_map(|index| index.checked_sub(1).and_then(|index| lines.get(index)))
        .filter(|line| seen.insert((*line).clone()))
        .cloned()
        .collect()
}

/// Cuts `summary` to at most `G2_SUMMARY_MAX_CHARS` characters if needed.
///
/// A silent mid-sentence cut reads as a bug (the previous behavior: a plain
/// `.chars().take(1_200)` with no indication anything was omitted). When a
/// cut is unavoidable, prefer the last sentence boundary within the trailing
/// `lookback` characters of the cut point, and always append a visible
/// marker so the reader knows the text was shortened.
fn truncate_g2_summary(summary: &str) -> String {
    let chars: Vec<char> = summary.chars().collect();
    if chars.len() <= G2_SUMMARY_MAX_CHARS {
        return summary.to_string();
    }
    const LOOKBACK: usize = 200;
    let hard_cut = &chars[..G2_SUMMARY_MAX_CHARS];
    let lookback_start = hard_cut.len().saturating_sub(LOOKBACK);
    let boundary = hard_cut[lookback_start..]
        .iter()
        .rposition(|ch| matches!(ch, '。' | '\n' | '!' | '?' | '！' | '？'))
        .map(|rel| lookback_start + rel + 1);
    let cut_len = boundary.unwrap_or(hard_cut.len());
    let mut result: String = hard_cut[..cut_len].iter().collect();
    result.push_str(G2_SUMMARY_TRUNCATION_MARK);
    result
}

fn g2_summary_from_model(model: ModelG2View, lines: &[String]) -> Option<G2SummaryView> {
    if !model.waiting_for_user {
        return None;
    }
    let summary = truncate_g2_summary(model.summary.trim());
    let question = selected_g2_lines(&model.question_lines, lines).join("\n");
    let options = selected_g2_lines(&model.option_lines, lines);
    if summary.is_empty() && question.is_empty() && options.is_empty() {
        return None;
    }
    Some(G2SummaryView {
        summary,
        question,
        options,
    })
}

/// Render the last `nlines` lines of the workspace's active pane as plain
/// text plus palette-resolved color runs so the mobile app can mirror the
/// terminal screen.
fn screen_pane(id: &str) -> anyhow::Result<std::sync::Arc<dyn mux::pane::Pane>> {
    let workspace = find_workspace(id)?;
    workspace_active_pane(&workspace)
}

fn screen_text(
    pane: &std::sync::Arc<dyn mux::pane::Pane>,
    nlines: usize,
) -> anyhow::Result<String> {
    harbor_workspace::poll_session_host(pane);
    let mirror = pane_mirror(pane, nlines)?;

    let mut json = serde_json::json!({
        "text": mirror.text,
        "lines": nlines,
        "truncated": mirror.truncated,
        "alt_screen": pane.is_alt_screen_active(),
        "foreground": mirror.foreground,
        "background": mirror.background,
        "runs": mirror.runs.iter().map(color_run_json).collect::<Vec<_>>(),
    });
    if let Some(cursor) = mirror.cursor {
        json["cursor"] = serde_json::json!(cursor);
    }
    Ok(json.to_string())
}

/// Toggle the pairing QR panel in the sidebar and mint a fresh one-time token.
/// Start (or continue) offering mobile pairing and return the current offer.
/// A still-valid offer is reused unless `fresh` asks for a new token, so
/// reopening the QR code does not invalidate one the user is about to scan.
pub fn begin_mobile_pairing(fresh: bool) -> Option<PairingView> {
    ensure_running();
    {
        let mut inner = INNER.lock();
        let first = !inner.pairing_active;
        inner.pairing_active = true;
        if fresh || first {
            refresh_pair_offer_locked(&mut inner);
        }
    }
    pairing_view()
}

/// Flip the no-code Tailscale pairing policy for desktop peers. The bridge
/// itself stays untouched; the endpoint reads the setting per request.
pub fn toggle_tailnet_pairing() -> bool {
    let enabled = match crate::harbor_settings::toggle_allow_tailnet_pairing() {
        Ok(enabled) => enabled,
        Err(err) => {
            log::error!("saving Tailscale auto-pair setting: {err:#}");
            crate::harbor_settings::allow_tailnet_pairing()
        }
    };
    // A peer can only reach us once the bridge listens; enabling the policy is
    // the moment the user expects that to matter.
    if enabled {
        ensure_running();
    }
    enabled
}

pub fn tailnet_pairing_enabled() -> bool {
    crate::harbor_settings::allow_tailnet_pairing()
}

fn refresh_pair_offer_locked(inner: &mut BridgeInner) {
    if inner.host.is_empty() {
        inner.host = guess_lan_ip();
    }
    inner.pair_offer = Some(PairOffer {
        token: random_token(),
        expires_at: Instant::now() + PAIR_TOKEN_TTL,
    });
}

pub fn pairing_view() -> Option<PairingView> {
    let mut inner = INNER.lock();
    if !inner.pairing_active {
        return None;
    }
    if inner.host.is_empty() {
        inner.host = guess_lan_ip();
    }
    let offer = match &inner.pair_offer {
        Some(o) if Instant::now() <= o.expires_at => o.clone(),
        _ => {
            refresh_pair_offer_locked(&mut inner);
            inner.pair_offer.clone().unwrap()
        }
    };
    let remaining = offer
        .expires_at
        .saturating_duration_since(Instant::now())
        .as_secs();
    let uri = build_pair_uri(&inner.host, inner.port, &offer.token, &inner.server_id);

    // (Re)render the scannable PNG when the offer changes.
    let needs_png = match &inner.qr_png {
        Some((token, _)) => token != &offer.token,
        None => true,
    };
    if needs_png {
        match write_pair_qr_png(&uri) {
            Ok(path) => inner.qr_png = Some((offer.token.clone(), path)),
            Err(err) => log::error!("rendering pair QR: {err:#}"),
        }
    }

    Some(PairingView {
        uri,
        expires_in_sec: remaining,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_home_bypasses_the_selected_workspace() {
        assert_eq!(
            workspace_root(Some("~"), || panic!("unexpected selection lookup")).unwrap(),
            dirs_next::home_dir().unwrap()
        );
        for root in [None, Some(" ")] {
            assert_eq!(
                workspace_root(root, || Some("/selected".into())).unwrap(),
                PathBuf::from("/selected")
            );
        }
        assert!(create_workspace(Some("~/child".into())).is_err());
    }

    #[test]
    fn hmac_canonical_request_binds_method_target_and_body() {
        let canonical = canonical_request(
            "post",
            "/v1/workspaces/one/instruction",
            "1700000000",
            "abcdefghijklmnop",
            br#"{"text":"continue"}"#,
        );
        assert_eq!(
            canonical,
            format!(
                "TH-HMAC-V1\nPOST\n/v1/workspaces/one/instruction\n1700000000\nabcdefghijklmnop\n{}",
                sha256_hex(br#"{"text":"continue"}"#)
            )
        );
        assert_ne!(
            hmac_value(b"secret", canonical.as_bytes()),
            hmac_value(b"secret", canonical.replace("POST", "GET").as_bytes())
        );
    }

    #[test]
    fn device_key_derivation_is_stable_and_context_bound() {
        let nonce = [7u8; 32];
        let first = derive_device_key("pair-token", "server-one", "client-one", &nonce);
        let again = derive_device_key("pair-token", "server-one", "client-one", &nonce);
        let other_server = derive_device_key("pair-token", "server-two", "client-one", &nonce);
        assert_eq!(first.len(), 32);
        assert_eq!(first, again);
        assert_ne!(first, other_server);
        let hex = first
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(
            hex,
            "313c4fbd5eb8f46a4a6a25427b18281b3ad8b351aaad1e650f561b37aaa6fdff"
        );
    }

    #[test]
    fn session_names_are_non_empty() {
        assert!(!device_name().is_empty());
        assert!(!host_name().is_empty());
    }

    fn full_access_record(client_id: &str, tailscale: bool, full_access: bool) -> DeviceRecord {
        DeviceRecord {
            client_id: client_id.into(),
            auth_version: 2,
            tailscale_id: tailscale.then(|| "node".into()),
            full_access,
            ..Default::default()
        }
    }

    #[test]
    fn full_access_needs_a_grant_and_a_tailscale_pairing() {
        let devices = [
            full_access_record("granted", true, true),
            full_access_record("not-granted", true, false),
            full_access_record("phone", false, true),
            full_access_record("", true, true),
        ];
        let allowed = |id| granted_full_access(devices.iter(), id);
        assert!(allowed("granted"));
        assert!(!allowed("not-granted"));
        assert!(!allowed("phone"));
        assert!(!allowed(""));
        assert!(!allowed("unknown"));
    }

    #[test]
    fn full_access_is_refused_when_another_device_claims_the_same_id() {
        let devices = [
            full_access_record("same", true, true),
            full_access_record("same", false, false),
        ];
        assert!(!granted_full_access(devices.iter(), "same"));
    }

    #[test]
    fn device_records_without_full_access_load_as_not_granted() {
        let record: DeviceRecord = serde_json::from_str(
            r#"{"client_id":"a","token":"t","name":"Mac","created_at":1,"auth_version":2,"tailscale_id":"n"}"#,
        )
        .unwrap();
        assert!(!record.full_access);
        assert!(!serde_json::to_string(&record)
            .unwrap()
            .contains("full_access"));
    }

    #[test]
    fn device_use_is_recorded_coarsely_and_optional_on_disk() {
        let mut device: DeviceRecord =
            serde_json::from_str(r#"{"token":"t","name":"Phone","created_at":1}"#).unwrap();
        assert_eq!(device.last_used, None);
        assert!(!serde_json::to_string(&device)
            .unwrap()
            .contains("last_used"));
        assert!(device.mark_used(1000));
        assert!(!device.mark_used(1000 + LAST_USED_GRANULARITY_SECS - 1));
        assert_eq!(device.last_used, Some(1000));
        assert!(device.mark_used(1000 + LAST_USED_GRANULARITY_SECS));
        // A clock that was set back must not freeze the record in the future.
        assert!(device.mark_used(5));
        assert_eq!(device.last_used, Some(5));
    }

    #[test]
    fn removing_devices_takes_only_the_named_records() {
        let mut devices: HashMap<String, DeviceRecord> = ["a", "b", "c"]
            .iter()
            .map(|token| {
                let mut record = full_access_record("same-client", false, false);
                record.token = token.to_string();
                (token.to_string(), record)
            })
            .collect();
        devices.get_mut("b").unwrap().last_used = Some(1);
        let keys = [sha256_hex(b"a"), sha256_hex(b"b")];
        assert_eq!(take_devices(&mut devices, &keys, true).len(), 1);
        assert!(!devices.contains_key("a") && devices.contains_key("b"));
        assert_eq!(take_devices(&mut devices, &keys, false).len(), 1);
        assert_eq!(devices.keys().collect::<Vec<_>>(), ["c"]);
    }

    #[test]
    fn tailscale_ipv4_uses_the_cgnat_range() {
        assert!(is_tailscale_ipv4("100.64.0.1".parse().unwrap()));
        assert!(is_tailscale_ipv4("100.127.255.254".parse().unwrap()));
        assert!(!is_tailscale_ipv4("100.63.255.255".parse().unwrap()));
        assert!(!is_tailscale_ipv4("10.0.0.1".parse().unwrap()));
    }

    #[test]
    fn tailscale_addr_covers_v4_cgnat_and_v6_ula() {
        assert!(is_tailscale_addr(Some("100.64.0.1:7780".parse().unwrap())));
        assert!(is_tailscale_addr(Some(
            "100.127.255.254:7780".parse().unwrap()
        )));
        assert!(is_tailscale_addr(Some(
            "[fd7a:115c:a1e0::1]:7780".parse().unwrap()
        )));
        assert!(!is_tailscale_addr(Some(
            "100.128.0.1:7780".parse().unwrap()
        )));
        assert!(!is_tailscale_addr(Some(
            "192.168.1.20:7780".parse().unwrap()
        )));
        assert!(!is_tailscale_addr(Some("127.0.0.1:7780".parse().unwrap())));
        assert!(!is_tailscale_addr(Some(
            "[2001:db8::1]:7780".parse().unwrap()
        )));
        assert!(!is_tailscale_addr(None));
    }

    fn fixture_status() -> serde_json::Value {
        serde_json::json!({
            "BackendState": "Running",
            "MagicDNSSuffix": "tailnet-abc123.ts.net",
            "Self": {
                "ID": "nSelfExample000",
                "HostName": "laptop-host",
                "DNSName": "laptop.tailnet-abc123.ts.net.",
                "UserID": 1122334455667788u64,
                "TailscaleIPs": ["100.64.0.10", "fd7a:115c:a1e0::1"],
            },
            "Peer": {
                "nodekey:aaaa": {
                    "ID": "nPeerExample000",
                    "HostName": "pc-office",
                    "DNSName": "pc-office.tailnet-abc123.ts.net.",
                    "UserID": 1122334455667788u64,
                    "TailscaleIPs": ["100.64.0.20"],
                },
                "nodekey:bbbb": {
                    "ID": "nGuestExample000",
                    "HostName": "guest-laptop",
                    "DNSName": "guest-laptop.tailnet-abc123.ts.net.",
                    "UserID": 555u64,
                    "TailscaleIPs": ["100.77.77.77"],
                },
            }
        })
    }

    #[test]
    fn tailscale_snapshot_reads_self_and_peers_from_the_status_document() {
        let snapshot = tailscale_snapshot_from_status(&fixture_status());
        assert_eq!(snapshot.self_user_id, "1122334455667788");
        assert_eq!(snapshot.magic_dns_suffix, "tailnet-abc123.ts.net");
        let self_node = snapshot.self_node.expect("self node");
        // The status document reports fully qualified names with a trailing dot.
        assert_eq!(self_node.dns_name, "laptop.tailnet-abc123.ts.net");
        assert_eq!(self_node.id, "nSelfExample000");
        assert_eq!(snapshot.peers.len(), 2);
    }

    #[test]
    fn tailscale_snapshot_is_empty_until_the_backend_runs() {
        let mut status = fixture_status();
        status["BackendState"] = serde_json::Value::String("Stopped".to_string());
        let snapshot = tailscale_snapshot_from_status(&status);
        assert!(snapshot.self_node.is_none());
        assert!(snapshot.peers.is_empty());
        assert!(snapshot.self_user_id.is_empty());
    }

    #[test]
    fn tailnet_access_grants_only_peers_of_the_same_tailnet_user() {
        let snapshot = tailscale_snapshot_from_status(&fixture_status());
        assert!(matches!(
            decide_tailnet_access(&snapshot, "100.64.0.20".parse().unwrap()),
            Some(TailnetAccess::SameUser(_))
        ));
        assert_eq!(
            decide_tailnet_access(&snapshot, "100.64.0.10".parse().unwrap()),
            Some(TailnetAccess::SelfNode)
        );
        assert_eq!(
            decide_tailnet_access(&snapshot, "100.77.77.77".parse().unwrap()),
            Some(TailnetAccess::DifferentUser)
        );
        // An address nobody owns must fall through to the `whois` lookup.
        assert_eq!(
            decide_tailnet_access(&snapshot, "100.99.99.99".parse().unwrap()),
            None
        );
    }

    #[test]
    fn off_tailnet_sources_are_never_authorized() {
        // These return before any Tailscale CLI call.
        assert_eq!(
            authorize_tailnet_source("192.168.1.20".parse().unwrap()),
            TailnetAccess::NotTailnet
        );
        assert_eq!(
            authorize_tailnet_source("127.0.0.1".parse().unwrap()),
            TailnetAccess::NotTailnet
        );
        assert_eq!(
            authorize_tailnet_source("[::1]:7780".parse::<SocketAddr>().unwrap().ip()),
            TailnetAccess::NotTailnet
        );
    }

    #[test]
    fn tailnet_pairing_refuses_a_local_network_requester() {
        // Whether the opt-in is on or off, a LAN or loopback source is refused
        // before any credential is minted and without invoking Tailscale.
        for peer in [
            Some("192.168.1.10:7780".parse().unwrap()),
            Some("127.0.0.1:52000".parse().unwrap()),
            None,
        ] {
            assert_eq!(
                pair_tailnet(&HashMap::new(), b"{}", peer).status,
                403,
                "peer {peer:?} must not pair over the tailnet endpoint"
            );
        }
    }

    fn minted_pair_body() -> serde_json::Value {
        serde_json::json!({
            "auth_version": AUTH_VERSION,
            "client_id": "11111111-1111-1111-1111-111111111111",
            "client_nonce": URL_SAFE_NO_PAD.encode([7u8; 32]),
            "device_name": "Studio PC",
        })
    }

    #[test]
    fn desktop_pairing_request_matches_the_host_contract() {
        let outgoing = crate::harbor_peer::PeerPairingRequest::new().expect("desktop request");
        let headers =
            HashMap::from([("x-harbor-nonce".to_string(), "abcdefghijklmnop".to_string())]);
        let incoming = parse_minted_pair_request(&headers, &outgoing.body).expect("valid request");
        assert_eq!(incoming.client_id, outgoing.client_id);
        assert_eq!(incoming.client_nonce, outgoing.client_nonce);
    }

    #[test]
    fn minted_pair_request_requires_the_full_hmac_shape() {
        let headers =
            HashMap::from([("x-harbor-nonce".to_string(), "abcdefghijklmnop".to_string())]);
        let valid = serde_json::to_vec(&minted_pair_body()).unwrap();
        let request = parse_minted_pair_request(&headers, &valid).expect("valid request");
        assert_eq!(request.client_id, "11111111-1111-1111-1111-111111111111");
        assert_eq!(request.client_nonce, vec![7u8; 32]);
        assert_eq!(request.request_nonce, "abcdefghijklmnop");

        let status_for = |body: serde_json::Value| {
            parse_minted_pair_request(&headers, &serde_json::to_vec(&body).unwrap())
                .expect_err("must reject")
                .status
        };
        let mut wrong_id = minted_pair_body();
        wrong_id["client_id"] = serde_json::Value::String("not-a-uuid".to_string());
        assert_eq!(status_for(wrong_id), 400);

        let mut legacy_auth = minted_pair_body();
        legacy_auth["auth_version"] = serde_json::Value::String("bearer-v1".to_string());
        assert_eq!(status_for(legacy_auth), 400);

        let mut short_nonce = minted_pair_body();
        short_nonce["client_nonce"] = serde_json::Value::String("too-short".to_string());
        assert_eq!(status_for(short_nonce), 400);

        // The response signature is bound to the request nonce header, so a
        // request without it cannot be verified by the pairing client.
        assert_eq!(
            parse_minted_pair_request(&HashMap::new(), &valid)
                .expect_err("must reject")
                .status,
            400
        );
    }

    #[test]
    fn workspace_creation_rejects_relative_directories() {
        let error = create_workspace(Some("relative/project".to_string())).unwrap_err();
        assert!(error.to_string().contains("absolute path"));
    }

    #[test]
    fn destructive_requests_require_literal_confirmation() {
        assert!(confirmed_destructive_request(br#"{"confirm":true}"#));
        assert!(!confirmed_destructive_request(br#"{"confirm":false}"#));
        assert!(!confirmed_destructive_request(br#"{}"#));
        assert!(!confirmed_destructive_request(b"not json"));
    }

    #[test]
    fn pair_qr_png_is_written_and_decodable_shape() {
        let uri = build_pair_uri(
            "192.168.1.20",
            DEFAULT_PORT,
            "deadbeefcafe",
            "11111111-1111-1111-1111-111111111111",
        );
        let path = write_pair_qr_png(&uri).expect("write qr png");
        assert!(uri.contains("sid=11111111-1111-1111-1111-111111111111"));
        assert!(uri.contains("auth=hmac-sha256-v1"));
        assert!(uri.contains("endpoint="));
        let bytes = std::fs::read(&path).expect("read qr png");
        // PNG magic
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let img = image::load_from_memory(&bytes).expect("decode qr png");
        assert!(img.width() >= 360);
        assert_eq!(img.width(), img.height());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mirrored_rows_drop_blank_padding_at_both_ends() {
        let rows: Vec<String> = ["", "", "prompt", "", "output", "", ""]
            .iter()
            .map(|row| row.to_string())
            .collect();
        // Interior blank rows are real terminal content and must survive.
        assert_eq!(join_pane_rows(&rows), "prompt\n\noutput");

        let blank: Vec<String> = vec![String::new(); 4];
        assert_eq!(join_pane_rows(&blank), "");
        assert_eq!(join_pane_rows(&[]), "");
    }

    #[test]
    fn screen_range_includes_scrollback_when_request_is_large_enough() {
        let dims = RenderableDimensions {
            physical_top: 120,
            scrollback_top: -80,
            viewport_rows: 40,
            ..RenderableDimensions::default()
        };

        assert_eq!(screen_row_range(&dims, 500), (-80..160, false));
    }

    #[test]
    fn screen_range_reports_line_limit_truncation() {
        let dims = RenderableDimensions {
            physical_top: 120,
            scrollback_top: -80,
            viewport_rows: 40,
            ..RenderableDimensions::default()
        };

        assert_eq!(screen_row_range(&dims, 60), (100..160, true));
    }

    fn cursor_in(rows: &[&str], y: StableRowIndex) -> Option<MirrorCursor> {
        let rows: Vec<_> = rows
            .iter()
            .map(|text| (text.to_string(), Vec::new()))
            .collect();
        let cursor = StableCursorPosition {
            x: 2,
            y,
            ..Default::default()
        };
        mirror_cursor(&cursor, &(100..100 + rows.len() as StableRowIndex), &rows)
    }

    #[test]
    fn mirrored_cursor_follows_the_rows_that_remain_in_the_text() {
        let row = |cursor: Option<MirrorCursor>| cursor.map(|cursor| cursor.row);
        assert_eq!(row(cursor_in(&["a", "$"], 101)), Some(1));
        assert_eq!(row(cursor_in(&["", "", "a", "$"], 103)), Some(1));
        // Trailing blank rows are trimmed from the text but still hold a cursor.
        assert_eq!(row(cursor_in(&["", "a", "", ""], 103)), Some(2));
        assert_eq!(row(cursor_in(&["", ""], 101)), Some(0));
    }

    #[test]
    fn mirrored_cursor_is_omitted_outside_the_text() {
        assert_eq!(cursor_in(&["", "a"], 100), None);
        assert_eq!(cursor_in(&["a"], 99), None);
        assert_eq!(cursor_in(&["a"], 101), None);
    }

    #[test]
    fn mirrored_cursor_reports_a_hidden_cursor() {
        let cursor = StableCursorPosition {
            visibility: CursorVisibility::Hidden,
            ..Default::default()
        };
        let rows = [("a".to_string(), Vec::new())];
        assert!(!mirror_cursor(&cursor, &(0..1), &rows).unwrap().visible);
    }

    fn default_line(text: &str) -> Line {
        Line::from_text(text, &wezterm_term::CellAttributes::default(), 0, None)
    }

    #[test]
    fn styled_row_omits_default_palette_colors() {
        let palette = ColorPalette::default();
        let (text, runs) = styled_row_from_line(&default_line("hello"), &palette);
        assert_eq!(text, "hello");
        assert_eq!(
            runs,
            vec![ColorRun {
                n: 5,
                fg: None,
                bg: None
            }]
        );
    }

    #[test]
    fn styled_row_merges_adjacent_cells_and_emits_non_default_fg() {
        let palette = ColorPalette::default();
        let expected = srgba_to_hex(palette.resolve_fg(ColorAttribute::PaletteIndex(2)));
        let mut line = default_line("ok later");
        {
            let cells = line.cells_mut();
            cells[0]
                .attrs_mut()
                .set_foreground(wezterm_term::color::AnsiColor::Green);
            cells[1]
                .attrs_mut()
                .set_foreground(wezterm_term::color::AnsiColor::Green);
        }
        let (text, runs) = styled_row_from_line(&line, &palette);
        assert_eq!(text, "ok later");
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].n, 2);
        assert_eq!(runs[0].fg.as_deref(), Some(expected.as_str()));
        assert_eq!(runs[1].n, 6);
        assert_eq!(runs[1].fg, None);
    }

    #[test]
    fn styled_row_bold_ansi_green_uses_the_bright_index() {
        let palette = ColorPalette::default();
        let expected = srgba_to_hex(palette.resolve_fg(ColorAttribute::PaletteIndex(10)));
        let mut attrs = wezterm_term::CellAttributes::default();
        attrs.set_foreground(wezterm_term::color::AnsiColor::Green);
        attrs.set_intensity(Intensity::Bold);
        let line = Line::from_text("ok", &attrs, 0, None);
        let (text, runs) = styled_row_from_line(&line, &palette);
        assert_eq!(text, "ok");
        assert_eq!(runs[0].fg.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn styled_row_reverse_swaps_default_fg_and_bg() {
        let palette = ColorPalette::default();
        let mut attrs = wezterm_term::CellAttributes::default();
        attrs.set_reverse(true);
        let line = Line::from_text("x", &attrs, 0, None);
        let (_, runs) = styled_row_from_line(&line, &palette);
        let expected_fg = srgba_to_hex(palette.background);
        let expected_bg = srgba_to_hex(palette.foreground);
        assert_eq!(runs[0].fg.as_deref(), Some(expected_fg.as_str()));
        assert_eq!(runs[0].bg.as_deref(), Some(expected_bg.as_str()));
    }

    #[test]
    fn styled_row_trims_trailing_spaces_from_text_and_runs() {
        let (text, runs) = styled_row_from_line(&default_line("hi  "), &ColorPalette::default());
        assert_eq!(text, "hi");
        assert_eq!(
            runs,
            vec![ColorRun {
                n: 2,
                fg: None,
                bg: None
            }]
        );
    }

    #[test]
    fn join_styled_rows_drops_blank_ends_and_covers_every_scalar() {
        let def = vec![ColorRun {
            n: 1,
            fg: None,
            bg: None,
        }];
        let rows = vec![
            (String::new(), Vec::new()),
            ("a".into(), def.clone()),
            (String::new(), Vec::new()),
            ("b".into(), def),
            (String::new(), Vec::new()),
        ];
        let (text, runs) = join_styled_rows(&rows);
        assert_eq!(text, "a\n\nb");
        let total: usize = runs.iter().map(|run| run.n).sum();
        assert_eq!(total, text.chars().count());
        assert!(runs.iter().all(|run| run.fg.is_none() && run.bg.is_none()));
        assert_eq!(runs.len(), 1);
    }

    #[test]
    fn terminal_navigation_keys_are_explicitly_limited() {
        assert!(matches!(
            terminal_key_code("left"),
            Some((KeyCode::LeftArrow, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("right"),
            Some((KeyCode::RightArrow, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("up"),
            Some((KeyCode::UpArrow, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("down"),
            Some((KeyCode::DownArrow, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("escape"),
            Some((KeyCode::Char('\u{1b}'), KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("ctrl-c"),
            Some((KeyCode::Char('c'), KeyModifiers::CTRL))
        ));
        assert!(matches!(
            terminal_key_code("space"),
            Some((KeyCode::Char(' '), KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("tab"),
            Some((KeyCode::Tab, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("shift-tab"),
            Some((KeyCode::Tab, KeyModifiers::SHIFT))
        ));
        assert!(matches!(
            terminal_key_code("enter"),
            Some((KeyCode::Enter, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("return"),
            Some((KeyCode::Enter, KeyModifiers::NONE))
        ));
        assert!(matches!(
            terminal_key_code("backspace"),
            Some((KeyCode::Backspace, KeyModifiers::NONE))
        ));
        assert!(terminal_key_code("ctrl-d").is_none());
    }

    #[test]
    fn speech_candidates_extract_recent_technical_terms_and_drop_secrets() {
        let mut scores = HashMap::new();
        collect_conversation_candidates(
            &mut scores,
            "Use HarborApiClient and client_test.dart\n\
             Update /Users/private/project/lib/client.dart\n\
             Run flutter analyze after sk-secret1234567890",
        );
        assert!(scores.contains_key("HarborApiClient"));
        assert!(scores.contains_key("client_test.dart"));
        assert!(scores.contains_key("flutter"));
        assert!(scores.contains_key("client.dart"));
        assert!(!scores.keys().any(|term| term.contains("/Users/")));
        assert!(!scores.keys().any(|term| term.starts_with("sk-")));
        assert!(!scores.contains_key("after"));
        assert!(is_sensitive_speech_candidate(
            "AbCdEfGhIjKlMnOpQrStUvWxYz_1234567890"
        ));
    }

    #[test]
    fn speech_candidates_create_spoken_identifier_forms() {
        assert_eq!(
            spoken_form("HarborApiClient").as_deref(),
            Some("Harbor Api Client")
        );
        assert_eq!(
            spoken_form("client_test.dart").as_deref(),
            Some("client test dart")
        );
        assert_eq!(fixed_spoken_alias("Codex"), Some("コーデックス"));
    }

    fn voice_workspace(
        id: &str,
        name: &str,
        directory: &str,
        agent: Option<&str>,
    ) -> VoiceWorkspace {
        VoiceWorkspace {
            id: Uuid::parse_str(id).unwrap(),
            name: name.to_string(),
            directory: directory.to_string(),
            agent: agent.map(str::to_string),
        }
    }

    #[test]
    fn voice_target_resolves_japanese_agent_aliases() {
        let workspaces = vec![
            voice_workspace(
                "11111111-1111-4111-8111-111111111111",
                "desktop",
                "terminal-harbor",
                Some("Codex"),
            ),
            voice_workspace(
                "22222222-2222-4222-8222-222222222222",
                "mobile",
                "terminal-harbor-mobile",
                Some("Claude"),
            ),
        ];
        assert_eq!(
            resolve_voice_workspace("クロード", &workspaces)
                .unwrap()
                .name,
            "mobile"
        );
        assert_eq!(
            resolve_voice_workspace("コーデックス", &workspaces)
                .unwrap()
                .name,
            "desktop"
        );
        assert_eq!(
            resolve_voice_workspace("terminal harbor に切り替えて", &workspaces)
                .unwrap()
                .directory,
            "terminal-harbor"
        );
    }

    #[test]
    fn voice_target_resolves_directory_basename() {
        let workspaces = vec![
            voice_workspace(
                "11111111-1111-4111-8111-111111111111",
                "one",
                "terminal-harbor",
                None,
            ),
            voice_workspace("22222222-2222-4222-8222-222222222222", "two", "Handy", None),
        ];
        assert_eq!(
            resolve_voice_workspace("handy", &workspaces)
                .unwrap()
                .directory,
            "Handy"
        );
        assert_eq!(
            resolve_voice_workspace("terminal-harbor に移動", &workspaces)
                .unwrap()
                .directory,
            "terminal-harbor"
        );
    }

    #[test]
    fn direct_switch_candidate_accepts_a_name_with_a_short_switch_phrase() {
        let workspaces = vec![
            voice_workspace(
                "11111111-1111-4111-8111-111111111111",
                "one",
                "terminal-harbor",
                None,
            ),
            voice_workspace("22222222-2222-4222-8222-222222222222", "two", "Handy", None),
        ];
        for spoken in ["handy", "terminal-harbor", "terminal-harbor に移動"] {
            assert_eq!(
                direct_switch_candidate(spoken, &workspaces)
                    .unwrap_or_else(|err| panic!("{spoken:?} rejected: {err}"))
                    .directory,
                if spoken == "handy" {
                    "Handy"
                } else {
                    "terminal-harbor"
                },
            );
        }
    }

    #[test]
    fn direct_switch_candidate_rejects_an_instruction_that_merely_names_a_workspace() {
        let workspaces = vec![
            voice_workspace(
                "11111111-1111-4111-8111-111111111111",
                "one",
                "voice-harness-even-g2",
                None,
            ),
            voice_workspace(
                "22222222-2222-4222-8222-222222222222",
                "two",
                "terminal-harbor",
                None,
            ),
        ];
        // The exact text the phone sent when this switched workspaces by mistake.
        assert_eq!(
            direct_switch_candidate(
                "はい。両リポジトリ（voice-harness-even-g2 と terminal-harbor）を整理してコミットし、プッシュまでお願いします。",
                &workspaces,
            ),
            Err("not-a-switch"),
        );
    }

    #[test]
    fn voice_target_also_matches_a_name_merely_mentioned_in_an_instruction() {
        // The raw-transcript match cannot tell "switch to X" from an instruction that
        // happens to name X, so handle_voice_intent must not let it override the
        // classifier's explicit `unsupported`.
        let workspaces = vec![
            voice_workspace(
                "11111111-1111-4111-8111-111111111111",
                "one",
                "terminal-harbor",
                None,
            ),
            voice_workspace("22222222-2222-4222-8222-222222222222", "two", "Handy", None),
        ];
        assert_eq!(
            resolve_voice_workspace(
                "terminal-harbor のテストを整理してコミットし、プッシュまでお願いします",
                &workspaces,
            )
            .unwrap()
            .directory,
            "terminal-harbor"
        );
    }

    #[test]
    fn voice_target_refuses_ambiguous_or_unknown_matches() {
        let workspaces = vec![
            voice_workspace(
                "11111111-1111-4111-8111-111111111111",
                "one",
                "one",
                Some("Claude"),
            ),
            voice_workspace(
                "22222222-2222-4222-8222-222222222222",
                "two",
                "two",
                Some("Claude"),
            ),
        ];
        assert_eq!(
            resolve_voice_workspace("Claude", &workspaces),
            Err("ambiguous")
        );
        assert_eq!(
            resolve_voice_workspace("missing", &workspaces),
            Err("unknown")
        );
    }

    #[test]
    fn voice_model_endpoint_must_remain_openrouter() {
        assert!(openrouter_chat_url("https://openrouter.ai/api/v1").is_ok());
        assert!(openrouter_chat_url("https://openrouter.ai/api/v1/").is_ok());
        assert!(openrouter_chat_url("https://example.com").is_err());
        assert!(openrouter_chat_url("http://127.0.0.1:11434").is_err());
    }

    #[test]
    fn voice_model_unavailable_message_is_sanitized() {
        assert!(
            voice_model_unavailable_message(&anyhow!("OpenRouter API key is not configured"))
                .contains("API キー未設定")
        );
        assert!(
            voice_model_unavailable_message(&anyhow!("OpenRouter returned HTTP 400"))
                .contains("HTTP 400")
        );
        assert!(
            voice_model_unavailable_message(&anyhow!("OpenRouter request failed: timed out"))
                .contains("タイムアウト")
        );
    }

    #[test]
    fn parse_intent_content_accepts_raw_and_wrapped_json() {
        let raw = parse_intent_content(r#"{"intent":"switch_workspace","target":"harness-node"}"#)
            .unwrap();
        assert_eq!(raw.intent, "switch_workspace");
        assert_eq!(raw.target, "harness-node");

        let wrapped = parse_intent_content(
            "Sure.\n```json\n{\"intent\":\"unsupported\",\"target\":\"\"}\n```",
        )
        .unwrap();
        assert_eq!(wrapped.intent, "unsupported");
    }

    #[test]
    fn parse_intent_content_accepts_unsupported_without_target() {
        // Every request that is not a workspace switch comes back this way, so a
        // missing target must read as "unsupported", not as an unavailable model.
        let omitted = parse_intent_content(r#"{"intent":"unsupported"}"#).unwrap();
        assert_eq!(omitted.intent, "unsupported");
        assert_eq!(omitted.target, "");

        let padded = parse_intent_content(r#" {"intent":"unsupported"} "#).unwrap();
        assert_eq!(padded.intent, "unsupported");
        assert_eq!(padded.target, "");
    }

    #[test]
    fn g2_filter_drops_blank_rule_and_dotted_rows() {
        let text = "\n────────\nworking\n. . .\nerror: failed\n--- result ---\n";
        assert_eq!(
            filter_g2_lines(text),
            vec!["working", "error: failed", "--- result ---"]
        );
    }

    #[test]
    fn g2_context_limit_keeps_utf8_intact() {
        let text = "前半😀後半";
        let tail = tail_utf8_bytes(text, 7);
        assert_eq!(tail, "後半");
        assert!(tail.is_char_boundary(0));
    }

    #[test]
    fn g2_summary_under_limit_is_unchanged() {
        let summary = "テストまで完了。コミットして良いですか？";
        assert_eq!(truncate_g2_summary(summary), summary);
    }

    #[test]
    fn g2_summary_over_limit_cuts_at_sentence_boundary_with_visible_marker() {
        // One short sentence near the cut point, then filler with no more
        // punctuation until well past G2_SUMMARY_MAX_CHARS.
        let head = "最初の結果です。";
        let filler: String = std::iter::repeat('あ')
            .take(G2_SUMMARY_MAX_CHARS + 500)
            .collect();
        let summary = format!("{head}{filler}");
        let truncated = truncate_g2_summary(&summary);

        assert!(
            truncated.starts_with(head),
            "should keep the leading sentence intact"
        );
        assert!(
            truncated.ends_with(G2_SUMMARY_TRUNCATION_MARK),
            "must visibly mark that content was omitted, not cut silently"
        );
        assert!(
            truncated.chars().count() < summary.chars().count(),
            "truncated output must actually be shorter than the input"
        );
    }

    #[test]
    fn g2_summary_without_nearby_boundary_still_marks_truncation() {
        // No sentence-ending punctuation anywhere, so no boundary exists
        // within the lookback window; must still hard-cut safely and mark it.
        let summary: String = std::iter::repeat('あ')
            .take(G2_SUMMARY_MAX_CHARS + 500)
            .collect();
        let truncated = truncate_g2_summary(&summary);
        assert!(truncated.ends_with(G2_SUMMARY_TRUNCATION_MARK));
        assert!(truncated.chars().count() < summary.chars().count());
    }

    #[test]
    fn g2_summary_from_model_applies_truncation() {
        let filler: String = std::iter::repeat('あ')
            .take(G2_SUMMARY_MAX_CHARS + 500)
            .collect();
        let view = g2_summary_from_model(
            ModelG2View {
                waiting_for_user: true,
                summary: filler,
                question_lines: vec![],
                option_lines: vec![],
            },
            &[],
        )
        .unwrap();
        assert!(view.summary.ends_with(G2_SUMMARY_TRUNCATION_MARK));
        assert!(
            view.summary.chars().count()
                <= G2_SUMMARY_MAX_CHARS + G2_SUMMARY_TRUNCATION_MARK.chars().count()
        );
    }

    #[test]
    fn g2_model_uses_original_question_and_option_lines() {
        let lines = vec![
            "Tests passed".to_string(),
            "続行しますか？".to_string(),
            "1. コミット".to_string(),
            "2. 修正を続ける".to_string(),
        ];
        let view = g2_summary_from_model(
            ModelG2View {
                waiting_for_user: true,
                summary: "テストまで完了。".to_string(),
                question_lines: vec![2, 99],
                option_lines: vec![3, 4, 3],
            },
            &lines,
        )
        .unwrap();
        assert_eq!(view.question, "続行しますか？");
        assert_eq!(view.options, vec!["1. コミット", "2. 修正を続ける"]);
    }

    #[test]
    fn g2_non_waiting_model_result_has_no_summary() {
        assert!(g2_summary_from_model(
            ModelG2View {
                waiting_for_user: false,
                summary: "ignored".to_string(),
                question_lines: vec![],
                option_lines: vec![],
            },
            &[],
        )
        .is_none());
    }

    #[test]
    fn local_pairing_accepts_only_loopback_peers() {
        assert!(is_loopback_addr(Some("127.0.0.1:12345".parse().unwrap())));
        assert!(is_loopback_addr(Some("[::1]:12345".parse().unwrap())));
        assert!(!is_loopback_addr(Some(
            "192.168.1.10:7780".parse().unwrap()
        )));
        assert!(!is_loopback_addr(None));
    }
}

/// Open the pairing QR image with the OS default image viewer.
pub fn open_pair_qr() {
    // Ensure the PNG exists for the current offer.
    let _ = pairing_view();
    let path = { INNER.lock().qr_png.as_ref().map(|(_, p)| p.clone()) };
    let Some(path) = path else {
        return;
    };
    let spawned = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(&path).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(&path)
            .spawn()
    } else {
        std::process::Command::new("xdg-open").arg(&path).spawn()
    };
    if let Err(err) = spawned {
        log::error!("opening pair QR image: {err:#}");
    }
}
