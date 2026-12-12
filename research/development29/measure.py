"""Time actual HQ and LAN clicks on Windows. Uses two disposable, local profiles.

Run with python -B research/development29/measure.py [path_to_exe].
Keep other graphics or compiler work idle for comparable timings. Frame times
come from the app's wall clock. No screenshots occur in the timed battle.
"""
import csv
from pathlib import Path
import re
from statistics import median
import sys
import tempfile

from verify_hq import FIRST
from verify_lan import DEFAULT, ROOT, click, start_client


def post_click_peaks(rows, following=20):
    """Capture deferred work even when the button release frame is fast."""
    for i, row in enumerate(rows):
        if row["click"] != "up":
            continue
        stop = min(i + following + 1, len(rows))
        # Attribute transitions to the initiating click. Stop at the next press.
        for j in range(i + 1, stop):
            if rows[j]["click"] in ("down", "up"):
                stop = j
                break
        peak = max(range(i, stop), key=lambda j: int(rows[j]["elapsed_us"]))
        yield row["page"], peak - i, int(rows[peak]["elapsed_us"]) / 1000


def battle():
    actions = [{"wait": .8}]
    for widget, delay in [
        ("MainMenuInterface/MainMenu/MainMenuButtonSinglePlayer", .45),
        ("SinglePlayerMenu/SinglePlayerMenuButtonCustom", .6),
        ("StagingMenu/MapButton", .6),
        ("StagingFileDialog/SelectButton", .5),
    ]:
        actions += [click(widget), {"wait": delay}]
    return actions + [
        click("StagingMenu/ActionPanel/LaunchButton"), {"until_state": "Battle"},
        {"wait": .7}, click("LoadingScreen/ReadyButton"), {"wait": 2},
        {"look_at": "own_corps"}, {"wait": .8}, {"stats": "warm"},
        {"wait": 3.5}, {"stats": "view"}, {"click_actor": "own_corps"},
        {"wait": .45}, {"stats": "first_selection"}, {"wait": 2.5}, {"stats": "selected"},
        click(FIRST), {"wait": .35}, {"stats": "recruit_page"},
        click(FIRST), {"wait": .45}, {"stats": "purchase"},
        {"wait": 2.5}, {"stats": "queued"}, {"key": "Escape"},
        {"wait": .4}, {"stats": "pause"}, click("GameMenuDialog/ButtonReturnToGame"),
        {"wait": .4}, {"stats": "resume"}, {"wait": 2.5}, {"stats": "playing"},
        {"exit": True},
    ]


def host():
    return [
        {"wait": .7}, click("MainMenuInterface/MainMenu/MainMenuButtonMultiplayer"),
        {"wait": .25}, click("MultiplayerMenu/MultiplayerMenuButtonLAN"),
        {"wait": .4}, click("LobbyMenu/LANButtonsPanel/CreateButton"),
        {"wait": .2}, click("CreateGameDialog/CreateButton"), {"wait": 3},
        {"shot": "lobby.png"}, {"exit": True},
    ]


def run(exe, folder, name, actions):
    client = start_client(exe, folder, name, actions, benchmark=True)
    try:
        if client.wait(timeout=110):
            raise RuntimeError(f"{name} client exited with an error")
    finally:
        if client.poll() is None:
            client.terminate()
            client.wait(timeout=10)
    work = folder / name
    log = (work / "log.txt").read_text(encoding="utf-8", errors="replace")
    required = ["stats playing: tick", "click_actor own_corps", "film: recording"] if name == "Battle" else ["lan: hosting"]
    if any(text not in log for text in required) or "script: widget" in log:
        raise RuntimeError(f"{name} did not complete. See {work / 'log.txt'}")
    for line in log.splitlines():
        if re.search(r"stats (?!warm)\w+: tick|long frame:|slow UI frame:", line):
            print(line.split("::")[-1])
    path = work / "frames.csv"
    if not path.exists():
        print("Client has no frame profiler. Only log timings are available.")
        return
    with path.open(newline="", encoding="utf-8") as data:
        rows = list(csv.DictReader(data))
    if name == "Battle":
        # The Bevy Time<Real> warning follows its render clock. Keep it
        # separate from elapsed time between main-world Last updates.
        loading = [r for r in rows if r["page"] == "Loading"]
        if loading:
            print(f"Loading main-loop peak {max(int(r['elapsed_us']) for r in loading)/1000:.2f} ms, "
                  f"update work peak {max(int(r['update_us']) for r in loading)/1000:.2f} ms")
        # Include the entire first selection, recruitment and pause/resume.
        # Drop exactly the first two seconds in the game HUD (loading).
        game = [int(r["elapsed_us"]) for r in rows if r["page"] == "Game"]
        first = 0
        elapsed = 0
        while first < len(game) and elapsed < 2_000_000:
            elapsed += game[first]
            first += 1
        frames = sorted(game[first:])
        if not frames:
            raise RuntimeError("No gameplay frames collected")
        print(f"Battle {len(frames)*1e6/sum(frames):.1f} FPS over {len(frames)} frames, "
              f"median {median(frames)/1000:.2f} ms, p95 {frames[int(.95*len(frames))]/1000:.2f} ms, "
              f"p99 {frames[int(.99*len(frames))]/1000:.2f} ms, worst {max(frames)/1000:.2f} ms")
    else:
        lobby = [int(r["elapsed_us"]) for r in rows if r["page"] in ("Lobby", "Staging")]
        if not any(r["page"] == "Staging" for r in rows):
            raise RuntimeError("Host never reached the staging screen")
        print(f"Longest lobby or staging frame {max(lobby)/1000:.2f} ms")
    print("Button release frames in ms", ", ".join(
        f"{r['page']} {int(r['elapsed_us'])/1000:.2f}" for r in rows if r["click"] == "up"))
    print("Peak over release and next 20 frames in ms", ", ".join(
        f"{page} +{offset} {ms:.2f}" for page, offset, ms in post_click_peaks(rows)))


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve(strict=True) if len(sys.argv) > 1 else DEFAULT
    output = Path(tempfile.mkdtemp(prefix="dev29-times-", dir=ROOT / "target"))
    print(output, flush=True)
    run(binary, output, "Battle", battle())
    run(binary, output, "Host", host())
