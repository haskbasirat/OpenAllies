# One download for Internet games and updates

For Development 44 and later, run `package_online.py` locally on each
ordinary CI package. Use the resulting ZIP unchanged for both new players
and signed updates. The tool leaves the CI package untouched. The two ZIPs
have the same filename, so keep the outputs in a separate directory.
Signing and publishing are separate steps.

## Release owner checks

**Anyone who receives the ZIP can recover every player setting.** Use only
a dedicated, untrusted public player client. Check its policy in the Epic
Developer Portal. Require a user and restrict permissions to the services
needed for device login, lobbies and peer connections. Verify the intended
live deployment. Never use trusted-server, developer, build-tool, signing
or personal account credentials. Players use a device ID for Internet
games. This package does not require an Epic Games account.

Use `--approve-player-client` only after checking that these specific player
settings are approved for distribution. Use `--approve-runtime-distribution`
only after checking the accepted SDK terms, distribution rights for all
target binaries, the notices and how players will accept the end-user terms.
The flags confirm the operator's review for this run. The tool cannot
verify portal policy, legal approval or live login.

## Inputs

Use an ordinary ZIP from a trusted build and its adjacent `.zip.sha256`.
The checksum verifies file integrity only. The tool checks
the platform, build, file list, permissions, hashes, scripts, lobby entry
point and `OpenAllies.online` support in both applications without running them.

Prepare the following private files outside the source checkout.

```text
sdk-archive/
  SDK/Bin/
    EOSSDK-Win64-Shipping.dll
    EOSSDK-Win64-Shippingarm64.dll
    libEOSSDK-Linux-Shipping.so
    libEOSSDK-LinuxArm64-Shipping.so
    libEOSSDK-Mac-Shipping.dylib
  ThirdPartyNotices/ThirdPartySoftwareNotice.txt
player/
  openallies-ids.txt
  client-secret.txt
approved/EPIC-ONLINE-SERVICES-NOTICE.txt
windows-x64/Microsoft.VC143.CRT/
  msvcp140.dll
  vcruntime140.dll
  vcruntime140_1.dll
windows-arm64/Microsoft.VC143.CRT/
  msvcp140.dll
  vcruntime140.dll
```

- Supply the extracted Epic SDK 1.19.2.1, CL58105819. Only the selected
  platform's library and the matching third-party notice are read. Both
  must match the pinned SHA-256 values. The Mac library contains both CPU
  architectures. The optional voice component is unused.
- For Windows targets, assemble and verify on Windows. Pass `--crt-root`
  pointing directly at the licensed desktop Visual Studio redistributable
  directory for the target CPU, or a flat folder staged by `windows_crt.py`.
  The tool checks architecture, runtime versions and Microsoft signatures.
  The selected DLLs ship beside the programs. Omit this option on Linux and Mac.
- In `player/openallies-ids.txt` use one ASCII `KEY=value` line for each
  of `EOS_PRODUCT_ID`, `EOS_SANDBOX_ID`, `EOS_DEPLOYMENT_ID` and `EOS_CLIENT_ID`.
  Blank lines and full-line `#` comments are omitted from the output.
  Use one 16–64 character player-client token in `player/client-secret.txt`. The folder
  must contain exactly those two regular files. No settings are discovered
  automatically or taken from environment variables.
- Review the [OpenAllies end-user notice](../crates/aa-eos/END-USER-NOTICE.txt)
  for the release. Pass the approved UTF-8 notice with `--notice`. The
  packager rejects text marked as a draft or awaiting review and includes
  the SDK's third-party terms separately.

## Run locally

Use a private output directory outside the checkout and separate from the
ordinary packages. Use a filesystem supporting hard links, such as NTFS.
The following example uses placeholder paths and requires both prior approvals.

```sh
python -B research/package_online.py --build 44 --platform linux-x64 \
  --base-zip /private/base/OpenAllies-Development-44-linux-x64.zip \
  --sdk-root /private/sdk-archive --player-config /private/player \
  --notice /private/approved/EPIC-ONLINE-SERVICES-NOTICE.txt \
  --out-dir /private/online-packages \
  --approve-player-client --approve-runtime-distribution
```

Repeat with the corresponding base ZIP for each target. For example, on
Windows x64 use `--platform windows-x64`, the matching Windows base ZIP
and `--crt-root C:\private\windows-x64\Microsoft.VC143.CRT`.
The tool refuses to overwrite an existing output ZIP or checksum.

## Contents and verification

The output `OpenAllies-Development-44-<platform>.zip` carries the original
executables, license and scripts, updated instructions, both notices and
`OpenAllies.online`. Windows packages also include the selected runtime
DLLs. The manifest records `distribution` as `online-device` and includes
the SHA-256 of every payload file.

`OpenAllies.online` is a ZIP with exactly two uncompressed entries. The
first, `player.json`, contains the four IDs and `EOS_CLIENT_SECRET` as
strings. The second is the unmodified SDK library under its platform
filename. The resource keeps these inputs together for updates. It does
not encrypt them. The package leaves any existing local `eos/` files alone.

Add `--verify-only` to the same command to recheck the ZIP against all
inputs. Before release, test an update and a clean install without developer
settings. Check device login, lobby search and a match with another player.
Use only the verified output directory when preparing the signed update feed.
Local packaging tests use synthetic inputs and mock Windows DLL selection.
Run `python -B research/test_release_packaging.py`.
