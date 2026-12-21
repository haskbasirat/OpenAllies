#!/usr/bin/env python3
"""Build and sign the OpenAllies Schema 2 multi-platform update feed (owner's local tool).

    python -B research/publish_openallies_update.py \
        --build 43 --version 0.43.0 --notes notes-dev43.txt \
        --site /path/to/playopenallies-site \
        --release-url-base https://github.com/haskbasirat/OpenAllies/releases/download/development-43 \
        [--release-dir release/Development-43] [--released 2026-12-19] [--dry-run]

What it does:
  1. Discovers packaged platform ZIP archives from `--archive <platform>=<path>` and/or
     `--release-dir` (defaulting to `release/Development-<build>` and
     `release/Development-<build>-*`), validates each archive's internal `manifest.json`,
     and computes exact byte size and SHA-256 checksums.
  2. Builds the Schema 2 OpenAllies update feed JSON (`product: "openallies"`) matching
     `crates/aa-updater/src/feed.rs` and validates every URL, filename, size, and checksum.
  3. Signs the exact UTF-8 JSON bytes with RSA-3072 PKCS#1 v1.5 SHA-256 using
     `~/.playopenallies-update-key/primary.xml` (or `backup.xml` with `--use-backup-key`,
     or `--signing-key` for isolated local tests) and verifies the signature against
     `crates/aa-updater/keys/public-keys.xml` (in pure Python and, on Windows, in .NET).
  4. Stages openallies.json and openallies.json.sig for release attachments
     (--output-dir), the website (--site), or both. Never uploads or deploys.

In `--dry-run` mode:
  - Never writes to `--site`.
  - From Development 44, ordinary CI archives are for unsigned previews only.
    Signing requires a complete online-device payload in every selected archive.
  - Never reads `~/.playopenallies-update-key/`. Only signs if an explicit `--signing-key`
    is passed (for isolated local verification with a throwaway key).
"""
from __future__ import annotations

import argparse
import base64
import datetime
import difflib
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile

if __package__:
    from .package_release import PLATFORMS
    from . import package_online
else:
    from package_release import PLATFORMS
    import package_online


ROOT = Path(__file__).resolve().parent.parent
DEFAULT_PUBLIC_KEYS = ROOT / "crates" / "aa-updater" / "keys" / "public-keys.xml"
DEFAULT_KEY_FOLDER = Path.home() / ".playopenallies-update-key"
SITE_URL = "https://playopenallies.com"
ALLOWED_PRODUCTION_PREFIXES = (
    "https://playopenallies.com/",
    "https://github.com/haskbasirat/OpenAllies/releases/download/",
)
SUPPORTED_PLATFORMS = tuple(PLATFORMS)
MAX_ARCHIVE_BYTES = 1024 * 1024 * 1024  # 1 GiB (matches aa-updater MAX_ARCHIVE_BYTES)
SHA256_DIGEST_INFO = bytes.fromhex("3031300d060960864801650304020105000420")
PRIVATE_KEY_TAGS = {"d", "p", "q", "dp", "dq", "inverseq"}


def fail(msg: str) -> None:
    raise SystemExit("publish_openallies_update: " + msg)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 22), b""):
            h.update(chunk)
    return h.hexdigest()


def is_safe_asset_name(name: str) -> bool:
    if not name or name in (".", "..") or name != name.strip():
        return False
    return not any(c in "/\\:\x00" or ord(c) < 32 or ord(c) == 127 for c in name)


def validate_url(url: str, require_path: bool, allow_loopback: bool) -> None:
    if not url:
        fail("URL is empty")
    if any(c.isspace() or ord(c) < 32 or ord(c) == 127 for c in url):
        fail(f"URL contains whitespace or control characters: {url!r}")
    if "@" in url:
        fail(f"URL must not contain '@': {url!r}")
    if "\\" in url:
        fail(f"URL must not contain backslashes: {url!r}")
    lower = url.lower()
    if any(tok in lower for tok in ("..", "%2e%2e", ".%2e", "%2e.")):
        fail(f"URL must not contain parent-directory traversal: {url!r}")

    if allow_loopback and re.match(r"^http://(?:127\.0\.0\.1|localhost):[1-9][0-9]*/", url):
        m = re.match(r"^http://(?:127\.0\.0\.1|localhost):[1-9][0-9]*/", url)
        assert m is not None
        if require_path and len(url) <= len(m.group(0)):
            fail(f"loopback URL is missing a resource path: {url!r}")
        return

    matched = next((p for p in ALLOWED_PRODUCTION_PREFIXES if url.startswith(p)), None)
    if matched is None:
        fail(f"URL is not under an allowed HTTPS production prefix: {url!r}")
    if require_path and len(url) <= len(matched):
        fail(f"URL is missing a resource path: {url!r}")


