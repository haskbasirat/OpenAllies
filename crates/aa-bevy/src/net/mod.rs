//! Multiplayer in the client: MainMenu -> `MultiplayerMenu` (`0x653780`) ->
//! `LobbyMenu` in LAN mode (`0x64AB20`, `0x648270`) -> `CreateGameDialog`
//! (`0x6EBC50`) or `JoinDirectDialog` (`0x6EC6D0`) -> the staging screen of a
//! networked session -> a battle run by `aa_netcode::lan::LanNode`.
//!
//! The session is the ported admin layer; this module is its front end, as
//! `ui/custom.rs` is the front end of an offline session. `Custom` stays the
//! staging screen's view of the session (`Custom::net_*`): on every node it is
//! rebuilt from `aa_netcode::lobby::Session`, so what a person sees and what a
//! launch builds are the replicated session's.
//!
//! The datagrams of a session go through `aa_netcode::udp::Transport`: UDP here
//! for a LAN and a direct address, and [`Lan::host_with`] / [`Lan::join_with`]
//! take any other path. Everything above it is the same.
pub mod data;
#[cfg(feature = "eos")]
pub mod eos;
#[cfg(not(feature = "eos"))]
#[path = "eos_off.rs"]
pub mod eos;
pub mod game;

use crate::session::Battle;
use crate::ui::custom::{Custom, NetRow, NetSource};
use aa_netcode::lan::registries::{self, NativeRegistries};
use aa_netcode::lan::{self, browse, descriptor as d, HostOptions, LanConfig, LanData, LanEvent, LanNode, NoWorld};
use aa_netcode::lobby::{self, LaunchSettings, Session};
use aa_netcode::session::PlayerId;
use aa_netcode::udp::Transport;
use aa_orders::payload::Field;
use aa_play::player_orders::native::{Outbox, Replay, Tables};
use aa_ui::staging::{Occupant, StagingState};
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass as C};
use bevy::log::{debug, info, warn};
use data::{text, units, Data};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The node of the session, shared between the front end and `step_battle`.
pub type SharedNode = Arc<Mutex<Option<LanNode>>>;

const LOBBY: &str = "/UI/Menus/lobby.tgi:LobbyMenu";
const MULTIPLAYER: &str = "/UI/Menus/Multiplayer.tgi:MultiplayerMenu";
const CREATE: &str = "/UI/Menus/create_game_dialog.tgi:CreateGameDialog";
const JOIN: &str = "/UI/Menus/join_direct_dialog.tgi:JoinDirectDialog";
const CREATE_ROOT: &str = "Root/CreateGameDialog";
const JOIN_ROOT: &str = "Root/JoinDirectDialog";

/// `0x653780` MultiplayerMenu (the menu's slot, Init with its three buttons).
pub fn multiplayer_menu(ui: &mut Ui) {
    ui.clear();
    aa_ui::screens::menu_backdrop(ui);
    let mut m = Widget::new(C::TopLevel, MULTIPLAYER, true);
    for (n, c) in [("MultiplayerMenuButtonLAN", "RequestLobbyLAN"), ("MultiplayerMenuButtonInternet", "RequestLobbyInternet"), ("MultiplayerMenuButtonMain", "RequestMainMenu")] {
        m.add_child(Widget::push_button(n, true, c));
    }
    aa_ui::screens::show(ui, m);
    ui.layout();
}

/// `0x64AB20` LobbyMenu in LAN mode: the children of Init `0x648270` this mode
/// shows (`0x647F00`, no-chat `0x647DC0(3)`: the browser takes the `full_` bounds
/// of the file, ChatPanel and the room list stay hidden).
pub fn lobby_menu(ui: &mut Ui) {
    ui.clear();
    aa_ui::screens::menu_backdrop(ui);
    let mut m = Widget::new(C::Interface, LOBBY, false);
    let mut logo = Widget::new(C::Decal, "GameSpyLogoDecal", false);
    logo.set_enabled(false);
    m.add_child(logo);
    let mut browser = Widget::new(C::Panel, "ServerBrowserPanel", false);
    let mut lb = Widget::composite(C::Listbox, "ServerListBox", false);
    if let Some(l) = lb.listbox_mut() {
        l.on_double = aa_ui::controls::ListCallback::Command("LobbyJoin".into());
    }
    browser.add_child(lb);
    for (idx, header) in ["PasswordButton", "ServerNameButton", "PlayersButton", "PingButton", "MapButton"].iter().enumerate() {
        let mut h = Widget::toggle_button(header, false, &format!("LobbySort {idx}"));
        h.radio_group = 1;
        browser.add_child(h);
    }
    m.add_child(browser);
    m.add_child(Widget::push_button("RefreshButton", false, "LobbyRefreshServerList"));
    let mut server_info = Widget::push_button("ServerInfoButton", false, "");
    server_info.set_enabled(false);
    m.add_child(server_info);
    let mut lan = Widget::new(C::Panel, "LANButtonsPanel", false);
    for (n, c) in [("CreateButton", "LobbyHost"), ("JoinButton", "LobbyJoin"), ("JoinDirectButton", "LobbyJoinDirect"), ("OptionsButton", "OpenOptionsMenu"), ("ExitButton", "LobbyConfirmExit")] {
        lan.add_child(Widget::push_button(n, false, c));
    }
    m.add_child(lan);
    aa_ui::screens::show(ui, m);
    // nothing to join yet: LobbyJoin 0x64A280 needs a selected game
    ui.with_widget("LobbyMenu/LANButtonsPanel/JoinButton", |w| w.set_enabled(false));
    // 0x647DC0(3): the bounds [full_L .. full_B], whose size is 719 x 662
    if let Some((w, h)) = ui.store.node(LOBBY).ok().and_then(|n| Some((full_size(&n, "full_R")?, full_size(&n, "full_B")?))) {
        ui.with_widget("LobbyMenu/ServerBrowserPanel", |p| aa_ui::geometry::set_size(p, w, h));
    }
    ui.layout();
}

/// Format a ServerBrowserPanel list row with `<SetX=...>` aligned to header buttons.
pub(super) fn browser_row(ui: &Ui, locked: bool, name: &str, players: &str, ping: &str, map: &str) -> String {
    let base = "Root/LobbyMenu/ServerBrowserPanel";
    let sx = if ui.reference.width > 0.0 { ui.screen.width as f32 / ui.reference.width } else { 1.0 };
    let l0 = ui.widget(&format!("{base}/ServerListBox")).map(|w| w.root.outer.rect.l).unwrap_or(0.0);
    let col = |btn: &str, fallback: f32| -> i32 {
        ui.widget(&format!("{base}/{btn}"))
            .map(|w| (w.root.outer.rect.l - l0).max(0.0))
            .filter(|&x| x > 1.0)
            .unwrap_or(fallback * sx)
            .round() as i32
    };
    let name_x = col("ServerNameButton", 30.0);
    let players_x = col("PlayersButton", 290.0);
    let ping_x = col("PingButton", 385.0);
    let map_x = col("MapButton", 460.0);
    let lock = if locked { "*" } else { "" };
    format!("{lock}<SetX={name_x}>{name}<SetX={players_x}>{players}<SetX={ping_x}>{ping}<SetX={map_x}>{map}")
}

/// `string full_R = +719` of the lobby's file, as a size.
fn full_size(node: &aa_ui::node::UiNode, key: &str) -> Option<f32> {
    node.string_or_empty(key).trim().trim_start_matches('+').parse().ok()
}

/// What the module asks of the front end.
pub enum Action {
    /// Keep the page (the module changed widgets).
    None,
    /// Show the staging screen of the joined or hosted session.
    Staging,
    /// Back to the lobby (a failed join, a left session).
    Lobby,
    /// A launch's world is to be built (`LanEvent::LoadWorld`).
    LoadWorld,
    /// Every peer finished its task: the battle runs.
    BeginPlay,
    /// The session ended while a battle ran: its score screen.
    SessionLost,
}

/// Makes the path of a join again: a game with a password asks, and the next
/// attempt is a new connection.
pub type TransportMaker = Box<dyn FnMut() -> aa_netcode::Result<Box<dyn Transport>> + Send + Sync>;

/// The address the person typed, being resolved (`0x6EC460`, `0x7877E0`).
struct Resolving {
    label: String,
    /// `None` until the lookup answered.
    answer: Arc<Mutex<Option<Option<SocketAddr>>>>,
}

/// The wait for a session (`0x64A350`: the box with its timeout).
struct Joining {
    /// The game as the box names it.
    label: String,
    addr: SocketAddr,
    /// UDP unless the path is another (`Lan::join_with`).
    maker: Option<TransportMaker>,
    started: std::time::Instant,
    /// UVar JoinTimeout.
    seconds: i32,
    shown: i32,
    /// Used only to distinguish the first prompt from a failed retry.
    tried_password: bool,
}

impl Joining {
    fn new(ui: &mut Ui, addr: SocketAddr, label: String, maker: Option<TransportMaker>, tried_password: bool) -> Self {
        let seconds = ui.store.node("UVars.tgi:Vars").ok().and_then(|n| n.int("JoinTimeout").ok()).unwrap_or(60);
        Self { label, addr, maker, started: std::time::Instant::now(), seconds, shown: seconds, tried_password }
    }
}

/// One row of the Multiplayer server browser (LAN or Internet) for the Modern UI.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LobbyBrowserRow {
    pub index: usize,
    pub locked: bool,
    pub name: String,
    pub players: String,
    pub ping: String,
    pub map: String,
    pub selected: bool,
}

