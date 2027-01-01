//! Clean-room MCP / JSON-RPC 2.0 structured playtest driver for `aa-bevy`.
//!
//! Activated only when explicitly requested via:
//! - `--mcp` / `--mcp stdio` / `AA_PLAYTEST_MCP=stdio` (newline-delimited JSON-RPC over stdin/stdout)
//! - `--mcp <port>` / `--mcp 127.0.0.1:<port>` / `AA_PLAYTEST_MCP=<port>` (local HTTP JSON-RPC server)
//!
//! Exposed MCP tools:
//! - `survey`: player-visible battle/UI state JSON (respects fog of war!).
//! - `command`: issue legal player orders (move, attack, stop, pack, unpack,
//!   produce, cancel_produce, rally, special_ability, set_formation,
//!   camera_look, camera_zoom, ui_press).
//! - `advance`: advance N deterministic simulation ticks.
//! - `pause`: pause/resume/toggle simulation pause.
//! - `speed`: set or query simulation speed multiplier.
//! - `screenshot`: capture the current frame to a PNG file path.
//! - `dev_inspect`: read-only debug info — strictly gated behind `--dev`
//!   (`AA_DEV_MODE`) AND disabled during networked matches!

use aa_play::data::{AMMO, DefClass, MONEY, OIL};
use aa_play::{AbilityTarget, Command, Unit};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MCP_ENV: &str = "AA_PLAYTEST_MCP";
pub const DEV_ENV: &str = "AA_DEV_MODE";
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "openallies-playtest";
pub const SERVER_VERSION: &str = "0.1.0";

/// Transport selected for the playtest driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpTransport {
    Stdio,
    Http(SocketAddr),
}

/// Parsed CLI/env configuration for the MCP playtest driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpConfig {
    pub transport: McpTransport,
    pub dev_mode: bool,
}

/// Parse `--mcp [stdio|<port>|ip:port]` and `--dev` from CLI args + env fallback.
pub fn parse_config<I: IntoIterator<Item = String>>(args: I, env_mcp: Option<&str>, env_dev: bool) -> Option<McpConfig> {
    let args: Vec<String> = args.into_iter().collect();
    let mut dev_mode = env_dev;
    let mut transport_spec: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--dev" {
            dev_mode = true;
        } else if a == "--mcp" {
            if let Some(next) = args.get(i + 1)
                && !next.starts_with('-')
            {
                transport_spec = Some(next.clone());
                i += 1;
            } else {
                transport_spec = Some("stdio".into());
            }
        } else if let Some(rest) = a.strip_prefix("--mcp=") {
            transport_spec = Some(if rest.is_empty() { "stdio".into() } else { rest.into() });
        }
        i += 1;
    }

    if transport_spec.is_none()
        && let Some(raw) = env_mcp
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false") {
            transport_spec = Some(trimmed.into());
        }
    }

    let spec = transport_spec?;
    let transport = parse_transport(&spec)?;
    Some(McpConfig { transport, dev_mode })
}

fn parse_transport(spec: &str) -> Option<McpTransport> {
    let s = spec.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("stdio") || s == "1" || s.eq_ignore_ascii_case("true") {
        return Some(McpTransport::Stdio);
    }
    if let Ok(port) = s.parse::<u16>() {
        return Some(McpTransport::Http(SocketAddr::from((Ipv4Addr::LOCALHOST, port))));
    }
    if let Ok(addr) = s.parse::<SocketAddr>() {
        // Restrict HTTP binding to loopback for safety.
        if addr.ip().is_loopback() {
            return Some(McpTransport::Http(addr));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// JSON-RPC 2.0 / MCP schema & request types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcRequest {
    #[allow(dead_code)]
    pub jsonrpc: Option<String>,
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
}

impl JsonRpcResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self { jsonrpc: "2.0", id, result: Some(result), error: None }
    }
    pub fn err(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self { jsonrpc: "2.0", id, result: None, error: Some(JsonRpcError { code, message: message.into() }) }
    }
}