# ------------------------------------------------------------------------------ RSA XML keys & signing


def parse_public_keys_xml(path: Path) -> list[tuple[str, int, int]]:
    """Parse `(label, n, e)` tuples from a public-keys XML file; rejects private key elements."""
    if not path.is_file():
        fail(f"public keys file not found: {path}")
    text = path.read_text(encoding="utf-8")
    # Strip comments before parsing so commented tags do not interfere.
    stripped = re.sub(r"<!--.*?-->", "", text, flags=re.S)
    for tag in PRIVATE_KEY_TAGS:
        if re.search(rf"<\s*{tag}\b", stripped, flags=re.I):
            fail(f"{path} contains private key material (<{tag}>) and was rejected")
    keys: list[tuple[str, int, int]] = []
    for m in re.finditer(r"<RSAKeyValue>\s*(.*?)\s*</RSAKeyValue>", stripped, flags=re.S):
        block = m.group(1)
        mod_m = re.search(r"<Modulus>\s*([^<]+?)\s*</Modulus>", block, flags=re.S)
        exp_m = re.search(r"<Exponent>\s*([^<]+?)\s*</Exponent>", block, flags=re.S)
        if not mod_m or not exp_m:
            fail(f"malformed <RSAKeyValue> block in {path}")
        n_bytes = base64.b64decode(re.sub(r"\s+", "", mod_m.group(1)), validate=True)
        e_bytes = base64.b64decode(re.sub(r"\s+", "", exp_m.group(1)), validate=True)
        n = int.from_bytes(n_bytes, "big")
        e = int.from_bytes(e_bytes, "big")
        label = "primary" if len(keys) == 0 else ("backup" if len(keys) == 1 else f"key-{len(keys)}")
        keys.append((label, n, e))
    if not keys:
        fail(f"no <RSAKeyValue> entries found in {path}")
    return keys


def verify_python(data: bytes, sig: bytes, n: int, e: int) -> bool:
    """RSASSA-PKCS1-v1_5 with SHA-256 (RFC 8017 8.2.2) in pure Python."""
    k = (n.bit_length() + 7) // 8
    if len(sig) != k:
        return False
    s = int.from_bytes(sig, "big")
    if s >= n:
        return False
    em = pow(s, e, n).to_bytes(k, "big")
    t = SHA256_DIGEST_INFO + hashlib.sha256(data).digest()
    if k < len(t) + 11:
        return False
    want = b"\x00\x01" + b"\xff" * (k - len(t) - 3) + b"\x00" + t
    return em == want


def sign_python(data: bytes, key_path: Path, min_bits: int = 3072) -> str:
    """Pure-Python RSA PKCS#1 v1.5 SHA-256 signer reading an XML `<RSAKeyValue>` private key."""
    text = key_path.read_text(encoding="utf-8")
    root = ET.fromstring(text.strip())
    if root.tag != "RSAKeyValue":
        fail("signing key XML root must be <RSAKeyValue>")
    mod_el = root.find("Modulus")
    d_el = root.find("D")
    if mod_el is None or mod_el.text is None or d_el is None or d_el.text is None:
        fail("signing key file holds no private key (<Modulus>/<D>)")
    n_bytes = base64.b64decode(re.sub(r"\s+", "", mod_el.text), validate=True)
    d_bytes = base64.b64decode(re.sub(r"\s+", "", d_el.text), validate=True)
    n = int.from_bytes(n_bytes, "big")
    d = int.from_bytes(d_bytes, "big")
    if n.bit_length() < min_bits:
        fail(f"signing key is shorter than {min_bits} bits ({n.bit_length()} bits)")
    k = (n.bit_length() + 7) // 8
    t = SHA256_DIGEST_INFO + hashlib.sha256(data).digest()
    em = b"\x00\x01" + b"\xff" * (k - len(t) - 3) + b"\x00" + t
    sig_bytes = pow(int.from_bytes(em, "big"), d, n).to_bytes(k, "big")
    return base64.b64encode(sig_bytes).decode("ascii")


