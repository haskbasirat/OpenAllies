# OpenAllies desktop releases

Players start **OpenAllies** or use the primary script in their download.
The launcher checks for signed updates when enabled. A player can keep
playing the installed copy if the network is unavailable.

The launcher checks at startup and every 30 minutes while idle. Players
can disable automatic checks in Settings and check manually in Updates.
After an unavailable check, it retries in five minutes while idle.

For a notification without an installer, publish a newer, non-draft,
non-prerelease GitHub release named with the next development tag, such
as `development-44`, and mark it **Latest**. The launcher can display
**New update available** and link to that release when no newer signed
package is available. It reads the tag from [GitHub's latest release API](https://docs.github.com/en/rest/releases/releases#get-the-latest-release).
Only a matching package in a verified signed feed enables **Update &
restart**. The GitHub release response cannot supply an installer, a
download URL, or a signature. The CLI checks the signed channel only.
A verification failure is shown to the player.

## Packages

| Update identifier | Platform | Rust target | Primary script |
| --- | --- | --- | --- |
| `windows-x64` | Windows x64 | `x86_64-pc-windows-msvc` | `Start.cmd` |
| `windows-arm64` | Windows ARM64 | `aarch64-pc-windows-msvc` | `Start.cmd` |
| `macos-arm64` | Mac with Apple silicon | `aarch64-apple-darwin` | `Start.command` |
| `macos-x64` | Mac with Intel processor | `x86_64-apple-darwin` | `Start.command` |
| `linux-x64` | Linux x64 | `x86_64-unknown-linux-gnu` | `start.sh` |
| `linux-arm64` | Linux ARM64 | `aarch64-unknown-linux-gnu` | `start.sh` |

The packages contain two native executables, two scripts, the license,
instructions and the file manifest. Keep them together in a writable
folder. During setup each player selects their own Axis & Allies (2004)
folder containing `Data.rwd`. The second-player script opens the game
directly with a separate profile.

The updater uses system curl and the system certificate store. Linux
also needs the graphics and sound libraries used by the game. On Ubuntu
install curl, a Vulkan driver, and the X11 libraries `libxkbcommon0`,
`libxkbcommon-x11-0` and `libxcb-xkb1` for X11 sessions.

The table describes build targets. Record a smoke test on each supported
host before claiming that release works there. The macOS ZIP is a flat
distribution. Signing the feed is separate from signing the native
executables and Apple notarization.

## Preparing a build

Development 44 uses version `0.44.0`. Increase the build number and version
in `crates/aa-updater/src/lib.rs` for a new release. Update the game title
in `crates/aa-bevy/src/scene.rs` and the corresponding tests. Put concise
release notes in `research/development<build>/changes.txt`, one change per
line. Use a new number and tag after publishing. An existing installation
will ignore an update with the same build and version.

Both executables use generated tables from a prepared development checkout.
These files are excluded from Git. To check them locally, run
`python -B research/release_inputs.py`. The historical baseline filename
in that list is a compile-time dependency.

For a local package, use your compiled binaries and a new output folder.
This example assumes a clean source commit.

```sh
python -B research/package_release.py --build 44 --platform linux-arm64 \
  --game-bin crates/aa-bevy/target/aarch64-unknown-linux-gnu/release/AxisAlliesBevy \
  --launcher-bin target/aarch64-unknown-linux-gnu/release/OpenAllies \
  --out-dir target/packages/Development-44-linux-arm64
```

The packaging script checks binary headers, architecture, build markers,
paths, filenames and file digests. Use the path remapping flags from
`.github/workflows/build-releases.yml` when compiling for distribution.
The script preserves Unix execute permissions inside the ZIP.

### Internet play with device IDs

The launcher and game compile with the eos feature by default. Internet mode in the game connects through a device ID after the player accepts the online terms. LAN and direct connections work independently.

The ordinary CI artifacts contain the executables and launcher scripts. For Internet play, use the [local packaging procedure](../research/package_online.md) to prepare the final ZIP for each platform. Use the **same final file** for a new installation and the signed update. Each download includes the appropriate native runtime, player settings, terms and notices. Existing user configuration remains untouched. Keep the two sets of archives in separate folders.

Run the [device login, lobby and peer checks](../crates/aa-eos/README.md) using isolated OS profiles. Test both a new installation and an upgrade. Never include a developer account, trusted-server credential, access token or signing key in any package.

## Optional hosted builds

The manual **Build Multi-Platform OpenAllies Releases** workflow uses
read-only repository permissions. It builds the six packages, collects
them in the **openallies-packages-44** workflow artifact and previews the
feed. It never signs a release or publishes one.

Use hosted runners only when those machines are approved to handle your
private build tables. From a prepared checkout, create the allowlisted
input bundle in a private folder outside the checkout.

```sh
python -B research/release_inputs.py --bundle /private/build-inputs.zip
```

Supply an authenticated, short-lived direct HTTPS download URL as
`OA_BUILD_INPUTS_URL` and the printed SHA-256 digest as
`OA_BUILD_INPUTS_SHA256` through GitHub Actions secrets. Use a trusted
revision for the manual run. Every runner checks the digest and exact
file list before writing missing tables. Keep the input ZIP and signing
keys out of Git, public downloads and workflow artifacts. The launcher
and game build on each runner without access to the signing keys.

For a one-off build without a download server, the restore step also accepts
the same bundle encoded as base64 in temporary Actions secrets named
OA_BUILD_TABLE_0 through OA_BUILD_TABLE_9. Split the encoded string in
order into chunks of at most 28,000 characters, with no line breaks.
Keep OA_BUILD_INPUTS_SHA256 set to the digest of the original ZIP.
Remove the temporary secrets when all the runners have restored the inputs.

After a successful build on main, run **Check native OpenAllies startup**
with the numeric run ID of the package build. Each job downloads its own
archive on a matching CPU and OS, checks the revision, checksums and file
modes and starts both programs with `--version` without any player data.
Testing a battle or opening
the graphical launcher requires a separate session with a display.

## Publishing an update

1. Collect the ordinary ZIPs and checksums from one commit. For Development
   44 and later, [assemble and verify the final packages](../research/package_online.md)
   in a separate folder such as `/private/online-packages`. Test those ZIPs
   and use that folder for both preview and signing. The final ZIPs have
   the same filenames as the ordinary CI packages.
2. Preview the exact platform list, download URLs, sizes and digests.

   ```sh
   python -B research/publish_openallies_update.py --build 44 --version 0.44.0 \
     --notes research/development44/changes.txt --release-dir /private/online-packages \
     --require-all-platforms --dry-run
   ```

   For a limited release, omit `--require-all-platforms` and supply only
   the platforms you intend to distribute. A missing platform has no
   installable update.

   From Development 44 onward, signing requires a verified `online-device`
   package for every included platform. CI can still preview a set of
   ordinary packages with `--dry-run` and no `--signing-key`. The publisher
   rejects a mix of ordinary and final packages even in a preview.
3. On the release owner's machine, repeat the command replacing
   `--dry-run` with `--output-dir target/signed-feed`. The existing signer
   verifies the result against the trusted public keys. Optionally add
   `--site ../playopenallies-site` in the same invocation to stage identical
   bytes in the website's `site/updates` folder. Both actions are local.
4. Create a draft GitHub release for `development-44`. Attach each platform
   ZIP under its original filename, its checksum, and the two signed feed
   files `openallies.json` and `openallies.json.sig`. Publish the reviewed
   release and mark it **Latest** so the launcher can discover it. If using
   the website, deploy the matching files under `/updates/` after the
   downloads are live. A ZIP alone cannot enable in-app installation.
5. From a previous build, check the launcher or run
   `OpenAllies --check-update`. Confirm that the offered download matches
   that system's platform and that the new launcher reports the intended
   version after installation.
6. For a six-platform release, run **Check public OpenAllies release** on
   `main`. Supply the build number, the full source commit from the package
   manifests and the SHA-256 of the locally signed `openallies.json`.
   Each native runner checks its public ZIP and checksum against that feed,
   starts both executables with `--version` and loads the Epic runtime to
   check its device, lobby and peer functions. It does not sign in or play
   a match. Test multiplayer separately with two device profiles.

Run `python -B research/test_release_packaging.py` for a local synthetic
test. This exercises packaging, metadata and staging without private files,
network access or a real signing operation.
