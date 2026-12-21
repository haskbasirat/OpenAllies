"""Exercise release tooling with disposable binaries and synthetic build inputs."""
from contextlib import redirect_stderr, redirect_stdout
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
    from . import package_online, package_release as package, publish_openallies_update as publish, release_inputs
else:
    import package_online
    import package_release as package
    import publish_openallies_update as publish
    import release_inputs


def stub(spec, build=43, *, dll=False):
    arm = spec.id.endswith("arm64")
    if spec.os_family == "windows":
        data = b"MZ" + bytes(58) + struct.pack("<I4sH16xHHBB", 64, b"PE\0\0", 0xAA64 if arm else 0x8664,
                                              0x2000 if dll else 0, 0x20B, 14, 44)
    elif spec.os_family == "linux":
        data = b"\x7fELF\x02\x01" + bytes(12) + struct.pack("<H", 0xB7 if arm else 0x3E)
    else:
        data = struct.pack("<II", 0xFEEDFACF, 0x0100000C if arm else 0x01000007)
    return data + f"OpenAllies - Development {build}".encode() + b"\0EOS_Lobby_CreateLobby\0OpenAllies.online\0"


class ReleasePackages(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dist = self.root / "packages"

    def stage(self, spec, eos_dir=None, *, build=43):
        folder = self.dist / spec.id
        zip_name = f"OpenAllies-Development-{build}-{spec.id}.zip"
        binary = self.root / "stub"
        binary.write_bytes(stub(spec, build))
        with patch.object(package, "git", side_effect=["a" * 40, "1700000000"]):
            package.stage(build, spec, binary, binary, folder, zip_name, None, eos_dir, True, False, False)
        package.verify(folder, zip_name, spec)
        return folder / zip_name

    def test_offline_binaries_cannot_be_packaged_as_releases(self):
        spec = package.PLATFORMS["windows-x64"]
        game, launcher = self.root / spec.game_name, self.root / spec.launcher_name
        for path, symbol, reason in (
            (game, b"EOS_Lobby_CreateLobby", "missing Internet lobbies"),
            (game, b"OpenAllies.online", "missing OpenAllies.online support"),
            (launcher, b"OpenAllies.online", "missing OpenAllies.online support"),
        ):
            game.write_bytes(stub(spec))
            launcher.write_bytes(stub(spec))
            path.write_bytes(stub(spec).replace(symbol, b""))
            with self.assertRaisesRegex(SystemExit, reason):
                package.verify_binaries(game, launcher, spec, 43, False)

    def test_new_package_instructions_name_original_files_and_optional_runtime(self):
        for spec in package.PLATFORMS.values():
            readme = package.render_fallback_readme(44, spec).decode()
            self.assertIn("Axis & Allies (2004)", readme)
            self.assertIn("Data.rwd", readme)
            self.assertNotIn("Expanded", readme)
            self.assertIn(spec.eos_lib, readme)
            self.assertIn("AA_EOS_CONFIG_DIR", readme)

    def test_arm64_discovery_prefers_vendor_names_over_x64_and_checks_legacy_files(self):
        for os_family, vendor_name in (
            ("windows", "EOSSDK-Win64-Shippingarm64.dll"),
            ("linux", "libEOSSDK-LinuxArm64-Shipping.so"),
        ):
            arm = package.PLATFORMS[f"{os_family}-arm64"]
            x64 = package.PLATFORMS[f"{os_family}-x64"]
            self.assertEqual(arm.eos_lib, vendor_name)
            archive = self.root / os_family
            sdk = archive / "SDK"
            bin_dir = sdk / "Bin"
            nested = bin_dir / "arm64"
            nested.mkdir(parents=True)
            other = bin_dir / x64.eos_lib
            other.write_bytes(stub(x64))
            runtime = bin_dir / vendor_name
            runtime.write_bytes(stub(arm))
            for root in (archive, sdk, bin_dir):
                self.assertEqual(package.local_eos_files(root, arm)[0], runtime)
                self.assertEqual(package.local_eos_files(root, x64)[0], other)
            runtime = runtime.rename(nested / vendor_name)
            self.assertEqual(package.local_eos_files(archive, arm)[0], runtime)
            legacy = runtime.rename(nested / x64.eos_lib)
            self.assertEqual(package.local_eos_files(sdk, arm)[0], legacy)
            legacy.write_bytes(stub(x64))
            with self.assertRaisesRegex(SystemExit, "expected Windows ARM64|unexpected ELF machine"):
                package.local_eos_files(sdk, arm)

    def test_sdk_and_notice_stay_local_and_credentials_are_never_copied(self):
        spec = package.PLATFORMS["windows-x64"]
        sdk = self.root / "private"
        runtime = sdk / "Bin" / spec.eos_lib
        runtime.parent.mkdir(parents=True)
        runtime.write_bytes(stub(spec) + b"local runtime")
        (sdk / "openallies-ids.txt").write_text("private IDs")
        (runtime.parent / "client-secret.txt").write_text("private credential")
        archive = self.stage(spec, sdk)
        public = {*spec.payload_files, "manifest.json"}
        with zipfile.ZipFile(archive) as z:
            self.assertEqual(set(z.namelist()), public)
        self.assertEqual({p.name for p in archive.parent.iterdir()},
                         public | {archive.name, archive.name + ".sha256", spec.eos_lib, package.EOS_NOTICE})
        self.assertEqual((archive.parent / spec.eos_lib).read_bytes(), runtime.read_bytes())
        self.assertEqual((archive.parent / package.EOS_NOTICE).read_bytes(),
                         (package.ROOT / "crates/aa-eos/END-USER-NOTICE.txt").read_bytes())

        notice = runtime.parent / package.EOS_NOTICE
        notice.write_text("local notice")
        self.assertEqual(package.local_eos_files(runtime.parent, spec), (runtime, notice))
        with self.assertRaisesRegex(SystemExit, "expected Windows ARM64"):
            package.local_eos_files(sdk, package.PLATFORMS["windows-arm64"])

    def test_all_six_archives_route_to_launcher_and_produce_correct_feed(self):
        for spec in package.PLATFORMS.values():
            path = self.stage(spec)
            with zipfile.ZipFile(path) as archive:
                primary, second = spec.scripts
                self.assertIn(spec.launcher_name, archive.read(primary).decode())
                self.assertNotIn(spec.game_name, archive.read(primary).decode())
                self.assertIn(spec.game_name, archive.read(second).decode())
                self.assertIn("OA_PROFILE_DIR", archive.read(second).decode())
                self.assertNotIn(b"AA_EOS_NEW_DEVICE_ID", archive.read(second))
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

    def test_ci_archives_are_only_for_unsigned_previews_from_development_44(self):
        for spec in package.PLATFORMS.values():
            self.stage(spec, build=44)
        args = ["--build", "44", "--version", "0.44.0", "--note", "Test", "--require-all-platforms",
                "--release-dir", str(self.dist)]
        output = self.root / "signed"
        with patch.object(publish, "sign_and_verify", return_value=("fixture", ["test"])) as signing, \
                redirect_stdout(io.StringIO()) as preview:
            self.assertEqual(publish.main(args + ["--dry-run"]), 0)
            self.assertIn("Unsigned preview", preview.getvalue())
            for flags in (["--output-dir", str(output)], ["--dry-run", "--signing-key", "fixture.xml"]):
                with self.assertRaisesRegex(SystemExit, "online-device"):
                    publish.main(args + flags)
            self.dist = self.root / "next-build"
            arm = self.stage(package.PLATFORMS["linux-arm64"], build=45)
            with self.assertRaisesRegex(SystemExit, "online-device"):
                publish.main(["--build", "45", "--version", "0.45.0", "--note", "Test",
                              "--archive", f"linux-arm64={arm}", "--output-dir", str(output)])
            signing.assert_not_called()
        self.assertFalse(output.exists())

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


class OnlineInstallers(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.out = self.root / "private-installers"
        self.sdk = self.root / "sdk"
        self.bin = self.sdk / "SDK/Bin"
        self.bin.mkdir(parents=True)
        self.license = self.sdk / "ThirdPartyNotices/ThirdPartySoftwareNotice.txt"
        self.license.parent.mkdir()
        self.license.write_bytes(b"Fixture third-party license")
        self.notice = self.root / "notice"
        self.notice.write_bytes(b"OpenAllies / Epic Online Services / warranties and liability fixture")
        self.config = self.root / "private-player-client"
        self.config.mkdir()
        self.ids_file = self.config / "openallies-ids.txt"
        self.ids = b"# private developer notes\n" + b"".join(
            k.encode() + b"=fixture-value\n" for k in package_online.IDS)
        self.ids_file.write_bytes(self.ids)
        self.credential = self.config / "client-secret.txt"
        self.credential.write_bytes(b"fictional-client-value\n")
        self.enterContext(patch.dict(package_online.SDK_HASHES, {
            package_online.THIRD_PARTY: package.digest_file(self.license),
        }))
        self.crt = self.enterContext(patch.object(package_online.windows_crt, "files_for"))

    def prepare(self, spec):
        folder = self.root / "ordinary" / spec.id
        binary = self.root / "binary"
        binary.write_bytes(stub(spec, 44))
        self.base = folder / f"OpenAllies-Development-44-{spec.id}.zip"
        with patch.object(package, "git", side_effect=["a" * 40, "1700000000"]):
            package.stage(44, spec, binary, binary, folder, self.base.name, None, None, True, False, False)
        self.runtime = self.bin / spec.eos_lib
        if spec.os_family == "macos":
            # As in the SDK, both Mac targets share one universal library hash.
            arm = stub(package.PLATFORMS["macos-arm64"])
            intel = stub(package.PLATFORMS["macos-x64"])
            runtime = (struct.pack(">II", 0xCAFEBABE, 2)
                       + struct.pack(">5I", 0x0100000C, 0, 48, len(arm), 0)
                       + struct.pack(">5I", 0x01000007, 0, 48 + len(arm), len(intel), 0)
                       + arm + intel)
        else:
            runtime = stub(spec, dll=True)
        self.runtime.write_bytes(runtime + b"synthetic runtime")
        package_online.SDK_HASHES[spec.eos_lib] = package.digest_file(self.runtime)
        self.installer = self.out / self.base.name
        self.crt.reset_mock()
        self.crt_data = {}
        if spec.os_family == "windows":
            self.crt_data = {name: stub(spec, dll=True) + name.encode()
                             for name in package_online.windows_crt.names_for(spec)}
        self.crt.return_value = self.crt_data
        self.args = [
            "--build", "44", "--platform", spec.id, "--base-zip", str(self.base),
            "--sdk-root", str(self.sdk), "--player-config", str(self.config),
            "--notice", str(self.notice), "--out-dir", str(self.out),
            *(["--crt-root", str(self.root / "crt")] if spec.os_family == "windows" else []),
            "--approve-player-client", "--approve-runtime-distribution",
        ]

    def rejected(self, args, reason):
        log = io.StringIO()
        with redirect_stdout(log), redirect_stderr(log), self.assertRaisesRegex(SystemExit, reason) as error:
            package_online.main(args)
        diagnostic = log.getvalue() + str(error.exception)
        for private in ("fixture-value", "fictional-client-value", "private-player-client", str(self.root)):
            self.assertNotIn(private, diagnostic)

    def test_each_target_uses_one_device_zip_for_installs_and_updates(self):
        for spec in package.PLATFORMS.values():
            self.prepare(spec)
            before = self.base.read_bytes()
            with redirect_stdout(io.StringIO()) as output:
                package_online.main(self.args)
                package_online.main(self.args + ["--verify-only"])
            self.assertNotIn("fictional-client-value", output.getvalue())
            self.assertEqual(before, self.base.read_bytes())
            self.assertEqual(publish.detect_archive_platform(self.base, 44), spec.id)
            self.assertEqual(publish.detect_archive_platform(self.installer, 44), spec.id)
            if spec.os_family == "windows":
                self.crt.assert_called_with(spec, self.root / "crt", stub(spec, 44), stub(spec, 44))
            else:
                self.crt.assert_not_called()
            with zipfile.ZipFile(self.installer) as archive:
                expected = {*spec.payload_files, "OpenAllies.online", "EPIC-ONLINE-SERVICES-NOTICE.txt",
                            "ThirdPartySoftwareNotice.txt", *self.crt_data}
                self.assertEqual(set(archive.namelist()), expected | {"manifest.json"})
                for name, data in self.crt_data.items():
                    self.assertEqual(archive.read(name), data)
                self.assertEqual(archive.read(package.EOS_NOTICE), self.notice.read_bytes())
                self.assertEqual(archive.read(package_online.THIRD_PARTY), self.license.read_bytes())
                with zipfile.ZipFile(io.BytesIO(archive.read("OpenAllies.online"))) as inner:
                    self.assertEqual(inner.namelist(), ["player.json", spec.eos_lib])
                    self.assertTrue(all(i.compress_type == zipfile.ZIP_STORED for i in inner.infolist()))
                    self.assertEqual(inner.read(spec.eos_lib), self.runtime.read_bytes())
                    player = dict.fromkeys(package_online.IDS, "fixture-value")
                    player["EOS_CLIENT_SECRET"] = "fictional-client-value"
                    self.assertEqual(inner.read("player.json"), json.dumps(player, separators=(",", ":")).encode())
                self.assertIn(b"OpenAllies.online", archive.read("README.txt"))
                self.assertNotIn(b"Epic Friends", archive.read("README.txt"))
                self.assertNotIn(b"Install the Microsoft", archive.read("README.txt"))
                manifest = json.loads(archive.read("manifest.json"))
                self.assertEqual(manifest["distribution"], "online-device")
                self.assertEqual(manifest["files"], {n: package.digest_bytes(archive.read(n)) for n in expected})
        self.assertEqual(len(list(self.out.iterdir())), 2 * len(package.PLATFORMS))
        preview = self.root / "online-preview.json"
        with patch.object(publish, "sign_and_verify") as signing, redirect_stdout(io.StringIO()):
            publish.main(["--build", "44", "--version", "0.44.0", "--release-dir", str(self.out),
                          "--note", "Device login", "--require-all-platforms", "--dry-run",
                          "--out-json", str(preview)])
            signing.assert_not_called()
        downloads = json.loads(preview.read_bytes())["latest"]["downloads"]
        self.assertEqual(set(downloads), set(package.PLATFORMS))
        for platform, record in downloads.items():
            self.assertEqual(record["name"], f"OpenAllies-Development-44-{platform}.zip")
            self.assertEqual(record["sha256"], package.digest_file(self.out / record["name"]))

    def test_windows_requires_flat_crt_inputs_and_exact_output_files(self):
        self.prepare(package.PLATFORMS["windows-x64"])
        self.rejected(self.args[:-4] + self.args[-2:], "require --crt-root")
        self.crt.assert_not_called()
        self.crt.return_value = {"unexpected.dll": b"unapproved"}
        self.rejected(self.args, "Unexpected Windows runtime file list")
        self.assertFalse(self.out.exists())

    def test_publisher_accepts_final_packages_and_rejects_mixed_previews(self):
        self.prepare(package.PLATFORMS["linux-x64"])
        args = ["--build", "44", "--version", "0.44.0", "--note", "Test", "--release-dir", str(self.out)]
        with patch.object(publish, "sign_and_verify", return_value=("fixture", ["test"])) as signing, \
                redirect_stdout(io.StringIO()):
            package_online.main(self.args)
            publish.main(args + ["--output-dir", str(self.root / "feed")])
            signing.assert_called_once()
            feed = json.loads(signing.call_args.args[0])
            self.assertEqual(feed["schema"], 2)
            self.assertEqual(feed["latest"]["downloads"]["linux-x64"]["sha256"], package.digest_file(self.installer))
            self.prepare(package.PLATFORMS["linux-arm64"])
            with self.assertRaisesRegex(SystemExit, "mix"):
                publish.main(args + ["--archive", f"linux-arm64={self.base}", "--dry-run"])
            signing.assert_called_once()

    def test_device_resource_rejects_invalid_shapes_and_tampering(self):
        spec = package.PLATFORMS["linux-x64"]
        self.prepare(spec)
        library = self.runtime.read_bytes()
        player = package_online.config_bytes(package_online.player_settings(self.config))
        for config, runtime, method, extra in (
            (b"{", library, zipfile.ZIP_STORED, False),
            (b'{"unexpected":"fixture-value"}', library, zipfile.ZIP_STORED, False),
            (player, library, zipfile.ZIP_DEFLATED, False),
            (player, library + b"tamper", zipfile.ZIP_STORED, False),
            (player, library, zipfile.ZIP_STORED, True),
        ):
            buffer = io.BytesIO()
            with zipfile.ZipFile(buffer, "w", compression=method) as resource:
                resource.writestr("player.json", config)
                resource.writestr(spec.eos_lib, runtime)
                if extra:
                    resource.writestr("unexpected", b"extra")
            with self.assertRaises(SystemExit) as error:
                package_online.verify_resource(buffer.getvalue(), spec)
            self.assertNotIn("fixture-value", str(error.exception))

    def test_requires_both_approvals_and_never_echoes_invalid_configuration(self):
        self.prepare(package.PLATFORMS["windows-x64"])
        for flag in self.args[-2:]:
            self.rejected([arg for arg in self.args if arg != flag], "missing approvals")
        self.rejected(self.args + ["--client-secret", "fictional-client-value"], "Invalid arguments")
        for data in (self.ids + b"EXTRA=fixture-value", self.ids * 2, b"\xfffixture-value", b" "):
            self.ids_file.write_bytes(data)
            self.rejected(self.args, "package_online")
        self.ids_file.write_bytes(self.ids)
        self.credential.write_bytes(b"fictional-client-value\nadditional-line")
        self.rejected(self.args, "Invalid player-client")
        (self.config / "unrelated").write_text("private")
        self.rejected(self.args, "dedicated external")
        self.assertFalse(self.out.exists())

    def test_rejects_runtime_or_license_mismatch_wrong_cpu_and_draft_terms(self):
        self.prepare(package.PLATFORMS["windows-arm64"])
        approved = self.notice.read_bytes()
        self.notice.write_bytes(b"DRAFT\n" + approved)
        self.rejected(self.args, "reviewed")
        self.notice.write_bytes(approved + b"\n" + self.credential.read_bytes())
        self.rejected(self.args, "outside the approved configuration")
        self.notice.write_bytes(approved)
        self.license.write_bytes(b"other version")
        self.rejected(self.args, "Unexpected SDK")
        self.license.write_bytes(b"Fixture third-party license")
        self.runtime.write_bytes(stub(package.PLATFORMS["windows-x64"]))
        self.rejected(self.args, "Unexpected SDK")
        package_online.SDK_HASHES[self.runtime.name] = package.digest_file(self.runtime)
        self.rejected(self.args, "expected Windows ARM64")
        self.assertFalse(self.out.exists())

    def test_rejects_modified_archives_and_refuses_overwrite(self):
        self.prepare(package.PLATFORMS["linux-x64"])
        with redirect_stdout(io.StringIO()):
            package_online.main(self.args)
        self.rejected(self.args, "already exists")
        with zipfile.ZipFile(self.installer, "a") as modified:
            modified.writestr("unexpected", b"extra")
        self.rejected(self.args + ["--verify-only"], "checksum mismatch")
        self.installer.with_suffix(".zip.sha256").write_bytes(package_online.checksum(self.installer))
        self.rejected(self.args + ["--verify-only"], "Unexpected archive contents")
        self.base.with_suffix(".zip.sha256").write_bytes(b"wrong")
        self.rejected(self.args + ["--verify-only"], "checksum mismatch")


if __name__ == "__main__":
    unittest.main()
