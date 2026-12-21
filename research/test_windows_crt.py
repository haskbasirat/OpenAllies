"""Run without Visual Studio, the Epic SDK, or any player settings."""
import hashlib
from pathlib import Path
import struct
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

if __package__:
    from . import windows_crt as crt
else:
    import windows_crt as crt


X64 = crt.PLATFORMS["windows-x64"]
ARM64 = crt.PLATFORMS["windows-arm64"]


def image(spec=X64, minor=52, *, dll=False):
    header = bytearray(512)
    header[:2] = b"MZ"
    struct.pack_into("<I4sH", header, 60, 64, b"PE\0\0", 0xAA64 if spec == ARM64 else 0x8664)
    struct.pack_into("<HHHBB", header, 84, 240, 0x2002 if dll else 2, 0x20B, 14, minor)
    return bytes(header)


class WindowsCRT(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def populate(self, spec):
        for name in crt.names_for(spec):
            (self.root / name).write_bytes(image(spec, dll=True) + name.encode())

    def test_arch_specific_allowlist_and_exclusive_staging(self):
        for spec in (X64, ARM64):
            self.populate(spec)
            (self.root / "other.dll").write_bytes(b"unrelated")
            game, launcher = self.root / spec.game_name, self.root / spec.launcher_name
            game.write_bytes(image(spec))
            launcher.write_bytes(image(spec))
            dest = self.root / spec.id
            args = ["--platform", spec.id, "--game-bin", str(game), "--launcher-bin", str(launcher),
                    "--crt-root", str(self.root), "--out-dir", str(dest)]
            with patch.object(crt, "microsoft_versions", return_value={(14, 52, 37029, 0)}):
                self.assertEqual(crt.main(args), 0)
                with self.assertRaises(FileExistsError):
                    crt.main(args)
            names = {"msvcp140.dll", "vcruntime140.dll"}
            if spec == X64:
                names.add("vcruntime140_1.dll")
            self.assertEqual({p.name for p in dest.iterdir()}, names)
            for name in names:
                self.assertEqual((dest / name).read_bytes(), (self.root / name).read_bytes())

    def test_floor_covers_both_programs_and_the_pinned_sdk(self):
        self.populate(X64)
        for game, launcher, floor in ((42, 43, 44), (51, 52, 52), (53, 50, 53)):
            with patch.object(crt, "microsoft_versions", return_value={(14, floor - 1, 1, 0)}):
                with self.assertRaisesRegex(SystemExit, f"14[.]{floor}"):
                    crt.files_for(X64, self.root, image(minor=game), image(minor=launcher))
            with patch.object(crt, "microsoft_versions", return_value={(14, floor + 1, 1, 0)}):
                self.assertEqual(len(crt.files_for(X64, self.root, image(minor=game), image(minor=launcher))), 3)
        with patch.object(crt, "microsoft_versions", return_value={(14, 52, 1, 0), (14, 52, 2, 0)}):
            with self.assertRaisesRegex(SystemExit, "matching set"):
                crt.files_for(X64, self.root, image(), image())

    def test_wrong_cpu_malformed_or_missing_files_fail_before_signature_checks(self):
        self.populate(X64)
        with patch.object(crt, "microsoft_versions") as verifier:
            for invalid in (image(ARM64), image(dll=True), b"bad", image()[:80]):
                with self.assertRaises(SystemExit):
                    crt.files_for(X64, self.root, image(), invalid)
            dll = self.root / "vcruntime140_1.dll"
            for invalid in (image(ARM64, dll=True), image(), b"bad", b""):
                dll.write_bytes(invalid)
                with self.assertRaises(SystemExit):
                    crt.files_for(X64, self.root, image(), image())
            dll.unlink()
            with self.assertRaisesRegex(SystemExit, "vcruntime140_1"):
                crt.files_for(X64, self.root, image(), image())
            with self.assertRaises(SystemExit):
                crt.names_for(crt.PLATFORMS["linux-x64"])
            verifier.assert_not_called()

    def test_signature_failure_or_changed_bytes_abort(self):
        win = SimpleNamespace(name="nt", environ={"SystemRoot": str(self.root)})
        data = {"vcruntime140.dll": b"fixture"}
        report = hashlib.sha256(b"fixture").hexdigest().upper() + " 14 52 37029 0\n"
        with patch.object(crt, "os", win), patch.object(crt.subprocess, "run") as run:
            for status, stdout in ((1, report), (0, ""), (0, "bad 14 52 37029 0")):
                run.return_value = subprocess.CompletedProcess([], status, stdout)
                with self.assertRaises(SystemExit):
                    crt.microsoft_versions([self.root / "vcruntime140.dll"], data)
            run.return_value = subprocess.CompletedProcess([], 0, report)
            self.assertEqual(crt.microsoft_versions([self.root / "vcruntime140.dll"], data), {(14, 52, 37029, 0)})

    def test_vs_discovery_only_returns_matching_desktop_redists_newest_first(self):
        vswhere = self.root / "Microsoft Visual Studio/Installer/vswhere.exe"
        vswhere.parent.mkdir(parents=True)
        vswhere.touch()
        redist = self.root / "VC/Redist/MSVC"
        folders = [redist / path / "Microsoft.VC145.CRT" for path in (
            "14.52.10/arm64", "14.52.9/arm64", "14.52.10/onecore/arm64",
            "14.52.10/debug_nonredist/arm64", "14.52.10/x64",
        )]
        for folder in folders:
            folder.mkdir(parents=True)
        win = SimpleNamespace(name="nt", environ={"ProgramFiles(x86)": str(self.root)})
        with patch.object(crt, "os", win), patch.object(crt.subprocess, "check_output", return_value=str(self.root)):
            self.assertEqual(crt.redist_dirs(ARM64), folders[:2])
            self.assertEqual(crt.redist_dirs(X64), folders[-1:])


if __name__ == "__main__":
    unittest.main()
