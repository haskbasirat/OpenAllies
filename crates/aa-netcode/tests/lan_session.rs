//! A LAN session of two nodes on 127.0.0.1 (one process, real UDP sockets):
//! host 0x75AEE0, join (Connect 0x750330 / 0x75BF90, PlayerJoin 306/317,
//! private join messages 0x753580 -> 0x7531A0), ready (99/103), the launch
//! countdown (96/97, 326/330) and launch (0/5), the launch task status
//! (304/315) and begin play (0x775BF0), gameplay decrees executed on both
//! nodes at the same world tick, and the original sync check (302/314 every
//! 17th admin tick, 0x751D00 -> SyncFailure 303) on a perturbed client.
//!
//! Two more sessions check the staging orders on both nodes: SetPlayerKingdom
//! with its release branch and rejections (0x778170 / 0x777F00), CreateExplicitAI
//! 0x754F50 and the cleanup 0x7744C0, kingdom nation and color (0x777D90 /
//! 0x771C70), the launch seed (0x776B20), the not-ready report 0x7725A0, the
//! refusal of an order without a process, and PlayerLeave 0x755D70.
//!
//! The world is a stand-in (`Fake`): a native clock and a world-RNG getter
//! value per tick; the aa-play battle runs in tests/lan_battle.rs. None of this
//! is compared with the original: only a real two-node session of this port.
use aa_netcode::lan::registries::{self, NativeRegistries};
use aa_netcode::lan::{descriptor, HostOptions, LanConfig, LanData, LanEvent, LanGame, LanNode};
use aa_netcode::lobby::{KingdomSetup, LaunchSettings};
use aa_netcode::session::PlayerId;
use aa_orders::payload::{Field, ThingCheck};
use aa_runtime::simulation::SpeedSettings;
use aa_simulation::{FloatBits, NativeClock};
use std::time::{Duration, Instant};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

struct Data {
    reg: NativeRegistries,
}
impl LanData for Data {
    fn registries(&self) -> &NativeRegistries {
        &self.reg
    }
    fn random_map_config(&self, key: &[u16]) -> Option<Vec<u16>> {
        Some(key.to_vec())
    }
    fn scenario(&self, key: &[u16]) -> Option<Vec<u16>> {
        Some(key.to_vec())
    }
    fn format(&self, _key: &str, args: &[Vec<u16>]) -> Vec<u16> {
        let mut out = args[0].clone();
        out.extend(units(" ("));
        out.extend(args[1].iter());
        out.extend(units(")"));
        out
    }
    fn countdown_time(&self) -> i32 {
        2
    }
    fn nation_factions(&self, nation: &[u16]) -> aa_netcode::Result<Vec<Vec<u16>>> {
        match String::from_utf16_lossy(nation).as_str() {
            "nation_b" => Ok(vec![units("faction_a")]),
            "nation_d" => Ok(vec![units("faction_d")]),
            other => panic!("unexpected faction lookup for {other}"),
        }
    }
    fn rmc_header(&self, rmc: &[u16]) -> Option<aa_netcode::lobby::MapHeader> {
        (rmc == units("random")).then(|| launch().map_default.header)
    }
    fn speed_settings(&self) -> SpeedSettings {
        SpeedSettings {
            game_speed_min: FloatBits::from_f32(-2.0),
            game_speed_max: FloatBits::from_f32(2.0),
            film_min: FloatBits::from_f32(-4.0),
            film_max: FloatBits::from_f32(4.0),
            admin_ticks_per_second: FloatBits::from_f32(16.0),
        }
    }
}