/// The front end's side of a LAN session.
pub struct Lan {
    pub node: SharedNode,
    events: Arc<Mutex<Vec<LanEvent>>>,
    root: PathBuf,
    data: Arc<std::sync::OnceLock<Result<Arc<Data>, String>>>,
    warming: bool,
    /// The lobby's dialog on show.
    dialog: Option<&'static str>,
    /// The staging screen shows this session (rebuild on change).
    dirty: bool,
    /// Last map and rule values applied to this peer's staging screen.
    source: Option<(NetSource, Vec<lobby::WorldRule>)>,
    /// A battle is linked to the node.
    pub in_battle: bool,
    pub local_name: String,
    /// The file the digest of every world tick goes to (`AA_LAN_DIGEST`).
    digest_path: Option<PathBuf>,
    resolving: Option<Resolving>,
    joining: Option<Joining>,
    /// The LAN list, while the lobby is open.
    browser: Option<browse::Browser>,
    /// Active server browser sort column (0=password, 1=name, 2=players, 3=ping, 4=map) and direction.
    pub(super) sort_col: usize,
    pub(super) sort_asc: bool,
    /// A password box is open. Keep the destination and pause the join timer.
    asking_password: bool,
    /// The Internet button's side (`eos.rs`).
    online: eos::Online,
}

/// `Lan` needs `Send` for the front end's resource: everything it holds is.
struct ArcData(Arc<Data>);
impl LanData for ArcData {
    fn registries(&self) -> &NativeRegistries {
        self.0.registries()
    }
    fn random_map_config(&self, key: &[u16]) -> Option<Vec<u16>> {
        self.0.random_map_config(key)
    }
    fn scenario(&self, key: &[u16]) -> Option<Vec<u16>> {
        self.0.scenario(key)
    }
    fn format(&self, key: &str, args: &[Vec<u16>]) -> Vec<u16> {
        self.0.format(key, args)
    }
    fn countdown_time(&self) -> i32 {
        self.0.countdown_time()
    }
    fn nation_factions(&self, nation: &[u16]) -> aa_netcode::Result<Vec<Vec<u16>>> {
        self.0.nation_factions(nation)
    }
    fn speed_settings(&self) -> aa_runtime::simulation::SpeedSettings {
        self.0.speed_settings()
    }
    fn kingdom_open(&self, session: &Session, record: usize) -> Option<bool> {
        self.0.kingdom_open(session, record)
    }
    fn rmc_header(&self, rmc: &[u16]) -> Option<lobby::MapHeader> {
        self.0.rmc_header(rmc)
    }
    fn transfer_source(&self, name: &std::path::Path) -> Option<std::path::PathBuf> {
        self.0.transfer_source(name)
    }
    fn profile_directory(&self) -> Option<Vec<u16>> {
        self.0.profile_directory()
    }
    fn map_lookup(&self, file: &[u16]) -> aa_netcode::lan::transfer::MapLookup {
        self.0.map_lookup(file)
    }
}

/// [0xB36530]+8 of the stock v14 data, as the original sent it in a Connect
/// (research/phase8-net/README.txt section 13). The function that computes it
/// is not ported: other data has another value, and an original peer refuses it.
const STOCK_DATA_CHECKSUM: u32 = 170_871_826;

/// 0x5AF810: `"%s %x"` of each depot in load order, the word at +26 of an archive
/// header, 0 for the loose folder (as the original sent it: `Data.rwd e1e2d0c9
/// data/ 0 Music.rwd 2e37de23`).
fn depot_checksums(game_root: &std::path::Path) -> String {
    let word = |name: &str| -> u32 {
        use std::io::Read;
        let mut header = [0u8; 30];
        match std::fs::File::open(game_root.join(name)).and_then(|mut f| f.read_exact(&mut header)) {
            Ok(()) => u32::from_le_bytes([header[26], header[27], header[28], header[29]]),
            Err(_) => 0,
        }
    };
    format!("Data.rwd {:x} data/ 0 Music.rwd {:x}", word("Data.rwd"), word("Music.rwd"))
}

fn player_serial() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1)
}

impl Lan {
    pub fn new(root: PathBuf) -> Self {
        Self {
            node: Default::default(),
            events: Default::default(),
            root,
            data: Default::default(),
            warming: false,
            dialog: None,
            dirty: false,
            source: None,
            in_battle: false,
            local_name: String::new(),
            digest_path: std::env::var_os("AA_LAN_DIGEST").map(PathBuf::from),
            resolving: None,
            joining: None,
            browser: None,
            sort_col: 1,
            sort_asc: true,
            asking_password: false,
            online: Default::default(),
        }
    }

    /// A session exists.
    pub fn active(&self) -> bool {
        self.node.lock().is_ok_and(|n| n.is_some())
    }

    pub fn is_internet(&self) -> bool {
        self.online.is_internet()
    }

