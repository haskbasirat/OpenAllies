//! An opt-in live check of the two steps behind the Internet lobby browser.
//! Never reset a device ID, host a match, join another player or log player data.
use aa_eos::{Config, Event, Service};
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires local EOS runtime and player configuration, uses Epic device login"]
fn device_login_and_lobby_search() {
    assert!(
        std::env::var_os("AA_EOS_NEW_DEVICE_ID").is_none(),
        "Unset AA_EOS_NEW_DEVICE_ID before running this check."
    );
    let config = Config::load("OpenAllies", "Lobby check", None).expect("online configuration");
    let service = Service::start(config).expect("start EOS");
    service.sign_in("OpenAllies");
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut searching = false;
    while Instant::now() < deadline {
        for event in service.poll() {
            match event {
                Event::SignedIn { .. } if !searching => {
                    searching = true;
                    service.find_lobbies();
                }
                Event::LobbiesFound(_) if searching => return,
                Event::StartFailed(_) => panic!("EOS platform did not start"),
                Event::SignedOut { .. } => panic!("EOS signed out before search completed"),
                Event::SignInFailed(e) | Event::LobbySearchFailed(e) => panic!("{e}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "Timed out during {}",
        if searching {
            "lobby search"
        } else {
            "device login"
        }
    );
}
