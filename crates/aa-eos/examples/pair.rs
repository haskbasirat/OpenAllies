//! Two independent OS profiles run `pair host <tag>` and `pair join <tag>`.
//! Use a fresh 32-digit hexadecimal tag per run. The first half identifies
//! the test lobby and the full tag must match in the initial P2P message.
//! This avoids cross-talk between test runs. Use a dedicated test deployment.
use aa_eos::{Config, Event, Link, LobbyInfo, LobbySpec, Service, UserId};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const COUNT: usize = 100;
const SIZES: [usize; 10] = [1, 64, 300, 1153, 1169, 1170, 1171, 4096, 20_000, 65_535];
const USAGE: &str = "pair library | pair (host|join) <32 hex digits> [cache folder]";
type Check<T> = Result<T, &'static str>;

fn main() -> ExitCode {
    // Reject even "0" so this test never depends on how a particular build
    // interprets the device reset option.
    if std::env::var_os("AA_EOS_NEW_DEVICE_ID").is_some() {
        eprintln!("Unset AA_EOS_NEW_DEVICE_ID before running pair.");
        return ExitCode::from(2);
    }
    let mut args = std::env::args_os().skip(1);
    let role = args.next().unwrap_or_default();
    let tag = args.next();
    let cache = args.next().map(PathBuf::from);
    let result = match (role.to_str(), tag.as_deref().and_then(|s| s.to_str())) {
        (Some("library"), None) if tag.is_none() => Service::check_library()
            .map(|()| println!("the library loaded and has every function"))
            .map_err(|_| "could not load the SDK and its required functions"),
        (Some(role @ ("host" | "join")), Some(tag)) if valid_tag(tag) && args.next().is_none() => {
            run(role, &tag.to_ascii_lowercase(), cache)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn valid_tag(tag: &str) -> bool {
    tag.len() == 32 && tag.bytes().all(|b| b.is_ascii_hexdigit())
}

fn run(role: &str, tag: &str, cache: Option<PathBuf>) -> Check<()> {
    let config =
        Config::load("OpenAllies", "Pair Test", cache).map_err(|_| "configuration unavailable")?;
    let service = Service::start(config).map_err(|_| "failed to start service")?;
    let hosting = role == "host";
    service.sign_in(if hosting { "TestHost" } else { "TestGuest" });
    let me = wait(&service, 60, |event| match event {
        Event::SignedIn { user } => Some(user),
        _ => None,
    })?;
    println!("signed in");
    let spec = LobbySpec {
        name: "OpenAllies network test".into(),
        map: "P2P test".into(),
        players: 1,
        max_players: 2,
        version: format!("pair-{}", &tag[..16]),
        ..LobbySpec::default()
    };
    let result = if hosting {
        host(&service, &me, spec, tag)
    } else {
        join(&service, &me, &spec, tag)
    };
    // Leave even on a timeout or a bad response. Keep the original failure.
    service.leave_lobby();
    let left = wait(&service, 10, |e| {
        matches!(e, Event::LobbyLeft).then_some(())
    });
    result.and(left)?;
    println!("left lobby");
    Ok(())
}

// Never print SDK messages, player IDs, addresses, or search results.
fn poll<T>(service: &Service, mut pick: impl FnMut(Event) -> Option<T>) -> Check<Option<T>> {
    for event in service.poll() {
        match event {
            Event::StartFailed(_) => return Err("platform startup failed"),
            Event::SignedOut { .. } => return Err("signed out unexpectedly"),
            Event::SignInFailed(f)
            | Event::LobbyCreateFailed(f)
            | Event::LobbyUpdateFailed(f)
            | Event::LobbySearchFailed(f)
            | Event::LobbyJoinFailed(f) => {
                eprintln!("SDK result code {}", f.code);
                return Err(f.doing);
            }
            Event::SdkLog(line) if line.starts_with("leaving the lobby:") => {
                return Err("failed to leave lobby");
            }
            _ => {
                if let Some(value) = pick(event) {
                    return Ok(Some(value));
                }
            }
        }
    }
    if service.finished() {
        return Err("service stopped");
    }
    Ok(None)
}

fn wait<T>(service: &Service, seconds: u64, mut pick: impl FnMut(Event) -> Option<T>) -> Check<T> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        if let Some(value) = poll(service, &mut pick)? {
            return Ok(value);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("timed out waiting for service")
}

fn sample(index: usize) -> Vec<u8> {
    (0..SIZES[index % SIZES.len()])
        .map(|n| (n * 7 + index) as u8)
        .collect()
}

// Both ends check the entire sequence. A retry of the last packet is valid
// after a lost reply but can never increase the count.
struct Echo {
    peer: Option<SocketAddr>,
    last: Vec<u8>,
    next: Vec<u8>,
    received: usize,
}

impl Echo {
    fn new(tag: &str) -> Self {
        Self {
            peer: None,
            last: Vec::new(),
            next: tag.as_bytes().to_vec(),
            received: 0,
        }
    }

    fn accept(&mut self, from: SocketAddr, packet: &[u8]) -> bool {
        if packet.is_empty() || self.peer.is_some_and(|peer| peer != from) {
            return false;
        }
        if packet == self.last {
            return true;
        }
        if packet != self.next {
            return false;
        }
        self.peer = Some(from);
        self.last = std::mem::take(&mut self.next);
        self.next = match self.received {
            COUNT => b"done".to_vec(),
            n if n < COUNT => sample(n),
            _ => Vec::new(),
        };
        self.received += 1;
        true
    }

    fn complete(&self) -> bool {
        self.received == COUNT + 2 // opening tag, COUNT samples, then done
    }
}

fn host(service: &Service, me: &UserId, spec: LobbySpec, tag: &str) -> Check<()> {
    service.create_lobby(spec);
    wait(service, 60, |e| {
        matches!(e, Event::LobbyCreated { .. }).then_some(())
    })?;
    println!("lobby created");
    let mut link = service.link(me);
    let mut buffer = vec![0u8; 65_535];
    let mut echo = Echo::new(tag);
    let mut finished = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(240) {
        poll(service, |_| None::<()>)?;
        while let Some((n, from)) = link.recv_from(&mut buffer) {
            if from == link.local_addr() || !echo.accept(from, &buffer[..n]) {
                continue;
            }
            if !link.send_to(&buffer[..n], from) {
                return Err("failed to queue reply");
            }
            if echo.complete() {
                finished.get_or_insert_with(Instant::now);
            }
        }
        // Keep answering retries while the guest receives the last reply.
        if finished.is_some_and(|t| t.elapsed() >= Duration::from_secs(3)) {
            println!("verified and echoed all {COUNT} datagrams");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Err("host timed out before completing the exchange")
}

fn select_lobby(list: Vec<LobbyInfo>, spec: &LobbySpec, me: &UserId) -> Check<Option<LobbyInfo>> {
    let mut matches = list.into_iter().filter(|l| {
        l.version == spec.version
            && l.name == spec.name
            && l.map == spec.map
            && l.max_players == 2
            && !l.password
            && l.owner != *me
    });
    let first = matches.next();
    if matches.next().is_some() {
        return Err("ambiguous test lobby, use a fresh tag");
    }
    Ok(first)
}

fn join(service: &Service, me: &UserId, spec: &LobbySpec, tag: &str) -> Check<()> {
    let start = Instant::now();
    let lobby = loop {
        if start.elapsed() > Duration::from_secs(120) {
            return Err("test lobby not found");
        }
        service.find_lobbies();
        let list = wait(service, 30, |event| match event {
            Event::LobbiesFound(list) => Some(list),
            _ => None,
        })?;
        if let Some(lobby) = select_lobby(list, spec, me)? {
            break lobby;
        }
        std::thread::sleep(Duration::from_secs(3));
    };
    service.join_lobby(&lobby);
    let (id, owner) = wait(service, 60, |e| match e {
        Event::LobbyJoined { id, owner } => Some((id, owner)),
        _ => None,
    })?;
    if id != lobby.id || owner != lobby.owner {
        return Err("unexpected lobby or host");
    }
    let mut link = service.link(me);
    let host = link.add_peer(&owner);
    if host == link.local_addr() {
        return Err("two independent players required");
    }
    println!("joined test lobby");
    let mut buffer = vec![0u8; 65_535];
    roundtrip(service, &mut link, host, tag.as_bytes(), &mut buffer)?;
    for index in 0..COUNT {
        let data = sample(index);
        let then = Instant::now();
        if let Err(message) = roundtrip(service, &mut link, host, &data, &mut buffer) {
            eprintln!(
                "failed at datagram {} of {COUNT} ({} bytes)",
                index + 1,
                data.len()
            );
            return Err(message);
        }
        if index < SIZES.len() {
            println!(
                "{} bytes returned in {} ms",
                data.len(),
                then.elapsed().as_millis()
            );
        }
    }
    roundtrip(service, &mut link, host, b"done", &mut buffer)?;
    println!("all {COUNT} datagrams came back");
    Ok(())
}

fn roundtrip(
    service: &Service,
    link: &mut Link,
    host: SocketAddr,
    data: &[u8],
    buffer: &mut [u8],
) -> Check<()> {
    for _ in 0..10 {
        if !link.send_to(data, host) {
            return Err("failed to queue datagram");
        }
        let sent = Instant::now();
        while sent.elapsed() < Duration::from_millis(1500) {
            if let Some((n, from)) = link.recv_from(buffer)
                && from == host
                && &buffer[..n] == data
            {
                return Ok(());
            }
            poll(service, |_| None::<()>)?;
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    Err("no matching reply")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "123456789abcdef0123456789abcdef0";

    #[test]
    fn require_explicit_test_tag() {
        assert!(valid_tag(TAG));
        for invalid in [
            "",
            "pair",
            "Bob",
            &TAG[..31],
            "123456789abcdef0123456789abcdef!",
        ] {
            assert!(!valid_tag(invalid));
        }
    }

    #[test]
    fn rejects_unrelated_or_ambiguous_lobbies() {
        let me = UserId("guest".into());
        let spec = LobbySpec {
            name: "example".into(),
            map: "test".into(),
            version: format!("pair-{}", &TAG[..16]),
            ..LobbySpec::default()
        };
        let lobby = LobbyInfo {
            id: "test".into(),
            owner: UserId("host".into()),
            name: spec.name.clone(),
            map: spec.map.clone(),
            version: spec.version.clone(),
            password: false,
            players: 1,
            max_players: 2,
        };
        let mut other = lobby.clone();
        other.version = "pair".into();
        assert!(
            select_lobby(vec![other.clone()], &spec, &me)
                .unwrap()
                .is_none()
        );
        assert!(
            select_lobby(vec![other, lobby.clone()], &spec, &me)
                .unwrap()
                .is_some()
        );
        assert!(
            select_lobby(vec![lobby.clone()], &spec, &lobby.owner)
                .unwrap()
                .is_none()
        );
        assert!(select_lobby(vec![lobby.clone(), lobby], &spec, &me).is_err());
    }

    #[test]
    fn only_one_peer_can_complete_the_full_sequence() {
        let mut echo = Echo::new(TAG);
        let guest = SocketAddr::from(([127, 0, 0, 1], 1));
        let other = SocketAddr::from(([127, 0, 0, 1], 2));
        assert!(!echo.accept(other, &TAG.as_bytes()[..16]));
        assert!(!echo.accept(guest, b"done"));
        assert!(echo.accept(guest, TAG.as_bytes()));
        assert!(!echo.accept(other, TAG.as_bytes()));
        assert!(!echo.accept(other, &sample(0)));
        assert!(!echo.accept(guest, &sample(1)));
        for i in 0..COUNT {
            assert!(!echo.accept(guest, b"done"));
            let data = sample(i);
            assert!(echo.accept(guest, &data));
            assert!(echo.accept(guest, &data));
            assert!(!echo.complete());
        }
        assert!(!echo.accept(other, b"done"));
        assert!(echo.accept(guest, b"done"));
        assert!(echo.accept(guest, b"done"));
        assert!(echo.complete());
    }
}