def powershell(script: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script],
        capture_output=True,
        text=True,
    )


def ps_quote(p: Path | str) -> str:
    return "'" + str(p).replace("'", "''") + "'"


def sign_dotnet(json_path: Path, sig_path: Path, key_path: Path) -> None:
    """Signs the exact bytes of json_path with .NET RSACryptoServiceProvider (no key material printed)."""
    script = (
        "$ErrorActionPreference = 'Stop';"
        "$rsa = New-Object System.Security.Cryptography.RSACryptoServiceProvider;"
        "try { $rsa.PersistKeyInCsp = $false;"
        " $rsa.FromXmlString([IO.File]::ReadAllText(%s));"
        " if ($rsa.PublicOnly) { throw 'the key file holds no private key' };"
        " if ($rsa.KeySize -lt 3072) { throw 'the key is shorter than 3072 bits' };"
        " $d = [IO.File]::ReadAllBytes(%s);"
        " $s = $rsa.SignData($d, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1);"
        " [IO.File]::WriteAllText(%s, [Convert]::ToBase64String($s), (New-Object Text.UTF8Encoding($false))) }"
        " catch { [Console]::Error.WriteLine('sign failed: ' + $_.Exception.GetType().Name); exit 1 }"
        " finally { $rsa.Dispose() }"
    ) % (ps_quote(key_path), ps_quote(json_path), ps_quote(sig_path))
    r = powershell(script)
    if r.returncode or not sig_path.is_file():
        reason = (r.stderr.strip().splitlines() or ["no reason"])[-1][:120]
        fail(f"signing failed ({reason})")


def verify_dotnet(public_keys_path: Path, json_path: Path, sig_text: str) -> list[str]:
    """Checks signature with .NET RSACryptoServiceProvider against every key in public-keys.xml."""
    script = (
        "$ErrorActionPreference = 'Stop';"
        "$x = [IO.File]::ReadAllText(%s);"
        "$d = [IO.File]::ReadAllBytes(%s);"
        "$s = [Convert]::FromBase64String(%s);"
        "$i = 0; foreach ($m in [regex]::Matches($x, '(?s)<RSAKeyValue>.*?</RSAKeyValue>')) {"
        " $r = New-Object System.Security.Cryptography.RSACryptoServiceProvider; $r.PersistKeyInCsp = $false;"
        " $r.FromXmlString($m.Value);"
        " if ($r.VerifyData($d, $s, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)) { 'ok ' + $i } else { 'no ' + $i };"
        " $r.Dispose(); $i++ }"
    ) % (ps_quote(public_keys_path), ps_quote(json_path), ps_quote(sig_text))
    r = powershell(script)
    if r.returncode:
        fail(".NET signature check failed to run: " + r.stderr.strip()[-200:])
    labels = ["primary", "backup"]
    matched: list[str] = []
    for line in r.stdout.splitlines():
        if line.startswith("ok "):
            idx = int(line.split()[1])
            matched.append(labels[idx] if idx < len(labels) else f"key-{idx}")
    return matched