fn data() -> Box<Data> {
    let mut reg = NativeRegistries::default();
    for (r, n) in [
        (registries::OBJECT_DEFINITIONS, 40),
        (registries::BIOMES, 3),
        (registries::SHARED_PROPERTIES, 20),
        (registries::WEATHERS, 4),
        (registries::NATIONS, 6),
        (registries::FACTIONS, 12),
        (registries::KINGDOM_COLORS, 9),
        (registries::HANDICAPS, 3),
        (registries::GAME_TYPES, 5),
        (registries::WORLD_RULES, 7),
        (registries::ORGANIZATION_LAYOUTS, 10),
        (registries::FORMATIONS, 5),
        (registries::ABILITIES, 30),
    ] {
        reg.counts.insert(r.0, n);
    }
    reg.world_rule_kinds = vec![0; 7];
    reg.slots.insert(registries::NATIONS.0, (0..6).map(|i| ["nation_a", "nation_b", "nation_c", "nation_d", "nation_e", "nation_f"][i].to_string()).collect());
    reg.slots.insert(registries::HANDICAPS.0, ["easy", "normal", "hard"].map(String::from).to_vec());
    reg.slots.insert(registries::FACTIONS.0, (0..12).map(|i| format!("faction_{}", ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"][i])).collect());
    Box::new(Data { reg })
}

fn config(name: &str) -> LanConfig {
    LanConfig {
        name: units(name),
        password: Vec::new(),
        version: units("1.0.5.0"),
        build: units("AA"),
        data_checksum: 0x1234,
        depot_checksums: Vec::new(),
        mods: Vec::new(),
        player_id: PlayerId { name: units(name), serial: 1, a: 0, b: 0, c: 0 },
    }
}

/// Three playable kingdom records on the default creator (map type 1).
fn launch() -> LaunchSettings {
    let mut ls = LaunchSettings { mode: 1, ..Default::default() };
    for k in ["kingdom_a", "kingdom_b", "kingdom_c"] {
        ls.map_default.header.kingdoms.push(KingdomSetup { name: units(k), flag_28: true, ..Default::default() });
        // Session+0x68: the header 0x777CD0 / 0x777610 check against.
        ls.game.header.kingdoms.push(KingdomSetup { name: units(k), flag_28: true, ..Default::default() });
    }
    ls.state.field_10 = 1;
    ls.state.field_18 = 4;
    ls.state.field_1c = 1;
    ls
}

/// The stand-in world.
#[derive(Default)]
struct Fake {
    clock: Option<NativeClock>,
    allies: Vec<u32>,
    /// (world tick, ordering player, descriptor, fields) of every gameplay decree.
    decrees: Vec<(u32, Option<u32>, usize, Vec<Field>)>,
    applied_ticks: u32,
}
impl LanGame for Fake {
    fn decree(&mut self, player: Option<u32>, descriptor: usize, fields: &[Field]) -> aa_netcode::Result<()> {
        let tick = self.clock.map_or(0, |c| c.tick);
        self.decrees.push((tick, player, descriptor, fields.to_vec()));
        Ok(())
    }
    fn thing(&self, _check: ThingCheck, slot: u16) -> Option<u16> {
        (slot != 0).then_some(slot)
    }
    fn world_clock(&self) -> Option<NativeClock> {
        self.clock
    }
    fn same_chat_team(&self, _: &aa_netcode::lobby::Session, sender: u32, recipient: u32) -> bool {
        self.allies.contains(&sender) && self.allies.contains(&recipient)
    }
    fn world_update(&mut self) -> aa_netcode::Result<(NativeClock, Vec<u32>)> {
        let c = self.clock.as_mut().expect("world");
        c.advance_fragment();
        self.applied_ticks += 1;
        // One world-RNG draw per tick, depending on the decrees so far.
        let draw = c.tick.wrapping_mul(2_654_435_761) ^ (self.decrees.len() as u32);
        Ok((*c, vec![draw]))
    }
}

fn move_command(x: f32, y: f32) -> Vec<Field> {
    // 0x61EBA0: mask bit6 command (move, ActorCommand 5) and bit2 position.
    vec![
        Field::Bounded { n: 0x800, value: (1 << 6) | (1 << 2) },
        Field::Def { registry: registries::ACTOR_COMMANDS, index: 5 },
        Field::Uint { width: 32, value: x.to_bits() },
        Field::Uint { width: 32, value: y.to_bits() },
        Field::Uint { width: 1, value: 0 },
    ]
}

fn options() -> HostOptions {
    HostOptions {
        game_name: units("test"),
        password: Vec::new(),
        max_players: 4,
        allow_observers: false,
        port: 0,
        ports_to_try: 1,
        bind: std::net::Ipv4Addr::LOCALHOST,
    }
}

#[derive(Default)]
struct Seen {
    joined: bool,
    load: bool,
    begin: bool,
    sync_failure: Option<u32>,
    messages: Vec<String>,
    disconnected: Option<Option<u32>>,
}
fn note(seen: &mut Seen, events: Vec<LanEvent>) {
    for e in events {
        match e {
            LanEvent::Joined { .. } => seen.joined = true,
            LanEvent::LoadWorld => seen.load = true,
            LanEvent::BeginPlay => seen.begin = true,
            LanEvent::SyncFailure { player } => seen.sync_failure = Some(player),
            LanEvent::Message { key, .. } => seen.messages.push(key),
            LanEvent::Disconnected { reason } => seen.disconnected = Some(reason),
            _ => {}
        }
    }
}

#[test]
fn lan_session_staging_launch_lockstep_and_sync_check() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let port = host.local_addr().unwrap().port();
    let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hg, mut cg) = (Fake::default(), Fake::default());
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    let start = Instant::now();
    let mut phase = 0;
    let mut sent_orders = 0;
    let mut perturbed_at = None;
    while start.elapsed() < Duration::from_secs(40) {
        note(&mut hs, host.frame(&mut hg).unwrap());
        note(&mut cs, client.frame(&mut cg).unwrap());
        match phase {
            // joined: both sessions hold both players with kingdoms
            0 if cs.joined && host.session().players.len() == 2 && client.session().players.len() == 2 => {
                let kingdoms: Vec<Vec<u16>> = host.session().players.iter().map(|p| p.kingdom.clone()).collect();
                assert_eq!(kingdoms, vec![units("kingdom_a"), units("kingdom_b")], "0x778D10 auto-assigns the free records in order");
                let ck: Vec<Vec<u16>> = client.session().players.iter().map(|p| p.kingdom.clone()).collect();
                assert_eq!(ck, kingdoms);
                let me = client.local_player().unwrap();
                client.request(descriptor::SET_READY_REQUEST, &[Field::Player(me), Field::Uint { width: 32, value: 1 }]).unwrap();
                phase = 1;
            }
            // the client is ready (and its map status known): launch
            1 if host.session().players.iter().all(|p| p.status == 1 || p.status == 2) => {
                host.start_launch().unwrap();
                phase = 2;
            }
            // the launch task: both build their world and report it
            2 if hs.load && cs.load => {
                assert_eq!(host.session().state, 2);
                assert_eq!(client.session().state, 2);
                hg.clock = Some(NativeClock::stock());
                cg.clock = Some(NativeClock::stock());
                host.report_world_loaded(true).unwrap();
                client.report_world_loaded(true).unwrap();
                phase = 3;
            }
            3 if hs.begin && cs.begin => phase = 4,
            // play: orders from both players
            4 => {
                if hg.applied_ticks > 10 && sent_orders < 6 && hg.applied_ticks % 7 == 0 {
                    let (node, x) = if sent_orders % 2 == 0 { (&mut host, 10.0) } else { (&mut client, 20.0) };
                    if node.request(descriptor::TELL_SELECTED_REQUEST, &move_command(x + sent_orders as f32, 5.0)).unwrap() {
                        sent_orders += 1;
                    }
                }
                if sent_orders == 6 && hg.applied_ticks > 120 && cg.applied_ticks > 120 {
                    phase = 5;
                }
            }
            // no desync so far; now a client whose admin log differs
            5 => {
                assert_eq!(hs.sync_failure, None, "no sync failure before the perturbation: {:?}", hs.messages);
                assert_eq!(cs.sync_failure, None);
                client.perturb_sync_a(7);
                perturbed_at = Some(Instant::now());
                phase = 6;
            }
            6 if hs.sync_failure.is_some() && cs.sync_failure.is_some() => break,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(phase, 6, "session reached phase {phase} (host {:?}, client {:?})", hs.messages, cs.messages);
    let me = client.local_player().unwrap();
    assert_eq!(hs.sync_failure, Some(me), "the host's 0x751D00 named the client");
    assert_eq!(cs.sync_failure, Some(me), "the client executed the SyncFailure decree");
    assert!(perturbed_at.unwrap().elapsed() < Duration::from_secs(10));
    // Lockstep: every gameplay decree at the same world tick on both nodes.
    let moves: Vec<_> = hg.decrees.iter().filter(|d| d.2 == descriptor::TELL_SELECTED_DECREE).collect();
    assert_eq!(moves.len(), 6, "{:?}", hg.decrees);
    let n = hg.decrees.len().min(cg.decrees.len());
    assert!(n >= 6);
    assert_eq!(&hg.decrees[..n], &cg.decrees[..n], "same gameplay decrees, players, fields and world ticks");
    // Both ordering players appear.
    let players: std::collections::BTreeSet<_> = moves.iter().map(|d| d.1).collect();
    assert_eq!(players.len(), 2);
    eprintln!(
        "lan session: {} world ticks on the host, {} on the client, {} gameplay decrees, sync failure of player {me} detected",
        hg.applied_ticks,
        cg.applied_ticks,
        hg.decrees.len()
    );
}

/// Run both nodes until `done`, or fail with `what`.
fn pump(host: &mut LanNode, client: &mut LanNode, hs: &mut Seen, cs: &mut Seen, what: &str, done: impl Fn(&LanNode, &LanNode, &Seen, &Seen) -> bool) {
    let (mut hg, mut cg) = (aa_netcode::lan::NoWorld, aa_netcode::lan::NoWorld);
    let start = Instant::now();
    while !done(host, client, hs, cs) {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out: {what} (host {:?}, client {:?})", hs.messages, cs.messages);
        note(hs, host.frame(&mut hg).unwrap());
        note(cs, client.frame(&mut cg).unwrap());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn joined(host: &mut LanNode, client: &mut LanNode, hs: &mut Seen, cs: &mut Seen) {
    pump(host, client, hs, cs, "join", |h, c, _, cs| cs.joined && h.session().players.len() == 2 && c.session().players.len() == 2);
}

// Reusing the socket retains the endpoint and receive queue, just like EOS Link.
fn join_from(socket: &std::net::UdpSocket, host: &LanNode, cfg: &LanConfig) -> LanNode {
    use aa_netcode::udp::UdpTransport;
    let transport = UdpTransport::new(socket.try_clone().unwrap()).unwrap();
    LanNode::join_on(Box::new(transport), cfg, host.local_addr().unwrap(), data()).unwrap()
}

#[test]
fn password_retries_on_one_peer_address_revalidate_each_attempt() {
    let mut opts = options();
    opts.password = units("123456");
    let mut host = LanNode::host(&config("Host"), &opts, launch(), data()).unwrap();
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut cfg = config("Client");
    let mut hs = Seen::default();
    for password in ["", "123455", "123454"] {
        cfg.password = units(password);
        let mut client = join_from(&socket, &host, &cfg);
        let mut cs = Seen::default();
        pump(&mut host, &mut client, &mut hs, &mut cs, "password rejection", |_, _, _, cs| {
            cs.disconnected.is_some() || cs.joined
        });
        assert_eq!(cs.disconnected, Some(Some(1)));
        assert_eq!(host.session().players.len(), 1);
        // Node session IDs advance at 10 Hz. Queue the host's repeated refusal.
        std::thread::sleep(Duration::from_millis(120));
        host.frame(&mut aa_netcode::lan::NoWorld).unwrap();
    }
    cfg.password = opts.password;
    let mut client = join_from(&socket, &host, &cfg);
    let mut cs = Seen::default();
    pump(&mut host, &mut client, &mut hs, &mut cs, "corrected password", |_, _, _, cs| {
        cs.disconnected.is_some() || cs.joined
    });
    assert_eq!(cs.disconnected, None);
    joined(&mut host, &mut client, &mut hs, &mut cs);
}

#[test]
fn password_retry_still_checks_content_and_cannot_reopen_a_nonpassword_refusal() {
    let mut opts = options();
    opts.password = units("123456");
    let mut host = LanNode::host(&config("Host"), &opts, launch(), data()).unwrap();
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut hs = Seen::default();
    for (password, corrupt, expected) in [("", true, 1), ("123456", true, 7), ("123456", false, 7)] {
        let mut cfg = config("Client");
        cfg.password = units(password);
        if corrupt {
            cfg.data_checksum ^= 1;
        }
        let mut client = join_from(&socket, &host, &cfg);
        let mut cs = Seen::default();
        pump(&mut host, &mut client, &mut hs, &mut cs, "connection refusal", |_, _, _, cs| {
            cs.disconnected.is_some() || cs.joined
        });
        assert_eq!(cs.disconnected, Some(Some(expected)));
        assert_eq!(host.session().players.len(), 1);
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn kingdoms(node: &LanNode) -> Vec<Vec<u16>> {
    node.session().players.iter().map(|p| p.kingdom.clone()).collect()
}

fn record(node: &LanNode, kingdom: &str) -> KingdomSetup {
    node.session().launch.active_map().header.kingdoms.iter().find(|k| k.name == units(kingdom)).unwrap().clone()
}

#[test]
fn lan_session_staging_orders_on_both_nodes() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    assert_eq!(host.session().options.field_d8, u32::from(host.local_addr().unwrap().port()), "0x75B11D: +0xD8 holds the bound port");
    let port = host.local_addr().unwrap().port();
    let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    assert_eq!(client.session().options.field_d8, u32::from(port), "the snapshot carries +0xD8");
    let (me, boss) = (client.local_player().unwrap(), host.local_player().unwrap());

    // 0x778170: a client moves itself; the record it leaves is released.
    client.request(descriptor::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(me), Field::Text(units("kingdom_c"))]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "client moves to kingdom_c", |h, c, _, _| {
        h.session().players[1].kingdom == units("kingdom_c") && c.session().players[1].kingdom == units("kingdom_c")
    });
    // ... but not another player: the key of 0x7781C5, on the ordering node only.
    client.request(descriptor::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(boss), Field::Text(units("kingdom_b"))]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "rejection", |_, _, _, cs| cs.messages.iter().any(|m| m == "set_player_kingdom_failed"));
    assert!(!hs.messages.iter().any(|m| m == "set_player_kingdom_failed"), "0x76DA60 shows only the ordering player");
    assert_eq!(kingdoms(&host)[0], units("kingdom_a"));

    // 0x754F50 on both nodes; 0x765EA0 keeps an AI at status 2.
    host.request(descriptor::CREATE_EXPLICIT_AI_REQUEST, &[Field::Text(units("kingdom_b")), Field::Text(Vec::new()), Field::Text(units("Computer"))]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "AI created", |h, c, _, _| h.session().players.len() == 3 && c.session().players.len() == 3);
    assert_eq!(kingdoms(&host), kingdoms(&client));
    let ai = &host.session().players[2];
    assert!(ai.ai && ai.status == 2 && ai.kingdom == units("kingdom_b") && ai.name == units("Computer"));

    // 0x7744C0: the AI that lost its kingdom is destroyed.
    host.request(descriptor::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(host.session().players[2].id), Field::Text(Vec::new())]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "kingdomless AI destroyed", |h, c, _, _| h.session().players.len() == 2 && c.session().players.len() == 2);

    // 0x771C70: the host may recolor; a client may not touch the host's kingdom.
    let color = |index| Field::Def { registry: registries::KINGDOM_COLORS, index };
    host.request(descriptor::SET_KINGDOM_COLOR_REQUEST, &[Field::Text(units("kingdom_a")), color(2)]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "color", |h, c, _, _| record(h, "kingdom_a").color == Some(2) && record(c, "kingdom_a").color == Some(2));
    client.request(descriptor::SET_KINGDOM_COLOR_REQUEST, &[Field::Text(units("kingdom_a")), color(3)]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "color rejection", |_, _, _, cs| cs.messages.iter().any(|m| m == "set_kingdom_color_failed"));
    assert_eq!(record(&host, "kingdom_a").color, Some(2));

    // 0x777D90: the nation goes to the record as its registry index and to the
    // owner's +0x30 as IDS, on both nodes.
    let nation = Field::Def { registry: registries::NATIONS, index: 1 };
    client.request(descriptor::SET_KINGDOM_NATION_REQUEST, &[Field::Text(units("kingdom_c")), nation]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "nation", |h, c, _, _| record(h, "kingdom_c").nation == Some(1) && record(c, "kingdom_c").nation == Some(1));
    assert_eq!(host.session().players[1].text_30, units("nation_b"));
    assert_eq!(client.session().players[1].text_30, units("nation_b"));

    // Orders without a process are refused by name, before the stream.
    // (the pause has one since 0x754880 was ported: lan_session_pause_vote)
    for d in [59usize] {
        match client.request(d, &[Field::Uint { width: 32, value: 0 }, Field::Uint { width: 32, value: 0 }, Field::Text(Vec::new())]) {
            Err(aa_netcode::Error::Unsupported(name)) => assert!(name.contains("Chat"), "{name}"),
            other => panic!("descriptor {d}: {other:?}"),
        }
    }
}

#[test]
fn lan_random_map_country_choices_survive_ready_and_launch() {
    // Match the multiplayer Create dialog. Only the random creator has a
    // header here. Pre-filling game.header hides dropped country requests.
    let mut settings = LaunchSettings {
        mode: 0,
        game_type: 2,
        field_0c: 1,
        random_map: Some(units("random")),
        state: launch().state,
        ..Default::default()
    };
    settings.map_random.header = data().rmc_header(&units("random")).unwrap();
    settings.map_random.size_x = 384;
    settings.map_random.size_y = 384;
    let mut host = LanNode::host(&config("Host"), &options(), settings, data()).unwrap();
    let mut client = LanNode::join(&config("Guest"), host.local_addr().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);

    let nation = |node: &mut LanNode, kingdom: &str, index| {
        let fields = [Field::Text(units(kingdom)), Field::Def { registry: registries::NATIONS, index }];
        assert!(node.request(descriptor::SET_KINGDOM_NATION_REQUEST, &fields).unwrap());
    };
    let faction = |node: &mut LanNode, index| {
        let fields = [Field::Text(units("kingdom_b")), Field::Def { registry: registries::FACTIONS, index }];
        assert!(node.request(descriptor::SET_KINGDOM_FACTION_REQUEST, &fields).unwrap());
    };
    nation(&mut host, "kingdom_a", 0);
    nation(&mut client, "kingdom_b", 1);
    faction(&mut client, 0);
    let ai = [Field::Text(units("kingdom_c")), Field::Text(Vec::new()), Field::Text(units("Computer"))];
    assert!(host.request(descriptor::CREATE_EXPLICIT_AI_REQUEST, &ai).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "AI and human countries", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().players.len() == 3 && record(n, "kingdom_b").faction == Some(0))
    });
    for node in [&host, &client] {
        assert_eq!(record(node, "kingdom_a").nation, Some(0));
        assert_eq!(record(node, "kingdom_b").nation, Some(1));
        assert!(node.session().players[2].ai);
    }

    // Host changes to another player's seat have to be accepted on *both*
    // nodes. Switching country invalidates an incompatible general.
    nation(&mut host, "kingdom_c", 2);
    nation(&mut host, "kingdom_b", 3);
    pump(&mut host, &mut client, &mut hs, &mut cs, "change countries", |h, c, _, _| {
        [h, c].iter().all(|n| record(n, "kingdom_b").nation == Some(3) && record(n, "kingdom_c").nation == Some(2))
    });
    for node in [&host, &client] {
        assert_eq!(record(node, "kingdom_b").faction, None);
        assert!(node.session().players[1].text_34.is_empty());
    }
    // The reverse must be rejected. The guest only has control of its own seat.
    nation(&mut client, "kingdom_a", 1);
    pump(&mut host, &mut client, &mut hs, &mut cs, "guest cannot change host", |_, _, _, cs| {
        cs.messages.iter().any(|m| m == "set_kingdom_nation_failed")
    });
    assert!(!hs.messages.iter().any(|m| m == "set_kingdom_nation_failed"));
    // The registry count is the drop-down's wire value for "Random".
    let random = client.data().registries().count(registries::NATIONS).unwrap() as u32;
    nation(&mut client, "kingdom_b", random);
    pump(&mut host, &mut client, &mut hs, &mut cs, "reset to Random", |h, c, _, _| {
        [h, c].iter().all(|n| record(n, "kingdom_b").nation.is_none() && n.session().players[1].text_30.is_empty())
    });
    nation(&mut client, "kingdom_b", 3);
    faction(&mut client, 3);
    let me = client.local_player().unwrap();
    assert!(client.request(descriptor::SET_READY_REQUEST, &[Field::Player(me), Field::Uint { width: 32, value: 1 }]).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "guest ready", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().players[1].status == 1)
    });
    host.start_launch().unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "launch", |_, _, hs, cs| hs.load && cs.load);
    assert_eq!(host.session().launch.active_map(), client.session().launch.active_map());
    for node in [&host, &client] {
        for (slot, index, name) in [("kingdom_a", 0, "nation_a"), ("kingdom_b", 3, "nation_d"), ("kingdom_c", 2, "nation_c")] {
            let player = node.session().players.iter().find(|p| p.kingdom == units(slot)).unwrap();
            assert_eq!(record(node, slot).nation, Some(index));
            assert_eq!(player.text_30, units(name));
        }
        assert_eq!(record(node, "kingdom_b").faction, Some(3));
        assert_eq!(node.session().players[1].text_34, units("faction_d"));
    }
}

