# aa-eos

The game uses Epic Online Services for Internet lobbies and P2P networking.
Development 44 uses device login. No Epic account or Friends setup is required.
Both enable the `eos` feature by default. Build with `--no-default-features` to
omit it. LAN and direct connections still work in the game.

This crate and aa-bevy each have an independent workspace. The main workspace
also resolves the bindings through aa-launcher. No SDK is needed to compile.
Leave `EOS_SDK_DIR` unset during Cargo builds. On Windows, setting it at build
time makes `eos-sys` require an import library under `Lib/`. For development
with a runtime-only SDK folder, set it when starting the compiled program.

## Player downloads

The full installation includes the managed OpenAllies.online game resource. The runtime reads its player configuration in memory and verifies the native library against the pinned vendor release before caching it. The device ID remains in OS storage. A normal start never deletes that identity. See the [packaging guide](../../research/package_online.md).

## Development without a player package

- Place `EOSSDK-Win64-Shipping.dll` beside both executables on Windows.
  Developers can use `EOS_SDK_DIR/Bin` at run time. A missing library disables
  the online features while allowing both programs to start.
- `openallies-ids.txt`: `EOS_PRODUCT_ID`, `EOS_SANDBOX_ID`, `EOS_DEPLOYMENT_ID` and
  `EOS_CLIENT_ID`, one `KEY=value` per line.
- The client secret: `client-secret.txt` beside that file, or `AA_EOS_CLIENT_SECRET`.

The folder for the two files is `AA_EOS_CONFIG_DIR`, else `eos/` beside the program,
else `target/eos/` of any folder above the program or the current directory.

A release that carries the DLL must carry `END-USER-NOTICE.txt` too.

## Optional Friends development code (hidden in 44)

Link the configured client to an Epic Account Services application with
Basic Profile, Friends List and Presence permissions. The launcher calls
`Service::sign_in_epic` only when the player requests it. Epic's own account
portal handles sign-in and consent. No password or token is passed to the UI.
The [Epic privacy rules](https://dev.epicgames.com/docs/epic-online-services/accounts-and-social/eos-epic-account-services/eos-data-privacy-visibility)
limit the list to friends who have also allowed access for this application.
The game's anonymous device login works independently of account sign-in.

Keep the same service for retries. Poll `Service::poll` for platform errors
and `Service::poll_social` for account changes and sorted friends snapshots.
After sign-in, the launcher queries the list once through
[Epic's Friends Interface](https://dev.epicgames.com/docs/epic-online-services/accounts-and-social/eos-friends-interface?lang=en-US).
SDK notifications keep membership and presence up to date.
`refresh_friends` reads the cached list and requests current names and
presence. It retries the list query only if the initial download failed.
An empty list counts as a successful download. `sign_out_epic` ends the
session and the next sign-in starts a new query. Late callbacks cannot
update later sessions.

The ignored test `installed_sdk_supports_the_social_interfaces_without_signing_in`
loads local runtime configuration, creates the platform and checks account,
friends and presence notifications without prompting for login. To test live
data, sign in from the launcher with an account authorized for the deployment,
check a consenting friend's name and status, refresh, and sign out.

## Online components

- `api.rs` resolves the SDK's functions at run time. The compiler checks
  signatures declared by `eos-sys`. Additional Friends, User Info and Presence
  functions use the C API with the bound option and callback types.
- `worker/social.rs` handles portal login, logout, presence updates and the
  friends list. `worker/social/sdk.rs` holds the Epic service handles.
- `worker.rs`: one thread owns the SDK, makes every call and ticks the platform.
- `service.rs`: what the game holds. Commands in, events and datagrams out. Nothing
  blocks and nothing touches the SDK.
- `frame.rs`: datagrams up to 65,535 bytes over P2P packets of 1,170.
- `addr.rs`: a player's IPv4 address on this path, computed from the ProductUserId, so
  every machine computes the same one (the session sends these to its peers).
- `config.rs`: the IDs and the secret. Nothing prints the secret.

The client's `net/eos.rs` is the front end: the Internet panel of `LobbyMenu`, the
list, and `aa_netcode::udp::Transport` over the link.

## Trying it without the game

To check the Internet browser with one device, run
`cargo test --test live_lobby -- --ignored` from this crate with local
settings and the runtime beside the test executable. You can also compile
with `--no-run` and then run that executable with `--ignored` and
`EOS_SDK_DIR` set. This uses Epic device login and searches for lobbies.
An empty list is a successful search. It never hosts or joins a game.
It does not test Epic Account Services or connectivity between two players.

For a two-player network test, use two independent OS profiles on the same
test deployment. Windows and native Linux under WSL can each run their own
build. Two Windows processes under the same user share a device ID, even
with separate `APPDATA` or cache folders. Leave `AA_EOS_NEW_DEVICE_ID` unset.
The test refuses to run if it is present. A first login can register a new
anonymous player on that deployment.

Build the example on each platform. Run `pair library` first to check local
SDK loading without a login. Generate a fresh 32-digit hexadecimal tag for
each run (for example, `[guid]::NewGuid().ToString('N')` in PowerShell).
Replace `<tag>` with the same value on both machines.

    cargo build --release --example pair
    target/release/examples/pair library
    target/release/examples/pair host <tag>
    target/release/examples/pair join <tag>

Run the host and wait for `lobby created` before starting the guest on the
other profile. The lobby advertises the first half of the tag publicly.
The guest matches that test lobby and sends the full tag directly to the
host. Both peers check 100 datagrams, from 1 to 65,535 bytes, then leave
the lobby. Both processes should exit successfully. No display names,
addresses or lobby listings are printed.