    pub fn active_dialog(&self) -> Option<&'static str> {
        self.dialog
    }

    pub fn lobby_sort(&self) -> (usize, bool) {
        (self.sort_col, self.sort_asc)
    }

    pub fn is_host(&self) -> bool {
        self.node.lock().is_ok_and(|n| n.as_ref().is_some_and(|n| n.role() == lan::Role::Host))
    }

    pub fn lobby_rows(&self, ui: &Ui) -> Vec<LobbyBrowserRow> {
        let selected = ui.listbox_selected(SERVER_LIST);
        if self.online.is_internet() {
            let rows = self.online.internet_rows();
            if !rows.is_empty() {
                return rows
                    .into_iter()
                    .enumerate()
                    .map(|(index, (locked, name, players, ping, map))| LobbyBrowserRow {
                        index,
                        locked,
                        name,
                        players,
                        ping,
                        map,
                        selected: selected == Some(index),
                    })
                    .collect();
            }
        } else if let Some(b) = &self.browser
            && !b.games.is_empty()
        {
            return b
                .games
                .iter()
                .enumerate()
                .map(|(index, g)| LobbyBrowserRow {
                    index,
                    locked: g.info.password,
                    name: g.info.name.clone(),
                    players: format!("{}/{}", g.info.players, g.info.max_players),
                    ping: format!("{}", g.ping_ms),
                    map: g.info.map.clone(),
                    selected: selected == Some(index),
                })
                .collect();
        }
        // Fallback to whatever rows are already loaded in SERVER_LIST.
        ui.listbox_entries(SERVER_LIST)
            .iter()
            .enumerate()
            .map(|(index, e)| LobbyBrowserRow {
                index,
                locked: false,
                name: e.text.clone(),
                players: String::new(),
                ping: String::new(),
                map: String::new(),
                selected: selected == Some(index),
            })
            .collect()
    }

    pub fn select_lobby_row(&mut self, ui: &mut Ui, index: usize) {
        ui.listbox_select(SERVER_LIST, index, false);
        ui.with_widget("LobbyMenu/LANButtonsPanel/JoinButton", |w| w.set_enabled(true));
        ui.with_widget("LobbyMenu/InternetButtonsPanel/JoinButton", |w| w.set_enabled(true));
        ui.layout();
    }

    fn game_root(&self) -> PathBuf {
        self.root.parent().map_or_else(|| self.root.clone(), PathBuf::from)
    }

    /// The registries and maps of a session, in the background from the moment
    /// the multiplayer menu opens (`RequestMultiplayer`).
    pub fn warm(&mut self, ui: &Ui, custom: &mut Custom) {
        if self.warming || custom.warming() {
            return;
        }
        self.warming = true;
        let root = self.game_root();
        let slot = self.data.clone();
        let store = ui.store.root.clone();
        let strings = ui.strings.clone();
        let countdown = ui.avars.get("LaunchCountdownTime").and_then(|v| aa_ui::node::unquote(v).trim().parse().ok()).unwrap_or(5);
        let game = data::GameParts::of(custom.game_data(ui));
        let maps = custom.map_loader(store.clone());
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let cache = crate::session::own_profile().map(|p| p.join("lan-registries.json"));
            let reg = match NativeRegistries::load_runtime(&root, cache.as_deref()) {
                Ok(r) => r,
                Err(e) => {
                    warn!("lan: the registries did not load: {e}");
                    let _ = slot.set(Err(e.to_string()));
                    return;
                }
            };
            let maps = maps();
            let rules = crate::preload::game_data(&root).ok();
            let rule = |name: &str, default: f32| rules.as_ref().and_then(|d| d.rule_ci(name)).unwrap_or(default);
            let data = Data::new(reg, game, &maps, store, strings, countdown, rule, units(&depot_checksums(&root)));
            info!("lan: session data prepared in {} ms", started.elapsed().as_millis());
            let _ = slot.set(Ok(data));
        });
    }

    pub fn preparation(&self) -> Option<Result<(), &str>> {
        self.data.get().map(|ready| ready.as_ref().map(|_| ()).map_err(String::as_str))
    }

    fn session_data(&self) -> Option<Arc<Data>> {
        self.data.get()?.as_ref().ok().cloned()
    }

    fn config(&self, ui: &Ui, data: &Data, password: Vec<u16>) -> LanConfig {
        // These are the same AVars_version and AVars_AA values already
        // loaded by the UI. Opening the archive here rehashes all of Data.rwd
        // on the render thread every time the player connects or hosts.
        let avar = |key| units(&ui.avars.get(key).map(aa_ui::node::unquote).unwrap_or_default());
        LanConfig {
            name: units(&self.local_name),
            password,
            version: avar("Version"),
            build: avar("ApplicationIDS"),
            data_checksum: STOCK_DATA_CHECKSUM,
            depot_checksums: data.depot_checksums.clone(),
            mods: Vec::new(),
            player_id: PlayerId { name: units(&self.local_name), serial: player_serial(), a: 0, b: 0, c: 0 },
        }
    }

    /// A lobby command; `None` when it is not one of the lobby's.
    pub fn lobby_command(&mut self, ui: &mut Ui, custom: &mut Custom, cmd: &str) -> Option<Action> {
        // the Internet button and its lobby (`eos.rs`)
        if let Some(action) = self.online_command(ui, cmd) {
            return Some(action);
        }
        match cmd {
            "RequestLobbyLAN" => {
                self.dialog = None;
                return Some(Action::Lobby);
            }
            // 0x64A6E0: ui_lobby_confirm_exit with LobbyExit
            "LobbyConfirmExit" => {
                let text = ui.strings.resolve("#ui_lobby_confirm_exit");
                let (ok, cancel) = (ui.strings.resolve("#button_ok"), ui.strings.resolve("#button_cancel"));
                ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, "LobbyExit".into()), (cancel, String::new())] });
                return Some(Action::None);
            }
            // 0x64A6E0 -> LobbyExit: the lobby closes, and its list
            "LobbyExit" => {
                self.browser = None;
                return None;
            }
            // 0x6F40C0: the list starts again
            "LobbyRefreshServerList" => {
                ui.listbox_clear(SERVER_LIST);
                ui.with_widget("LobbyMenu/LANButtonsPanel/JoinButton", |w| w.set_enabled(false));
                if let Some(b) = &mut self.browser {
                    b.refresh();
                }
                return Some(Action::None);
            }
            c if c.starts_with("LobbySort ") => {
                if let Ok(col) = c["LobbySort ".len()..].trim().parse::<usize>() {
                    if self.sort_col == col {
                        self.sort_asc = !self.sort_asc;
                    } else {
                        self.sort_col = col;
                        self.sort_asc = true;
                    }
                    self.rebuild_lan_rows(ui);
                    #[cfg(feature = "eos")]
                    self.rebuild_online_rows(ui);
                }
                return Some(Action::None);
            }
            // 0x64A280: the selected game; 0x64A280 asks for one without a selection
            "LobbyJoin" => return Some(self.join_selected(ui)),
            // 0x75D460 RequestCancelJoin, the box's button and its timeout
            "LobbyCancelJoin" => {
                self.cancel_join();
                return Some(Action::None);
            }
            // 0x414C84: the password box's answer
            c if c.starts_with("ServerPassword ") => {
                let value = c["ServerPassword ".len()..].trim();
                let password = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(value);
                return Some(self.retry_with_password(ui, password.to_string()));
            }
            // 0x6471B0: CreateGameDialog
            "LobbyHost" => {
                self.open_create(ui);
                return Some(Action::None);
            }
            "LobbyJoinDirect" => {
                self.open_join(ui);
                return Some(Action::None);
            }
            "CreateGameCancel" => {
                self.close_dialog(ui);
                return Some(Action::None);
            }
            // 0x6EC640 (the box of 0x6EC460 too): the dialog closes, and the
            // answer of the name's lookup finds nobody waiting
            "JoinDirectCancel" => {
                self.resolving = None;
                self.close_dialog(ui);
                return Some(Action::None);
            }
            "CreateGameCreate" => return Some(self.create(ui, custom)),
            "JoinDirectJoin" => return Some(self.join(ui)),
            _ => {}
        }
        None
    }

    fn close_dialog(&mut self, ui: &mut Ui) {
        if let Some(name) = self.dialog.take() {
            ui.disconnect(name);
            ui.layout();
        }
    }

    /// `0x6EAFD0` CreateGameDialog: name, password, maximum players, observers.
    fn open_create(&mut self, ui: &mut Ui) {
        self.close_dialog(ui);
        let mut d = Widget::new(C::TopLevel, CREATE, true);
        for label in ["GameNameLabel", "PasswordLabel", "MaxPlayersLabel", "AllowObserversLabel"] {
            d.add_child(Widget::new(C::Label, label, false));
        }
        d.add_child(Widget::composite(C::Editbox, "GameNameEditbox", false));
        d.add_child(Widget::composite(C::Editbox, "PasswordEditbox", false));
        d.add_child(Widget::composite(C::DropDown, "MaxPlayersDropDown", false));
        d.add_child(Widget::toggle_button("AllowObserversToggle", false, ""));
        d.add_child(Widget::push_button("CreateButton", false, "CreateGameCreate"));
        d.add_child(Widget::push_button("CancelButton", false, "CreateGameCancel"));
        aa_ui::screens::show(ui, d);
        self.dialog = Some("CreateGameDialog");
        // 0x6EB530: ui_lobby_default_game_name with the profile's nickname
        let name = ui.strings.format("ui_lobby_default_game_name|s", &[&self.local_name]);
        ui.editbox_set_text(&format!("{CREATE_ROOT}/GameNameEditbox"), &name);
        let list = format!("{CREATE_ROOT}/MaxPlayersDropDown");
        let lo = ui.avars.float("MultiplayerMinNumPlayers").unwrap_or(2.0) as i32;
        let hi = ui.avars.float("MultiplayerMaxNumPlayers").unwrap_or(12.0) as i32;
        for n in lo..=hi {
            ui.listbox_add(&format!("{list}/Listbox"), &n.to_string(), &n.to_string());
        }
        ui.dropdown_select(&list, (hi - lo).max(0) as usize);
        ui.layout();
    }

    /// `0x6EC060` JoinDirectDialog: address and port (HostPortDefault).
    fn open_join(&mut self, ui: &mut Ui) {
        self.close_dialog(ui);
        let mut d = Widget::new(C::TopLevel, JOIN, true);
        d.add_child(Widget::new(C::Label, "IPLabel", false));
        d.add_child(Widget::composite(C::Editbox, "IPEditbox", false));
        d.add_child(Widget::new(C::Label, "PortLabel", false));
        d.add_child(Widget::composite(C::Editbox, "PortEditbox", false));
        d.add_child(Widget::push_button("JoinButton", false, "JoinDirectJoin"));
        d.add_child(Widget::push_button("CancelButton", false, "JoinDirectCancel"));
        aa_ui::screens::show(ui, d);
        self.dialog = Some("JoinDirectDialog");
        let port = ui.avars.float("HostPortDefault").map_or(lan::HOST_PORT_DEFAULT, |p| p as u16);
        ui.editbox_set_text(&format!("{JOIN_ROOT}/PortEditbox"), &port.to_string());
        ui.layout();
    }

    /// `0x6EBAB0` -> `0x6EB960` -> `0x651720` (TGC_AdminNode::Host 0x75AEE0): the
    /// session staging the multiplayer default (RestoreLaunchSettings 0x77A000,
    /// fresh profile): RMC `StagingMultiPlayerDefaultRMCIds`, its size and team
    /// format.
    fn create(&mut self, ui: &mut Ui, custom: &mut Custom) -> Action {
        let Some(data) = self.session_data() else {
            warn!("lan: no session data");
            return Action::None;
        };
        let name = ui.editbox_text(&format!("{CREATE_ROOT}/GameNameEditbox")).unwrap_or_default();
        let password = ui.editbox_text(&format!("{CREATE_ROOT}/PasswordEditbox")).unwrap_or_default();
        let list = format!("{CREATE_ROOT}/MaxPlayersDropDown");
        let max = ui.listbox_selected(&format!("{list}/Listbox")).and_then(|s| ui.listbox_entries(&format!("{list}/Listbox")).get(s).and_then(|e| e.param.parse().ok())).unwrap_or(ui.avars.float("MultiplayerMaxNumPlayers").unwrap_or(12.0) as i32);
        let observers = ui.widget(&format!("{CREATE_ROOT}/AllowObserversToggle")).is_some_and(|t| t.flags & aa_ui::state::widget_flag::SELECTED != 0);
        self.close_dialog(ui);
        let rmc = ui.avars.get("StagingMultiPlayerDefaultRMCIds").map(aa_ui::node::unquote).unwrap_or_default();
        let w = ui.avars.float("StagingMultiPlayerDefaultRMCWidth").unwrap_or(384.0);
        let h = ui.avars.float("StagingMultiPlayerDefaultRMCHeight").unwrap_or(384.0);
        let format = ui.avars.get("StagingMultiPlayerDefaultRMCTeamConfig").map(aa_ui::node::unquote).unwrap_or_default();
        let mut launch = LaunchSettings { mode: 0, game_type: 2, field_0c: 1, random_map: Some(units(&rmc)), ..Default::default() };
        launch.map_random.header = data.rmc_header(&units(&rmc)).unwrap_or_default();
        launch.map_random.size_x = w as u32;
        launch.map_random.size_y = h as u32;
        launch.state.field_10 = 1;
        launch.state.field_18 = 4;
        launch.state.field_1c = 1;
        let port = ui.avars.float("HostPortDefault").map_or(lan::HOST_PORT_DEFAULT, |p| p as u16);
        let tries = ui.avars.float("NetworkNumPortsToTry").map_or(lan::PORTS_TO_TRY, |p| p as u16);
        // 0.0.0.0 natively; AA_LAN_BIND keeps a test on this machine
        let bind = std::env::var("AA_LAN_BIND").ok().and_then(|b| b.parse().ok()).unwrap_or(Ipv4Addr::UNSPECIFIED);
        let options = HostOptions {
            game_name: units(&name),
            password: units(&password),
            max_players: max,
            allow_observers: observers,
            port,
            ports_to_try: tries,
            bind,
        };
        let config = self.config(ui, &data, Vec::new());
        match LanNode::host(&config, &options, launch, Box::new(ArcData(data.clone()))) {
            Ok(node) => self.hosted(node, &format),
            Err(e) => {
                // 0x75B00B: no port of the range bound
                let text = ui.strings.format("networking_unable_to_bind|d", &[&port.to_string()]);
                warn!("lan: host failed: {e}");
                box_ok(ui, text);
                Action::None
            }
        }
    }

    fn hosted(&mut self, mut node: LanNode, format: &str) -> Action {
        info!("lan: hosting on {:?}", node.local_addr());
        if !format.is_empty() {
            let _ = node.request(d::SET_TEAMS_REQUEST, &[Field::Text(units(format))]);
        }
        if let Ok(mut n) = self.node.lock() {
            *n = Some(node);
        }
        self.browser = None;
        self.dirty = true;
        self.source = None;
        Action::Staging
    }

    /// The name and password of a host on another path come from that path's
    /// lobby; everything else is [`Self::create`]'s. The staging opens on the
    /// action this returns (`Front::lan_action`, `Action::Staging`).
    pub fn host_with(&mut self, ui: &mut Ui, transport: Box<dyn Transport>, game_name: &str, password: &str, max_players: i32, allow_observers: bool) -> Result<Action, String> {
        let data = self.session_data().ok_or("no session data")?;
        let rmc = ui.avars.get("StagingMultiPlayerDefaultRMCIds").map(aa_ui::node::unquote).unwrap_or_default();
        let w = ui.avars.float("StagingMultiPlayerDefaultRMCWidth").unwrap_or(384.0);
        let h = ui.avars.float("StagingMultiPlayerDefaultRMCHeight").unwrap_or(384.0);
        let format = ui.avars.get("StagingMultiPlayerDefaultRMCTeamConfig").map(aa_ui::node::unquote).unwrap_or_default();
        let mut launch = LaunchSettings { mode: 0, game_type: 2, field_0c: 1, random_map: Some(units(&rmc)), ..Default::default() };
        launch.map_random.header = data.rmc_header(&units(&rmc)).unwrap_or_default();
        launch.map_random.size_x = w as u32;
        launch.map_random.size_y = h as u32;
        launch.state.field_10 = 1;
        launch.state.field_18 = 4;
        launch.state.field_1c = 1;
        let options = HostOptions { game_name: units(game_name), password: units(password), max_players, allow_observers, port: 0, ports_to_try: 0, bind: Ipv4Addr::UNSPECIFIED };
        let config = self.config(ui, &data, Vec::new());
        let node = LanNode::host_on(transport, &config, &options, launch, Box::new(ArcData(data))).map_err(|e| e.to_string())?;
        Ok(self.hosted(node, &format))
    }

    /// `0x6EC460`: the box "Resolving address for %s" while the address is looked
    /// up (`0x7877E0` on GameSpy's thread); `0x6EC8B0` has the answer in [`Self::pump`].
    fn join(&mut self, ui: &mut Ui) -> Action {
        let address = ui.editbox_text(&format!("{JOIN_ROOT}/IPEditbox")).unwrap_or_default().trim().to_string();
        let port = ui.editbox_text(&format!("{JOIN_ROOT}/PortEditbox")).and_then(|p| p.trim().parse::<u16>().ok()).unwrap_or(lan::HOST_PORT_DEFAULT);
        self.close_dialog(ui);
        let text = ui.strings.format("ui_lobby_join_direct_resolve|s", &[&address]);
        let cancel = ui.strings.resolve("#button_cancel");
        ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(cancel, "JoinDirectCancel".into())] });
        let answer: Arc<Mutex<Option<Option<SocketAddr>>>> = Default::default();
        let tell = answer.clone();
        let name = address.clone();
        std::thread::spawn(move || {
            // The network layer is IPv4 (the original's 0x781F30).
            let found = (name.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.find(SocketAddr::is_ipv4));
            if let Ok(mut t) = tell.lock() {
                *t = Some(found);
            }
        });
        self.resolving = Some(Resolving { label: address, answer });
        Action::None
    }

    /// `0x64A280`: the selected game of the list (`0x6523C0`). The game's name
    /// goes in the box.
    fn join_selected(&mut self, ui: &mut Ui) -> Action {
        let entries = ui.listbox_entries(SERVER_LIST);
        let Some(game) = ui.listbox_selected(SERVER_LIST).and_then(|s| entries.get(s)).and_then(|e| {
            self.browser.as_ref()?.games.iter().find(|g| g.address.to_string() == e.param)
        }) else {
            let text = ui.strings.resolve("#ui_lobby_select_server");
            box_ok(ui, text);
            return Action::None;
        };
        self.join_with(ui, None, game.address, game.info.name.clone(), game.info.password)
    }

    /// `0x651A10` / `0x6523C0`: TGC_AdminNode::RequestJoin 0x75D390 and the box
    /// `0x64A350`.
    fn start_join(&mut self, ui: &mut Ui, addr: SocketAddr, label: String, mut maker: Option<TransportMaker>, password: String) -> Action {
        let Some(data) = self.session_data() else {
            warn!("lan: no session data");
            return Action::None;
        };
        let config = self.config(ui, &data, units(&password));
        let node = match maker.as_mut() {
            Some(make) => make().and_then(|t| LanNode::join_on(t, &config, addr, Box::new(ArcData(data)))),
            None => LanNode::join(&config, addr, Box::new(ArcData(data))),
        };
        match node {
            Ok(node) => {
                info!("lan: joining {addr}");
                if let Ok(mut n) = self.node.lock() {
                    *n = Some(node);
                }
                // Keep the browser and selection for Cancel, timeout or a password retry.
                self.dirty = true;
                self.source = None;
                let joining = Joining::new(ui, addr, label, maker, !password.is_empty());
                let text = joining_text(ui, &joining.label, joining.seconds);
                let cancel = ui.strings.resolve("#button_cancel");
                ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(cancel, "LobbyCancelJoin".into())] });
                self.joining = Some(joining);
            }
            Err(e) => {
                warn!("lan: join failed: {e}");
                let text = ui.strings.resolve("#ui_lobby_connect_failed");
                box_ok(ui, text);
            }
        }
        Action::None
    }

    /// Join a listed LAN or Internet game. When it advertised a password, wait
    /// for it before sending anything to the host at this fixed address.
    fn join_with(&mut self, ui: &mut Ui, maker: Option<TransportMaker>, addr: SocketAddr, label: String, password_required: bool) -> Action {
        if password_required {
            self.joining = Some(Joining::new(ui, addr, label, maker, false));
            self.prompt_password(ui);
            return Action::None;
        }
        self.start_join(ui, addr, label, maker, String::new())
    }

    fn prompt_password(&mut self, ui: &mut Ui) {
        let tried = self.joining.as_ref().is_some_and(|j| j.tried_password);
        let key = if tried { "#networking_disconnect_prompt_incorrect_password" } else { "#networking_disconnect_prompt_password" };
        let text = ui.strings.resolve(key);
        let (ok, cancel) = (ui.strings.resolve("#button_ok"), ui.strings.resolve("#button_cancel"));
        self.asking_password = true;
        ui.show_prompt_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, "ServerPassword \"%s\"".into()), (cancel, "LobbyCancelJoin".into())] }, "");
    }

    /// 0x75D460: the node leaves, the box is gone by then.
    fn cancel_join(&mut self) {
        self.joining = None;
        self.asking_password = false;
        self.with_node(LanNode::leave);
        // nothing was joined: nothing is left to tell the host for long
        if let Ok(mut n) = self.node.lock()
            && n.as_ref().is_some_and(|node| !node.joined())
        {
            *n = None;
        }
    }

    fn retry_with_password(&mut self, ui: &mut Ui, password: String) -> Action {
        if !self.asking_password {
            return Action::None;
        }
        if password.is_empty() {
            self.prompt_password(ui);
            return Action::None;
        }
        self.asking_password = false;
        let Some(j) = self.joining.take() else { return Action::None };
        self.start_join(ui, j.addr, j.label, j.maker, password)
    }

    /// The lobby came up (Activate `0x6495F0`): the list asks (`0x6F40C0(1)`),
    /// and the first time, a nickname (`+0x200 = !profile+0x28`, `0x649475`).
    pub fn lobby_shown(&mut self, ui: &mut Ui, first_time: bool) {
        // AA_LAN_BROWSE=127.0.0.1 keeps a test on this machine
        let broadcast = match std::env::var("AA_LAN_BROWSE").ok().and_then(|b| b.parse::<Ipv4Addr>().ok()) {
            Some(ip) if ip.is_loopback() => None,
            Some(ip) => Some(ip),
            None => Some(Ipv4Addr::BROADCAST),
        };
        match browse::Browser::new(broadcast) {
            Ok(b) => self.browser = Some(b),
            Err(e) => warn!("lan: the game list: {e}"),
        }
        if first_time {
            let text = ui.strings.resolve("#ui_lobby_prompt_lan_nickname");
            let (ok, cancel) = (ui.strings.resolve("#button_ok"), ui.strings.resolve("#button_cancel"));
            let name = self.local_name.clone();
            let cmd = "LobbySetLANNickname \"%s\"".to_string();
            ui.show_prompt_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, cmd), (cancel, String::new())] }, &name);
        }
    }

    fn rebuild_lan_rows(&mut self, ui: &mut Ui) {
        let Some(b) = &mut self.browser else { return };
        let keep = ui.listbox_selected(SERVER_LIST).and_then(|s| ui.listbox_entries(SERVER_LIST).get(s).map(|e| e.param.clone()));
        let col = self.sort_col;
        let asc = self.sort_asc;
        b.games.sort_by(|a, b| {
            let ord = match col {
                0 => a.info.password.cmp(&b.info.password),
                2 => a.info.players.cmp(&b.info.players).then(a.info.max_players.cmp(&b.info.max_players)),
                3 => a.ping_ms.cmp(&b.ping_ms),
                4 => a.info.map.to_ascii_lowercase().cmp(&b.info.map.to_ascii_lowercase()),
                _ => a.info.name.to_ascii_lowercase().cmp(&b.info.name.to_ascii_lowercase()),
            };
            if asc { ord } else { ord.reverse() }
        });
        ui.listbox_clear(SERVER_LIST);
        for (i, g) in b.games.iter().enumerate() {
            let players = format!("{}/{}", g.info.players, g.info.max_players);
            let ping = format!("{}", g.ping_ms);
            let row = browser_row(ui, g.info.password, &g.info.name, &players, &ping, &g.info.map);
            ui.listbox_add(SERVER_LIST, &row, &g.address.to_string());
            if keep.as_deref() == Some(&*g.address.to_string()) {
                ui.listbox_select(SERVER_LIST, i, false);
            }
        }
        ui.layout();
    }

    /// One frame of the lobby: the list's answers, the address being looked up,
    /// the box of a join.
    fn lobby_frame(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        // Update 0x649380: Join only with a selected game (0x6F3930)
        if self.browser.is_some() {
            let selected = ui.listbox_selected(SERVER_LIST).is_some();
            let mut changed = false;
            ui.with_widget("LobbyMenu/LANButtonsPanel/JoinButton", |w| {
                if (w.flags & aa_ui::state::widget_flag::ENABLED != 0) != selected {
                    w.set_enabled(selected);
                    changed = true;
                }
            });
            if changed {
                ui.layout();
            }
        }
        if self.joining.is_none()
            && let Some(b) = &mut self.browser
            && b.pump()
        {
            self.rebuild_lan_rows(ui);
        }
        if let Some(r) = &self.resolving
            && let Some(found) = r.answer.lock().ok().and_then(|mut a| a.take())
        {
            let label = r.label.clone();
            self.resolving = None;
            ui.close_message_box();
            match found {
                // 0x6EC8B0: the address as the box says it, inet_ntoa of the answer
                Some(addr) => actions.push(self.start_join(ui, addr, addr.ip().to_string(), None, String::new())),
                None => {
                    let text = ui.strings.format("ui_lobby_join_direct_failed|s", &[&label]);
                    box_ok(ui, text);
                }
            }
        }
        if !self.asking_password
            && let Some(j) = &mut self.joining
        {
            let left = j.seconds - j.started.elapsed().as_secs() as i32;
            if left <= 0 {
                self.cancel_join();
                let text = ui.strings.resolve("#ui_lobby_connect_failed");
                box_ok(ui, text);
            } else if left != j.shown {
                j.shown = left;
                let text = joining_text(ui, &j.label, left);
                ui.set_message_box_text(&text);
            }
        }
    }

    /// The staging commands of a networked session; `None` passes it on to
    /// `Custom` (dialogs, the exit box).
    pub fn staging_command(&mut self, ui: &mut Ui, custom: &mut Custom, cmd: &str, widget: &str) -> Option<Action> {
        if matches!(cmd, "ChatToggleWhisper" | "StagingWhisper") || cmd.starts_with("ChatOpenPlayer ") {
            // A double/right click also requests a whisper. Leave no active
            // channel until the player explicitly picks All or Team.
            select_chat_scope(ui, "");
            send_message(ui, "Whisper is unavailable. Select All or Team to send.");
            return Some(Action::None);
        }
        if cmd == "StagingReady" || cmd.starts_with("StagingReady ") {
            // The two no_auto_toggle buttons dispatch the literal "%d".
            // Base their next state on the server-confirmed status.
            self.with_node(|node| {
                let Some(me) = node.local_player() else { return };
                let Some(player) = node.session().players.iter().find(|p| p.id == me) else { return };
                let Some(on) = ready_choice(cmd, player.status) else { return };
                let _ = node.request(d::SET_READY_REQUEST, &[Field::Player(me), Field::Uint { width: 32, value: u32::from(on) }]);
            });
            return Some(Action::None);
        }
        match cmd {
            "StagingAbortLaunch" => {
                self.with_node(|node| {
                    let _ = node.request(d::STOP_COUNTDOWN_REQUEST, &[]);
                });
                return Some(Action::None);
            }
            // 0x69D6C0 MoveHere: this player into the slot's kingdom
            _ if matches!(cmd, "StagingMoveHere" | "StagingMoveToTeam" | "StagingMoveToObserver") || cmd.starts_with("StagingMoveToTeam ") => {
                let target = match cmd {
                    "StagingMoveToObserver" => Some(String::new()),
                    _ if cmd.starts_with("StagingMoveToTeam") => custom.net_team_seat(cmd),
                    _ => custom.selected_net_slot_ids().or_else(|| custom.net_slot_ids(ui, widget)),
                };
                if let Some(ids) = target {
                    self.with_node(|node| {
                        if let Some(me) = node.local_player() && (!ids.is_empty() || node.session().options.allow_observers) {
                            let _ = node.request(d::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(me), Field::Text(units(&ids))]);
                        }
                    });
                }
                return Some(Action::None);
            }
            "StagingKick" | "StagingSwapWithAI" => {
                let kingdom = custom.selected_net_slot_ids();
                let observer = custom.selected_net_observer();
                self.with_node(|node| {
                    let Some(me) = node.local_player() else { return };
                    let people = &node.session().players;
                    let selected = if let Some(ids) = &kingdom {
                        people.iter().find(|p| text(&p.kingdom).eq_ignore_ascii_case(ids))
                    } else {
                        observer.and_then(|i| people.iter().filter(|p| !p.ai && !p.film && p.kingdom.is_empty()).nth(i))
                    };
                    let Some((id, ai)) = selected.map(|p| (p.id, p.ai)) else { return };
                    if cmd == "StagingSwapWithAI" && ai {
                        let _ = node.request(d::SWAP_PLAYER_KINGDOMS_REQUEST, &[Field::Player(me), Field::Player(id)]);
                    } else if cmd == "StagingKick" && node.role() == lan::Role::Host && id != me {
                        if ai {
                            // Releasing an AI removes it without disconnecting its owner.
                            let _ = node.request(d::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(id), Field::Text(Vec::new())]);
                        } else {
                            let _ = node.request(d::KICK_PLAYER_REQUEST, &[Field::Player(id)]);
                        }
                    }
                });
                return Some(Action::None);
            }
            "ChatToggleAll" | "ChatToggleTeam" => {
                // The original's radio buttons have switched already; the Modern lobby sends only the command.
                select_chat_scope(ui, if cmd == "ChatToggleTeam" { "TeamToggle" } else { "AllToggle" });
                ui.focus_editbox(STAGING_EDIT);
                return Some(Action::None);
            }
            "ChatMessage" => {
                let line = ui.editbox_text(STAGING_EDIT).unwrap_or_default();
                if !line.trim().is_empty() {
                    let Some(kind) = staging_chat_scope(ui) else {
                        send_message(ui, "Message not sent. Select All or Team.");
                        return Some(Action::None);
                    };
                    let mut sent = false;
                    self.with_node(|node| {
                        if kind == d::TEAM_CHAT_REQUEST {
                            let Some(me) = node.session().players.iter().find(|p| Some(p.id) == node.local_player()) else { return };
                            if !me.kingdom.is_empty() && !StagingFrame(custom).same_team(node.session(), me.id, me.id) {
                                return;
                            }
                        }
                        sent = matches!(node.request(kind, &[Field::Uint { width: 32, value: 0 }, Field::Uint { width: 32, value: 0 }, Field::Text(units(&line))]), Ok(true));
                    });
                    if sent {
                        ui.editbox_set_text(STAGING_EDIT, "");
                    } else {
                        send_message(ui, "Message not sent. Check your team and connection.");
                    }
                }
                return Some(Action::None);
            }
            _ => {}
        }
        if let Some(name) = cmd.strip_prefix("StagingSetPlayerName ") {
            let name = name.trim().trim_matches('"').trim();
            if !name.is_empty() {
                self.with_node(|node| {
                    if let Some(me) = node.local_player() {
                        let _ = node.request(d::SET_PLAYER_NAME_REQUEST, &[Field::Player(me), Field::Text(units(name))]);
                    }
                });
            }
            return Some(Action::None);
        }
        if let Some(arg) = cmd.strip_prefix("StagingSelectSAI ") {
            // 0x69CDC0: an AI in the slot (TGC_CreateExplicitAIOrder), `_open`
            // takes its kingdom, and 0x7744C0 destroys an AI without one
            let arg = arg.trim().trim_matches('"').to_string();
            if let Some(ids) = custom.net_slot_ids(ui, widget) {
                let game = custom.game_data(ui);
                let sai = game.sais.iter().find(|s| s.ids.eq_ignore_ascii_case(&arg) && s.selectable);
                let nation = sai.and_then(|s| s.nation.as_deref()).and_then(|id| game.nation(id));
                let faction = sai.and_then(|s| s.faction.as_deref());
                if arg != "_open" && arg != "_random" && sai.is_none() {
                    return Some(Action::None);
                }
                self.with_node(|node| {
                    let session = node.session();
                    let holder = session.players.iter().find(|p| text(&p.kingdom).eq_ignore_ascii_case(&ids)).map(|p| (p.id, p.ai));
                    if arg == "_open" {
                        if let Some((id, true)) = holder {
                            let _ = node.request(d::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(id), Field::Text(Vec::new())]);
                        }
                    } else if holder.is_none() || matches!(holder, Some((_, true))) {
                        if let Some((id, true)) = holder {
                            let _ = node.request(d::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(id), Field::Text(Vec::new())]);
                        }
                        let profile = if arg == "_random" { Vec::new() } else { units(&arg) };
                        let name = units("Computer");
                        if matches!(node.request(d::CREATE_EXPLICIT_AI_REQUEST, &[Field::Text(units(&ids)), Field::Text(profile), Field::Text(name)]), Ok(true)) {
                            // The profile ID alone does not set the country's
                            // record. Replicate its defaults just like a pick.
                            if let Some(n) = nation {
                                request_choice(node, &ids, "Nation", &n.ids);
                            }
                            if let Some(f) = faction {
                                request_choice(node, &ids, "Faction", f);
                            }
                        }
                    }
                });
            }
            return Some(Action::None);
        }
        if cmd.starts_with("TeamFormatDropdown ") || cmd.starts_with("StagingCustomTeams ") {
            let Some(format) = custom.team_format_choice(ui, cmd) else {
                self.dirty = true;
                return Some(Action::None);
            };
            self.with_node(|node| {
                if node.role() == lan::Role::Host {
                    let _ = node.request(d::SET_TEAMS_REQUEST, &[Field::Text(units(&format))]);
                }
            });
            return Some(Action::None);
        }
        None
    }

    /// Nation, faction, handicap of a slot (0x69E080 / 0x69C1E0 / 0x69C2F0).
    pub fn staging_select(&mut self, ui: &mut Ui, custom: &mut Custom, widget: &str, param: &str) {
        let Some(which) = widget.rsplit('/').find(|s| matches!(*s, "Nation" | "Faction" | "Handicap")) else { return };
        let Some(ids) = custom.net_slot_ids(ui, widget) else { return };
        self.with_node(|node| request_choice(node, &ids, which, param));
    }

    fn with_node(&mut self, f: impl FnOnce(&mut LanNode)) {
        if let Ok(mut n) = self.node.lock()
            && let Some(node) = n.as_mut()
        {
            f(node);
        }
    }

    /// After a command went to `Custom`: its dialogs may have chosen a map.
    /// The host's order for it (the choice shows when its decree comes back).
    pub fn after_custom_command(&mut self, custom: &mut Custom) {
        let Some(wanted) = custom.net_source() else { return };
        // A dialog can change only the rules. Restore the authoritative
        // session even if the command fails or a non-host closes the dialog.
        self.source = None;
        self.dirty = true;
        let data = self.session_data();
        let Some(data) = data else { return };
        let rules = custom.film_rule_rows();
        let conditions = conditions_of(&data, &rules);
        let host = self.node.lock().is_ok_and(|n| n.as_ref().is_some_and(|n| n.role() == lan::Role::Host));
        if !host {
            return;
        }
        match wanted {
            NetSource::Map { path, size } => {
                // KKC_HostSetLoadMapOrder::Process 0x75EEB0: the file dialog's
                // name (+0xE4, the resource name: `SetSessionLoadMap(Maps/...RMP)`
                // in the original's log) is looked up (0x59F570) and its data
                // checksummed (0x858030) for SetSessionLoadMap.
                let file = units(&path);
                let Some(bytes) = data.map_bytes(&file) else {
                    warn!("lan: map {path} could not be read; no order sent");
                    return;
                };
                let crc = aa_netcode::file::map_checksum(&bytes);
                let Some(map) = crate::ui::gamedata::read_map_bytes(&data.root, &path, bytes) else {
                    warn!("lan: cannot read the header of {path}");
                    return;
                };
                let game = lobby::GameSettings { header: data.header(&data::map_records(&map)), conditions, ..Default::default() };
                let format = custom.net_format();
                self.with_node(|node| {
                    match lan::load_map_fields(&file, &game, crc, node.data()) {
                        Ok(fields) => {
                            let sent = node.request(d::SET_SESSION_LOAD_MAP_REQUEST, &fields);
                            if !matches!(sent, Ok(true)) {
                                warn!("lan: SetSessionLoadMap {} crc {crc:#x} failed: {sent:?}", text(&file));
                                return;
                            }
                            info!("lan: SetSessionLoadMap {} crc {crc:#x}", text(&file));
                            let _ = node.request(d::SET_MAP_SIZE_REQUEST, &[Field::Uint { width: 32, value: size.0 as u32 }, Field::Uint { width: 32, value: size.1 as u32 }]);
                            if !format.is_empty() {
                                let _ = node.request(d::SET_TEAMS_REQUEST, &[Field::Text(units(&format))]);
                            }
                        }
                        Err(e) => warn!("lan: the map's order: {e}"),
                    };
                });
            }
            NetSource::Random { rmc, size, terrain, objects } => {
                let format = custom.net_format();
                let settings = lobby::RmcSettings {
                    list_4: terrain.iter().map(|(n, v)| lobby::NamedWord { name: units(n), value: v.to_bits() }).collect(),
                    list_10: objects.iter().map(|(n, v)| lobby::NamedWord { name: units(n), value: v.to_bits() }).collect(),
                    ..Default::default()
                };
                self.with_node(|node| {
                    let fields = lan::random_map_fields(&units(&rmc), &settings, &conditions, (size.0 as u32, size.1 as u32), node.data());
                    let sent = fields.and_then(|fields| node.request(d::SET_RANDOM_MAP_REQUEST, &fields));
                    if !matches!(sent, Ok(true)) {
                        warn!("lan: setting random map {rmc} failed: {sent:?}");
                        return;
                    }
                    if !format.is_empty() {
                        let _ = node.request(d::SET_TEAMS_REQUEST, &[Field::Text(units(&format))]);
                    }
                });
            }
        }
    }

    /// The staging's view of the session.
    pub fn sync_staging(&mut self, ui: &mut Ui, custom: &mut Custom, show: bool) {
        let data = self.session_data();
        let Some(data) = data else { return };
        let guard = self.node.lock();
        let Ok(guard) = guard else { return };
        let Some(node) = guard.as_ref() else { return };
        let s = node.session();
        // the source
        let format = text(&s.info_text);
        let source = source_of(s).map(|src| (src, s.launch.active_map().conditions.rules.clone()));
        // a map this node lacks is staged once it has arrived (the transfer
        // ends with an UpdateMapStatus, which marks the staging dirty)
        let changed = self.source.as_ref() != source.as_ref() || custom.net_format() != format;
        if changed {
            debug!("lan: the session stages mode {} file {:?}", s.launch.mode, text(&s.launch.file));
            if source.as_ref().is_none_or(|(src, _)| custom.net_set_source(ui, src, &format, &rule_rows(&data, &s.launch.active_map().conditions))) {
                self.source = source;
            }
        }
        // the rows
        let local = node.local_player();
        let we_host = node.role() == lan::Role::Host;
        let mut rows = Vec::new();
        for k in &s.launch.active_map().header.kingdoms {
            let ids = text(&k.name);
            let def = |r: aa_orders::payload::Registry, i: Option<u32>| i.and_then(|i| data.registries.ids(r, i)).map(str::to_ascii_lowercase);
            let nation = def(registries::NATIONS, k.nation);
            let faction = def(registries::FACTIONS, k.faction);
            let handicap = def(registries::HANDICAPS, k.ai_handicap);
            let occupant = s.players.iter().find(|p| p.kingdom == k.name).map(|p| occupant_of(p, local, we_host, s, downloading(node, p.id)));
            rows.push(NetRow { ids, occupant, nation, faction, handicap });
        }
        custom.net_rows(rows);
        let mut state = custom.net_state(ui);
        state.networked = true;
        state.local_is_host = we_host;
        state.countdown = s.host_countdown > 0 || s.launch_countdown > 0;
        state.game_name = text(&s.options.name);
        state.password = text(&s.options.password);
        state.observers_allowed = s.options.allow_observers;
        let humans = s.players.iter().filter(|p| !p.ai && !p.film).count() as i32;
        state.players = (humans, s.options.max_players);
        let me = local.and_then(|id| s.players.iter().find(|p| p.id == id));
        state.local_has_kingdom = me.is_some_and(|p| !p.kingdom.is_empty());
        state.local_ready = me.is_some_and(|p| p.status == 1 || p.status == 2);
        state.observers = s.players.iter().filter(|p| !p.ai && !p.film && p.kingdom.is_empty()).map(|p| occupant_of(p, local, we_host, s, downloading(node, p.id))).collect();
        // 0x6673A0: PlayersListbox, the people of the session
        let people: Vec<(String, u32)> = s.players.iter().filter(|p| !p.ai && !p.film).map(|p| (text(&p.name), p.id)).collect();
        drop(guard);
        if show {
            custom.net_show(ui, state);
        } else {
            custom.net_set_state(ui, state);
        }
        ui.listbox_clear(PLAYERS_LIST);
        for (name, id) in people {
            ui.listbox_add(PLAYERS_LIST, &name, &id.to_string());
        }
        ui.layout();
        self.dirty = false;
    }

    /// One frame of the session while no battle runs it, and what its events
    /// ask of the front end.
    pub fn pump(&mut self, ui: &mut Ui, staging_page: bool, custom: &mut Custom) -> Vec<Action> {
        let mut actions = Vec::new();
        self.lobby_frame(ui, &mut actions);
        self.online_frame(ui, &mut actions);
        if !self.in_battle {
            let events = self.node.lock().ok().and_then(|mut n| {
                let node = n.as_mut()?;
                match node.frame(&mut StagingFrame(custom)) {
                    Ok(e) => Some(e),
                    Err(e) => {
                        warn!("lan: the session's frame failed: {e}");
                        Some(vec![LanEvent::Disconnected { reason: None }])
                    }
                }
            });
            if let (Some(events), Ok(mut q)) = (events, self.events.lock()) {
                q.extend(events);
            }
        }
        let events = self.events.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        for e in events {
            match e {
                LanEvent::Joined { player } => {
                    info!("lan: joined as player {player}");
                    if self.node.lock().is_ok_and(|n| n.as_ref().is_none_or(LanNode::leaving)) {
                        continue;
                    }
                    self.joining = None;
                    self.browser = None;
                    ui.close_message_box();
                    self.dirty = true;
                    actions.push(Action::Staging);
                }
                LanEvent::PlayersChanged | LanEvent::StateChanged { .. } => self.dirty = true,
                LanEvent::LoadWorld => actions.push(Action::LoadWorld),
                LanEvent::BeginPlay => {
                    info!("lan: every peer loaded, the battle runs");
                    actions.push(Action::BeginPlay);
                }
                LanEvent::TasksFailed => {
                    warn!("lan: a peer's task failed");
                    actions.push(self.end_session(ui, "#ui_lobby_connect_failed"));
                }
                LanEvent::Message { key, args, number, .. } => {
                    debug!("lan: message {key}");
                    let a: Vec<String> = args.iter().map(|x| text(x)).collect();
                    let mut b: Vec<&str> = a.iter().map(String::as_str).collect();
                    let n = number.map(|n| n.to_string());
                    if let Some(n) = &n {
                        b.push(n);
                    }
                    let line = ui.strings.format(&key, &b);
                    send_message(ui, &line);
                    self.dirty = true;
                }
                LanEvent::DownloadFailed { resource, reason } => {
                    let name = text(&resource);
                    warn!("lan: download of {name} failed: {reason}");
                    send_message(ui, &format!("Could not download {name}."));
                    self.dirty = true;
                }
                LanEvent::Chat { player, fields, team } => {
                    let line = fields.iter().find_map(|f| if let Field::Text(t) = f { Some(text(t)) } else { None }).unwrap_or_default();
                    let name = player
                        .and_then(|id| self.node.lock().ok().and_then(|n| n.as_ref().and_then(|n| n.session().players.iter().find(|p| p.id == id).map(|p| text(&p.name)))))
                        .unwrap_or_default();
                    let key = if team { "team_chat|ss" } else { "public_chat|ss" };
                    let clean = |s: &str| s.chars().filter(|c| !c.is_control() && !matches!(*c, '<' | '>')).take(128).collect::<String>();
                    let mut line = ui.strings.format(key, &[&clean(&name), &clean(&line)]);
                    if team {
                        let observer = self.node.lock().ok().and_then(|n| {
                            let node = n.as_ref()?;
                            let me = node.local_player()?;
                            node.session().players.iter().find(|p| p.id == me).map(|p| p.kingdom.is_empty())
                        }).unwrap_or(false);
                        let scope = ui.strings.resolve(if observer { "#ui_game_chat_filter_observers" } else { "#ui_game_chat_filter_allies" });
                        line = format!("[{scope}] {line}");
                    }
                    send_message(ui, &line);
                }
                LanEvent::SyncFailure { player } => {
                    let name = self.node.lock().ok().and_then(|n| n.as_ref().and_then(|n| n.session().players.iter().find(|p| p.id == player).map(|p| text(&p.name)))).unwrap_or_default();
                    warn!("lan: {name} is out of sync with the host (0x75BBC0)");
                    let status = ui.strings.resolve("#status_icon_out_of_sync");
                    let line = ui.strings.format("public_chat|ss", &[&name, &status]);
                    send_message(ui, &line);
                }
                // In battle the HUD shows the live countdown and recovery.
                LanEvent::PeerTimedOut { address } => {
                    warn!("lan: no datagram from {address:?}");
                    if !self.in_battle {
                        let line = ui.strings.format("csd_disconnecting_in_seconds|d", &[&(lan::LOST_PATIENCE as i32).to_string()]);
                        send_message(ui, &line);
                    }
                }
                LanEvent::ConnectRefused { reason, .. } => warn!("lan: connection refused (reason {reason})"),
                LanEvent::BadDatagram { address, error } => warn!("lan: a datagram from {address:?} refused: {error}"),
                LanEvent::Paused { paused, .. } => info!("lan: paused {paused}"),
                LanEvent::Disconnected { reason } => {
                    info!("lan: disconnected, reason {reason:?}");
                    // 0x414C2A: a game with a password asks for it, and again when it was wrong
                    if reason == Some(1) && self.joining.is_some() {
                        if let Ok(mut n) = self.node.lock() {
                            *n = None;
                        }
                        self.prompt_password(ui);
                        continue;
                    }
                    self.joining = None;
                    // (type 8 without a backup server to take over: the host quit)
                    let line = reason.and_then(disconnect_key).unwrap_or_else(|| "#networking_disconnect_quit".into());
                    actions.push(self.end_session(ui, &line));
                }
                LanEvent::Left => {
                    if let Ok(mut n) = self.node.lock() {
                        *n = None;
                    }
                    info!("lan: left the session");
                }
            }
        }
        if self.dirty && staging_page {
            self.sync_staging(ui, custom, false);
        }
        actions
    }

    fn end_session(&mut self, ui: &mut Ui, key: &str) -> Action {
        if let Ok(mut n) = self.node.lock() {
            *n = None;
        }
        let in_battle = std::mem::take(&mut self.in_battle);
        let line = ui.strings.resolve(key);
        let ok = ui.strings.resolve("#button_ok");
        ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text: line, buttons: vec![(ok, String::new())] });
        if in_battle { Action::SessionLost } else { Action::Lobby }
    }

    /// Leaving the staging or the game: the connections are told, the node
    /// closes when the delay ran out (`LanEvent::Left`).
    pub fn leave(&mut self) {
        self.in_battle = false;
        self.source = None;
        self.with_node(LanNode::leave);
    }

    /// The host's StagingLaunch (0x65DE80 -> 0x651950).
    pub fn start_launch(&mut self) {
        self.with_node(|node| {
            if let Err(e) = node.start_launch() {
                warn!("lan: launch: {e}");
            }
        });
    }

    /// The launch's world did not load: the other nodes are told (304 with
    /// status 4, 0x74FEC0), and every peer's session ends (0x773AE0).
    pub fn load_failed(&mut self) {
        self.with_node(|node| {
            if let Err(e) = node.report_world_loaded(false) {
                warn!("lan: task status: {e}");
            }
        });
    }

    /// The local kingdom and the map seed of a launch: what the front end needs
    /// to build the battle on every node alike.
    pub fn launch_seed(&self) -> Option<u32> {
        let n = self.node.lock().ok()?;
        let node = n.as_ref()?;
        Some(node.session().launch.active_map().field_4c)
    }

    /// The local player's kingdom in the setup's order (the records with a
    /// player, in record order).
    pub fn kingdoms(&self, custom: &Custom) -> (BTreeMap<u32, aa_play::KingdomId>, Option<aa_play::KingdomId>) {
        let mut out = BTreeMap::new();
        let Ok(n) = self.node.lock() else { return (out, None) };
        let Some(node) = n.as_ref() else { return (out, None) };
        let s = node.session();
        let order = custom.net_player_records();
        for (kingdom, ids) in order.iter().enumerate() {
            if let Some(p) = s.players.iter().find(|p| text(&p.kingdom).eq_ignore_ascii_case(ids)) {
                out.insert(p.id, kingdom as aa_play::KingdomId);
            }
        }
        let local = node.local_player().and_then(|me| out.get(&me).copied());
        (out, local)
    }

    /// The battle the loader built joins the session: what its decrees need,
    /// and the task report (304).
    pub fn attach(&mut self, battle: &mut Battle, kingdoms: BTreeMap<u32, aa_play::KingdomId>) {
        let reg = crate::preload::registries(&self.game_root());
        let tables: Tables = match reg {
            Ok(r) => aa_parity::recording::wire_tables(&r),
            Err(e) => {
                warn!("lan: the registries did not load: {e:#}");
                return;
            }
        };
        battle.world.trace.record(true);
        let digest_log = self.digest_path.as_ref().and_then(|p| std::fs::File::create(p).ok());
        battle.lan = Some(game::Link {
            node: self.node.clone(),
            kingdoms,
            tables,
            outbox: Outbox::default(),
            replay: Replay::default(),
            pending: Vec::new(),
            flares: Vec::new(),
            refused: 0,
            events: self.events.clone(),
            failed: false,
            digest_log,
        });
        self.in_battle = true;
        self.with_node(|node| {
            game::sync_controls(battle, node.timeline());
            if let Err(e) = node.report_world_loaded(true) {
                warn!("lan: task status: {e}");
            }
        });
    }
}