fn configure_guest_and_ai(guest: &mut LanNode) {
    let ai_fields = [Field::Text(units("kingdom_c")), Field::Text(units("ai_profile")), Field::Text(units("Computer"))];
    assert!(guest.request(descriptor::CREATE_EXPLICIT_AI_REQUEST, &ai_fields).unwrap());
    for (id, kingdom, registry, index) in [
        (descriptor::SET_KINGDOM_NATION_REQUEST, "kingdom_b", registries::NATIONS, 1),
        (descriptor::SET_KINGDOM_FACTION_REQUEST, "kingdom_b", registries::FACTIONS, 0),
        (descriptor::SET_KINGDOM_NATION_REQUEST, "kingdom_c", registries::NATIONS, 3),
        (descriptor::SET_KINGDOM_FACTION_REQUEST, "kingdom_c", registries::FACTIONS, 3),
        (descriptor::SET_AI_HANDICAP_REQUEST, "kingdom_c", registries::HANDICAPS, 2),
    ] {
        assert!(guest.request(id, &[Field::Text(units(kingdom)), Field::Def { registry, index }]).unwrap());
    }
}

#[test]
fn guest_can_swap_with_own_ai_and_keep_country_general_and_difficulty() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let mut guest = LanNode::join(&config("Guest"), host.local_addr().unwrap(), data()).unwrap();
    let (mut hs, mut gs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut guest, &mut hs, &mut gs);
    let me = guest.local_player().unwrap();
    configure_guest_and_ai(&mut guest);
    pump(&mut host, &mut guest, &mut hs, &mut gs, "guest-owned AI", |h, g, _, _| {
        [h, g].iter().all(|n| record(n, "kingdom_c").ai_handicap == Some(2))
    });
    let ai = guest.session().players.iter().find(|p| p.ai).unwrap().id;
    let swap = [Field::Player(me), Field::Player(ai)];
    assert!(guest.request(descriptor::SWAP_PLAYER_KINGDOMS_REQUEST, &swap).unwrap());
    pump(&mut host, &mut guest, &mut hs, &mut gs, "swap with AI", |h, g, _, _| {
        [h, g].iter().all(|n| kingdoms(n) == [units("kingdom_a"), units("kingdom_c"), units("kingdom_b")])
    });
    for n in [&host, &guest] {
        let (human, computer) = (record(n, "kingdom_c"), record(n, "kingdom_b"));
        assert_eq!((human.nation, human.faction, human.ai_handicap), (Some(1), Some(0), None));
        assert_eq!((computer.nation, computer.faction, computer.ai_handicap), (Some(3), Some(3), Some(2)));
        assert_eq!(n.session().players[2].id, ai);
        assert_eq!(n.session().players[2].text_14, units("ai_profile"));
    }
}

