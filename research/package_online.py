"""Prepare one device-login ZIP for new installs and signed updates. Never publishes.

See research/package_online.md. All player settings in the ZIP are recoverable.
Use only a dedicated, untrusted client approved for distribution.
"""
from __future__ import annotations

import argparse
import io
import json
import os
from pathlib import Path
import re
import stat
import tempfile
import zipfile

if __package__:
    from . import windows_crt
    from . import package_release as base
else:
    import package_release as base
    import windows_crt


# Runtime file fingerprints from Epic's EOS-SDK-58105819-Release-v1.19.2.1.zip.
# A version change needs new pins for the binaries AND matching third-party terms.
RESOURCE = "OpenAllies.online"
THIRD_PARTY = "ThirdPartySoftwareNotice.txt"
DISTRIBUTION = "online-device"
SDK_HASHES = {
    "EOSSDK-Win64-Shipping.dll": "ab25af350c48856633d671a16e8469277f9acee39186d69fe5b2a26100d738e8",
    "EOSSDK-Win64-Shippingarm64.dll": "ef4fd2d301ee9eccbdc756ee8e74002abb7f15aebc409f4f6b04f1745856335d",
    "libEOSSDK-Linux-Shipping.so": "05c88b7adb10bfe3dc89d133af7318422838ab6909c06dcd3e74bd2af4ac2309",
    "libEOSSDK-LinuxArm64-Shipping.so": "e62f372892bf5c8f04dacfda803984abc751dd7a661a8732a404396fe59de0e1",
    "libEOSSDK-Mac-Shipping.dylib": "42851f9fe019194ecefc932096cfe7b70a584d126316b46f8e32a6de2119b282",
    THIRD_PARTY: "9aa38890a43af9304c06ac03f8ba6288bba7373ad73474633b6200caf3198c32",
}
IDS = ("EOS_PRODUCT_ID", "EOS_SANDBOX_ID", "EOS_DEPLOYMENT_ID", "EOS_CLIENT_ID")
CONFIG_NAMES = {"openallies-ids.txt", "client-secret.txt"}
MAX_ZIP = 1 << 30


def require(ok: bool, message: str) -> None:
    if not ok:
        raise SystemExit("package_online: " + message)


def read_input(path: Path, maximum: int) -> bytes:
    require(not path.is_symlink() and path.is_file() and 0 < path.stat().st_size <= maximum,
            "Missing, linked, empty, or oversized input.")
    return path.read_bytes()


def payload_names(spec: base.PlatformSpec) -> set[str]:
    names = {*spec.payload_files, RESOURCE, base.EOS_NOTICE, THIRD_PARTY}
    if spec.os_family == "windows":
        names.update(windows_crt.names_for(spec))
    return names


def config_bytes(values: dict[str, str]) -> bytes:
    keys = (*IDS, "EOS_CLIENT_SECRET")
    require(isinstance(values, dict) and set(values) == set(keys)
            and all(isinstance(v, str) for v in values.values()), "Incomplete player settings.")
    require(all(re.fullmatch(r"[A-Za-z0-9_.-]{1,64}", values[k]) for k in IDS),
            "Invalid player ID field.")
    require(re.fullmatch(r"[A-Za-z0-9_+./=-]{16,64}", values["EOS_CLIENT_SECRET"]),
            "Invalid player-client credential.")
    return json.dumps({k: values[k] for k in keys}, separators=(",", ":")).encode("ascii")


def player_settings(folder: Path) -> dict[str, str]:
    # Never consult the environment, a developer installation, or target/eos.
    require(not folder.is_symlink() and not folder.resolve().is_relative_to(base.ROOT)
            and {p.name for p in folder.iterdir()} == CONFIG_NAMES,
            "Use a dedicated external player configuration folder with exactly two files.")
    values = {}
    for line in read_input(folder / "openallies-ids.txt", 4096).splitlines():
        if not line.strip() or line.lstrip().startswith(b"#"):
            continue
        key, _, value = line.partition(b"=")
        field = key.strip().decode("ascii")
        require(field in IDS and field not in values,
                "Invalid, unexpected or duplicate player ID field.")
        values[field] = value.strip().decode("ascii")
    secret = read_input(folder / "client-secret.txt", 128).removesuffix(b"\n").removesuffix(b"\r")
    values["EOS_CLIENT_SECRET"] = secret.decode("ascii")
    return values