def sign_and_verify(
    feed_bytes: bytes,
    key_path: Path,
    public_keys_path: Path,
    expected_label: str | None,
) -> tuple[str, list[str]]:
    if not key_path.is_file():
        fail(f"signing key not found: {key_path}")
    pub_keys = parse_public_keys_xml(public_keys_path)

    with tempfile.TemporaryDirectory() as td:
        tj = Path(td) / "openallies.json"
        ts = Path(td) / "openallies.json.sig"
        tj.write_bytes(feed_bytes)

        if os.name == "nt":
            sign_dotnet(tj, ts, key_path)
            sig_text = ts.read_text(encoding="ascii").strip()
        else:
            sig_text = sign_python(feed_bytes, key_path)
            ts.write_text(sig_text, encoding="ascii")

        sig_bytes = base64.b64decode(sig_text, validate=True)
        py_ok = [label for label, n, e in pub_keys if verify_python(feed_bytes, sig_bytes, n, e)]
        if os.name == "nt":
            net_ok = verify_dotnet(public_keys_path, tj, sig_text)
            if py_ok != net_ok:
                fail(f"verification mismatch between Python ({py_ok}) and .NET ({net_ok})")
        if not py_ok:
            fail(f"signature did not verify against any public key in {public_keys_path}")
        if expected_label is not None and py_ok != [expected_label]:
            fail(f"signature verified as {py_ok}, expected [{expected_label!r}]")
        return sig_text, py_ok


# ------------------------------------------------------------------------------ archive discovery


def _validate_archive(zip_path: Path, expected_build: int) -> tuple[str, bool]:
    """Return the platform and online status from the verified package contents."""
    if not 0 < zip_path.stat().st_size <= MAX_ARCHIVE_BYTES:
        fail(f"{zip_path.name}: unexpected size")
    with zipfile.ZipFile(zip_path, "r") as zf:
        if zf.namelist().count("manifest.json") != 1 or zf.getinfo("manifest.json").file_size > 1 << 20:
            fail(f"{zip_path.name}: expected one release manifest")
        manifest = json.loads(zf.read("manifest.json").decode("utf-8"))
        if (manifest.get("build") != f"Development {expected_build}"
                or manifest.get("build_number", expected_build) != expected_build):
            fail(f"{zip_path.name}: manifest does not identify Development {expected_build}")
        platform_id = str(manifest.get("platform", "")).strip()
        if platform_id.lower() == "windows x64":
            platform_id = "windows-x64"  # earlier local Windows packages
        if platform_id not in PLATFORMS:
            fail(f"{zip_path.name}: unsupported manifest platform {platform_id!r}")
        spec = PLATFORMS[platform_id]
        distribution = manifest.get("distribution")
        if distribution not in (None, package_online.DISTRIBUTION):
            fail(f"{zip_path.name}: unsupported package distribution")
        online = distribution == package_online.DISTRIBUTION
        payload = package_online.payload_names(spec) if online else set(spec.payload_files)
        if sorted(zf.namelist()) != sorted((*payload, "manifest.json")):
            fail(f"{zip_path.name}: package contents do not match {platform_id}")
        files_map = manifest.get("files")
        if not isinstance(files_map, dict) or set(files_map) != payload:
            fail(f"{zip_path.name}: incomplete manifest")
        if online:
            resource = zf.getinfo(package_online.RESOURCE)
            if resource.file_size > 129 << 20:
                fail(f"{zip_path.name}: online payload too large")
            package_online.verify_resource(zf.read(resource), spec)
            if files_map[package_online.THIRD_PARTY] != package_online.SDK_HASHES[package_online.THIRD_PARTY]:
                fail(f"{zip_path.name}: incorrect third-party notice")
        for fname, expected_sha in files_map.items():
            item = zf.getinfo(fname)
            if item.file_size > MAX_ARCHIVE_BYTES:
                fail(f"{zip_path.name}: entry too large: {fname}")
            if spec.os_family != "windows" and spec.is_executable(fname) and not (item.external_attr >> 16 & 0o100):
                fail(f"{zip_path.name}: {fname} is not executable")
            with zf.open(item) as stream:
                actual_sha = hashlib.file_digest(stream, "sha256").hexdigest()
            if actual_sha != expected_sha:
                fail(f"{zip_path.name}: manifest checksum mismatch for {fname!r}")
    return platform_id, online


def detect_archive_platform(zip_path: Path, expected_build: int) -> str:
    return _validate_archive(zip_path, expected_build)[0]