#[test]
fn lan_team_change_releases_country_and_general_before_reusing_ai_seat() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let mut guest = LanNode::join(&config("Guest"), host.local_addr().unwrap(), data()).unwrap();
    let (mut hs, mut gs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut guest, &mut hs, &mut gs);
    configure_guest_and_ai(&mut guest);
    pump(&mut host, &mut guest, &mut hs, &mut gs, "AI choices", |h, g, _, _| {
        [h, g].iter().all(|n| {
            let ai = record(n, "kingdom_c");
            (ai.nation, ai.faction, ai.ai_handicap) == (Some(3), Some(3), Some(2))
        })
    });
    assert!(host.request(descriptor::SET_TEAMS_REQUEST, &[Field::Text(units("1v1"))]).unwrap());
    pump(&mut host, &mut guest, &mut hs, &mut gs, "reseat", |h, g, _, _| {
        [h, g].iter().all(|n| n.session().players.len() == 2)
    });
    let ai = [Field::Text(units("kingdom_c")), Field::Text(Vec::new()), Field::Text(units("Computer"))];
    assert!(host.request(descriptor::CREATE_EXPLICIT_AI_REQUEST, &ai).unwrap());
    pump(&mut host, &mut guest, &mut hs, &mut gs, "new random AI", |h, g, _, _| {
        [h, g].iter().all(|n| n.session().players.len() == 3)
    });
    for n in [&host, &guest] {
        let (human, computer) = (record(n, "kingdom_b"), record(n, "kingdom_c"));
        assert_eq!((human.nation, human.faction), (Some(1), Some(0)));
        assert_eq!((computer.nation, computer.faction, computer.ai_handicap), (None, None, None));
    }
}