def make_resource(library: bytes, settings: dict[str, str], spec: base.PlatformSpec) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", allowZip64=False) as archive:
        for name, data in (("player.json", config_bytes(settings)), (spec.eos_lib, library)):
            info = zipfile.ZipInfo(name)  # deterministic timestamp, no descriptors on BytesIO
            info.create_system = base.ZIP_HOST_UNIX
            info.external_attr = base.MODE_REG_FILE
            archive.writestr(info, data, compress_type=zipfile.ZIP_STORED)
    return buffer.getvalue()


def verify_resource(data: bytes, spec: base.PlatformSpec) -> None:
    """Validate the public player resource without extracting or printing its contents."""
    try:
        require(0 < len(data) <= (128 << 20) + 65536, "Invalid online resource size.")
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            require(archive.namelist() == ["player.json", spec.eos_lib] and not archive.comment
                    and all(i.compress_type == zipfile.ZIP_STORED and i.file_size == i.compress_size
                            and not (i.comment or i.extra or i.flag_bits)
                            for i in archive.infolist())
                    and archive.getinfo("player.json").file_size <= 4096
                    and archive.getinfo(spec.eos_lib).file_size <= 128 << 20,
                    "Unexpected online resource layout.")
            player = archive.read("player.json")
            require(player == config_bytes(json.loads(player)), "Unexpected player settings format.")
            library = archive.read(spec.eos_lib)
            require(base.digest_bytes(library) == SDK_HASHES[spec.eos_lib], "Unexpected SDK runtime.")
            base.check_binary_format(library, spec, spec.eos_lib)
    except Exception:
        raise SystemExit("package_online: Invalid online resource.") from None


def runtime_files(root: Path, notice: Path, spec: base.PlatformSpec) -> dict[str, bytes]:
    files = {
        spec.eos_lib: read_input(root / "SDK/Bin" / spec.eos_lib, 128 << 20),
        THIRD_PARTY: read_input(root / "ThirdPartyNotices/ThirdPartySoftwareNotice.txt", 4 << 20),
    }
    for name, data in files.items():
        require(base.digest_bytes(data) == SDK_HASHES[name], "Unexpected SDK runtime or third-party notice.")
    base.check_binary_format(files[spec.eos_lib], spec, spec.eos_lib)
    text = read_input(notice, 1 << 20)
    body = text.decode("utf-8-sig").casefold()
    require(all(term in body for term in ("epic online services", "openallies", "warrant", "liabil"))
            and not any(term in body for term in ("draft", "not yet reviewed", "private key", "\0"))
            and not re.search(r"eos_[a-z_]+\s*=", body),
            "Provide the reviewed OpenAllies end-user notice, not a draft.")
    base.check_no_local_paths(text, base.EOS_NOTICE)
    files[base.EOS_NOTICE] = text
    return files


def checksum(path: Path) -> bytes:
    return f"{base.digest_file(path)}  {path.name}\n".encode("ascii")


def check_archive(path: Path, spec: base.PlatformSpec, names: set[str],
                  expected: dict[str, bytes] | None = None) -> tuple[dict[str, bytes], tuple]:
    require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= MAX_ZIP,
            "Missing or oversized archive.")
    require(read_input(path.with_suffix(".zip.sha256"), 512).strip() == checksum(path).strip(),
            "Archive checksum mismatch.")
    files = {}
    with zipfile.ZipFile(path) as archive:
        require(sorted(archive.namelist()) == sorted(names)
                and sum(i.file_size for i in archive.infolist()) <= MAX_ZIP,
                "Unexpected archive contents.")
        for info in archive.infolist():
            name = info.filename
            mode = base.MODE_REG_EXEC if spec.is_executable(name) else base.MODE_REG_FILE
            require((info.external_attr >> 16) == (mode >> 16), "Unexpected archive permissions.")
            data = archive.read(info)
            if expected is None:
                files[name] = data
            else:
                require(data == expected[name], "Installer differs from approved inputs.")
        return files, archive.getinfo("manifest.json").date_time