/// Structured player-visible snapshot returned by `survey`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurveySnapshot {
    pub tick: u64,
    pub time: f32,
    pub paused: bool,
    pub speed: f32,
    pub page: String,
    pub dialogs: Vec<String>,
    pub networked: bool,
    pub dev_enabled: bool,
    pub local_kingdom: Option<u32>,
    pub winner: Option<u32>,
    pub resources: Option<ResourceView>,
    pub pop: Option<PopView>,
    pub camera: Option<CameraView>,
    pub friendly_regiments: Vec<RegimentView>,
    pub enemy_regiments: Vec<RegimentView>,
    pub buildings: Vec<BuildingView>,
    pub objectives: Vec<ObjectiveView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceView {
    pub money: f32,
    pub ammo: f32,
    pub oil: f32,
    pub income_money: f32,
    pub income_ammo: f32,
    pub income_oil: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopView {
    pub used: f32,
    pub limit: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraView {
    pub target: [f32; 3],
    pub zoom: f32,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegimentView {
    pub org_id: u32,
    pub def_id: String,
    pub kingdom: u32,
    pub pos: [f32; 2],
    pub alive_members: usize,
    pub morale: f32,
    pub experience: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildingView {
    pub actor_id: u32,
    pub def_id: String,
    pub kingdom: Option<u32>,
    pub friendly: bool,
    pub pos: [f32; 3],
    pub health: f32,
    pub queue_len: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectiveView {
    pub id: String,
    pub completed: bool,
}

/// Parsed tool action dispatched from the transport thread to the Bevy main world.
#[derive(Debug, Clone, PartialEq)]
pub enum McpToolAction {
    Survey,
    Command(PlayerCommandArgs),
    Advance { ticks: u32 },
    Pause { state: Option<bool> },
    Speed { multiplier: Option<f32> },
    Screenshot { path: String },
    DevInspect { section: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlayerCommandArgs {
    Move { units: Vec<UnitRef>, x: f32, y: f32, #[serde(default)] attack_move: bool },
    Attack { units: Vec<UnitRef>, target: u32 },
    Stop { units: Vec<UnitRef> },
    Pack { building: u32 },
    Unpack { truck: u32, x: f32, y: f32, #[serde(default)] facing: f32 },
    Produce { building: u32, def_id: String },
    CancelProduce { building: u32, index: usize },
    Rally { building: u32, x: f32, y: f32 },
    SpecialAbility { ability: u32, target_actor: Option<u32>, x: Option<f32>, y: Option<f32> },
    SetFormation { orgs: Vec<u32>, formation: usize },
    CameraLook { x: f32, y: f32 },
    CameraZoom { zoom: f32 },
    UiPress { button: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum UnitRef {
    Org(u32),
    Actor(u32),
}

impl From<UnitRef> for Unit {
    fn from(u: UnitRef) -> Self {
        match u {
            UnitRef::Org(id) => Unit::Org(id),
            UnitRef::Actor(id) => Unit::Actor(id),
        }
    }
}

/// Complete MCP `tools/list` schema descriptor.
pub fn tool_schemas(dev_mode: bool) -> Value {
    let mut tools = vec![
        json!({
            "name": "survey",
            "description": "Return player-visible game state JSON (respects fog of war).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "command",
            "description": "Issue a legal player order (move, attack, stop, pack, unpack, produce, cancel_produce, rally, special_ability, set_formation, camera_look, camera_zoom, ui_press).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["move", "attack", "stop", "pack", "unpack", "produce", "cancel_produce", "rally", "special_ability", "set_formation", "camera_look", "camera_zoom", "ui_press"]
                    },
                    "units": { "type": "array" },
                    "target": { "type": "integer" },
                    "building": { "type": "integer" },
                    "truck": { "type": "integer" },
                    "def_id": { "type": "string" },
                    "index": { "type": "integer" },
                    "ability": { "type": "integer" },
                    "orgs": { "type": "array", "items": { "type": "integer" } },
                    "formation": { "type": "integer" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "facing": { "type": "number" },
                    "attack_move": { "type": "boolean" },
                    "zoom": { "type": "number" },
                    "button": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "advance",
            "description": "Advance N deterministic simulation ticks (capped at 1024 per call).",
            "inputSchema": {
                "type": "object",
                "required": ["ticks"],
                "properties": {
                    "ticks": { "type": "integer", "minimum": 1, "maximum": 1024 }
                }
            }
        }),
        json!({
            "name": "pause",
            "description": "Pause, resume, or toggle the simulation pause state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "paused": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "speed",
            "description": "Set or query the speed multiplier. Live battles allow up to 4x and films up to 16x.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "multiplier": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "screenshot",
            "description": "Capture the current frame to a PNG file path.",
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string" }
                }
            }
        }),
    ];
    if dev_mode {
        tools.push(json!({
            "name": "dev_inspect",
            "description": "Read-only debug inspection (requires --dev and disabled in networked matches).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "section": { "type": "string" }
                }
            }
        }));
    }
    json!({ "tools": tools })
}

/// Parse an MCP `tools/call` params object into a typed [`McpToolAction`].
pub fn parse_tool_call(params: &Value) -> std::result::Result<McpToolAction, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing tool name".to_string())?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match name {
        "survey" => Ok(McpToolAction::Survey),
        "command" => {
            let cmd: PlayerCommandArgs =
                serde_json::from_value(args).map_err(|e| format!("invalid command arguments: {e}"))?;
            Ok(McpToolAction::Command(cmd))
        }
        "advance" => {
            let ticks = args
                .get("ticks")
                .and_then(Value::as_u64)
                .ok_or_else(|| "advance requires integer 'ticks'".to_string())?;
            if ticks == 0 || ticks > 1024 {
                return Err("ticks must be between 1 and 1024".into());
            }
            Ok(McpToolAction::Advance { ticks: ticks as u32 })
        }
        "pause" => {
            let state = args.get("paused").and_then(Value::as_bool);
            Ok(McpToolAction::Pause { state })
        }
        "speed" => {
            let multiplier = args.get("multiplier").and_then(Value::as_f64).map(|v| v as f32);
            Ok(McpToolAction::Speed { multiplier })
        }
        "screenshot" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "screenshot requires non-empty string 'path'".to_string())?;
            Ok(McpToolAction::Screenshot { path: path.to_string() })
        }
        "dev_inspect" => {
            let section = args.get("section").and_then(Value::as_str).map(String::from);
            Ok(McpToolAction::DevInspect { section })
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

/// Handle a JSON-RPC request line, dispatching tool calls via `dispatch`.
/// Returns `None` for JSON-RPC notifications (requests without an `id`).
pub fn handle_json_rpc_line(
    line: &str,
    dev_mode: bool,
    dispatch: &mut dyn FnMut(McpToolAction) -> std::result::Result<Value, String>,
) -> Option<JsonRpcResponse> {
    let req: JsonRpcRequest = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => return Some(JsonRpcResponse::err(Value::Null, -32700, format!("parse error: {e}"))),
    };
    let is_notification = req.id.is_none();
    let id = req.id.clone().unwrap_or(Value::Null);

    let response = match req.method.as_str() {
        "notifications/initialized" | "initialized" => return None,
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION,
                }
            }),
        ),
        "tools/list" => JsonRpcResponse::ok(id, tool_schemas(dev_mode)),
        "tools/call" => match parse_tool_call(&req.params) {
            Ok(action) => {
                if matches!(action, McpToolAction::DevInspect { .. }) && !dev_mode {
                    JsonRpcResponse::err(id, -32001, "dev_inspect requires --dev flag")
                } else {
                    match dispatch(action) {
                        Ok(value) => JsonRpcResponse::ok(
                            id,
                            json!({
                                "content": [{
                                    "type": "text",
                                    "text": serde_json::to_string(&value).unwrap_or_else(|_| "{}".into())
                                }],
                                "structuredContent": value,
                                "isError": false
                            }),
                        ),
                        Err(msg) => JsonRpcResponse::ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": msg }],
                                "isError": true
                            }),
                        ),
                    }
                }
            }
            Err(msg) => JsonRpcResponse::err(id, -32602, msg),
        },
        other => JsonRpcResponse::err(id, -32601, format!("method not found: {other}")),
    };
    if is_notification { None } else { Some(response) }
}