def discover_archives(
    build: int,
    release_dirs: list[Path],
    explicit_archives: list[str],
    *,
    unsigned_preview: bool = False,
) -> dict[str, Path]:
    found: dict[str, Path] = {}
    online_flags: set[bool] = set()

    def inspect(path: Path) -> str:
        # CI and final ZIPs share filenames. Apply the same rule to every
        # input, including explicit mappings and automatically discovered ZIPs.
        platform, online = _validate_archive(path, build)
        if build >= 44:
            online_flags.add(online)
            if len(online_flags) > 1:
                fail("cannot mix ordinary CI packages and online-device packages in one feed")
            if not online and not unsigned_preview:
                fail(f"{path.name}: signing requires online-device packages from Development 44 onward. "
                     "Use the output of package_online.py.")
        return platform

    for item in explicit_archives:
        if "=" not in item:
            fail(f"--archive must be <platform>=<path>, got {item!r}")
        plat, raw_path = item.split("=", 1)
        plat = plat.strip()
        if plat not in SUPPORTED_PLATFORMS:
            fail(f"unsupported platform {plat!r}; expected one of {', '.join(SUPPORTED_PLATFORMS)}")
        p = Path(raw_path).resolve()
        if not p.is_file():
            fail(f"archive not found: {p}")
        detected = inspect(p)
        if detected != plat:
            fail(f"{p.name}: manifest reports platform {detected!r}, not {plat!r}")
        if plat in found:
            fail(f"duplicate archive specified for platform {plat}")
        found[plat] = p

    dirs_to_scan = [d.resolve() for d in release_dirs]
    if not dirs_to_scan and not found:
        release_root = ROOT / "release"
        if release_root.is_dir():
            for candidate in [release_root / f"Development-{build}", *sorted(release_root.glob(f"Development-{build}-*"))]:
                if candidate.is_dir():
                    dirs_to_scan.append(candidate)

    for folder in dirs_to_scan:
        if not folder.is_dir():
            fail(f"release directory not found: {folder}")
        for zpath in sorted(folder.rglob("*.zip")):
            plat = inspect(zpath)
            if plat in found and found[plat] != zpath.resolve():
                fail(f"duplicate archive for {plat}: {found[plat]} and {zpath}")
            found[plat] = zpath.resolve()

    if not found:
        fail("no platform ZIP archives found; pass --release-dir or --archive <platform>=<path>")
    if len({path.name.lower() for path in found.values()}) != len(found):
        fail("each platform needs a unique release attachment filename")
    return dict(sorted(found.items()))


def build_feed(
    build: int,
    version: str,
    name: str,
    released: str,
    channel: str,
    reference_game: str,
    notes: list[str],
    notes_url: str,
    archives: dict[str, Path],
    release_url_base: str,
    now: datetime.datetime,
    allow_loopback: bool,
) -> bytes:
    base = release_url_base.rstrip("/")
    validate_url(notes_url, require_path=False, allow_loopback=allow_loopback)

    downloads: dict[str, dict[str, object]] = {}
    for plat in sorted(archives):
        path = archives[plat]
        asset_name = path.name
        if not is_safe_asset_name(asset_name):
            fail(f"unsafe archive filename {asset_name!r}")
        size = path.stat().st_size
        if size <= 0 or size > MAX_ARCHIVE_BYTES:
            fail(f"{asset_name}: size {size} out of valid range (1..={MAX_ARCHIVE_BYTES})")
        digest = sha256_file(path)
        url = f"{base}/{asset_name}"
        validate_url(url, require_path=True, allow_loopback=allow_loopback)
        downloads[plat] = {
            "url": url,
            "name": asset_name,
            "size": size,
            "sha256": digest,
        }

    payload = {
        "schema": 2,
        "product": "openallies",
        "channel": channel,
        "updated": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "latest": {
            "build": build,
            "version": version,
            "name": name,
            "released": released,
            "reference_game": reference_game,
            "notes": notes,
            "notes_url": notes_url,
            "downloads": downloads,
        },
    }
    return (json.dumps(payload, indent=2, ensure_ascii=False) + "\n").encode("utf-8")