#[test]
fn lan_staging_rename_toggle_ready_and_kick_on_both_peers() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let mut guest = LanNode::join(&config("Guest"), host.local_addr().unwrap(), data()).unwrap();
    let (mut hs, mut gs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut guest, &mut hs, &mut gs);
    let me = guest.local_player().unwrap();
    assert!(guest.request(descriptor::SET_PLAYER_NAME_REQUEST, &[Field::Player(me), Field::Text(units("Guest 2"))]).unwrap());
    for value in [1, 0] {
        assert!(guest.request(descriptor::SET_READY_REQUEST, &[Field::Player(me), Field::Uint { width: 32, value }]).unwrap());
        pump(&mut host, &mut guest, &mut hs, &mut gs, "name and ready", |h, g, _, _| {
            [h, g].iter().all(|n| {
                let p = &n.session().players[1];
                p.name == units("Guest 2") && p.status == value
            })
        });
    }
    assert!(host.request(descriptor::KICK_PLAYER_REQUEST, &[Field::Player(me)]).unwrap());
    pump(&mut host, &mut guest, &mut hs, &mut gs, "kick player", |h, _, _, gs| {
        h.session().players.len() == 1 && gs.disconnected == Some(Some(4))
    });
}

#[test]
fn lan_session_not_ready_report_and_leave() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let port = host.local_addr().unwrap().port();
    let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    let me = client.local_player().unwrap();

    // The client is not ready: the launch request reports instead of counting.
    host.start_launch().unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "not-ready report", |_, _, hs, cs| {
        hs.messages.iter().any(|m| m == "host_requested_players_ready") && cs.messages.iter().any(|m| m == "host_requested_players_ready_client_is_ready")
    });
    assert_eq!(host.session().host_countdown, 0, "no countdown started");

    // PlayerLeave with reason 4: ClientLeave on the host, type 11 to the client.
    host.request(descriptor::PLAYER_LEAVE_REQUEST, &[Field::Player(me), Field::Bounded { n: 13, value: 4 }]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "leave", |h, _, _, cs| h.session().players.len() == 1 && cs.disconnected == Some(Some(4)));
    assert!(hs.messages.iter().any(|m| m == "networking_player_kicked|s"));
}

#[test]
fn lan_session_launch_seed_is_the_same_on_both_nodes() {
    // With the map seed order (0x7710E0), and without it (one draw of the
    // session stream, whose state the joiner got in the snapshot).
    for seed in [Some(4242u32), None] {
        let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
        let port = host.local_addr().unwrap().port();
        let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
        let (mut hs, mut cs) = (Seen::default(), Seen::default());
        joined(&mut host, &mut client, &mut hs, &mut cs);
        let me = client.local_player().unwrap();
        client.request(descriptor::SET_READY_REQUEST, &[Field::Player(me), Field::Uint { width: 32, value: 1 }]).unwrap();
        pump(&mut host, &mut client, &mut hs, &mut cs, "ready", |h, _, _, _| h.session().players[1].status == 1);
        if let Some(seed) = seed {
            host.request(descriptor::SET_MAP_SEED_REQUEST, &[Field::Uint { width: 32, value: seed }]).unwrap();
        }
        host.start_launch().unwrap();
        pump(&mut host, &mut client, &mut hs, &mut cs, "launch", |_, _, hs, cs| hs.load && cs.load);
        let (h, c) = (host.session().launch.active_map().field_4c, client.session().launch.active_map().field_4c);
        assert_eq!(h, c, "0x776B20 gives both nodes one seed");
        match seed {
            Some(seed) => assert_eq!(h, seed),
            None => assert_ne!(h, 0),
        }
    }
}