const SERVER_LIST: &str = "Root/LobbyMenu/ServerBrowserPanel/ServerListBox";
const PLAYERS_LIST: &str = "Root/StagingMenu/StagingChatPanel/PlayersListBoxPanel/PlayersListbox";
pub const STAGING_EDIT: &str = "Root/StagingMenu/StagingChatPanel/MessageLogPanel/MessageEditbox";
const FILTERS: &str = "Root/StagingMenu/StagingChatPanel/PlayersListBoxPanel/FilterPanel";

/// Switch the staging chat to one of its toggles, or to none of them.
fn select_chat_scope(ui: &mut Ui, on: &str) {
    for name in ["AllToggle", "TeamToggle", "WhisperToggle"] {
        ui.set_flag(&format!("{FILTERS}/{name}"), aa_ui::state::widget_flag::SELECTED, name == on);
    }
}

/// The staging chat goes to the sender's team only.
pub fn staging_chat_to_team(ui: &Ui) -> bool {
    staging_chat_scope(ui) == Some(d::TEAM_CHAT_REQUEST)
}

fn staging_chat_scope(ui: &Ui) -> Option<usize> {
    use aa_ui::state::widget_flag as wf;
    let selected = |name| ui.widget(&format!("{FILTERS}/{name}")).map(|w| w.flags & wf::SELECTED != 0);
    match (selected("AllToggle")?, selected("TeamToggle")?, selected("WhisperToggle")?) {
        (true, false, false) => Some(d::PUBLIC_CHAT_REQUEST),
        (false, true, false) => Some(d::TEAM_CHAT_REQUEST),
        _ => None,
    }
}

