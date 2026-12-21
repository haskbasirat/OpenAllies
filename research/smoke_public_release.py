"""Check an official public release against the owner's locally verified feed digest.

The feed supplies expected hashes, never download locations. No tokens, signing
keys, Epic initialization, player login, or graphical startup are involved.
"""
import io
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import sysconfig
import tempfile
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, build_opener
import zipfile

if __package__:
    from . import package_online as online, package_release as base
else:
    import package_online as online
    import package_release as base


RELEASES = "https://github.com/haskbasirat/OpenAllies/releases/download"
EXPORTS = ("EOS_Initialize", "EOS_Shutdown", "EOS_Platform_Create", "EOS_Platform_Tick",
           "EOS_Connect_CreateDeviceId", "EOS_Connect_Login", "EOS_Lobby_CreateLobby",
           "EOS_LobbySearch_Find", "EOS_P2P_SendPacket", "EOS_P2P_ReceivePacket")


class AssetRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        url = urlsplit(newurl)
        base.require(url.scheme == "https" and url.netloc in {
            "release-assets.githubusercontent.com", "objects.githubusercontent.com"
        } and url.path.startswith("/github-production-release-asset/"), "Unexpected download redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url: str, limit: int) -> bytes:
    with build_opener(AssetRedirect()).open(url, timeout=90) as response:
        data = response.read(limit + 1)
        base.require(response.status == 200 and 0 < len(data) <= limit, "Unexpected download size or status")
        return data


def run_checks(out: Path, spec: base.PlatformSpec, build: int, version: str) -> None:
    # Capture all child output. Only the fixed success message goes to the CI log.
    def run(*args):
        env = {"SYSTEMROOT": os.environ["SYSTEMROOT"]} if os.name == "nt" else {}
        return subprocess.check_output(args, cwd=out, env=env, stdin=subprocess.DEVNULL,
                                       stderr=subprocess.PIPE, timeout=30, text=True).strip()

    launcher = run(out / spec.launcher_name, "--version")
    base.require(launcher == f"OpenAllies Development {build} ({version}, build {build}, {spec.id})",
                 "Incorrect launcher version")
    base.require(run(out / spec.game_name, "--version") == f"OpenAllies - Development {build}",
                 "Incorrect game version")
    # Load only the vendor-pinned runtime in a disposable native interpreter.
    # Symbol resolution makes no SDK calls and releases the DLL when Python exits.
    run(sys.executable, "-I", "-B", "-c",
        "import ctypes,sys; lib=ctypes.CDLL(sys.argv[1]); [getattr(lib,k) for k in sys.argv[2:]]",
        out / spec.eos_lib, *EXPORTS)


def smoke(target: str, build: str, digest: str, revision: str) -> None:
    base.require(re.fullmatch(r"[1-9][0-9]*", build) and re.fullmatch(r"[a-fA-F0-9]{64}", digest)
                 and re.fullmatch(r"[a-fA-F0-9]{40}", revision), "Invalid release inputs")
    system = {"Darwin": "macos", "Windows": "windows", "Linux": "linux"}[platform.system()]
    cpu = {"x86_64": "x64", "amd64": "x64", "arm64": "arm64", "aarch64": "arm64"}[platform.machine().lower()]
    base.require(target == f"{system}-{cpu}", "Runner does not match target")
    if system == "windows":
        expected = "win-arm64" if cpu == "arm64" else "win-amd64"
        base.require(sysconfig.get_platform() == expected, "Windows Python must match the native CPU")
    spec = base.PLATFORMS[target]
    root = f"{RELEASES}/development-{build}"
    name = f"OpenAllies-Development-{build}-{target}.zip"
    feed = fetch(f"{root}/openallies.json", 1 << 20)
    base.require(base.digest_bytes(feed) == digest.lower(), "Feed digest mismatch")
    doc = json.loads(feed)
    latest = doc["latest"]
    base.require(doc["product"] == "openallies" and doc["schema"] == 2 and latest["build"] == int(build),
                 "Unexpected product, schema or build")
    asset = latest["downloads"][target]
    url = f"{root}/{name}"
    size = asset["size"]
    base.require(asset["name"] == name and asset["url"] == url and type(size) is int
                 and 0 < size <= online.MAX_ZIP and re.fullmatch(r"[a-f0-9]{64}", asset["sha256"]),
                 "Unexpected release asset")
    with tempfile.TemporaryDirectory(prefix="OpenAllies smoke ") as folder:
        archive = Path(folder) / name
        archive.with_suffix(".zip.sha256").write_bytes(fetch(url + ".sha256", 512))
        archive.write_bytes(fetch(url, size))
        base.require(archive.stat().st_size == size and base.digest_file(archive) == asset["sha256"],
                     "ZIP differs from pinned feed")
        files, _ = online.check_archive(archive, spec, online.payload_names(spec) | {"manifest.json"})
        manifest = json.loads(files.pop("manifest.json"))
        base.require(manifest["source_commit"] == revision.lower() and manifest["platform"] == target
                     and manifest["distribution"] == online.DISTRIBUTION and manifest["build_number"] == int(build)
                     and manifest["build"] == f"Development {build}"
                     and manifest["files"] == {key: base.digest_bytes(data) for key, data in files.items()}
                     and manifest["files"][online.THIRD_PARTY] == online.SDK_HASHES[online.THIRD_PARTY],
                     "Unexpected release manifest or file hashes")
        base.verify_binary_data(files[spec.game_name], files[spec.launcher_name], spec, int(build))
        online.verify_resource(files[online.RESOURCE], spec)
        # Write only the required executable files. Leave player settings in the archive.
        out = Path(folder) / "programs"
        out.mkdir()
        with zipfile.ZipFile(io.BytesIO(files[online.RESOURCE])) as bundle:
            (out / spec.eos_lib).write_bytes(bundle.read(spec.eos_lib))
        for executable in (spec.game_name, spec.launcher_name):
            (out / executable).write_bytes(files[executable])
            (out / executable).chmod(0o755)
        if system == "windows":
            for dll in online.windows_crt.names_for(spec):
                base.check_binary_format(files[dll], spec, dll)
                (out / dll).write_bytes(files[dll])
        run_checks(out, spec, int(build), latest["version"])
    print(f"{target} Development {build} verified. Both version checks and Epic runtime exports passed.")


if __name__ == "__main__":
    try:
        smoke(*(os.environ["SMOKE_" + key] for key in ("PLATFORM", "BUILD", "FEED_SHA256", "REVISION")))
    except Exception as exc:
        # A redirect may contain temporary URL parameters. Never log the URL or child output.
        raise SystemExit(f"Public release smoke check failed ({type(exc).__name__}).") from None