/// TGC_SetSessionLoadMapOrder 0x779780 and the staging setters: the same stage
/// on both nodes, the people seated again on the new records.
#[test]
fn lan_session_map_order_on_both_nodes() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let port = host.local_addr().unwrap().port();
    let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);

    let mut game = aa_netcode::lobby::GameSettings::default();
    for k in ["north", "south"] {
        game.header.kingdoms.push(KingdomSetup { name: units(k), flag_28: true, ..Default::default() });
    }
    let fields = aa_netcode::lan::load_map_fields(&units("(2v2)Somewhere"), &game, 77, host.data()).unwrap();
    host.request(descriptor::SET_SESSION_LOAD_MAP_REQUEST, &fields).unwrap();
    host.request(descriptor::SET_MAP_SIZE_REQUEST, &[Field::Uint { width: 32, value: 320 }, Field::Uint { width: 32, value: 256 }]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the map order", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().launch.mode == 2 && n.session().launch.active_map().size_x == 320)
    });
    for n in [&host, &client] {
        let s = n.session();
        assert_eq!(s.launch.file, units("(2v2)Somewhere"));
        assert_eq!(s.map_crc, 77);
        assert_eq!(s.launch.active_map().size_y, 256);
        assert_eq!(s.launch.active_map().header.kingdoms.len(), 2);
        assert_eq!(kingdoms(n), vec![units("north"), units("south")], "the people sit down on the new records");
    }
    // a client may not order it: 0x779780 rejects, nothing changes
    let fields = aa_netcode::lan::load_map_fields(&units("(2v2)Elsewhere"), &game, 78, client.data()).unwrap();
    client.request(descriptor::SET_SESSION_LOAD_MAP_REQUEST, &fields).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the rejection", |_, _, _, cs| cs.messages.iter().any(|m| m == "session_order_rejected"));
    assert_eq!(host.session().launch.file, units("(2v2)Somewhere"));

    // the format text travels and reseats (0x75E2D0)
    host.request(descriptor::SET_TEAMS_REQUEST, &[Field::Text(units("1v1"))]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the format", |h, c, _, _| h.session().info_text == units("1v1") && c.session().info_text == units("1v1"));

    // The same scenario with changed rules keeps the edited kingdom record.
    let choose = [Field::Text(units("south")), Field::Def { registry: registries::NATIONS, index: 1 }];
    assert!(client.request(descriptor::SET_KINGDOM_NATION_REQUEST, &choose).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "picked country", |h, c, _, _| {
        [h, c].iter().all(|n| record(n, "south").nation == Some(1))
    });
    let selection = host.session().field_154;
    game.conditions.rules.push(aa_netcode::lobby::WorldRule { rule: Some(0), enabled: true, value: 1 });
    let fields = aa_netcode::lan::load_map_fields(&units("(2v2)Somewhere"), &game, 77, host.data()).unwrap();
    assert!(host.request(descriptor::SET_SESSION_LOAD_MAP_REQUEST, &fields).unwrap());
    assert!(host.request(descriptor::SET_TEAMS_REQUEST, &[Field::Text(units("1v1"))]).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "scenario rule update", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().launch.active_map().conditions == game.conditions)
    });
    for node in [&host, &client] {
        assert_eq!(node.session().field_154, selection);
        assert_eq!(node.session().info_text, units("1v1"));
        assert_eq!(record(node, "south").nation, Some(1));
    }
}

/// 0x754880: whoever paused unpauses, with two humans the other cannot, and the
/// next pause of the same client waits for the delay.
#[test]
fn lan_session_pause_vote() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let port = host.local_addr().unwrap().port();
    let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    let set = |v: u32| [Field::Uint { width: 1, value: v }];

    client.request(descriptor::SET_PAUSED_REQUEST, &set(1)).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the pause", |h, c, _, _| h.timeline().paused && c.timeline().paused);
    assert!(hs.messages.iter().any(|m| m == "networking_vote_to_pause_player_game_paused|s"));

    // the host is not who paused, and there are only two humans
    host.request(descriptor::SET_PAUSED_REQUEST, &set(0)).unwrap();
    client.request(descriptor::SET_READY_REQUEST, &[Field::Player(client.local_player().unwrap()), Field::Uint { width: 32, value: 1 }]).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the order of the host passed", |h, _, _, _| h.session().players.iter().all(|p| p.status != 0));
    assert!(host.timeline().paused, "only the client who paused unpauses");

    client.request(descriptor::SET_PAUSED_REQUEST, &set(0)).unwrap();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the end of the pause", |h, c, _, _| !h.timeline().paused && !c.timeline().paused);
    assert!(cs.messages.iter().any(|m| m == "networking_vote_to_pause_player_game_unpaused|s"));
}

/// Leaving: the type 10 of a client makes the PlayerLeave of the host with
/// reason 5, the type 8 of a host ends the session of its clients.
#[test]
fn lan_session_leaving_tells_the_others() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let port = host.local_addr().unwrap().port();
    let mut client = LanNode::join(&config("Client"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    client.leave();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the client leaves", |h, _, _, _| h.session().players.len() == 1);
    assert!(hs.messages.iter().any(|m| m == "networking_player_quit|s"));

    let mut client = LanNode::join(&config("Second"), format!("127.0.0.1:{port}").parse().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    host.leave();
    pump(&mut host, &mut client, &mut hs, &mut cs, "the host leaves", |_, _, _, cs| cs.disconnected == Some(None));
}

#[test]
fn lan_scenario_country_lock_does_not_follow_the_seat_to_a_random_map() {
    let mut settings = launch();
    settings.mode = 2;
    settings.game.header.kingdoms[1].nation = Some(1);
    settings.map_scenario.header = settings.game.header.clone();
    let mut host = LanNode::host(&config("Host"), &options(), settings, data()).unwrap();
    // The front end orders the initial format immediately, before the first frame.
    assert!(host.request(descriptor::SET_TEAMS_REQUEST, &[Field::Text(units("1v1"))]).unwrap());
    let mut client = LanNode::join(&config("Guest"), host.local_addr().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    let choose = [Field::Text(units("kingdom_b")), Field::Def { registry: registries::NATIONS, index: 3 }];
    assert!(client.request(descriptor::SET_KINGDOM_NATION_REQUEST, &choose).unwrap());
    let ready = [Field::Player(client.local_player().unwrap()), Field::Uint { width: 32, value: 1 }];
    assert!(client.request(descriptor::SET_READY_REQUEST, &ready).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "scenario choice processed", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().players[1].status == 1)
    });
    for n in [&host, &client] {
        assert_eq!(n.session().info_text, units("1v1"), "first host request was dropped");
        assert_eq!(record(n, "kingdom_b").nation, Some(1), "fixed scenario nation must win");
    }

    let rmc = Field::Named { kind: aa_orders::payload::NameKind::RandomMapConfig, units: units("random") };
    assert!(host.request(descriptor::SET_RMC_REQUEST, &[rmc]).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "random map", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().launch.mode == 0)
    });
    for n in [&host, &client] {
        assert_eq!(n.session().launch.game.header.kingdoms[1].nation, None);
    }
    assert!(client.request(descriptor::SET_KINGDOM_NATION_REQUEST, &choose).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "unlocked random nation", |h, c, _, _| {
        [h, c].iter().all(|n| record(n, "kingdom_b").nation == Some(3))
    });
}