/// The map's seat assignment is available before a battle world exists.
/// Read current player seats at decree time and reject stale layout data.
struct StagingFrame<'a>(&'a Custom);
impl StagingFrame<'_> {
    fn same_team(&self, s: &Session, sender: u32, recipient: u32) -> bool {
        if s.state != 1 || self.0.net_format() != text(&s.info_text) {
            return false;
        }
        let team = |id| {
            let p = s.players.iter().find(|p| p.id == id && !p.ai && !p.film)?;
            self.0.net_chat_team(&text(&p.kingdom))
        };
        matches!((team(sender), team(recipient)), (Some(a), Some(b)) if a == b)
    }
}
impl lan::LanGame for StagingFrame<'_> {
    fn same_chat_team(&self, session: &Session, sender: u32, recipient: u32) -> bool {
        self.same_team(session, sender, recipient)
    }
    fn decree(&mut self, player: Option<u32>, descriptor: usize, fields: &[Field]) -> aa_netcode::Result<()> {
        lan::LanGame::decree(&mut NoWorld, player, descriptor, fields)
    }
    fn thing(&self, _: aa_orders::payload::ThingCheck, _: u16) -> Option<u16> { None }
    fn world_clock(&self) -> Option<aa_simulation::NativeClock> { None }
    fn world_update(&mut self) -> aa_netcode::Result<(aa_simulation::NativeClock, Vec<u32>)> {
        lan::LanGame::world_update(&mut NoWorld)
    }
}