// ---------------------------------------------------------------------------
// Bevy Plugin Integration
// ---------------------------------------------------------------------------

struct PendingRequest {
    action: McpToolAction,
    reply: Sender<std::result::Result<Value, String>>,
}

#[derive(Resource)]
struct McpBridge {
    rx: Mutex<Receiver<PendingRequest>>,
    dev_mode: bool,
}

/// Bevy plugin that enables the opt-in stdio or local HTTP MCP playtest driver.
pub struct PlaytestMcpPlugin;

impl Plugin for PlaytestMcpPlugin {
    fn build(&self, app: &mut App) {
        let env_mcp = std::env::var(MCP_ENV).ok();
        let env_dev = std::env::var_os(DEV_ENV).is_some_and(|v| v != "0" && !v.is_empty());
        let Some(cfg) = parse_config(std::env::args().skip(1), env_mcp.as_deref(), env_dev) else {
            return;
        };
        let (tx, rx) = mpsc::channel::<PendingRequest>();
        let dev_mode = cfg.dev_mode;
        match cfg.transport {
            McpTransport::Stdio => {
                info!("MCP playtest driver listening on stdio (dev_mode={dev_mode})");
                spawn_stdio_server(tx, dev_mode);
            }
            McpTransport::Http(addr) => {
                match spawn_http_server(addr, tx, dev_mode) {
                    Ok(bound) => info!("MCP playtest driver listening on http://{bound}/mcp (dev_mode={dev_mode})"),
                    Err(e) => {
                        warn!("Failed to start MCP HTTP server on {addr}: {e}");
                        return;
                    }
                }
            }
        }
        app.insert_resource(McpBridge { rx: Mutex::new(rx), dev_mode })
            .add_systems(Update, process_mcp_requests);
    }
}