#[test]
fn lan_random_map_options_and_rule_edits_preserve_seats() {
    use aa_netcode::lobby::{NamedWord, RmcSettings, WorldConditions, WorldRule};
    let rules_data = || {
        let mut d = data();
        d.reg.slots.insert(registries::WORLD_RULES.0, (0..7).map(|i| format!("rule_{i}")).collect());
        d.reg.world_rule_kinds[1] = 2;
        d
    };
    let mut host = LanNode::host(&config("Host"), &options(), launch(), rules_data()).unwrap();
    let mut client = LanNode::join(&config("Guest"), host.local_addr().unwrap(), rules_data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    let mut settings = RmcSettings {
        list_4: vec![NamedWord { name: units("grass"), value: 0.25f32.to_bits() }],
        list_10: vec![NamedWord { name: units("towns"), value: 4.5f32.to_bits() }],
        ..Default::default()
    };
    let mut rules = WorldConditions {
        rules: vec![
            WorldRule { rule: Some(0), enabled: true, value: 1 },
            WorldRule { rule: Some(1), enabled: true, value: 200.5f32.to_bits() },
        ],
        ..Default::default()
    };
    let send = |node: &mut LanNode, opts: &RmcSettings, rules: &WorldConditions, size| {
        let fields = aa_netcode::lan::random_map_fields(&units("random"), opts, rules, size, node.data()).unwrap();
        assert!(node.request(descriptor::SET_RANDOM_MAP_REQUEST, &fields).unwrap());
    };
    send(&mut host, &settings, &rules, (384, 512));
    assert!(host.request(descriptor::SET_TEAMS_REQUEST, &[Field::Text(units("1v1"))]).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "combined map order", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().launch.mode == 0)
    });
    let choose = [Field::Text(units("kingdom_b")), Field::Def { registry: registries::NATIONS, index: 1 }];
    assert!(client.request(descriptor::SET_KINGDOM_NATION_REQUEST, &choose).unwrap());
    assert!(host.request(descriptor::CREATE_EXPLICIT_AI_REQUEST, &[Field::Text(units("kingdom_c")), Field::Text(Vec::new()), Field::Text(units("AI"))]).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "seat choices", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().players.len() == 3 && record(n, "kingdom_b").nation == Some(1))
    });
    let seats = kingdoms(&host);
    for node in [&host, &client] {
        let launch = &node.session().launch;
        assert_eq!((launch.map_random.size_x, launch.map_random.size_y), (384, 512));
        assert_eq!(launch.rmc_settings, settings);
        assert_eq!(launch.map_random.conditions, rules);
    }
    settings.list_10[0].value = 9.5f32.to_bits();
    rules.rules[1].value = 310.75f32.to_bits();
    send(&mut host, &settings, &rules, (1024, 1024));
    assert!(host.request(descriptor::SET_TEAMS_REQUEST, &[Field::Text(units("1v1"))]).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "updated options", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().launch.rmc_settings == settings && n.session().launch.map_random.conditions == rules)
    });
    // The guest cannot replace the host's choices. The ready request is a barrier.
    send(&mut client, &RmcSettings::default(), &WorldConditions::default(), (384, 384));
    let ready = [Field::Player(client.local_player().unwrap()), Field::Uint { width: 32, value: 1 }];
    assert!(client.request(descriptor::SET_READY_REQUEST, &ready).unwrap());
    pump(&mut host, &mut client, &mut hs, &mut cs, "guest order processed", |h, c, _, _| {
        [h, c].iter().all(|n| n.session().players[1].status == 1)
    });
    for node in [&host, &client] {
        assert_eq!(kingdoms(node), seats);
        assert_eq!(record(node, "kingdom_b").nation, Some(1));
        let map = node.session().launch.active_map();
        assert_eq!((map.size_x, map.size_y), (1024, 1024));
        assert_eq!(node.session().launch.rmc_settings, settings);
        assert_eq!(node.session().launch.map_random.conditions, rules);
    }
}

#[test]
fn failed_lobby_query_reply_does_not_end_the_session() {
    use aa_netcode::udp::Transport;
    use std::net::SocketAddr;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    // Two discovery requests arrive in one frame. The first reply fails.
    struct Queries {
        pending: u8,
        replies: Arc<AtomicUsize>,
    }
    impl Transport for Queries {
        fn local_addr(&self) -> aa_netcode::Result<SocketAddr> {
            Ok("127.0.0.1:7290".parse().unwrap())
        }
        fn send_to(&mut self, bytes: &[u8], _: SocketAddr) -> aa_netcode::Result<()> {
            let sent = self.replies.fetch_add(1, Ordering::Relaxed);
            assert_eq!(&bytes[..5], &[0, 0, 0, 0, 2 - sent as u8]);
            if sent == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock).into());
            }
            Ok(())
        }
        fn recv_from(&mut self, buf: &mut [u8]) -> aa_netcode::Result<Option<(usize, SocketAddr)>> {
            if self.pending == 0 {
                return Ok(None);
            }
            buf[..7].copy_from_slice(&[0xfe, 0xfd, 0, 0, 0, 0, self.pending]);
            self.pending -= 1;
            Ok(Some((7, "127.0.0.1:12345".parse().unwrap())))
        }
    }
    let replies = Arc::new(AtomicUsize::new(0));
    let path = Queries { pending: 2, replies: replies.clone() };
    let mut host = LanNode::host_on(Box::new(path), &config("Host"), &options(), launch(), data()).unwrap();
    host.frame(&mut aa_netcode::lan::NoWorld).unwrap();
    assert!(host.running());
    assert_eq!(replies.load(Ordering::Relaxed), 2);
}