fn box_ok(ui: &mut Ui, text: String) {
    let ok = ui.strings.resolve("#button_ok");
    ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
}

/// `0x64A350`: ui_lobby_joining_game_format, a new line, ui_lobby_join_timeout.
fn joining_text(ui: &Ui, label: &str, seconds: i32) -> String {
    let joining = ui.strings.format("ui_lobby_joining_game_format|s", &[label]);
    let timeout = ui.strings.format("ui_lobby_join_timeout|d", &[&seconds.to_string()]);
    format!("{joining}\n{timeout}")
}

/// The text of a ClientDisconnectDecree's reason (`packets::REASON_KEYS`, 0x75A780).
fn disconnect_key(reason: u32) -> Option<String> {
    let key = aa_netcode::packets::REASON_KEYS.get(reason as usize)?;
    Some(if key.starts_with("networking_") { format!("#{key}") } else { format!("#networking_disconnect_{key}") })
}

fn send_message(ui: &mut Ui, line: &str) {
    let uv = ui.uvars.clone();
    ui.messages.send(&uv, "GENERIC_EVENT", line, None);
}

/// 0x69D6B2: a row shows the download (0x74B050: +0x3C is 2) and its
/// fraction (0x74B060: +0x40).
fn downloading(node: &LanNode, player: u32) -> Option<f32> {
    node.map_status(player).filter(|s| s.0 == 2).map(|s| s.1)
}

