//! Desktop HMAC client for another Terminal Harbor instance.
//!
//! Reuses the mobile bridge contract. Endpoint order matches the Flutter
//! companion: Tailscale HTTPS, Tailscale direct, then LAN after confirmation.

use crate::harbor_mobile::{
    self, canonical_request, derive_device_key, hmac_value, sha256_hex, TailscaleNode,
    TailscaleSnapshot, AUTH_VERSION, DEFAULT_PORT, PAIRING_CLIENT_NONCE_LEN,
};
use crate::harbor_workspace::WorkspaceActivity;
use crate::termwindow::TermWindowNotif;
use anyhow::{anyhow, Context};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use http_req::request::{Method, Request};
use http_req::uri::Uri;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::convert::TryFrom;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, thread};
use uuid::Uuid;
use window::WindowOps;

const PAIR_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_secs(3);
const MAX_CURSOR_COL: usize = 4096;

static POLLER_STARTED: AtomicBool = AtomicBool::new(false);

pub(crate) struct PeerPairingRequest {
    pub(crate) client_id: String,
    pub(crate) client_nonce: [u8; PAIRING_CLIENT_NONCE_LEN],
    pub(crate) body: Vec<u8>,
}

impl PeerPairingRequest {
    pub(crate) fn new() -> anyhow::Result<Self> {
        let client_id = Uuid::new_v4().to_string();
        let mut client_nonce = [0; PAIRING_CLIENT_NONCE_LEN];
        getrandom::fill(&mut client_nonce)
            .map_err(|err| anyhow!("could not generate the pairing nonce: {err}"))?;
        let body = serde_json::to_vec(&serde_json::json!({
            "auth_version": AUTH_VERSION,
            "client_id": client_id,
            "client_nonce": URL_SAFE_NO_PAD.encode(client_nonce),
            "device_name": harbor_mobile::device_name(),
        }))?;
        Ok(Self {
            client_id,
            client_nonce,
            body,
        })
    }
}