def load_notes(notes_file: Path | None, inline_notes: list[str]) -> list[str]:
    notes: list[str] = []
    if notes_file is not None:
        if not notes_file.is_file():
            fail(f"notes file not found: {notes_file}")
        notes.extend(line.strip() for line in notes_file.read_text(encoding="utf-8-sig").splitlines() if line.strip())
    notes.extend(line.strip() for line in inline_notes if line.strip())
    if not notes:
        fail("release notes are empty; pass --notes <file> or --note <line>")
    if any(len(line) > 300 for line in notes):
        fail("a release note line exceeds 300 characters; keep one short line per change")
    return notes


def build_arg_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(description="Build and sign the OpenAllies Schema 2 update feed.")
    ap.add_argument("--build", type=int, required=True, help="Development build number (e.g. 43)")
    ap.add_argument("--version", required=True, help="Semantic version string (e.g. 0.43.0)")
    ap.add_argument("--notes", type=Path, default=None, help="UTF-8 text file, one release note per line")
    ap.add_argument("--note", action="append", default=[], help="Inline release note line (repeatable)")
    ap.add_argument("--site", type=Path, default=None, help="Path to playopenallies-site folder")
    ap.add_argument("--output-dir", type=Path, help="Stage signed openallies.json and openallies.json.sig locally for GitHub")
    ap.add_argument("--require-all-platforms", action="store_true", help="Require packages for all six supported targets")
    ap.add_argument(
        "--release-dir",
        type=Path,
        action="append",
        default=[],
        help="Directory containing packaged platform ZIPs (repeatable)",
    )
    ap.add_argument(
        "--archive",
        action="append",
        default=[],
        help="Explicit platform archive mapping <platform>=<path> (repeatable)",
    )
    ap.add_argument(
        "--release-url-base",
        default=None,
        help="Base HTTPS download URL (default: https://github.com/haskbasirat/OpenAllies/releases/download/development-<build>)",
    )
    ap.add_argument("--notes-url", default=None, help="Release notes URL (default: https://playopenallies.com/openallies#download)")
    ap.add_argument("--released", default=None, help="Release date YYYY-MM-DD (default: today UTC)")
    ap.add_argument("--channel", default="stable", help="Update channel (default: stable)")
    ap.add_argument("--name", default=None, help="Display release name (default: Development <build>)")
    ap.add_argument("--reference-game", default="1.0.5.16", help="Reference game version (default: 1.0.5.16)")
    ap.add_argument("--signing-key", type=Path, default=None, help="Override XML RSA private key path (local tests)")
    ap.add_argument("--public-keys", type=Path, default=DEFAULT_PUBLIC_KEYS, help="Public keys XML used for signature verification")
    ap.add_argument("--use-backup-key", action="store_true", help="Sign with backup.xml instead of primary.xml")
    ap.add_argument("--allow-loopback-url", action="store_true", help="Allow loopback http://127.0.0.1:<port>/ URLs for local tests")
    ap.add_argument("--out-json", type=Path, default=None, help="Optional scratch output path for generated feed JSON in --dry-run")
    ap.add_argument("--out-sig", type=Path, default=None, help="Optional scratch output path for generated .sig in --dry-run")
    ap.add_argument("--dry-run", action="store_true", help="Do not write to --site; print generated feed and diff")
    return ap


