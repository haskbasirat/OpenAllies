# Local online installer for Development 44 and later

Use `package_online.py` only for a **separate, approved full installation**.
It has no network, sign or publish step. Ordinary builds and signed updates
continue to use `package_release.py`. The updater protects the installed EOS
runtime and configuration and rejects an installer containing those files.
Keep the full installers out of the release feed and CI artifacts.

## Release owner checks

The player credential is recoverable by anyone who receives the ZIP.
Supply a dedicated player client only. Check its actual policy in the Epic
Developer Portal, require a user, and allow only the game services in use.
Verify the production deployment, the linked Epic Account Services application,
the requested Basic Profile, Friends List and Presence permissions, and
brand approval for public sign-in. Never use trusted-server, developer,
build-tool, signing or personal account credentials.

Use `--approve-player-client` only after checking that these specific player
settings are approved for distribution. Use `--approve-runtime-distribution`
only after checking the accepted SDK terms, approval for the target binaries
and notices, and how players will accept the end-user terms. The flags record
operator confirmation for this run. The tool cannot verify portal policy,
legal approval, or live login. If either approval is missing, keep the
ordinary ZIP and do not claim clean-install online access.

## Inputs

Use an ordinary ZIP from a trusted build and its adjacent `.zip.sha256`.
The checksum verifies file integrity only. The tool checks
the platform, build, file list, permissions, hashes and both applications'
online SDK entry points without running them.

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
```

- Supply the extracted Epic SDK 1.19.2.1, CL58105819. Only the selected
  platform's library and the matching third-party notice are read. Both
  must match the pinned SHA-256 values. The Mac library contains both CPU
  architectures. Windows machines need the Microsoft Visual C++ runtime
  for their CPU. The optional voice component is unused.
- In `player/openallies-ids.txt` use one ASCII `KEY=value` line for each
  of `EOS_PRODUCT_ID`, `EOS_SANDBOX_ID`, `EOS_DEPLOYMENT_ID` and `EOS_CLIENT_ID`.
  Blank lines and full-line `#` comments are omitted from the output.
  Use one 16–64 character token in `player/client-secret.txt`. The folder
  must contain exactly those two regular files. No settings are discovered
  automatically or taken from environment variables.
- Provide a reviewed UTF-8 end-user notice for OpenAllies and Epic Online
  Services addressing warranties and liability. The repository draft is
  rejected. The SDK's third-party terms are included separately.

## Run locally

Use a private output directory outside the checkout and separate from the
ordinary packages. Use a filesystem supporting hard links, such as NTFS.
The following example uses placeholder paths and requires both prior approvals.

```sh
python -B research/package_online.py --build 44 --platform windows-x64 \
  --base-zip /private/base/OpenAllies-Development-44-windows-x64.zip \
  --sdk-root /private/sdk-archive --player-config /private/player \
  --notice /private/approved/EPIC-ONLINE-SERVICES-NOTICE.txt \
  --out-dir /private/full-installers \
  --approve-player-client --approve-runtime-distribution
```

Repeat with the corresponding base ZIP for each target. The resulting
`OpenAllies-Online-Development-44-<platform>.zip` and checksum are never
overwritten. The installer contains the original executables, license and
scripts, updated instructions and manifest, the platform library, both
notices and the two approved player files under `eos/`.

Add `--verify-only` to the same command to recheck an existing installer
against all inputs. Before release, test both the Internet lobby and Epic
Friends on a clean target with no developer settings. Local unit tests use
synthetic inputs only. Run `python -B research/test_release_packaging.py`.