#[test]
fn lagging_player_countdown_clears_on_recovery() {
    use aa_netcode::lan::ConnectionState;
    use aa_netcode::udp::{Transport, UdpTransport};
    use std::net::{SocketAddr, UdpSocket};
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

    // Delay a duplicate of the last real packet until the peer is waiting.
    struct Replay {
        udp: UdpTransport,
        duplicate: Arc<AtomicBool>,
        last: Option<(Vec<u8>, SocketAddr)>,
    }
    impl Transport for Replay {
        fn local_addr(&self) -> aa_netcode::Result<SocketAddr> {
            self.udp.local_addr()
        }
        fn send_to(&mut self, bytes: &[u8], to: SocketAddr) -> aa_netcode::Result<()> {
            self.udp.send_to(bytes, to)
        }
        fn recv_from(&mut self, buffer: &mut [u8]) -> aa_netcode::Result<Option<(usize, SocketAddr)>> {
            if self.duplicate.swap(false, Ordering::Relaxed) {
                let (bytes, addr) = self.last.as_ref().unwrap();
                buffer[..bytes.len()].copy_from_slice(bytes);
                return Ok(Some((bytes.len(), *addr)));
            }
            let incoming = self.udp.recv_from(buffer)?;
            if let Some((len, addr)) = incoming {
                self.last = Some((buffer[..len].to_vec(), addr));
            }
            Ok(incoming)
        }
    }
    let duplicate = Arc::new(AtomicBool::new(false));
    let udp = UdpTransport::new(UdpSocket::bind("127.0.0.1:0").unwrap()).unwrap();
    let replay = Replay { udp, duplicate: duplicate.clone(), last: None };
    let mut host = LanNode::host_on(Box::new(replay), &config("Host"), &options(), launch(), data()).unwrap();
    let mut client = LanNode::join(&config("Guest"), host.local_addr().unwrap(), data()).unwrap();
    let (mut hs, mut cs) = (Seen::default(), Seen::default());
    joined(&mut host, &mut client, &mut hs, &mut cs);
    let remote = client.local_player().unwrap();
    let local = host.local_player().unwrap();
    assert_eq!(host.connection_state(local), Some(ConnectionState::Local));
    assert!(matches!(host.connection_state(remote), Some(ConnectionState::Connected { .. })));
    // Keep the host responsive but stop pumping the client for three seconds.
    let started = Instant::now();
    let mut first = None;
    let mut warnings = 0;
    loop {
        assert!(started.elapsed() < Duration::from_secs(8), "silence never counted down");
        for e in host.frame(&mut aa_netcode::lan::NoWorld).unwrap() {
            if matches!(e, LanEvent::PeerTimedOut { .. }) {
                warnings += 1;
            }
        }
        if let Some(ConnectionState::Waiting { seconds_left }) = host.connection_state(remote) {
            if seconds_left < *first.get_or_insert(seconds_left) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(warnings, 1);
    assert_eq!(first, Some(aa_netcode::lan::LOST_PATIENCE as u32));
    duplicate.store(true, Ordering::Relaxed);
    let events = host.frame(&mut aa_netcode::lan::NoWorld).unwrap();
    assert!(!events.iter().any(|e| matches!(e, LanEvent::PeerTimedOut { .. })));
    assert!(matches!(host.connection_state(remote), Some(ConnectionState::Waiting { seconds_left }) if seconds_left < first.unwrap()));
    pump(&mut host, &mut client, &mut hs, &mut cs, "connection restored", |h, c, _, _| {
        matches!(h.connection_state(remote), Some(ConnectionState::Connected { .. }))
            && matches!(c.connection_state(local), Some(ConnectionState::Connected { .. }))
    });
    assert_eq!(host.session().players.len(), 2);
}

#[test]
fn simultaneous_guests_keep_their_own_seats_and_ready_votes() {
    let mut host = LanNode::host(&config("Host"), &options(), launch(), data()).unwrap();
    let mut guests = ["First", "Second"].map(|name| {
        LanNode::join(&config(name), host.local_addr().unwrap(), data()).unwrap()
    });
    let mut sent = [false; 2];
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(15), "waiting for both ready votes");
        // Give the host both connect datagrams in the same frame. Its
        // snapshots must each resume immediately after that guest's join.
        for (i, guest) in guests.iter_mut().enumerate() {
            guest.frame(&mut aa_netcode::lan::NoWorld).unwrap();
            if guest.joined() && !sent[i] {
                let id = guest.local_player().unwrap();
                let local = guest.session().players.iter().find(|p| p.id == id).unwrap();
                assert_eq!(local.name, units(["First", "Second"][i]));
                let fields = [Field::Player(id), Field::Uint { width: 32, value: 1 }];
                sent[i] = guest.request(descriptor::SET_READY_REQUEST, &fields).unwrap();
            }
        }
        host.frame(&mut aa_netcode::lan::NoWorld).unwrap();
        let ready = |n: &LanNode| n.session().players.len() == 3 &&
            n.session().players.iter().all(|p| matches!(p.status, 1 | 2));
        if sent == [true, true] && ready(&host) && guests.iter().all(ready) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_ne!(guests[0].local_player(), guests[1].local_player());
    let roster = |n: &LanNode| n.session().players.iter()
        .map(|p| (p.id, p.name.clone(), p.kingdom.clone(), p.status))
        .collect::<Vec<_>>();
    for guest in &guests {
        assert_eq!(roster(guest), roster(&host));
    }
}

#[test]
fn team_chat_only_reaches_the_senders_team_and_public_chat_reaches_everyone() {
    let opts = HostOptions { allow_observers: true, ..options() };
    let mut host = LanNode::host(&config("Host"), &opts, launch(), data()).unwrap();
    let mut ally = LanNode::join(&config("Ally"), host.local_addr().unwrap(), data()).unwrap();
    joined(&mut host, &mut ally, &mut Seen::default(), &mut Seen::default());
    let mut rival = LanNode::join(&config("Rival"), host.local_addr().unwrap(), data()).unwrap();
    let mut game = Fake { allies: vec![host.local_player().unwrap(), ally.local_player().unwrap()], ..Default::default() };
    let start = Instant::now();
    while [&host, &ally, &rival].iter().any(|node| node.session().players.len() != 3 || !node.joined()) {
        assert!(start.elapsed() < Duration::from_secs(12), "third player did not join");
        for node in [&mut host, &mut ally, &mut rival] {
            node.frame(&mut game).unwrap();
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    // A public message after each restricted one acts as a delivery barrier.
    let send = |node: &mut LanNode, kind, text: &str| {
        let fields = [Field::Uint { width: 32, value: 0 }, Field::Uint { width: 32, value: 0 }, Field::Text(units(text))];
        assert!(node.request(kind, &fields).unwrap());
    };
    send(&mut ally, descriptor::TEAM_CHAT_REQUEST, "allies");
    // The host moves both allied players to observer. Their next team
    // message should still exclude the remaining seated player.
    let mut seen: [Vec<(bool, String)>; 3] = Default::default();
    let mut moved = false;
    while seen.iter().any(|messages| messages.last().is_none_or(|(_, text)| text != "all")) {
        assert!(start.elapsed() < Duration::from_secs(18), "chat failed to arrive: {seen:?}");
        for (i, node) in [&mut host, &mut ally, &mut rival].into_iter().enumerate() {
            for e in node.frame(&mut game).unwrap() {
                if let LanEvent::Chat { team, fields, .. } = e && let Field::Text(text) = &fields[2] {
                    seen[i].push((team, String::from_utf16_lossy(text)));
                }
            }
        }
        if !moved && !seen[0].is_empty() && !seen[1].is_empty() {
            moved = true;
            for id in &game.allies {
                assert!(host.request(descriptor::SET_PLAYER_KINGDOM_REQUEST, &[Field::Player(*id), Field::Text(Vec::new())]).unwrap());
            }
            game.allies.clear();
            send(&mut host, descriptor::TEAM_CHAT_REQUEST, "observers");
            send(&mut host, descriptor::PUBLIC_CHAT_REQUEST, "all");
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(seen[0], vec![(true, "allies".into()), (true, "observers".into()), (false, "all".into())]);
    assert_eq!(seen[1], seen[0]);
    assert_eq!(seen[2], vec![(false, "all".into())]);
}