def assemble(args: argparse.Namespace, spec: base.PlatformSpec) -> tuple[dict[str, bytes], tuple]:
    files, timestamp = check_archive(args.base_zip, spec, {*spec.payload_files, "manifest.json"})
    manifest = json.loads(files.pop("manifest.json"))
    require(manifest["build"] == f"Development {args.build}" and manifest["build_number"] == args.build
            and manifest["platform"] == spec.id and re.fullmatch(r"[0-9a-f]{40}", manifest["source_commit"])
            and manifest["files"] == {name: base.digest_bytes(data) for name, data in files.items()},
            "Invalid base build, platform, revision or file checksums.")
    require(all(files[name] == data for name, data in base.render_scripts(spec).items()),
            "Unexpected launch scripts in base package.")
    base.verify_binary_data(files[spec.game_name], files[spec.launcher_name], spec, args.build)
    runtime = runtime_files(args.sdk_root, args.notice, spec)
    library = runtime.pop(spec.eos_lib)
    files.update(runtime)
    if spec.os_family == "windows":
        crt = windows_crt.files_for(spec, args.crt_root, files[spec.game_name], files[spec.launcher_name])
        require(set(crt) == set(windows_crt.names_for(spec)), "Unexpected Windows runtime file list.")
        files.update(crt)
    files["README.txt"] = base.render_fallback_readme(args.build, spec, online_install=True)
    settings = player_settings(args.player_config)
    resource = make_resource(library, settings, spec)
    verify_resource(resource, spec)
    credential = settings["EOS_CLIENT_SECRET"].encode("ascii")
    require(all(credential not in data for data in files.values()),
            "The player credential also appears outside the approved configuration.")
    files[RESOURCE] = resource
    require(set(files) == payload_names(spec), "Unexpected device-login package contents.")
    manifest["distribution"] = DISTRIBUTION
    manifest["files"] = {name: base.digest_bytes(data) for name, data in sorted(files.items())}
    files["manifest.json"] = (json.dumps(manifest, indent=2) + "\n").encode()
    return files, timestamp


def create(path: Path, files: dict[str, bytes], timestamp: tuple, spec: base.PlatformSpec) -> None:
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        with zipfile.ZipFile(staged, "x", allowZip64=False) as archive:
            for name, data in sorted(files.items()):
                info = zipfile.ZipInfo(name, timestamp)
                info.create_system = base.ZIP_HOST_UNIX
                info.external_attr = base.MODE_REG_EXEC if spec.is_executable(name) else base.MODE_REG_FILE
                archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
        sidecar = staged.with_suffix(".zip.sha256")
        sidecar.write_bytes(checksum(staged))
        check_archive(staged, spec, set(files), files)
        # Same filesystem, exclusive creation. Never replace the base, another
        # package or a pre-existing checksum. No loose copies of player settings.
        staged.chmod(stat.S_IRUSR | stat.S_IWUSR)
        os.link(staged, path)
        try:
            os.link(sidecar, path.with_suffix(".zip.sha256"))
        except OSError:
            path.unlink()
            raise


class Parser(argparse.ArgumentParser):
    def error(self, message: str) -> None:
        # argparse normally echoes unrecognised arguments, potentially credentials.
        raise SystemExit("package_online: Invalid arguments or missing approvals. See --help.")


def main(argv: list[str] | None = None) -> int:
    parser = Parser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--build", type=int, required=True)
    parser.add_argument("--platform", choices=sorted(base.PLATFORMS), required=True)
    for arg in ("base-zip", "sdk-root", "player-config", "notice", "out-dir"):
        parser.add_argument("--" + arg, type=Path, required=True)
    parser.add_argument("--crt-root", type=Path, help="Windows only. Folder of app-local Visual C++ runtime DLLs.")
    parser.add_argument("--approve-player-client", action="store_true", required=True,
                        help="Confirm the untrusted, user-required device client is approved for distribution.")
    parser.add_argument("--approve-runtime-distribution", action="store_true", required=True,
                        help="Confirm the runtime, end-user terms and notices are approved for this build.")
    parser.add_argument("--verify-only", action="store_true", help="Compare an existing package to all inputs.")
    args = parser.parse_args(argv)
    spec = base.PLATFORMS[args.platform]
    try:
        require(spec.os_family != "windows" or args.crt_root is not None,
                "Windows packages require --crt-root.")
        directory = args.out_dir.resolve()
        require(args.build >= 44 and not directory.is_relative_to(base.ROOT)
                and directory != args.base_zip.resolve().parent and directory != args.player_config.resolve(),
                "Use Development 44 or later and a separate private output directory outside the checkout.")
        path = directory / f"OpenAllies-Development-{args.build}-{spec.id}.zip"
        if not args.verify_only:
            require(not path.exists() and not path.with_suffix(".zip.sha256").exists(),
                    "Installer or checksum already exists.")
        files, timestamp = assemble(args, spec)
        if args.verify_only:
            check_archive(path, spec, set(files), files)
        else:
            create(path, files, timestamp, spec)
    except Exception:
        # I/O, archive and parser errors may contain private names, values or
        # local paths. Never forward them to a console or CI log.
        raise SystemExit("package_online: Invalid input or file operation failed. See package_online.md.") from None
    print(f"Verified device-login package for {spec.id}, Development {args.build}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