def main(argv: list[str] | None = None) -> int:
    a = build_arg_parser().parse_args(argv)
    if a.build <= 0:
        fail(f"--build must be positive, got {a.build}")
    version = a.version.strip().lstrip("vV")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", version):
        fail(f"--version {a.version!r}: expected semantic version like 0.43.0")
    released = a.released or datetime.datetime.now(datetime.timezone.utc).date().isoformat()
    try:
        datetime.date.fromisoformat(released)
    except ValueError:
        fail(f"--released {released!r}: expected YYYY-MM-DD")

    notes = load_notes(a.notes, a.note)
    release_url_base = a.release_url_base or f"https://github.com/haskbasirat/OpenAllies/releases/download/development-{a.build}"
    notes_url = a.notes_url or f"{SITE_URL}/openallies#download"
    display_name = a.name or f"Development {a.build}"

    archives = discover_archives(a.build, a.release_dir, a.archive,
                                 unsigned_preview=a.dry_run and a.signing_key is None)
    missing = sorted(set(SUPPORTED_PLATFORMS) - set(archives))
    if missing and a.require_all_platforms:
        fail("missing release archives: " + ", ".join(missing))
    now = datetime.datetime.now(datetime.timezone.utc)
    feed_bytes = build_feed(
        build=a.build,
        version=version,
        name=display_name,
        released=released,
        channel=a.channel,
        reference_game=a.reference_game,
        notes=notes,
        notes_url=notes_url,
        archives=archives,
        release_url_base=release_url_base,
        now=now,
        allow_loopback=a.allow_loopback_url,
    )

    destinations = []
    if a.output_dir is not None:
        destinations.append(a.output_dir.resolve())
    old_feed = ""
    if a.site is not None:
        site = a.site.resolve()
        updates_dir = site / "site" / "updates"
        if not updates_dir.is_dir():
            fail(f"{site} does not contain site/updates")
        destinations.append(updates_dir)
        feed_path = updates_dir / "openallies.json"
        if feed_path.is_file():
            old_feed = feed_path.read_text(encoding="utf-8")
    if not destinations and not a.dry_run:
        fail("pass --output-dir or --site unless --dry-run is set")

    print(f"OpenAllies Schema 2 feed: {display_name} ({version}, build {a.build}, released {released})")
    for plat, path in archives.items():
        print(f"  {plat:14s}  {path.stat().st_size:10,d} bytes  {sha256_file(path)}  {path.name}")

    if a.dry_run:
        print("\n--- dry run: site is NOT modified. Generated openallies.json:\n" + feed_bytes.decode("utf-8"))
        if old_feed:
            diff = "".join(difflib.unified_diff(
                old_feed.splitlines(True),
                feed_bytes.decode("utf-8").splitlines(True),
                fromfile=str(feed_path),
                tofile=str(feed_path) + " (new)",
                n=0,
            ))
            if diff:
                print(diff[:4000])
        if a.out_json is not None:
            a.out_json.parent.mkdir(parents=True, exist_ok=True)
            a.out_json.write_bytes(feed_bytes)
            print(f"dry-run wrote scratch JSON: {a.out_json}")
        if a.signing_key is not None:
            sig_text, verified = sign_and_verify(feed_bytes, a.signing_key.resolve(), a.public_keys.resolve(), None)
            print(f"dry-run signature verified against {a.public_keys} ({verified})")
            if a.out_sig is not None:
                a.out_sig.parent.mkdir(parents=True, exist_ok=True)
                a.out_sig.write_text(sig_text + "\n", encoding="ascii", newline="\n")
                print(f"dry-run wrote scratch sig:  {a.out_sig}")
        elif a.build >= 44:
            print("--- Unsigned preview. Signing requires online-device packages for every selected platform.")
        else:
            which = "backup" if a.use_backup_key else "primary"
            print(f"--- dry run: would sign with {which} key and verify against {a.public_keys}.")
        return 0

    if a.signing_key is not None:
        key_path = a.signing_key.resolve()
        expected_label = None
    else:
        expected_label = "backup" if a.use_backup_key else "primary"
        key_path = DEFAULT_KEY_FOLDER / ("backup.xml" if a.use_backup_key else "primary.xml")

    sig_text, verified = sign_and_verify(feed_bytes, key_path, a.public_keys.resolve(), expected_label)
    print(f"signature: verified by {verified} in {a.public_keys}")

    for folder in dict.fromkeys(destinations):
        folder.mkdir(parents=True, exist_ok=True)
        for filename, data in (("openallies.json", feed_bytes), ("openallies.json.sig", (sig_text + "\n").encode("ascii"))):
            path = folder / filename
            tmp = path.with_name(path.name + ".publish-tmp")
            tmp.write_bytes(data)
            os.replace(tmp, path)
            print(f"wrote: {path}")

    print(
        "\nNext manual steps (this tool never uploads or deploys):\n"
        f"  1. Upload each platform ZIP to the GitHub Release matching {release_url_base}\n"
        "  2. Attach openallies.json and openallies.json.sig to that release and mark it Latest.\n"
        "  3. If using the website, publish the same pair under /updates/."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