lazy_static::lazy_static! {
    static ref INNER: Mutex<Inner> = Mutex::new(Inner::load());
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerEndpoint {
    pub kind: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedPeer {
    server_id: String,
    client_id: String,
    secret: String,
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    host_name: String,
    /// Last Tailscale device name seen for this peer. Hosts that cannot query
    /// their own Tailscale status send endpoints without it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    tailscale_name: String,
    #[serde(default)]
    endpoints: Vec<PeerEndpoint>,
    #[serde(default)]
    last_successful_url: Option<String>,
    #[serde(default)]
    allow_lan_fallback: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PersistedPeers {
    #[serde(default)]
    peers: Vec<PersistedPeer>,
}

#[derive(Clone, Debug)]
pub struct RemoteWorkspace {
    pub id: String,
    pub directory: String,
    pub activity: WorkspaceActivity,
    pub selected: bool,
    /// `None` without a running agent, and for hosts older than bridge 1.6.0.
    pub agent: Option<String>,
    pub summary: Option<String>,
}

/// Zero-based position relative to the first line of `RemoteScreen::text`,
/// with `col` in terminal cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct RemoteCursor {
    pub row: usize,
    pub col: usize,
    pub visible: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteScreen {
    pub text: String,
    /// `None` for hosts older than bridge 1.14.0.
    pub cursor: Option<RemoteCursor>,
}

#[derive(Clone, Debug)]
pub struct PeerView {
    pub server_id: String,
    pub label: String,
    pub error: Option<String>,
    pub needs_lan_confirm: bool,
    pub workspaces: Vec<RemoteWorkspace>,
}

#[derive(Clone, Debug)]
struct LivePeer {
    persisted: PersistedPeer,
    workspaces: Vec<RemoteWorkspace>,
    error: Option<String>,
    needs_lan_confirm: bool,
    last_refresh: Option<Instant>,
}

struct Inner {
    peers: BTreeMap<String, LivePeer>,
    pair_status: Option<String>,
}

impl Inner {
    fn load() -> Self {
        let mut peers = BTreeMap::new();
        if let Ok(bytes) = fs::read(peers_path()) {
            if let Ok(stored) = serde_json::from_slice::<PersistedPeers>(&bytes) {
                for peer in stored.peers {
                    peers.insert(
                        peer.server_id.clone(),
                        LivePeer {
                            persisted: peer,
                            workspaces: Vec::new(),
                            error: None,
                            needs_lan_confirm: false,
                            last_refresh: None,
                        },
                    );
                }
            }
        }
        Self {
            peers,
            pair_status: None,
        }
    }
}

fn peers_path() -> std::path::PathBuf {
    harbor_mobile::state_dir().join("paired-desktops.json")
}

fn save_peers(inner: &Inner) -> anyhow::Result<()> {
    let dir = harbor_mobile::state_dir();
    fs::create_dir_all(&dir)?;
    let stored = PersistedPeers {
        peers: inner
            .peers
            .values()
            .map(|peer| peer.persisted.clone())
            .collect(),
    };
    let temp = dir.join("paired-desktops.json.tmp");
    fs::write(&temp, serde_json::to_vec_pretty(&stored)?)?;
    fs::rename(temp, peers_path())?;
    Ok(())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn endpoint_rank(kind: &str) -> u8 {
    match kind {
        "tailscale_https" => 0,
        "tailscale_direct" => 1,
        "lan" => 2,
        _ => 3,
    }
}

fn is_lan_kind(kind: &str) -> bool {
    kind == "lan" || kind == "legacy"
}

fn sort_endpoints(endpoints: &mut [PeerEndpoint], last_successful: Option<&str>) {
    endpoints.sort_by(|a, b| {
        endpoint_rank(&a.kind)
            .cmp(&endpoint_rank(&b.kind))
            .then_with(|| match last_successful {
                Some(url) if a.url == url => std::cmp::Ordering::Less,
                Some(url) if b.url == url => std::cmp::Ordering::Greater,
                _ => a.url.cmp(&b.url),
            })
    });
}

fn ordered_endpoints(
    endpoints: &[PeerEndpoint],
    last_successful: Option<&str>,
) -> Vec<PeerEndpoint> {
    let mut unique = Vec::new();
    for endpoint in endpoints {
        if unique
            .iter()
            .any(|item: &PeerEndpoint| item.url == endpoint.url)
        {
            continue;
        }
        unique.push(endpoint.clone());
    }
    sort_endpoints(&mut unique, last_successful);
    unique
}

#[derive(Debug, Clone)]
struct PairPayload {
    host: String,
    port: u16,
    tls: bool,
    token: String,
    server_id: String,
    _auth: String,
    endpoints: Vec<PeerEndpoint>,
}

impl PairPayload {
    fn parse(raw: &str) -> anyhow::Result<Self> {
        let trimmed = raw.trim();
        let uri = url::Url::parse(trimmed).context("invalid pair URI")?;
        if uri.scheme() != "harbor" || uri.host_str() != Some("pair") {
            anyhow::bail!("not a Terminal Harbor pair URI");
        }
        let mut version = None;
        let mut host = None;
        let mut port = None;
        let mut tls = false;
        let mut token = None;
        let mut server_id = None;
        let mut auth = None;
        let mut endpoints = Vec::new();
        for (key, value) in uri.query_pairs() {
            match key.as_ref() {
                "v" => version = value.parse::<u32>().ok(),
                "host" => host = Some(value.into_owned()),
                "port" => port = value.parse::<u16>().ok(),
                "tls" => tls = value == "1" || value.eq_ignore_ascii_case("true"),
                "token" => token = Some(value.into_owned()),
                "sid" => server_id = Some(value.into_owned()),
                "auth" => auth = Some(value.into_owned()),
                "endpoint" => {
                    if let Some((kind, url)) = value.split_once(',') {
                        if looks_like_base_url(url) {
                            endpoints.push(PeerEndpoint {
                                kind: kind.to_string(),
                                url: url.trim_end_matches('/').to_string(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        if version != Some(1) {
            anyhow::bail!("unsupported pair URI version");
        }
        let host = host
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow!("pair URI is missing a host"))?;
        let port = port
            .filter(|value| *value > 0)
            .ok_or_else(|| anyhow!("pair URI is missing a port"))?;
        let token = token
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow!("pair URI is missing a token"))?;
        let server_id = server_id
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow!("pair URI is missing a server id"))?;
        let auth = auth.unwrap_or_default();
        if auth != AUTH_VERSION {
            anyhow::bail!("pair URI does not use HMAC authentication");
        }
        Ok(Self {
            host,
            port,
            tls,
            token,
            server_id,
            _auth: auth,
            endpoints,
        })
    }

    fn legacy_url(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}:{}", self.host, self.port)
    }

    fn pairing_endpoints(&self) -> Vec<PeerEndpoint> {
        let mut endpoints = self.endpoints.clone();
        let legacy = self.legacy_url();
        if !endpoints.iter().any(|endpoint| endpoint.url == legacy) {
            endpoints.push(PeerEndpoint {
                kind: "legacy".to_string(),
                url: legacy,
            });
        }
        ordered_endpoints(&endpoints, None)
    }
}

fn looks_like_base_url(raw: &str) -> bool {
    let Ok(uri) = url::Url::parse(raw) else {
        return false;
    };
    (uri.scheme() == "http" || uri.scheme() == "https")
        && uri.host_str().map(|host| !host.is_empty()).unwrap_or(false)
        && uri.username().is_empty()
        && uri.password().is_none()
        && (uri.path().is_empty() || uri.path() == "/")
        && uri.query().is_none()
        && uri.fragment().is_none()
}

struct SignedResponse {
    status: u16,
    body: Vec<u8>,
    /// Nonce this client generated for the request; the host binds its response
    /// signature to it.
    nonce: String,
    response_signature: Option<String>,
}

fn header_value(headers: &http_req::response::Headers, name: &str) -> Option<String> {
    headers.get(name).cloned()
}

fn method_name(method: Method) -> &'static str {
    match method {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::DELETE => "DELETE",
        _ => "GET",
    }
}

/// Send one request to another Harbor. Without a `signing_key` the request is
/// sent unsigned, which only the pairing endpoints accept because they are the
/// endpoints that establish a secret in the first place.
fn send_request(
    method: Method,
    base_url: &str,
    path: &str,
    body: &[u8],
    signing_key: Option<&[u8]>,
    client_id: Option<&str>,
    timeout: Duration,
) -> anyhow::Result<SignedResponse> {
    let timestamp = now_unix().to_string();
    let nonce = URL_SAFE_NO_PAD.encode(Uuid::new_v4().as_bytes());
    let url = format!("{}{path}", base_url.trim_end_matches('/'));
    let uri = Uri::try_from(url.as_str()).map_err(|err| anyhow!("invalid URL: {err}"))?;
    let mut request = Request::new(&uri);
    request
        .method(method)
        .timeout(timeout)
        .header("Accept", "application/json")
        .header("X-Harbor-Timestamp", &timestamp)
        .header("X-Harbor-Nonce", &nonce);
    if let Some(signing_key) = signing_key {
        let canonical = canonical_request(method_name(method), path, &timestamp, &nonce, body);
        request.header(
            "X-Harbor-Signature",
            &hmac_value(signing_key, canonical.as_bytes()),
        );
    }
    if let Some(client_id) = client_id {
        request.header("X-Harbor-Client-Id", client_id);
    }
    if !body.is_empty() {
        // http_req does not add the length. Without it the host treats the
        // bytes of its first read as the whole body.
        request
            .header("Content-Type", "application/json")
            .header("Content-Length", &body.len())
            .body(body);
    }
    let mut writer = Vec::new();
    let response = request
        .send(&mut writer)
        .map_err(|err| anyhow!("request failed: {err}"))?;
    Ok(SignedResponse {
        status: u16::from(response.status_code()),
        body: writer,
        nonce,
        response_signature: header_value(response.headers(), "x-harbor-response-signature"),
    })
}

/// Check that the host knows the device secret, which is what proves the pair
/// response and later payloads came from the machine we paired with.
fn verify_response(response: &SignedResponse, key: &[u8]) -> anyhow::Result<()> {
    let signature = response
        .response_signature
        .as_deref()
        .ok_or_else(|| anyhow!("Harbor did not return an authenticated response"))?;
    let response_canonical = format!(
        "TH-HMAC-V1-RESPONSE\n{}\n{}\n{}",
        response.nonce,
        response.status,
        sha256_hex(&response.body)
    );
    let expected = hmac_value(key, response_canonical.as_bytes());
    if expected != signature {
        anyhow::bail!("Harbor response signature is invalid");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn signed_request(
    method: Method,
    base_url: &str,
    path: &str,
    body: &[u8],
    signing_key: &[u8],
    response_key: Option<&[u8]>,
    client_id: Option<&str>,
    timeout: Duration,
) -> anyhow::Result<SignedResponse> {
    let response = send_request(
        method,
        base_url,
        path,
        body,
        Some(signing_key),
        client_id,
        timeout,
    )?;
    verify_response(&response, response_key.unwrap_or(signing_key))?;
    Ok(response)
}

fn parse_json_map(body: &[u8]) -> anyhow::Result<serde_json::Value> {
    serde_json::from_slice(body).context("invalid JSON from Harbor")
}

fn require_ok(response: &SignedResponse, what: &str) -> anyhow::Result<()> {
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        anyhow::bail!("{what} failed")
    }
}

fn parse_endpoints(value: &serde_json::Value) -> Vec<PeerEndpoint> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let kind = item.get("kind")?.as_str()?;
            let url = item.get("url")?.as_str()?;
            if looks_like_base_url(url) {
                Some(PeerEndpoint {
                    kind: kind.to_string(),
                    url: url.trim_end_matches('/').to_string(),
                })
            } else {
                None
            }
        })
        .collect()
}

fn parse_workspaces(value: &serde_json::Value) -> Vec<RemoteWorkspace> {
    value
        .get("workspaces")
        .and_then(|item| item.as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let directory = item
                .get("directory")
                .and_then(|value| value.as_str())
                .filter(|value| !value.is_empty())
                .or_else(|| item.get("name").and_then(|value| value.as_str()))
                .unwrap_or("workspace")
                .to_string();
            let text = |key: &str| {
                item.get(key)
                    .and_then(|value| value.as_str())
                    .map(str::to_string)
            };
            Some(RemoteWorkspace {
                id,
                directory,
                activity: WorkspaceActivity::from_wire(
                    item.get("activity")
                        .and_then(|value| value.as_str())
                        .unwrap_or(""),
                ),
                selected: item
                    .get("selected")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false),
                agent: text("agent"),
                summary: text("summary"),
            })
        })
        .collect()
}

/// What the Pairing menu shows per peer. The poller notifies on every
/// refresh, so the menubar is rebuilt only when this changes.
type MenuEntry = (String, String, bool);

fn menu_signature() -> Vec<MenuEntry> {
    let mut signature: Vec<_> = snapshot()
        .into_iter()
        .map(|peer| (peer.server_id, peer.label, peer.needs_lan_confirm))
        .collect();
    signature.extend(
        harbor_mobile::incoming_desktops()
            .into_iter()
            .map(|peer| (peer.client_id, peer.name, peer.full_access)),
    );
    signature.sort();
    signature
}

static MENU_SIGNATURE: Mutex<Vec<MenuEntry>> = Mutex::new(Vec::new());

pub(crate) fn notify_sidebar() {
    promise::spawn::spawn_into_main_thread(async {
        let signature = menu_signature();
        let changed = {
            let mut last = MENU_SIGNATURE.lock();
            if *last != signature {
                *last = signature;
                true
            } else {
                false
            }
        };
        if changed {
            crate::commands::CommandDef::recreate_menubar(&config::configuration());
        }
        if let Some(fe) = crate::frontend::try_front_end() {
            for gui in fe.gui_windows() {
                gui.window.notify(TermWindowNotif::Apply(Box::new(|tw| {
                    tw.invalidate_harbor_sidebar();
                    if let Some(window) = tw.window.as_ref() {
                        window.invalidate();
                    }
                })));
            }
        }
    })
    .detach();
}

fn with_peer_mut<T>(server_id: &str, func: impl FnOnce(&mut LivePeer) -> T) -> Option<T> {
    let mut inner = INNER.lock();
    inner.peers.get_mut(server_id).map(func)
}

fn persist() {
    let inner = INNER.lock();
    if let Err(err) = save_peers(&inner) {
        log::error!("saving paired desktops: {err:#}");
    }
}

pub fn ensure_running() {
    if POLLER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    thread::Builder::new()
        .name("harbor-peer-poll".into())
        .spawn(|| loop {
            refresh_all();
            refresh_local_label();
            thread::sleep(POLL_INTERVAL);
        })
        .expect("spawn harbor peer poller");
}

pub fn snapshot() -> Vec<PeerView> {
    let inner = INNER.lock();
    inner
        .peers
        .values()
        .map(|peer| PeerView {
            server_id: peer.persisted.server_id.clone(),
            label: peer_label_from(&peer.persisted),
            error: peer.error.clone(),
            needs_lan_confirm: peer.needs_lan_confirm,
            workspaces: peer.workspaces.clone(),
        })
        .collect()
}

pub fn pair_status() -> Option<String> {
    INNER.lock().pair_status.clone()
}

fn tailscale_label(endpoint: &PeerEndpoint) -> Option<String> {
    if !matches!(
        endpoint.kind.as_str(),
        "tailscale_direct" | "tailscale_https"
    ) {
        return None;
    }
    let url = url::Url::parse(&endpoint.url).ok()?;
    magicdns_label(url.domain()?)
}

fn magicdns_label(dns_name: &str) -> Option<String> {
    let host = dns_name.trim_end_matches('.').strip_suffix(".ts.net")?;
    let (name, tailnet) = host.split_once('.')?;
    if name.is_empty() || tailnet.is_empty() || tailnet.contains('.') {
        return None;
    }
    Some(name.to_string())
}

/// The name this computer's own Tailscale gives to a peer's address.
fn tailscale_name_by_address(
    endpoints: &[PeerEndpoint],
    snapshot: &TailscaleSnapshot,
) -> Option<String> {
    endpoints
        .iter()
        .filter(|endpoint| endpoint.kind == "tailscale_direct")
        .filter_map(|endpoint| {
            let url = url::Url::parse(&endpoint.url).ok()?;
            let ip = match url.host()? {
                url::Host::Ipv4(ip) => ip.to_string(),
                url::Host::Ipv6(ip) => ip.to_string(),
                url::Host::Domain(_) => return None,
            };
            let node = snapshot.peers.iter().find(|node| node.ips.contains(&ip))?;
            magicdns_label(&node.dns_name)
        })
        .next()
}

/// `tailscale status` starts a process, so peers polled every few seconds
/// share one result.
fn recent_tailscale_snapshot() -> Option<TailscaleSnapshot> {
    const TTL: Duration = Duration::from_secs(60);
    static CACHE: Mutex<Option<(Instant, Option<TailscaleSnapshot>)>> = Mutex::new(None);
    let mut cache = CACHE.lock();
    if let Some((read_at, snapshot)) = cache.as_ref() {
        if read_at.elapsed() < TTL {
            return snapshot.clone();
        }
    }
    let snapshot = harbor_mobile::tailscale_snapshot();
    *cache = Some((Instant::now(), snapshot.clone()));
    snapshot
}

static LOCAL_LABEL: Mutex<String> = Mutex::new(String::new());

/// This computer's name for the sidebar, in the same form as a peer's label.
/// Empty until the poller has resolved it: that starts processes, which must
/// not happen while the sidebar is being laid out.
pub fn local_label() -> String {
    LOCAL_LABEL.lock().clone()
}

fn local_label_from(snapshot: Option<&TailscaleSnapshot>) -> Option<String> {
    magicdns_label(&snapshot?.self_node.as_ref()?.dns_name)
}

fn refresh_local_label() {
    // The name is only shown next to other devices.
    if INNER.lock().peers.is_empty() {
        return;
    }
    let label = match local_label_from(recent_tailscale_snapshot().as_ref()) {
        Some(label) => label,
        // Keep the known name while Tailscale is off, as peers do.
        None if !LOCAL_LABEL.lock().is_empty() => return,
        None => harbor_mobile::device_name(),
    };
    let changed = {
        let mut current = LOCAL_LABEL.lock();
        let changed = *current != label;
        *current = label;
        changed
    };
    if changed {
        notify_sidebar();
    }
}

/// Keep the known name when neither side can report one right now.
fn remember_tailscale_name(
    peer: &mut PersistedPeer,
    snapshot: impl FnOnce() -> Option<TailscaleSnapshot>,
) {
    let name = peer
        .endpoints
        .iter()
        .find_map(tailscale_label)
        .or_else(|| tailscale_name_by_address(&peer.endpoints, &snapshot()?));
    if let Some(name) = name {
        peer.tailscale_name = name;
    }
}

fn peer_label_from(peer: &PersistedPeer) -> String {
    // Signed session endpoints carry the MagicDNS name even when we use an IP.
    if let Some(label) = peer.endpoints.iter().find_map(tailscale_label) {
        return label;
    }
    if !peer.tailscale_name.is_empty() {
        return peer.tailscale_name.clone();
    }
    let name = peer.device_name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    let host = peer.host_name.trim();
    if !host.is_empty() {
        return host.to_string();
    }
    "Paired Harbor".to_string()
}

pub fn peer_label(server_id: &str) -> String {
    INNER
        .lock()
        .peers
        .get(server_id)
        .map(|peer| peer_label_from(&peer.persisted))
        .unwrap_or_else(|| "Paired Harbor".to_string())
}

pub fn pair_from_uri(raw: &str) -> anyhow::Result<()> {
    INNER.lock().pair_status = Some("Pairing another Harbor…".to_string());
    notify_sidebar();
    let result = pair_from_uri_inner(raw);
    INNER.lock().pair_status = match &result {
        Ok(()) => None,
        Err(_) => Some("Could not pair with the other Harbor".to_string()),
    };
    notify_sidebar();
    result
}

fn pair_from_uri_inner(raw: &str) -> anyhow::Result<()> {
    let payload = PairPayload::parse(raw)?;
    let PeerPairingRequest {
        client_id,
        client_nonce,
        body,
    } = PeerPairingRequest::new()?;
    let key = derive_device_key(
        &payload.token,
        &payload.server_id,
        &client_id,
        &client_nonce,
    );
    let mut last_error = None;
    let mut connected = None;
    for endpoint in payload.pairing_endpoints() {
        match signed_request(
            Method::POST,
            &endpoint.url,
            "/v1/pair",
            &body,
            payload.token.as_bytes(),
            Some(&key),
            None,
            PAIR_TIMEOUT,
        ) {
            Ok(response) => {
                if let Err(err) = require_ok(&response, "Pairing") {
                    last_error = Some(err);
                    continue;
                }
                connected = Some((endpoint, response));
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let (connected_endpoint, response) = connected.ok_or_else(|| {
        last_error.unwrap_or_else(|| {
            anyhow!("Could not reach the other Harbor through Tailscale or the local network")
        })
    })?;
    let json = parse_json_map(&response.body)?;
    let server_id = json
        .get("server_id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| anyhow!("pair response came from a different Harbor"))?;
    if server_id != payload.server_id {
        anyhow::bail!("pair response came from a different Harbor");
    }
    let response_client_id = json
        .get("client_id")
        .and_then(|value| value.as_str())
        .unwrap_or(&client_id)
        .to_string();
    let mut endpoints = parse_endpoints(&json["endpoints"]);
    if endpoints.is_empty() {
        endpoints = payload.endpoints.clone();
    }
    if !endpoints
        .iter()
        .any(|endpoint| endpoint.url == connected_endpoint.url)
    {
        endpoints.push(connected_endpoint.clone());
    }
    let allow_lan_fallback = is_lan_kind(&connected_endpoint.kind);
    let mut persisted = PersistedPeer {
        server_id: server_id.to_string(),
        client_id: response_client_id,
        secret: URL_SAFE_NO_PAD.encode(&key),
        device_name: String::new(),
        host_name: String::new(),
        tailscale_name: String::new(),
        endpoints,
        last_successful_url: Some(connected_endpoint.url.clone()),
        allow_lan_fallback,
    };
    if let Ok(session) = fetch_session(&persisted, &connected_endpoint.url) {
        apply_session(&mut persisted, &session, &connected_endpoint.url);
    }
    {
        let mut inner = INNER.lock();
        inner.peers.insert(
            persisted.server_id.clone(),
            LivePeer {
                persisted: persisted.clone(),
                workspaces: Vec::new(),
                error: None,
                needs_lan_confirm: false,
                last_refresh: None,
            },
        );
        inner.pair_status = None;
        save_peers(&inner)?;
    }
    refresh_peer(&persisted.server_id);
    Ok(())
}

/// Pair with another Harbor from clipboard or selection content: a
/// `harbor://pair` URI keeps the pairing-code path, anything else is read as a
/// Tailscale device id.
pub fn pair_from_text(raw: &str) -> anyhow::Result<()> {
    if is_pair_uri(raw) {
        pair_from_uri(raw)
    } else {
        pair_from_tailscale_id(raw)
    }
}

fn is_pair_uri(raw: &str) -> bool {
    raw.trim().starts_with("harbor://pair")
}

/// Normalize a clipboard Tailscale id: MagicDNS names arrive with a trailing
/// dot, hostnames may carry their search domain, and an id can be pasted with a
/// scheme or port still attached.
fn normalize_tailscale_id(raw: &str) -> String {
    let mut text = raw.trim().to_ascii_lowercase();
    for scheme in ["http://", "https://", "harbor://"] {
        if let Some(rest) = text.strip_prefix(scheme) {
            text = rest.to_string();
        }
    }
    text = text.trim_end_matches('/').trim_end_matches('.').to_string();
    if let Some(rest) = text.strip_prefix('[') {
        // A bracketed IPv6 literal may carry ":port" after the closing bracket.
        if let Some((inner, port)) = rest.split_once("]:") {
            if port.parse::<u16>().is_ok() {
                return inner.to_string();
            }
        }
        return rest.trim_end_matches(']').to_string();
    }
    // Drop a trailing ":port" from a host, but never the groups of an IPv6
    // address, which is only ever written with more than one colon.
    if let Some((host, port)) = text.rsplit_once(':') {
        if host.matches(':').count() <= 1 && port.parse::<u16>().is_ok() {
            text = host.to_string();
        }
    }
    text.trim().to_string()
}

fn direct_endpoint(authority: &str) -> PeerEndpoint {
    let authority = if authority.contains(':') {
        format!("[{authority}]")
    } else {
        authority.to_string()
    };
    PeerEndpoint {
        kind: "tailscale_direct".to_string(),
        url: format!("http://{authority}:{DEFAULT_PORT}"),
    }
}

fn first_label(value: &str) -> &str {
    value.split('.').next().unwrap_or(value)
}

/// A Tailscale node answers to its MagicDNS name, its machine name, the first
/// label of either, or any of its tailnet addresses.
fn node_matches_id(node: &TailscaleNode, needle: &str) -> bool {
    let dns = node.dns_name.to_ascii_lowercase();
    let host = node.host_name.to_ascii_lowercase();
    if needle == dns || needle == host {
        return true;
    }
    if needle == first_label(&dns) || needle == first_label(&host) {
        return true;
    }
    node.ips
        .iter()
        .any(|ip| ip.to_ascii_lowercase().trim_matches(['[', ']']) == needle)
}

fn endpoints_for_node(node: &TailscaleNode) -> Vec<PeerEndpoint> {
    let mut endpoints = Vec::new();
    if !node.dns_name.is_empty() {
        endpoints.push(direct_endpoint(&node.dns_name));
    }
    for ip in &node.ips {
        endpoints.push(direct_endpoint(ip));
    }
    ordered_endpoints(&endpoints, None)
}

/// Resolve a Tailscale device id into the addresses Harbor listens on.
fn tailnet_endpoints_for_id(
    needle: &str,
    snapshot: &TailscaleSnapshot,
) -> anyhow::Result<Vec<PeerEndpoint>> {
    if needle.is_empty() {
        anyhow::bail!("no Tailscale device id was given");
    }
    if let Some(self_node) = snapshot.self_node.as_ref() {
        if node_matches_id(self_node, needle) {
            anyhow::bail!("that is this Terminal Harbor instance, not another one");
        }
    }
    let matches: Vec<&TailscaleNode> = snapshot
        .peers
        .iter()
        .filter(|node| node_matches_id(node, needle))
        .collect();
    match matches.len() {
        1 => Ok(endpoints_for_node(matches[0])),
        0 => {
            // A peer that is not in our own status document can still be
            // reachable: MagicDNS resolves any node of the tailnet, and a bare
            // tailnet address needs no lookup at all.
            if needle.parse::<std::net::IpAddr>().is_ok() {
                return Ok(vec![direct_endpoint(needle)]);
            }
            if needle.contains('.') {
                return Ok(vec![direct_endpoint(needle)]);
            }
            if !snapshot.magic_dns_suffix.is_empty() {
                return Ok(vec![direct_endpoint(&format!(
                    "{needle}.{}",
                    snapshot.magic_dns_suffix
                ))]);
            }
            anyhow::bail!("no Tailscale device matched that id")
        }
        count => {
            anyhow::bail!("the id matches {count} Tailscale devices; use its MagicDNS name instead")
        }
    }
}

fn fetch_server_id(base_url: &str) -> anyhow::Result<String> {
    // `/v1/identity` is answered unsigned before a credential exists, so the
    // value is only a hint here. A wrong server id turns into a key mismatch in
    // `verify_response` below, and the signed identity check on the first poll
    // confirms it.
    let response = send_request(
        Method::GET,
        base_url,
        "/v1/identity",
        &[],
        None,
        None,
        PAIR_TIMEOUT,
    )?;
    require_ok(&response, "Identity")?;
    let json = parse_json_map(&response.body)?;
    json.get("server_id")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| anyhow!("Harbor did not report a server id"))
}

/// Pair at one endpoint. The host has no secret to verify yet, so the request is
/// unsigned; the token it mints is what both sides derive the device key from.
fn pair_at_tailnet_endpoint(
    base_url: &str,
    request: &PeerPairingRequest,
) -> anyhow::Result<(Vec<u8>, serde_json::Value)> {
    let server_id = fetch_server_id(base_url)?;
    let response = send_request(
        Method::POST,
        base_url,
        "/v1/pair/tailnet",
        &request.body,
        None,
        None,
        PAIR_TIMEOUT,
    )?;
    require_ok(&response, "Pairing")?;
    let json = parse_json_map(&response.body)?;
    if json
        .get("server_id")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        != server_id
    {
        anyhow::bail!("pair response came from a different Harbor");
    }
    let token = json
        .get("tailnet_pair_token")
        .and_then(|value| value.as_str())
        .ok_or_else(|| anyhow!("pair response did not carry a token"))?;
    let key = derive_device_key(token, &server_id, &request.client_id, &request.client_nonce);
    verify_response(&response, &key)?;
    Ok((key, json))
}

pub fn pair_from_tailscale_id(raw: &str) -> anyhow::Result<()> {
    INNER.lock().pair_status = Some("Pairing over Tailscale…".to_string());
    notify_sidebar();
    let result = pair_from_tailscale_id_inner(raw);
    INNER.lock().pair_status = match &result {
        Ok(()) => None,
        Err(_) => Some("Could not pair over Tailscale".to_string()),
    };
    notify_sidebar();
    result
}

fn pair_from_tailscale_id_inner(raw: &str) -> anyhow::Result<()> {
    let needle = normalize_tailscale_id(raw);
    let snapshot = harbor_mobile::tailscale_snapshot().ok_or_else(|| {
        anyhow!("Tailscale is not reachable from this machine, so no device id can resolve")
    })?;
    let endpoints = tailnet_endpoints_for_id(&needle, &snapshot)?;
    let request = PeerPairingRequest::new()?;

    let mut last_error = None;
    let mut connected = None;
    for endpoint in &endpoints {
        match pair_at_tailnet_endpoint(&endpoint.url, &request) {
            Ok((key, json)) => {
                connected = Some((endpoint.clone(), key, json));
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let (connected_endpoint, key, json) = connected.ok_or_else(|| {
        last_error.unwrap_or_else(|| anyhow!("Could not reach the other Harbor through Tailscale"))
    })?;

    let server_id = json
        .get("server_id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| anyhow!("pair response did not carry a server id"))?;
    let response_client_id = json
        .get("client_id")
        .and_then(|value| value.as_str())
        .unwrap_or(&request.client_id)
        .to_string();
    let mut persisted_endpoints = parse_endpoints(&json["endpoints"]);
    if persisted_endpoints.is_empty() {
        persisted_endpoints = endpoints.clone();
    }
    if !persisted_endpoints
        .iter()
        .any(|endpoint| endpoint.url == connected_endpoint.url)
    {
        persisted_endpoints.push(connected_endpoint.clone());
    }
    // A tailnet pairing never drops to the local network on its own; the
    // existing **Use local network** confirmation still governs LAN.
    let mut persisted = PersistedPeer {
        server_id: server_id.to_string(),
        client_id: response_client_id,
        secret: URL_SAFE_NO_PAD.encode(&key),
        device_name: String::new(),
        host_name: String::new(),
        tailscale_name: String::new(),
        endpoints: persisted_endpoints,
        last_successful_url: Some(connected_endpoint.url.clone()),
        allow_lan_fallback: false,
    };
    if let Ok(session) = fetch_session(&persisted, &connected_endpoint.url) {
        apply_session(&mut persisted, &session, &connected_endpoint.url);
    }
    {
        let mut inner = INNER.lock();
        inner.peers.insert(
            persisted.server_id.clone(),
            LivePeer {
                persisted: persisted.clone(),
                workspaces: Vec::new(),
                error: None,
                needs_lan_confirm: false,
                last_refresh: None,
            },
        );
        inner.pair_status = None;
        save_peers(&inner)?;
    }
    refresh_peer(&persisted.server_id);
    Ok(())
}

fn apply_session(peer: &mut PersistedPeer, session: &serde_json::Value, url: &str) {
    if let Some(name) = session.get("device_name").and_then(|value| value.as_str()) {
        if !name.trim().is_empty() {
            peer.device_name = name.to_string();
        }
    }
    if let Some(name) = session.get("host_name").and_then(|value| value.as_str()) {
        if !name.trim().is_empty() {
            peer.host_name = name.to_string();
        }
    }
    let endpoints = parse_endpoints(&session["endpoints"]);
    if !endpoints.is_empty() {
        peer.endpoints = endpoints;
    }
    peer.last_successful_url = Some(url.to_string());
}

fn decode_secret(peer: &PersistedPeer) -> anyhow::Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(peer.secret.as_bytes())
        .context("stored pairing secret is invalid")
}

fn fetch_session(peer: &PersistedPeer, base_url: &str) -> anyhow::Result<serde_json::Value> {
    let secret = decode_secret(peer)?;
    let response = signed_request(
        Method::GET,
        base_url,
        "/v1/session",
        &[],
        &secret,
        None,
        Some(&peer.client_id),
        REQUEST_TIMEOUT,
    )?;
    require_ok(&response, "Session")?;
    parse_json_map(&response.body)
}

fn check_identity(peer: &PersistedPeer, base_url: &str) -> anyhow::Result<()> {
    let secret = decode_secret(peer)?;
    let response = signed_request(
        Method::GET,
        base_url,
        "/v1/identity",
        &[],
        &secret,
        None,
        Some(&peer.client_id),
        REQUEST_TIMEOUT,
    )?;
    require_ok(&response, "Identity")?;
    let json = parse_json_map(&response.body)?;
    let server_id = json
        .get("server_id")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    if server_id != peer.server_id {
        anyhow::bail!("Harbor identity did not match");
    }
    Ok(())
}

fn connect_peer(peer: &mut LivePeer) -> anyhow::Result<String> {
    let endpoints = ordered_endpoints(
        &peer.persisted.endpoints,
        peer.persisted.last_successful_url.as_deref(),
    );
    let mut last_error = None;
    let mut try_group = |lan: bool| -> Option<String> {
        for endpoint in &endpoints {
            if is_lan_kind(&endpoint.kind) != lan {
                continue;
            }
            if lan && !peer.persisted.allow_lan_fallback {
                peer.needs_lan_confirm = true;
                continue;
            }
            match check_identity(&peer.persisted, &endpoint.url)
                .and_then(|_| fetch_session(&peer.persisted, &endpoint.url))
            {
                Ok(session) => {
                    apply_session(&mut peer.persisted, &session, &endpoint.url);
                    peer.needs_lan_confirm = false;
                    peer.error = None;
                    return Some(endpoint.url.clone());
                }
                Err(err) => last_error = Some(err),
            }
        }
        None
    };
    if let Some(url) = try_group(false) {
        return Ok(url);
    }
    if let Some(url) = try_group(true) {
        return Ok(url);
    }
    Err(last_error.unwrap_or_else(|| anyhow!("Host is unavailable")))
}

pub(crate) fn refresh_peer(server_id: &str) {
    let persisted = {
        let inner = INNER.lock();
        match inner.peers.get(server_id) {
            Some(peer) => peer.persisted.clone(),
            None => return,
        }
    };
    let mut live = LivePeer {
        persisted,
        workspaces: Vec::new(),
        error: None,
        needs_lan_confirm: false,
        last_refresh: Some(Instant::now()),
    };
    match connect_peer(&mut live) {
        Ok(url) => match list_workspaces(&live.persisted, &url) {
            Ok(workspaces) => live.workspaces = workspaces,
            Err(err) => live.error = Some(user_error(err)),
        },
        Err(err) => live.error = Some(user_error(err)),
    }
    remember_tailscale_name(&mut live.persisted, recent_tailscale_snapshot);
    {
        let mut inner = INNER.lock();
        if let Some(existing) = inner.peers.get_mut(server_id) {
            existing.persisted = live.persisted;
            existing.workspaces = live.workspaces;
            existing.error = live.error;
            existing.needs_lan_confirm = live.needs_lan_confirm;
            existing.last_refresh = live.last_refresh;
        }
        let _ = save_peers(&inner);
    }
    notify_sidebar();
}

fn list_workspaces(peer: &PersistedPeer, base_url: &str) -> anyhow::Result<Vec<RemoteWorkspace>> {
    let secret = decode_secret(peer)?;
    let response = signed_request(
        Method::GET,
        base_url,
        "/v1/workspaces",
        &[],
        &secret,
        None,
        Some(&peer.client_id),
        REQUEST_TIMEOUT,
    )?;
    require_ok(&response, "Workspaces")?;
    Ok(parse_workspaces(&parse_json_map(&response.body)?))
}

fn user_error(err: anyhow::Error) -> String {
    let message = format!("{err:#}");
    if message.contains("unavailable") || message.contains("reach") {
        "Host is unavailable".to_string()
    } else if message.contains("identity") {
        "Harbor identity did not match".to_string()
    } else if message.contains("unauthorized") || message.contains("401") {
        "Pairing is no longer valid".to_string()
    } else {
        "Could not reach the other Harbor".to_string()
    }
}

fn refresh_all() {
    let ids: Vec<String> = INNER.lock().peers.keys().cloned().collect();
    for id in ids {
        refresh_peer(&id);
    }
}

pub fn confirm_lan_fallback(server_id: &str) {
    if let Some(()) = with_peer_mut(server_id, |peer| {
        peer.persisted.allow_lan_fallback = true;
        peer.needs_lan_confirm = false;
    }) {
        persist();
        let server_id = server_id.to_string();
        thread::spawn(move || refresh_peer(&server_id));
    }
}

pub fn unpair(server_id: &str) {
    {
        let mut inner = INNER.lock();
        inner.peers.remove(server_id);
        let _ = save_peers(&inner);
    }
    notify_sidebar();
}

fn active_base_url(peer: &PersistedPeer) -> anyhow::Result<String> {
    peer.last_successful_url
        .clone()
        .ok_or_else(|| anyhow!("Host is unavailable"))
}

pub fn activate_workspace(server_id: &str, workspace_id: &str) -> anyhow::Result<()> {
    call_workspace(
        server_id,
        &format!("/v1/workspaces/{workspace_id}/activate"),
        b"",
        Method::POST,
    )
}

pub fn send_instruction(
    server_id: &str,
    workspace_id: &str,
    text: &str,
    submit: bool,
) -> anyhow::Result<()> {
    let body = serde_json::to_vec(&serde_json::json!({ "text": text, "submit": submit }))?;
    call_workspace(
        server_id,
        &format!("/v1/workspaces/{workspace_id}/instruction"),
        &body,
        Method::POST,
    )
}

pub fn send_key(server_id: &str, workspace_id: &str, key: &str) -> anyhow::Result<()> {
    let body = serde_json::to_vec(&serde_json::json!({ "key": key }))?;
    call_workspace(
        server_id,
        &format!("/v1/workspaces/{workspace_id}/key"),
        &body,
        Method::POST,
    )
}

/// Callers pad the screen out to the cursor, so a position the host could not
/// have produced for this request is dropped rather than trusted.
fn parse_screen(json: &serde_json::Value, lines: u32) -> RemoteScreen {
    RemoteScreen {
        text: json
            .get("text")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        cursor: json
            .get("cursor")
            .and_then(|value| RemoteCursor::deserialize(value).ok())
            .filter(|cursor| cursor.row < lines as usize && cursor.col <= MAX_CURSOR_COL),
    }
}

pub fn fetch_screen(
    server_id: &str,
    workspace_id: &str,
    lines: u32,
) -> anyhow::Result<RemoteScreen> {
    let peer = {
        let inner = INNER.lock();
        inner
            .peers
            .get(server_id)
            .map(|peer| peer.persisted.clone())
            .ok_or_else(|| anyhow!("Host is unavailable"))?
    };
    let base = active_base_url(&peer)?;
    let secret = decode_secret(&peer)?;
    let path = format!("/v1/workspaces/{workspace_id}/screen?lines={lines}");
    let response = signed_request(
        Method::GET,
        &base,
        &path,
        &[],
        &secret,
        None,
        Some(&peer.client_id),
        REQUEST_TIMEOUT,
    )?;
    require_ok(&response, "Screen")?;
    Ok(parse_screen(&parse_json_map(&response.body)?, lines))
}

fn call_workspace(server_id: &str, path: &str, body: &[u8], method: Method) -> anyhow::Result<()> {
    require_ok(
        &workspace_request(server_id, path, body, method)?,
        "Request",
    )
}

fn workspace_request(
    server_id: &str,
    path: &str,
    body: &[u8],
    method: Method,
) -> anyhow::Result<SignedResponse> {
    let peer = {
        let inner = INNER.lock();
        inner
            .peers
            .get(server_id)
            .map(|peer| peer.persisted.clone())
            .ok_or_else(|| anyhow!("Host is unavailable"))?
    };
    let base = active_base_url(&peer)?;
    let secret = decode_secret(&peer)?;
    signed_request(
        method,
        &base,
        path,
        body,
        &secret,
        None,
        Some(&peer.client_id),
        REQUEST_TIMEOUT,
    )
}

const CREATE_UNCERTAIN: &str = "Creation unconfirmed. Check remote workspaces before retrying.";

fn created_workspace_id(status: u16, body: &[u8]) -> Result<String, &'static str> {
    match status {
        201 => parse_json_map(body)
            .ok()
            .and_then(|json| Uuid::parse_str(json["id"].as_str()?).ok())
            .map(|id| id.to_string())
            .ok_or(CREATE_UNCERTAIN),
        400 => Err("Check remote home or update remote Harbor to 1.13+."),
        _ => Err("Remote Harbor rejected workspace creation."),
    }
}

pub(crate) fn create_home_workspace(server_id: &str) -> Result<String, &'static str> {
    // Never retry this POST: a lost reply may follow a successful creation.
    let reply = workspace_request(
        server_id,
        "/v1/workspaces",
        br#"{"root":"~"}"#,
        Method::POST,
    )
    .map_err(|_| CREATE_UNCERTAIN)?;
    created_workspace_id(reply.status, &reply.body)
}

#[cfg(target_os = "macos")]
pub(crate) fn call_work(
    server_id: &str,
    call: &wezterm_gui_subcommands::harbor_work::Call,
) -> anyhow::Result<wezterm_gui_subcommands::harbor_work::Reply> {
    use wezterm_gui_subcommands::harbor_work::{Reply, MAX_FRAME, ROUTE};
    let peer = INNER
        .lock()
        .peers
        .get(server_id)
        .map(|peer| peer.persisted.clone())
        .context("Unknown paired desktop")?;
    let direct = peer.endpoints.iter().filter(|endpoint| {
        if endpoint.kind != "tailscale_direct" {
            return false;
        }
        let Ok(url) = url::Url::parse(&endpoint.url) else { return false };
        url.scheme() == "http"
            && matches!(url.host(), Some(url::Host::Ipv4(ip)) if harbor_mobile::is_tailscale_ipv4(ip))
    });
    let endpoint = direct
        .clone()
        .find(|endpoint| Some(&endpoint.url) == peer.last_successful_url.as_ref())
        .or_else(|| direct.into_iter().next())
        .context("This peer has no direct Tailscale endpoint")?;
    let body = serde_json::to_vec(call)?;
    anyhow::ensure!(body.len() <= MAX_FRAME, "Harbor work request is too large");
    let secret = decode_secret(&peer)?;
    let response = signed_request(
        Method::POST,
        &endpoint.url,
        ROUTE,
        &body,
        &secret,
        Some(&secret),
        Some(&peer.client_id),
        Duration::from_secs(12),
    )?;
    if response.status == 404 {
        return Ok(Reply::error(
            "unsupported_peer",
            "Update Terminal Harbor on the paired desktop.",
        ));
    }
    anyhow::ensure!(
        response.body.len() <= MAX_FRAME,
        "Harbor work response is too large"
    );
    Ok(serde_json::from_slice(&response.body)?)
}

/// Shared with tests that should not log or persist secrets.
#[cfg(test)]
pub fn endpoint_order_for_tests(endpoints: &[PeerEndpoint], last: Option<&str>) -> Vec<String> {
    ordered_endpoints(endpoints, last)
        .into_iter()
        .map(|endpoint| format!("{}:{}", endpoint.kind, endpoint.url))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_workspaces_keep_the_agent_and_its_summary() {
        let rows = parse_workspaces(&serde_json::json!({"workspaces": [
            {"id": "a", "directory": "harbor", "agent": "Claude", "summary": "作業中"},
            {"id": "b", "directory": "home", "agent": null, "summary": null},
            {"id": "c", "name": "older-host"},
        ]}));
        let seen: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.id.as_str(),
                    row.agent.as_deref(),
                    row.summary.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                ("a", Some("Claude"), Some("作業中")),
                ("b", None, None),
                ("c", None, None),
            ]
        );
    }

    #[test]
    fn screen_cursor_is_optional_and_bounded_by_the_request() {
        let parse = |json| parse_screen(&json, 80);
        let old_host = parse(serde_json::json!({"text": "$"}));
        assert_eq!((old_host.text.as_str(), old_host.cursor), ("$", None));
        let cursor = |row: u64, col: u64| {
            parse(serde_json::json!({
                "text": "$",
                "cursor": {"row": row, "col": col, "visible": true}
            }))
            .cursor
        };
        assert_eq!(
            cursor(79, 2),
            Some(RemoteCursor {
                row: 79,
                col: 2,
                visible: true
            })
        );
        assert_eq!(cursor(80, 2), None);
        assert_eq!(cursor(0, u64::MAX), None);
    }

    #[test]
    fn only_follow_a_created_workspace_with_a_valid_id() {
        let id = Uuid::new_v4().to_string();
        let body = serde_json::to_vec(&serde_json::json!({"id":id})).unwrap();
        assert_eq!(created_workspace_id(201, &body).unwrap(), id);
        assert_eq!(
            created_workspace_id(201, br#"{"id":"../other"}"#),
            Err(CREATE_UNCERTAIN)
        );
        assert!(created_workspace_id(400, &body)
            .unwrap_err()
            .contains("update"));
        assert!(created_workspace_id(200, &body).is_err());
    }

    #[test]
    fn pair_uri_parses_typed_endpoints_and_rejects_non_pair_text() {
        let uri = "harbor://pair?v=1&host=192.168.1.20&port=7780&tls=0&token=secret&sid=11111111-1111-1111-1111-111111111111&auth=hmac-sha256-v1&endpoint=tailscale_https%2Chttps%3A%2F%2Fmac.tailnet.ts.net&endpoint=tailscale_direct%2Chttp%3A%2F%2F100.64.0.2%3A7780&endpoint=lan%2Chttp%3A%2F%2F192.168.1.20%3A7780";
        let parsed = PairPayload::parse(uri).expect("parse");
        assert_eq!(parsed.server_id, "11111111-1111-1111-1111-111111111111");
        let urls: Vec<_> = parsed
            .pairing_endpoints()
            .into_iter()
            .map(|endpoint| endpoint.kind)
            .collect();
        assert_eq!(urls, vec!["tailscale_https", "tailscale_direct", "lan"]);
        assert!(PairPayload::parse("https://example.com").is_err());
    }

    #[test]
    fn endpoints_prefer_tailscale_and_keep_last_success_inside_group() {
        let endpoints = vec![
            PeerEndpoint {
                kind: "lan".into(),
                url: "http://192.168.1.8:7780".into(),
            },
            PeerEndpoint {
                kind: "tailscale_direct".into(),
                url: "http://100.64.0.2:7780".into(),
            },
            PeerEndpoint {
                kind: "tailscale_direct".into(),
                url: "http://mac.tailnet.ts.net:7780".into(),
            },
            PeerEndpoint {
                kind: "tailscale_https".into(),
                url: "https://mac.tailnet.ts.net".into(),
            },
        ];
        let ordered = endpoint_order_for_tests(&endpoints, Some("http://mac.tailnet.ts.net:7780"));
        assert_eq!(
            ordered,
            vec![
                "tailscale_https:https://mac.tailnet.ts.net",
                "tailscale_direct:http://mac.tailnet.ts.net:7780",
                "tailscale_direct:http://100.64.0.2:7780",
                "lan:http://192.168.1.8:7780",
            ]
        );
    }

    #[test]
    fn lan_kind_is_confirmed_separately_from_tailscale() {
        assert!(is_lan_kind("lan"));
        assert!(is_lan_kind("legacy"));
        assert!(!is_lan_kind("tailscale_direct"));
        assert!(!is_lan_kind("tailscale_https"));
    }

    fn fixture_node(id: &str, host: &str, dns: &str, user: &str, ips: &[&str]) -> TailscaleNode {
        TailscaleNode {
            id: id.to_string(),
            host_name: host.to_string(),
            dns_name: dns.to_string(),
            user_id: user.to_string(),
            ips: ips.iter().map(|ip| ip.to_string()).collect(),
        }
    }

    /// The tailnet of the working machine: one own laptop, one same-user PC, one
    /// foreign-user laptop.
    fn fixture_snapshot() -> TailscaleSnapshot {
        TailscaleSnapshot {
            self_user_id: "1122334455667788".to_string(),
            self_node: Some(fixture_node(
                "nSelfExample000",
                "laptop-host",
                "laptop.tailnet-abc123.ts.net",
                "1122334455667788",
                &["100.64.0.10", "fd7a:115c:a1e0::1"],
            )),
            peers: vec![
                fixture_node(
                    "nPeerExample000",
                    "pc-office",
                    "pc-office.tailnet-abc123.ts.net",
                    "1122334455667788",
                    &["100.64.0.20", "fd7a:115c:a1e0::2"],
                ),
                fixture_node(
                    "nGuestExample000",
                    "guest-laptop",
                    "guest-laptop.tailnet-abc123.ts.net",
                    "555",
                    &["100.77.77.77"],
                ),
            ],
            magic_dns_suffix: "tailnet-abc123.ts.net".to_string(),
        }
    }

    fn endpoint_urls(endpoints: &[PeerEndpoint]) -> Vec<String> {
        endpoints
            .iter()
            .map(|endpoint| endpoint.url.clone())
            .collect()
    }

    #[test]
    fn peer_label_tracks_magicdns_renames_without_exposing_the_tailnet() {
        let mut peer: PersistedPeer = serde_json::from_value(serde_json::json!({
            "server_id": "server", "client_id": "client", "secret": "",
            "device_name": "作業用 Mac", "host_name": "local-host",
            "endpoints": [
                {"kind":"lan", "url":"http://wrong.example.ts.net:7780"},
                {"kind":"tailscale_direct", "url":"http://100.64.0.20:7780"}
            ]
        }))
        .unwrap();
        assert_eq!(peer_label_from(&peer), "作業用 Mac");
        peer.endpoints
            .push(direct_endpoint("studio.example.ts.net."));
        assert_eq!(peer_label_from(&peer), "studio");
        peer.endpoints = vec![PeerEndpoint {
            kind: "tailscale_https".into(),
            url: "https://renamed.example.ts.net".into(),
        }];
        assert_eq!(peer_label_from(&peer), "renamed");
    }

    #[test]
    fn local_label_uses_the_device_name_without_the_tailnet() {
        let mut snapshot = fixture_snapshot();
        snapshot.self_node = Some(fixture_node(
            "nSelf",
            "Laptop",
            "laptop.tailnet-abc123.ts.net.",
            "1",
            &["100.64.0.1"],
        ));
        assert_eq!(local_label_from(Some(&snapshot)).as_deref(), Some("laptop"));
        snapshot.self_node = None;
        assert_eq!(local_label_from(Some(&snapshot)), None);
        assert_eq!(local_label_from(None), None);
    }

    #[test]
    fn requests_state_their_body_length() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let body = vec![b'x'; 300 * 1024];
        let expected = body.len();
        let host = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 8192];
            let head = loop {
                let read = stream.read(&mut buf).unwrap();
                assert!(read > 0);
                request.extend_from_slice(&buf[..read]);
                if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                    break end;
                }
            };
            let headers = String::from_utf8(request[..head].to_vec()).unwrap();
            while request.len() < head + 4 + expected {
                let read = stream.read(&mut buf).unwrap();
                assert!(read > 0);
                request.extend_from_slice(&buf[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
            headers
        });
        let timeout = Duration::from_secs(5);
        let reply = send_request(Method::POST, &base, "/", &body, None, None, timeout).unwrap();
        assert_eq!(reply.status, 200);
        assert!(host
            .join()
            .unwrap()
            .to_ascii_lowercase()
            .contains(&format!("content-length: {expected}")));
    }

    #[test]
    fn peer_label_survives_a_host_that_only_sends_addresses() {
        let mut peer: PersistedPeer = serde_json::from_value(serde_json::json!({
            "server_id": "server", "client_id": "client", "secret": "",
            "device_name": "作業用 Mac",
            "endpoints": [{"kind":"tailscale_direct", "url":"http://100.64.0.20:7780"}]
        }))
        .unwrap();
        let snapshot = |dns_name: &str, ip: &str| {
            harbor_mobile::tailscale_snapshot_from_status(&serde_json::json!({
                "BackendState": "Running",
                "Peer": {"key": {
                    "ID": "node", "HostName": "other-name", "DNSName": dns_name,
                    "UserID": 1, "TailscaleIPs": [ip]
                }}
            }))
        };
        remember_tailscale_name(&mut peer, || {
            Some(snapshot("someone.example.ts.net.", "100.64.0.99"))
        });
        assert_eq!(peer_label_from(&peer), "作業用 Mac");
        remember_tailscale_name(&mut peer, || {
            Some(snapshot("studio.example.ts.net.", "100.64.0.20"))
        });
        assert_eq!(peer_label_from(&peer), "studio");
        remember_tailscale_name(&mut peer, || None);
        assert_eq!(peer_label_from(&peer), "studio");
        remember_tailscale_name(&mut peer, || {
            Some(snapshot("renamed.example.ts.net.", "100.64.0.20"))
        });
        assert_eq!(peer_label_from(&peer), "renamed");
    }

    #[test]
    fn tailscale_id_normalizes_the_pasted_forms() {
        assert_eq!(
            normalize_tailscale_id("  PC-Office.tailnet-abc123.ts.net. "),
            "pc-office.tailnet-abc123.ts.net"
        );
        assert_eq!(
            normalize_tailscale_id("http://pc-office.tailnet-abc123.ts.net:7780/"),
            "pc-office.tailnet-abc123.ts.net"
        );
        assert_eq!(normalize_tailscale_id("100.64.0.20:7780"), "100.64.0.20");
        assert_eq!(
            normalize_tailscale_id("[fd7a:115c:a1e0::2]:7780"),
            "fd7a:115c:a1e0::2"
        );
        assert_eq!(
            normalize_tailscale_id("[fd7a:115c:a1e0::2]"),
            "fd7a:115c:a1e0::2"
        );
        // An unbracketed IPv6 must keep its groups.
        assert_eq!(
            normalize_tailscale_id("fd7a:115c:a1e0::2"),
            "fd7a:115c:a1e0::2"
        );
    }

    #[test]
    fn tailscale_id_resolves_by_name_or_by_address() {
        let snapshot = fixture_snapshot();
        for pasted in [
            "pc-office.tailnet-abc123.ts.net",
            "PC-Office.tailnet-abc123.ts.net.",
            "pc-office",
            "100.64.0.20",
            "http://pc-office.tailnet-abc123.ts.net:7780",
        ] {
            let needle = normalize_tailscale_id(pasted);
            let endpoints = tailnet_endpoints_for_id(&needle, &snapshot)
                .unwrap_or_else(|err| panic!("{} must resolve: {}", pasted, err));
            let urls = endpoint_urls(&endpoints);
            assert!(
                urls.contains(&"http://100.64.0.20:7780".to_string()),
                "{pasted} resolved to {urls:?}"
            );
            assert!(
                urls.contains(&"http://[fd7a:115c:a1e0::2]:7780".to_string()),
                "{pasted} resolved to {urls:?}"
            );
            assert!(
                urls.contains(&"http://pc-office.tailnet-abc123.ts.net:7780".to_string()),
                "{pasted} resolved to {urls:?}"
            );
            assert!(
                endpoints
                    .iter()
                    .all(|endpoint| endpoint.kind == "tailscale_direct"),
                "a resolved peer is reached over the tailnet only: {endpoints:?}"
            );
        }
    }

    #[test]
    fn tailscale_id_refuses_this_machine_and_ambiguous_names() {
        let snapshot = fixture_snapshot();
        let error = tailnet_endpoints_for_id("laptop.tailnet-abc123.ts.net", &snapshot)
            .expect_err("pairing with yourself is not a peer");
        assert!(error.to_string().contains("this Terminal Harbor instance"));

        let mut ambiguous = fixture_snapshot();
        ambiguous.peers.push(fixture_node(
            "nOtherOffice",
            "pc-office",
            "pc-office.other-tailnet.ts.net",
            "1122334455667788",
            &["100.9.9.9"],
        ));
        let error =
            tailnet_endpoints_for_id("pc-office", &ambiguous).expect_err("short name is ambiguous");
        assert!(error.to_string().contains("MagicDNS name"));
        // The fully qualified name still picks exactly one device.
        assert!(tailnet_endpoints_for_id("pc-office.other-tailnet.ts.net", &ambiguous).is_ok());
    }

    #[test]
    fn unknown_tailscale_id_falls_back_to_magicdns_or_a_bare_address() {
        let snapshot = fixture_snapshot();
        let endpoints = tailnet_endpoints_for_id("new-studio", &snapshot).expect("MagicDNS guess");
        assert_eq!(
            endpoint_urls(&endpoints),
            vec!["http://new-studio.tailnet-abc123.ts.net:7780".to_string()]
        );

        let endpoints = tailnet_endpoints_for_id("100.64.0.99", &snapshot).expect("bare address");
        assert_eq!(
            endpoint_urls(&endpoints),
            vec!["http://100.64.0.99:7780".to_string()]
        );

        let mut no_magic_dns = fixture_snapshot();
        no_magic_dns.magic_dns_suffix.clear();
        assert!(tailnet_endpoints_for_id("new-studio", &no_magic_dns).is_err());
        assert!(tailnet_endpoints_for_id("", &no_magic_dns).is_err());
    }

    #[test]
    fn clipboard_text_splits_the_pair_uri_from_a_device_id() {
        assert!(is_pair_uri("harbor://pair?v=1&host=192.168.1.20"));
        assert!(is_pair_uri("  harbor://pair?v=1"));
        assert!(!is_pair_uri("pc-office.tailnet-abc123.ts.net"));
        assert!(!is_pair_uri("https://example.com"));
    }
}