fn send_and_wait(tx: &Sender<PendingRequest>, action: McpToolAction) -> std::result::Result<Value, String> {
    let (reply_tx, reply_rx) = mpsc::channel();
    tx.send(PendingRequest { action, reply: reply_tx })
        .map_err(|_| "game thread closed".to_string())?;
    reply_rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "timed out waiting for game frame".to_string())?
}

fn spawn_stdio_server(tx: Sender<PendingRequest>, dev_mode: bool) {
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut stdout = std::io::stdout();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let resp = handle_json_rpc_line(trimmed, dev_mode, &mut |action| send_and_wait(&tx, action));
            if let Some(r) = resp {
                if let Ok(encoded) = serde_json::to_string(&r) {
                    let _ = writeln!(stdout, "{encoded}");
                    let _ = stdout.flush();
                }
            }
        }
    });
}

fn spawn_http_server(addr: SocketAddr, tx: Sender<PendingRequest>, dev_mode: bool) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(addr)?;
    let bound = listener.local_addr()?;
    let tx = Arc::new(Mutex::new(tx));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx_c = tx.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap_or_else(|_| panic!("clone tcp")));
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line == "\r\n" || line == "\n" || line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let (status, resp_body) = if first.starts_with("GET /health") {
                    ("200 OK", json!({ "ok": true, "server": SERVER_NAME, "dev_mode": dev_mode }).to_string())
                } else {
                    let mut body_buf = vec![0u8; content_len.min(1024 * 1024)];
                    let _ = reader.read_exact(&mut body_buf);
                    let body = String::from_utf8_lossy(&body_buf);
                    let reply = handle_json_rpc_line(body.trim(), dev_mode, &mut |action| {
                        let sender = tx_c.lock().map_err(|_| "channel lock poisoned".to_string())?.clone();
                        send_and_wait(&sender, action)
                    });
                    match reply {
                        Some(r) => ("200 OK", serde_json::to_string(&r).unwrap_or_else(|_| "{}".into())),
                        None => ("204 No Content", String::new()),
                    }
                };
                if let Ok(mut out) = stream.try_clone() {
                    let header = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        resp_body.len()
                    );
                    let _ = out.write_all(header.as_bytes());
                    let _ = out.write_all(resp_body.as_bytes());
                    let _ = out.flush();
                }
            });
        }
    });
    Ok(bound)
}

fn process_mcp_requests(
    mut commands: Commands,
    bridge: Option<Res<McpBridge>>,
    mut battle: Option<ResMut<crate::session::Battle>>,
    mut front: Option<ResMut<crate::ui::front::Front>>,
    mut cam_q: Query<&mut crate::camera::NativeCamera>,
) {
    let Some(bridge) = bridge else { return };
    let Ok(rx) = bridge.rx.lock() else { return };
    while let Ok(req) = rx.try_recv() {
        let result = execute_action(
            req.action,
            bridge.dev_mode,
            &mut commands,
            battle.as_deref_mut(),
            front.as_deref_mut(),
            cam_q.iter_mut().next().as_deref_mut(),
        );
        let _ = req.reply.send(result);
    }
}