fn request_choice(node: &mut LanNode, ids: &str, which: &str, param: &str) {
    let (descriptor, registry) = match which {
        "Nation" => (d::SET_KINGDOM_NATION_REQUEST, registries::NATIONS),
        "Faction" => (d::SET_KINGDOM_FACTION_REQUEST, registries::FACTIONS),
        "Handicap" => (d::SET_AI_HANDICAP_REQUEST, registries::HANDICAPS),
        _ => return,
    };
    let regs = node.data().registries();
    let index = if param == "_random" {
        regs.count(registry).map(|n| n as u32)
    } else {
        regs.index(registry, param)
    };
    let Some(index) = index else {
        warn!("lan: unrecognized {which} choice {param:?} for {ids}");
        return;
    };
    let fields = [Field::Text(units(ids)), Field::Def { registry, index }];
    if let Err(err) = node.request(descriptor, &fields) {
        warn!("lan: {which} change for {ids} failed: {err}");
    }
}

fn ready_choice(cmd: &str, status: u32) -> Option<bool> {
    match cmd.strip_prefix("StagingReady")?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        "" | "%d" => Some(!matches!(status, 1 | 2)),
        _ => None,
    }
}

#[cfg(test)]
mod staging_tests {
    use super::*;

    #[test]
    fn canceled_and_timed_out_lan_joins_keep_the_selected_game_and_refresh() {
        use aa_ui::{fs::DataRoot, layout::Screen};
        let root = std::env::temp_dir().join("oa-lan-retry-empty-ui");
        let mut ui = Ui::new(DataRoot::new(root.clone()), Screen { width: 1280, height: 720 });
        let mut custom = Custom::new(&root);
        let mut lan = Lan::new(root);
        let game = data::GameParts::of(custom.game_data(&ui));
        let data = Data::new(Default::default(), game, &[], ui.store.root.clone(), ui.strings.clone(), 5, |_, v| v, vec![]);
        assert!(lan.data.set(Ok(data)).is_ok());
        lobby_menu(&mut ui);
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, 7290));
        let mut browser = browse::Browser::new(None).unwrap();
        let info = browse::GameInfo { name: "Room".into(), password: true, ..Default::default() };
        browser.games.push(browse::ListedGame { address, info, ping_ms: 0 });
        lan.browser = Some(browser);
        lan.rebuild_lan_rows(&mut ui);
        lan.select_lobby_row(&mut ui, 0);

        lan.join_selected(&mut ui);
        assert!(lan.asking_password && !lan.active());
        ui.close_message_box();
        lan.retry_with_password(&mut ui, "secret".into());
        assert!(lan.active());
        ui.close_message_box();
        lan.lobby_command(&mut ui, &mut custom, "LobbyCancelJoin");
        assert!(!lan.active());
        assert_eq!(lan.lobby_rows(&ui)[0].name, "Room");

        lan.join_selected(&mut ui);
        assert!(lan.asking_password);
        ui.close_message_box();
        lan.retry_with_password(&mut ui, "secret".into());
        lan.joining.as_mut().unwrap().seconds = 0;
        lan.lobby_frame(&mut ui, &mut Vec::new());
        assert!(!lan.active() && lan.joining.is_none());
        assert!(lan.lobby_rows(&ui)[0].selected);
        ui.close_message_box();
        lan.lobby_command(&mut ui, &mut custom, "LobbyRefreshServerList");
        assert!(lan.browser.as_ref().unwrap().games.is_empty());
        assert!(lan.lobby_rows(&ui).is_empty());
    }

    #[test]
    fn staging_chat_keeps_team_and_unavailable_whisper_out_of_public_chat() {
        use aa_ui::{fs::DataRoot, layout::Screen, staging, state::widget_flag as wf, ui::MouseButton};
        let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
        let mut state = staging::placeholder_state();
        state.networked = true;
        let _staging = staging::Staging::show(&mut ui, state);
        let filter = |name| format!("{FILTERS}/{name}");
        assert_eq!(staging_chat_scope(&ui), Some(d::PUBLIC_CHAT_REQUEST));
        assert_eq!(ui.widget(&filter("WhisperToggle")).unwrap().flags & wf::ENABLED, 0);
        for (name, kind) in [("TeamToggle", d::TEAM_CHAT_REQUEST), ("AllToggle", d::PUBLIC_CHAT_REQUEST)] {
            let r = ui.widget(&filter(name)).unwrap().root.outer.rect;
            let (x, y) = ((r.l + r.r) * 0.5, (r.t + r.b) * 0.5);
            ui.mouse_down(x, y, MouseButton::Left);
            ui.mouse_up(x, y, MouseButton::Left);
            assert_eq!(staging_chat_scope(&ui), Some(kind));
        }
        for (name, kind) in [("TeamToggle", d::TEAM_CHAT_REQUEST), ("AllToggle", d::PUBLIC_CHAT_REQUEST)] {
            select_chat_scope(&mut ui, name);
            assert_eq!(staging_chat_scope(&ui), Some(kind));
        }
        // the box the Modern lobby types into is the one that is sent
        ui.focus_editbox(STAGING_EDIT);
        assert!(ui.editbox_text(STAGING_EDIT).is_some());
        ui.set_flag(&filter("WhisperToggle"), wf::SELECTED, true);
        assert_eq!(staging_chat_scope(&ui), None);
        ui.set_flag(&filter("AllToggle"), wf::SELECTED, false);
        assert_eq!(staging_chat_scope(&ui), None);
        ui.set_flag(&filter("WhisperToggle"), wf::SELECTED, false);
        assert_eq!(staging_chat_scope(&ui), None);
    }

    #[test]
    fn ready_toggle_uses_the_replicated_status() {
        assert_eq!(ready_choice("StagingReady %d", 0), Some(true));
        assert_eq!(ready_choice("StagingReady %d", 1), Some(false));
        assert_eq!(ready_choice("StagingReady 0", 0), Some(false));
        assert_eq!(ready_choice("StagingReady 1", 1), Some(true));
    }

    #[test]
    fn guest_controls_the_ai_on_the_same_connection() {
        let addr = aa_netcode::session::PeerAddress { ip: 0x7f00_0001, port: 7290 };
        let view = lobby::NodeView { host: lobby::PeerLink::Conn(addr) };
        let host = lobby::SessionPlayer::new(view.host, 1, false, false, false, &view);
        let mut guest = lobby::SessionPlayer::new(lobby::PeerLink::Node, 2, false, false, false, &view);
        guest.name = units("Guest");
        let ai = lobby::SessionPlayer::new(guest.link, 3, true, false, false, &view);
        let other_ai = lobby::SessionPlayer::new(host.link, 4, true, false, false, &view);
        let s = Session { players: vec![host, guest, ai, other_ai], ..Default::default() };
        let ai = occupant_of(&s.players[2], Some(2), false, &s, None);
        assert!(matches!(ai, Occupant::Ai { local: true, client, .. } if client == "Guest"));
        let other = occupant_of(&s.players[3], Some(2), false, &s, None);
        assert!(matches!(other, Occupant::Ai { local: false, .. }));
    }
}

