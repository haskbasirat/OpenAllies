"""Exercise release tooling with disposable binaries and synthetic build inputs."""
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
import zipfile

if __package__:
    from . import package_release as package, publish_openallies_update as publish, release_inputs
else:
    import package_release as package
    import publish_openallies_update as publish
    import release_inputs


def stub(spec):
    arm = spec.id.endswith("arm64")
    if spec.os_family == "windows":
        data = b"MZ" + bytes(58) + struct.pack("<I4sH", 64, b"PE\0\0", 0xAA64 if arm else 0x8664)
    elif spec.os_family == "linux":
        data = b"\x7fELF\x02\x01" + bytes(12) + struct.pack("<H", 0xB7 if arm else 0x3E)
    else:
        data = struct.pack("<II", 0xFEEDFACF, 0x0100000C if arm else 0x01000007)
    return data + b"OpenAllies - Development 43"


class ReleasePackages(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dist = self.root / "packages"

    def stage(self, spec):
        folder = self.dist / spec.id
        zip_name = f"OpenAllies-Development-43-{spec.id}.zip"
        binary = self.root / "stub"
        binary.write_bytes(stub(spec))
        with patch.object(package, "git", side_effect=["a" * 40, "1700000000"]):
            package.stage(43, spec, binary, binary, folder, zip_name, None, None, True, False, False)
        package.verify(folder, zip_name, spec)
        return folder / zip_name

    def test_all_six_archives_route_to_launcher_and_produce_correct_feed(self):
        for spec in package.PLATFORMS.values():
            path = self.stage(spec)
            with zipfile.ZipFile(path) as archive:
                primary, second = spec.scripts
                self.assertIn(spec.launcher_name, archive.read(primary).decode())
                self.assertNotIn(spec.game_name, archive.read(primary).decode())
                self.assertIn(spec.game_name, archive.read(second).decode())
                self.assertIn("OA_PROFILE_DIR", archive.read(second).decode())
                readme = archive.read("README.txt").decode()
                self.assertIn(primary, readme)
                self.assertIn(second, readme)
                if spec.os_family != "windows":
                    self.assertNotIn(".exe", readme)
                    self.assertTrue(archive.getinfo(spec.launcher_name).external_attr >> 16 & 0o100)
        preview = self.root / "preview.json"
        with patch.object(publish, "sign_and_verify") as signing, redirect_stdout(io.StringIO()):
            self.assertEqual(publish.main(["--build", "43", "--version", "0.43.0", "--release-dir",
                                          str(self.dist), "--note", "Update", "--require-all-platforms",
                                          "--dry-run", "--out-json", str(preview)]), 0)
            signing.assert_not_called()
        feed = json.loads(preview.read_bytes())
        self.assertEqual(feed["schema"], 2)
        downloads = feed["latest"]["downloads"]
        self.assertEqual(set(downloads), {f"{os}-{arch}" for os in ("macos", "windows", "linux")
                                          for arch in ("x64", "arm64")})
        for platform, record in downloads.items():
            archive = self.dist / platform / record["name"]
            self.assertEqual(record["size"], archive.stat().st_size)
            self.assertEqual(record["sha256"], hashlib.sha256(archive.read_bytes()).hexdigest())
            self.assertTrue(record["url"].endswith("/releases/download/development-43/" + archive.name))

    def test_publisher_stages_the_same_pair_for_github_and_site(self):
        self.stage(package.PLATFORMS["windows-x64"])
        output = self.root / "release-assets"
        site = self.root / "website"
        updates = site / "site" / "updates"
        updates.mkdir(parents=True)
        with patch.object(publish, "sign_and_verify", return_value=("fixture", ["test"])) as signing, redirect_stdout(io.StringIO()):
            publish.main(["--build", "43", "--version", "0.43.0", "--release-dir", str(self.dist),
                          "--output-dir", str(output), "--site", str(site), "--note", "Update"])
            signing.assert_called_once()
            self.assertEqual((output / "openallies.json").read_bytes(), signing.call_args.args[0])
        for filename in ["openallies.json", "openallies.json.sig"]:
            self.assertEqual((updates / filename).read_bytes(), (output / filename).read_bytes())

    def test_reject_wrong_target_and_missing_archives(self):
        spec = package.PLATFORMS["linux-arm64"]
        archive = self.stage(spec)
        with self.assertRaisesRegex(SystemExit, "Expected Development"):
            package.verify(archive.parent, archive.name, spec, build=44)
        with self.assertRaisesRegex(SystemExit, "ELF machine"):
            package.check_binary_format(stub(package.PLATFORMS["linux-x64"]), spec, "launcher")
        with self.assertRaisesRegex(SystemExit, "manifest reports platform"):
            publish.discover_archives(43, [], [f"linux-x64={archive}"])
        with self.assertRaisesRegex(SystemExit, "does not identify"):
            publish.detect_archive_platform(archive, 44)
        with self.assertRaisesRegex(SystemExit, "missing release archives"):
            publish.main(["--build", "43", "--version", "0.43.0", "--release-dir", str(self.dist),
                          "--note", "Test", "--require-all-platforms", "--dry-run"])
        with zipfile.ZipFile(archive, "a") as z:
            z.writestr("settings.txt", b"private")
        with self.assertRaisesRegex(SystemExit, "package contents"):
            publish.detect_archive_platform(archive, 43)

    def test_macos_universal_requires_the_requested_cpu(self):
        arm = package.PLATFORMS["macos-arm64"]
        intel = package.PLATFORMS["macos-x64"]
        data = struct.pack(">IIIIIII", 0xCAFEBABE, 1, 0x0100000C, 0, 28, 8, 0) + stub(arm)
        package.check_binary_format(data, arm, "launcher")
        with self.assertRaisesRegex(SystemExit, "no macos-x64 slice"):
            package.check_binary_format(data, intel, "launcher")
        with self.assertRaisesRegex(SystemExit, "wrong Mach-O slice"):
            package.check_binary_format(data[:28] + stub(intel), arm, "launcher")

    def test_restore_only_the_allowlisted_build_tables(self):
        original, clean, archive = self.root / "source", self.root / "clean", self.root / "private.zip"
        with patch.object(release_inputs, "ROOT", original), redirect_stdout(io.StringIO()):
            for name in release_inputs.TABLES:
                path = original / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"table")
            (original / "research/private.txt").write_bytes(b"unrelated")
            release_inputs.bundle(archive)
        with patch.object(release_inputs, "ROOT", clean):
            with self.assertRaisesRegex(SystemExit, "checksum"):
                release_inputs.restore(archive, "0" * 64)
            self.assertFalse(clean.exists())
            release_inputs.restore(archive, hashlib.sha256(archive.read_bytes()).hexdigest())
            self.assertFalse((clean / "research/private.txt").exists())
            with zipfile.ZipFile(archive, "a") as z:
                z.writestr("../unexpected", b"extra")
            with self.assertRaisesRegex(SystemExit, "Unexpected build inputs"):
                release_inputs.restore(archive, hashlib.sha256(archive.read_bytes()).hexdigest())


if __name__ == "__main__":
    unittest.main()