fn execute_action(
    action: McpToolAction,
    dev_mode: bool,
    commands: &mut Commands,
    battle: Option<&mut crate::session::Battle>,
    front: Option<&mut crate::ui::front::Front>,
    camera: Option<&mut crate::camera::NativeCamera>,
) -> std::result::Result<Value, String> {
    let networked = battle.as_ref().is_some_and(|b| b.lan.is_some());
    match action {
        McpToolAction::Survey => {
            let snap = build_survey(battle.as_deref(), front.as_deref(), camera.as_deref(), dev_mode);
            serde_json::to_value(snap).map_err(|e| e.to_string())
        }
        McpToolAction::Advance { ticks } => {
            let Some(b) = battle else {
                return Err("no active battle".into());
            };
            if b.lan.is_some() {
                return Err("advance is disabled during networked matches".into());
            }
            for _ in 0..ticks {
                let cmds = std::mem::take(&mut b.pending);
                b.world.step(cmds);
                b.frame_events.extend(b.world.events.iter().cloned());
            }
            Ok(json!({ "tick": b.world.tick, "time": b.world.time }))
        }
        McpToolAction::Pause { state } => {
            let Some(b) = battle else {
                return Err("no active battle".into());
            };
            b.paused = state.unwrap_or(!b.paused);
            Ok(json!({ "paused": b.paused }))
        }
        McpToolAction::Speed { multiplier } => {
            let Some(b) = battle else {
                return Err("no active battle".into());
            };
            if let Some(m) = multiplier {
                let max = b.limited_speed(16.0);
                if !m.is_finite() || m <= 0.0 || m > max {
                    return Err(format!("speed multiplier must be within (0, {max}]"));
                }
                b.speed = m;
            }
            Ok(json!({ "speed": b.speed }))
        }
        McpToolAction::Screenshot { path } => {
            let out_path = PathBuf::from(&path);
            let target = out_path.clone();
            commands.spawn(Screenshot::primary_window()).observe(move |captured: On<ScreenshotCaptured>| {
                if let Ok(dyn_img) = captured.image.clone().try_into_dynamic() {
                    let rgba = dyn_img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    if let Some(parent) = target.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = image::save_buffer_with_format(
                        &target,
                        rgba.as_raw(),
                        w,
                        h,
                        image::ExtendedColorType::Rgba8,
                        image::ImageFormat::Png,
                    );
                }
            });
            Ok(json!({ "scheduled": true, "path": path }))
        }
        McpToolAction::Command(cmd_args) => execute_player_command(cmd_args, battle, front, camera),
        McpToolAction::DevInspect { section } => {
            if !dev_mode {
                return Err("dev_inspect requires --dev flag".into());
            }
            if networked {
                return Err("dev_inspect is disabled in networked matches".into());
            }
            let info = match battle {
                Some(b) => json!({
                    "section": section,
                    "tick": b.world.tick,
                    "actors_total": b.world.actors.len(),
                    "orgs_total": b.world.orgs.len(),
                    "kingdoms": b.world.kingdoms.len(),
                    "pending_commands": b.pending.len(),
                }),
                None => json!({ "section": section, "battle": false }),
            };
            Ok(info)
        }
    }
}