fn occupant_of(p: &lobby::SessionPlayer, local: Option<u32>, we_host: bool, s: &Session, download: Option<f32>) -> Occupant {
    let is_local = Some(p.id) == local;
    let on_host = matches!(p.link, lobby::PeerLink::Node) && we_host || (!we_host && s.players.iter().next().is_some_and(|h| h.id == p.id));
    if p.ai {
        let owner = s.players.iter().find(|human| !human.ai && !human.film && human.link == p.link);
        let client = owner.map(|h| text(&h.name)).unwrap_or_default();
        let local = owner.is_some_and(|h| Some(h.id) == local);
        Occupant::Ai { name: text(&p.name), client, sai: (!p.text_14.is_empty()).then(|| text(&p.text_14)), local }
    } else {
        Occupant::Human { name: text(&p.name), local: is_local, on_host, ready: p.status == 1 || p.status == 2, ping_ms: 0, download, swap_from: false, swap_to: false }
    }
}

/// The session's stage as `Custom` names it.
fn source_of(s: &Session) -> Option<NetSource> {
    let map = s.launch.active_map();
    match s.launch.mode {
        0 => {
            let rmc = text(s.launch.random_map.as_deref()?);
            let terrain = s.launch.rmc_settings.list_4.iter().map(|r| (text(&r.name), f32::from_bits(r.value))).collect();
            let objects = s.launch.rmc_settings.list_10.iter().map(|r| (text(&r.name), f32::from_bits(r.value))).collect();
            Some(NetSource::Random { rmc, size: (map.size_x as f32, map.size_y as f32), terrain, objects })
        }
        // Keep the full depot path: installed and received maps can share a basename.
        2 => Some(NetSource::Map { path: text(&s.launch.file).replace('\\', "/"), size: (map.size_x as i32, map.size_y as i32) }),
        _ => None,
    }
}

/// The file title of a resource name: `Maps/(2v2)Berlin.RMP` -> `(2v2)Berlin`.
fn map_title(file: &str) -> String {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_string()
}

/// `Custom`'s rule rows (IDS, native kind, raw) as the creator's conditions:
/// the rules whose value differs from the default travel, in the registry's
/// order (0x511BB0).
fn conditions_of(data: &Data, rows: &[(String, u32, u32)]) -> lobby::WorldConditions {
    let mut rules = Vec::new();
    for (ids, _kind, raw) in rows {
        let Some(slots) = data.registries.slots.get(&registries::WORLD_RULES.0) else { break };
        if let Some(i) = slots.iter().position(|s| s.eq_ignore_ascii_case(ids)) {
            rules.push(lobby::WorldRule { rule: Some(i as u32), enabled: true, value: *raw });
        }
    }
    lobby::WorldConditions { rules, ..Default::default() }
}

fn rule_rows(data: &Data, conditions: &lobby::WorldConditions) -> Vec<(String, u32, u32)> {
    let Some(slots) = data.registries.slots.get(&registries::WORLD_RULES.0) else { return Vec::new() };
    conditions
        .rules
        .iter()
        .filter_map(|r| {
            let i = r.rule? as usize;
            Some((slots.get(i)?.clone(), *data.registries.world_rule_kinds.get(i)?, r.value))
        })
        .collect()
}
