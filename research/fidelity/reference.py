"""Read-only audit of the current Expanded game and local capture provenance."""
from pathlib import Path, PureWindowsPath
import hashlib
import json
import re


ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT.parent / "reconstruction/release/Expanded-v16.1"
GAME = RELEASE / "game"
DATA = GAME / "Profile/data"
OUTPUT = ROOT / "target/fidelity"
VERSION = "1.0.5.16"
EXE_SHA = "702eeab219d02bd05ccfe38542a12949c50209231ab8a586a3164cd1000a7070"
MANIFEST_SHA = "f0b0133310289ccc5178718741d92d718d1c0cebdf884fe83133cb96ae589a8e"
DATA_SHA = "acd3015070b7550f397ad30cf4fb6a788fe77a03252ca70d6cca5cb2a388f06f"
FILMS = [
    "04dc6b39ff6e441f56c6242f24207b4667b4750c7bda74e300164d145c6de985",
    "16065dd865302a44300951942cfadb9b279faa02a51dc501df98fa496e5e25f0",
]
TEXT_TABLES = [
    "0a877dffb60b7bdcbcf4418ca9584d1c543cd87658fb1d407a7f1bcb3acc92a2",
    "af56a71a15a99517c4e10d5973b71914b7e450720a9ee44aea9542205d2366cf",
]
FRAMES = [
    "24a4bb0acf5fa87841ccfb553d59107384968a31afdcb0e564b2aa27bed46d5a",
    "5210f2f63d58150db3a99c38f1cac1ca1de4ef4ff3c0716bb45d20533e795a48",
    "12c5462563445387ec09c9205bc7da8ff1ca82b6d0874fb07a776c8a4ddf053d",
    "353459d21e1bdb419acd7ec9ee08fa7388ac707e0a423679af12c0a81419755b",
    "ddc441c9580cf2db65311b34f78f4cd916b1610f6ca6dc78dd67d6de40226686",
    "ed002b02907862f7f8c36e73b15e36b25c20234c4f8e7fee26612a2f27823f82",
    "15e7d916037db471e7b0608a3fb632ee5f03241cc3dabaa75bc63fc128dcd7f9",
    "c726ad3946330e563ebc0231a69aa3f726e73f85dd018dcf8d54173727e57695",
]


def digest(path):
    hasher = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            hasher.update(block)
    return hasher.hexdigest()


def require(path, expected):
    if digest(path) != expected:
        raise ValueError(f"Reference identity changed for {path.name}. Re-establish the comparison first.")


def reference_frame(i):
    path = DATA / f"Screenshots/A&A_{i:04}.png"
    require(path, FRAMES[i])
    return path


def film(i):
    path = DATA / f"Films/LastFilm_{i}.RFM"
    require(path, FILMS[i])
    require(path.with_suffix(".TGI"), TEXT_TABLES[i])
    return path


def audit():
    manifest = RELEASE / "game-files.sha256"
    require(manifest, MANIFEST_SHA)
    require(GAME / "AA.exe", EXE_SHA)
    avars = (GAME / "Data/AVars_version.tgi").read_text(encoding="latin-1")
    if not re.search(r"(?mi)^\s*string\s+Version\s*=\s*" + re.escape(VERSION) + r"\s*$", avars):
        raise ValueError("Game version variable does not match the release")
    feed = ROOT.parent / "playopenallies-site/site/updates/expanded.json"
    if feed.exists():
        latest = json.loads(feed.read_text(encoding="utf-8-sig"))["latest"]
        if (latest["version"], latest["game_version"]) != ("16.1", VERSION):
            raise ValueError("The project update feed identifies a different latest release")
    files = {}
    settings = []
    for line in manifest.read_text(encoding="utf-8-sig").splitlines():
        sha, size, rel = line.split("  ", 2)
        name = PureWindowsPath(rel)
        if name.anchor or ".." in name.parts or name.parts[0].lower() == "profile" or name in files:
            raise ValueError("Unexpected manifest path")
        path = GAME.joinpath(*name.parts)
        if not path.resolve().is_relative_to(GAME.resolve()):
            raise ValueError(f"Path escapes installed game directory: {rel}")
        # Launcher or game preferences can change after installation. Keep
        # these differences explicit without copying any settings or keys.
        if rel in ("dgVoodoo.conf", "user.txt") and digest(path) != sha:
            settings.append(rel)
        elif path.stat().st_size != int(size):
            raise ValueError(f"Invalid file or length for {rel}")
        else:
            require(path, sha)
        files[name] = path.stat().st_size
    loose = {p for p in files if p.parts[0].lower() == "data"}
    actual = {PureWindowsPath(p.relative_to(GAME)) for p in (GAME / "Data").rglob("*") if p.is_file()}
    if actual != loose:
        raise ValueError("Installed loose data differs from the manifest")
    for i in range(len(FILMS)):
        film(i)
    for i in range(len(FRAMES)):
        reference_frame(i)
    return dict(edition="Expanded 16.1", version=VERSION, executable=EXE_SHA, manifest=MANIFEST_SHA,
                files=len(files), matching_files=len(files)-len(settings), changed_settings=settings,
                total_bytes=sum(files.values()), loose=len(loose), films=FILMS, text_tables=TEXT_TABLES, frames=FRAMES)


if __name__ == "__main__":
    report = audit()
    OUTPUT.mkdir(parents=True, exist_ok=True)
    (OUTPUT / "reference.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(report["edition"], report["version"], report["matching_files"], "file hashes matched,",
          report["loose"], "loose data files, changed settings", report["changed_settings"])