fn execute_player_command(
    args: PlayerCommandArgs,
    battle: Option<&mut crate::session::Battle>,
    front: Option<&mut crate::ui::front::Front>,
    camera: Option<&mut crate::camera::NativeCamera>,
) -> std::result::Result<Value, String> {
    match args {
        PlayerCommandArgs::CameraLook { x, y } => {
            let cam = camera.ok_or_else(|| "no active camera".to_string())?;
            cam.look_at(Vec2::new(x, y), 0.0);
            Ok(json!({ "camera_target": [cam.target.x, cam.target.y, cam.target.z] }))
        }
        PlayerCommandArgs::CameraZoom { zoom } => {
            let cam = camera.ok_or_else(|| "no active camera".to_string())?;
            cam.zoom = zoom.clamp(0.25, 4.0);
            Ok(json!({ "zoom": cam.zoom }))
        }
        PlayerCommandArgs::UiPress { button } => {
            let f = front.ok_or_else(|| "no UI front end".to_string())?;
            f.message(&format!("[mcp] ui_press: {button}"));
            Ok(json!({ "pressed": button, "page": format!("{:?}", f.page) }))
        }
        other => {
            let b = battle.ok_or_else(|| "no active battle".to_string())?;
            let kingdom = b.local_kingdom().ok_or_else(|| "observer cannot issue commands".to_string())?;
            let cmd = match other {
                PlayerCommandArgs::Move { units, x, y, attack_move } => Command::Move {
                    kingdom,
                    units: units.into_iter().map(Unit::from).collect(),
                    to: Vec2::new(x, y),
                    attack_move,
                },
                PlayerCommandArgs::Attack { units, target } => Command::Attack {
                    kingdom,
                    units: units.into_iter().map(Unit::from).collect(),
                    target,
                },
                PlayerCommandArgs::Stop { units } => Command::Stop {
                    kingdom,
                    units: units.into_iter().map(Unit::from).collect(),
                },
                PlayerCommandArgs::Pack { building } => Command::Pack { kingdom, building },
                PlayerCommandArgs::Unpack { truck, x, y, facing } => Command::Deploy {
                    kingdom,
                    truck,
                    at: Vec2::new(x, y),
                    facing,
                },
                PlayerCommandArgs::Produce { building, def_id } => {
                    let def = b
                        .world
                        .data
                        .by_id
                        .get(&def_id)
                        .copied()
                        .ok_or_else(|| format!("unknown def_id: {def_id}"))?;
                    Command::Recruit { kingdom, building, def }
                }
                PlayerCommandArgs::CancelProduce { building, index } => {
                    Command::CancelRecruit { kingdom, building, index }
                }
                PlayerCommandArgs::Rally { building, x, y } => {
                    Command::SetRallyPoint { kingdom, building, at: Vec2::new(x, y) }
                }
                PlayerCommandArgs::SpecialAbility { ability, target_actor, x, y } => {
                    let target = if let Some(a) = target_actor {
                        Some(AbilityTarget::Actor(a))
                    } else if let (Some(tx), Some(ty)) = (x, y) {
                        Some(AbilityTarget::Point(Vec2::new(tx, ty)))
                    } else {
                        None
                    };
                    Command::UseAbility { kingdom, ability, target }
                }
                PlayerCommandArgs::SetFormation { orgs, formation } => {
                    Command::SetFormation { kingdom, orgs, formation }
                }
                PlayerCommandArgs::CameraLook { .. } | PlayerCommandArgs::CameraZoom { .. } | PlayerCommandArgs::UiPress { .. } => unreachable!(),
            };
            b.pending.push(cmd);
            Ok(json!({ "queued": true, "pending": b.pending.len() }))
        }
    }
}

fn build_survey(
    battle: Option<&crate::session::Battle>,
    front: Option<&crate::ui::front::Front>,
    camera: Option<&crate::camera::NativeCamera>,
    dev_mode: bool,
) -> SurveySnapshot {
    let page = front.map(|f| format!("{:?}", f.page)).unwrap_or_else(|| "None".into());
    let mut dialogs = Vec::new();
    if let Some(f) = front
        && f.options_open()
    {
        dialogs.push("options".into());
    }
    let cam_view = camera.map(|c| CameraView {
        target: [c.target.x, c.target.y, c.target.z],
        zoom: c.zoom,
        yaw: c.yaw,
        pitch: c.pitch,
    });
    let Some(b) = battle else {
        return SurveySnapshot {
            tick: 0,
            time: 0.0,
            paused: false,
            speed: 1.0,
            page,
            dialogs,
            networked: false,
            dev_enabled: dev_mode,
            local_kingdom: None,
            winner: None,
            resources: None,
            pop: None,
            camera: cam_view,
            friendly_regiments: Vec::new(),
            enemy_regiments: Vec::new(),
            buildings: Vec::new(),
            objectives: Vec::new(),
        };
    };

    let viewer = b.view_kingdom();
    let local_k = b.local_kingdom();
    let (resources, pop) = match local_k.and_then(|id| b.world.kingdoms.iter().find(|k| k.id == id)) {
        Some(k) => (
            Some(ResourceView {
                money: k.stockpile[MONEY],
                ammo: k.stockpile[AMMO],
                oil: k.stockpile[OIL],
                income_money: k.income[MONEY],
                income_ammo: k.income[AMMO],
                income_oil: k.income[OIL],
            }),
            Some(PopView { used: k.units_used, limit: k.unit_limit }),
        ),
        None => (None, None),
    };

    let mut friendly_regiments = Vec::new();
    let mut enemy_regiments = Vec::new();
    for org in &b.world.orgs {
        if !org.alive {
            continue;
        }
        let is_friendly = local_k.is_some_and(|lk| lk == org.kingdom);
        if !is_friendly && !aa_play::fog::org_visible(&b.world, org.id, viewer) {
            continue;
        }
        let def_id = b.world.data.defs.get(org.def as usize).map(|d| d.id.clone()).unwrap_or_default();
        let alive_members = org
            .members
            .iter()
            .filter(|&&id| b.world.actors.get(id as usize).is_some_and(|a| a.alive && !a.removed))
            .count();
        let rv = RegimentView {
            org_id: org.id,
            def_id,
            kingdom: org.kingdom,
            pos: [org.anchor.x, org.anchor.y],
            alive_members,
            morale: org.morale,
            experience: org.experience,
        };
        if is_friendly {
            friendly_regiments.push(rv);
        } else {
            enemy_regiments.push(rv);
        }
    }

    let mut buildings = Vec::new();
    for actor in &b.world.actors {
        if !actor.alive || actor.removed {
            continue;
        }
        let Some(def) = b.world.data.defs.get(actor.def as usize) else { continue };
        if def.class != Some(DefClass::Building) {
            continue;
        }
        let is_friendly = local_k.is_some_and(|lk| actor.kingdom == Some(lk));
        if !is_friendly && !aa_play::fog::actor_visible(&b.world, actor.id, viewer) {
            continue;
        }
        buildings.push(BuildingView {
            actor_id: actor.id,
            def_id: def.id.clone(),
            kingdom: actor.kingdom,
            friendly: is_friendly,
            pos: [actor.pos.x, actor.pos.y, actor.pos.z],
            health: actor.health,
            queue_len: actor.queue.len(),
        });
    }

    SurveySnapshot {
        tick: b.world.tick,
        time: b.world.time,
        paused: b.paused,
        speed: b.speed,
        page,
        dialogs,
        networked: b.lan.is_some(),
        dev_enabled: dev_mode,
        local_kingdom: local_k,
        winner: b.world.winner,
        resources,
        pop,
        camera: cam_view,
        friendly_regiments,
        enemy_regiments,
        buildings,
        objectives: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_speed_command_rejects_test_rates_without_changing_speed() {
        let mut world = bevy::prelude::World::new();
        let mut battle = crate::session::Battle::new(aa_play::World::empty(Default::default(), Default::default(), 71), 0);
        for requested in [4., 5., 6., 16.] {
            let action = McpToolAction::Speed { multiplier: Some(requested) };
            let result = execute_action(action, false, &mut world.commands(), Some(&mut battle), None, None);
            assert_eq!(result.is_ok(), requested == 4.);
            assert_eq!(battle.speed, 4.);
        }
    }

    #[test]
    fn parses_cli_and_env_config() {
        let stdio = parse_config(["--mcp".into()], None, false).unwrap();
        assert_eq!(stdio.transport, McpTransport::Stdio);
        assert!(!stdio.dev_mode);

        let http = parse_config(["--mcp".into(), "8765".into(), "--dev".into()], None, false).unwrap();
        assert_eq!(http.transport, McpTransport::Http("127.0.0.1:8765".parse().unwrap()));
        assert!(http.dev_mode);

        let env = parse_config(Vec::<String>::new(), Some("9001"), true).unwrap();
        assert_eq!(env.transport, McpTransport::Http("127.0.0.1:9001".parse().unwrap()));
        assert!(env.dev_mode);

        assert!(parse_config(Vec::<String>::new(), None, false).is_none());
    }

    #[test]
    fn initialize_and_tools_list_schemas() {
        let init = handle_json_rpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            false,
            &mut |_| Ok(json!({})),
        )
        .unwrap();
        assert!(init.error.is_none());
        assert_eq!(init.result.unwrap()["serverInfo"]["name"], SERVER_NAME);

        let tools_no_dev = handle_json_rpc_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            false,
            &mut |_| Ok(json!({})),
        )
        .unwrap();
        let tools_no_dev_val = tools_no_dev.result.unwrap();
        let names: Vec<&str> = tools_no_dev_val["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        for required in ["survey", "command", "advance", "pause", "speed", "screenshot"] {
            assert!(names.contains(&required), "missing tool {required}");
        }
        assert!(!names.contains(&"dev_inspect"), "dev_inspect must be hidden without --dev");

        let tools_dev = handle_json_rpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
            true,
            &mut |_| Ok(json!({})),
        )
        .unwrap();
        let tools_dev_val = tools_dev.result.unwrap();
        let dev_names: Vec<&str> = tools_dev_val["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(dev_names.contains(&"dev_inspect"));
    }

    #[test]
    fn parses_all_command_and_tool_calls_and_gates_dev() {
        let move_req = r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"command","arguments":{"action":"move","units":[{"kind":"org","id":3}],"x":12.5,"y":44.0,"attack_move":true}}}"#;
        let mut seen = None;
        let resp = handle_json_rpc_line(move_req, false, &mut |a| {
            seen = Some(a);
            Ok(json!({"queued": true}))
        })
        .unwrap();
        assert!(resp.error.is_none());
        assert_eq!(
            seen,
            Some(McpToolAction::Command(PlayerCommandArgs::Move {
                units: vec![UnitRef::Org(3)],
                x: 12.5,
                y: 44.0,
                attack_move: true,
            }))
        );

        let dev_req = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"dev_inspect","arguments":{"section":"actors"}}}"#;
        let denied = handle_json_rpc_line(dev_req, false, &mut |_| Ok(json!({}))).unwrap();
        assert_eq!(denied.error.unwrap().code, -32001);

        let allowed = handle_json_rpc_line(dev_req, true, &mut |_| Ok(json!({"ok": true}))).unwrap();
        assert!(allowed.error.is_none());

        let parse_err = handle_json_rpc_line("{not json", false, &mut |_| Ok(json!({}))).unwrap();
        assert_eq!(parse_err.error.unwrap().code, -32700);
    }

    #[test]
    fn survey_snapshot_serializes_cleanly() {
        let snap = SurveySnapshot {
            tick: 160,
            time: 10.0,
            paused: false,
            speed: 1.0,
            page: "InGame".into(),
            dialogs: vec![],
            networked: false,
            dev_enabled: false,
            local_kingdom: Some(0),
            winner: None,
            resources: Some(ResourceView {
                money: 500.0,
                ammo: 120.0,
                oil: 80.0,
                income_money: 60.0,
                income_ammo: 10.0,
                income_oil: 8.0,
            }),
            pop: Some(PopView { used: 18.0, limit: 100.0 }),
            camera: Some(CameraView { target: [10.0, 20.0, 0.0], zoom: 1.25, yaw: 0.0, pitch: 0.7 }),
            friendly_regiments: vec![RegimentView {
                org_id: 1,
                def_id: "Infantry".into(),
                kingdom: 0,
                pos: [12.0, 18.0],
                alive_members: 6,
                morale: 1.0,
                experience: 0.25,
            }],
            enemy_regiments: vec![],
            buildings: vec![],
            objectives: vec![ObjectiveView { id: "obj_1".into(), completed: false }],
        };
        let json = serde_json::to_value(&snap).unwrap();
        assert_eq!(json["tick"], 160);
        assert_eq!(json["resources"]["money"], 500.0);
        assert_eq!(json["friendly_regiments"][0]["def_id"], "Infantry");
    }

    #[test]
    fn http_transport_serves_health_and_tools_list() {
        let (tx, _rx) = mpsc::channel::<PendingRequest>();
        let bound = spawn_http_server("127.0.0.1:0".parse().unwrap(), tx, false).unwrap();

        let mut health_stream = std::net::TcpStream::connect(bound).unwrap();
        health_stream.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut health_resp = String::new();
        health_stream.read_to_string(&mut health_resp).unwrap();
        assert!(health_resp.contains("200 OK"));
        assert!(health_resp.contains(SERVER_NAME));

        let body = r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#;
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let mut rpc_stream = std::net::TcpStream::connect(bound).unwrap();
        rpc_stream.write_all(req.as_bytes()).unwrap();
        let mut rpc_resp = String::new();
        rpc_stream.read_to_string(&mut rpc_resp).unwrap();
        assert!(rpc_resp.contains("200 OK"));
        assert!(rpc_resp.contains("\"survey\""));
        assert!(rpc_resp.contains("\"screenshot\""));
    }
}
