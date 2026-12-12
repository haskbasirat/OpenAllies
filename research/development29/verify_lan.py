"""Run two local game clients through country selection and a head-to-head launch.

Usage on Windows: python research/development29/verify_lan.py [path_to_exe]
Both profiles, screenshots, logs and per-tick digests live in a fresh test folder.
The test opens no Internet service and needs the installed game and a free port 7290.
"""
from pathlib import Path
import json
import os
import re
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[2]
ROW = "StagingMenu/WorldParamsPanel/Slots/ItemPanel/PlayerSlot"
PANEL = "StagingMenu/ActionPanel/"
DEFAULT = ROOT / "target/bevy-ship/release/AxisAlliesBevy.exe"


def click(path):
    return {"click": path}


def choose(path, index):
    # The collapsed country's flag is much narrower than its opened list.
    return [click(path + "/SelectedItem"), {"wait": .15},
            click(path + f"/Listbox/ItemLook#{index}"), {"wait": .4}]


def capture(name):
    return [{"wait": .2}, {"shot": name + ".png"}, {"dump": name + ".json"}]


def steps(host):
    start = [{"wait": .8}, click("MainMenuInterface/MainMenu/MainMenuButtonMultiplayer"),
             {"wait": .3}, click("MultiplayerMenu/MultiplayerMenuButtonLAN"), {"wait": .6}]
    if host:
        start += [click("LobbyMenu/LANButtonsPanel/CreateButton"), {"wait": .3},
                  click("CreateGameDialog/CreateButton"), {"wait": 1.5},
                  {"select": ["StagingMenu/InfoPanel/TeamFormatDropdown/Listbox", "2 Free For All"]},
                  {"wait": .8}]
        start += choose(ROW + "/Nation", 2) + choose(ROW + "/Faction", 1)
        start += capture("hosted") + [{"until_lan_ready": 1}]
        start += capture("ready") + [click(PANEL + "LaunchButton"), {"wait": 1.1}]
        start += capture("countdown")
    else:
        start += [click("LobbyMenu/LANButtonsPanel/JoinDirectButton"), {"wait": .3},
                  click("JoinDirectDialog/IPEditbox"), {"text": "127.0.0.1"},
                  click("JoinDirectDialog/JoinButton"), {"wait": 2}]
        start += choose(ROW + "#1/Nation", 4) + choose(ROW + "#1/Faction", 1)
        log = "StagingMenu/StagingChatPanel/MessageLogPanel/"
        start += [click(log + "MessageEditbox"), {"text": "Ready from guest"},
                  click(log + "SendButton"), {"wait": .4}]
        start += capture("ready") + [click(PANEL + "ReadyToggle")]
    start += [{"until_state": "Battle"}, {"until_tick": 40}, {"stats": "joined"}]
    if host:
        start += [{"key": "Enter"}, {"wait": .3}, {"text": "Greetings from host"}, {"wait": .3},
                  {"shot": "chat.png"}, {"key": "Enter"}]
    return start + [{"until_tick": 80}] + capture("battle") + [
        # Keep pumping until the other client has also received tick 135.
        {"until_tick": 135}, {"stats": "end"}, {"wait": 1.5}, {"exit": True}]


def start_client(exe, folder, name, actions=None, *, benchmark=False):
    work = folder / name
    profile = work / "profile" / "AxisAlliesRust"
    profile.mkdir(parents=True)
    (profile / "settings.json").write_text(json.dumps({
        "lan_name": name, "uvars": {"AudioMainVolume": "0", "AudioMusicVolume": "0"}
    }), encoding="utf-8")
    script = work / "script.json"
    script.write_text(json.dumps(steps(name == "Host") if actions is None else actions), encoding="utf-8")
    env = dict(os.environ, APPDATA=str(work / "profile"), AA_GAME_ROOT=str(ROOT.parent),
               AA_LAN_BIND="127.0.0.1", AA_LAN_BROWSE="127.0.0.1", AA_BEVY_VSYNC="1",
               AA_LAN_DIGEST=str(work / "digest.txt"), AA_UI_SCRIPT=str(script),
               AA_BEVY_WINDOW=os.environ.get("AA_BEVY_WINDOW", "1280x720"), RUST_LOG="info,wgpu=error,naga=error")
    if benchmark:
        env.pop("AA_BEVY_VSYNC", None)
        env.pop("AA_LAN_DIGEST", None)
        env.update(AA_FRAME_PROFILE=str(work / "frames.csv"), AA_UI_SEED="15973",
                   AA_BEVY_WINDOW=os.environ.get("AA_BEVY_WINDOW", "1600x900"))
    info = subprocess.STARTUPINFO()
    info.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    info.wShowWindow = subprocess.SW_HIDE
    with (work / "log.txt").open("wb") as out:
        return subprocess.Popen([exe], cwd=work, env=env, stdout=out, stderr=out,
                                creationflags=subprocess.CREATE_NO_WINDOW, startupinfo=info)


def verify(work):
    draw = json.loads((work / "ready.json").read_text(encoding="utf-8"))
    labels = {c.get("text") for c in draw["commands"]}
    missing = {"Japan", "Russia", "Mikawa", "Konev", "2 Free For All"} - labels
    if missing:
        raise RuntimeError(f"{work.name} lobby missing {missing}")
    if work.name == "Host":
        verify_chat_panel(work)
    if "Greetings from host" not in (work / "battle.json").read_text(encoding="utf-8"):
        raise RuntimeError(f"{work.name} did not display the public chat message")
    log = (work / "log.txt").read_text(encoding="utf-8", errors="replace")
    teams = set()
    for player, nation in [("Host", "jpn"), ("Guest", "rus")]:
        match = re.search(rf"stats end: {player} {nation} team (\d+)", log)
        if not match:
            raise RuntimeError(f"{work.name} launched without {player} as {nation}")
        teams.add(match[1])
    if len(teams) != 2:
        raise RuntimeError("The two players are on the same team")
    ticks = (work / "digest.txt").read_text().splitlines()
    if len(ticks) < 135 or any(int(t.split()[0]) != i for i, t in enumerate(ticks, 1)):
        raise RuntimeError(f"{work.name} did not produce a continuous 135-tick trace")
    return ticks


def verify_chat_panel(work):
    draw = json.loads((work / "countdown.json").read_text(encoding="utf-8"))
    items = draw["commands"]
    players = [c["rect"]["t"] for c in items if "/PlayersListbox/" in c["widget"] and c.get("text") in ("Guest", "Host")]
    rows = [c for c in items if c["widget"].endswith("/MessageWidgetText") and c.get("text")]
    icons = [c for c in items if c["widget"].endswith("/MessageWidgetButtonDecal") and c.get("texture")]
    bottom = min(c["rect"]["t"] for c in items if c["widget"].endswith("/MessageLogSeparation"))
    if not players or len(rows) < 3 or not any("Ready from guest" in c["text"] for c in rows):
        raise RuntimeError(f"Missing lobby messages or player list. See {work / 'countdown.png'}")
    top = min(players)
    for c in rows + icons:
        if c["rect"]["t"] < top - 1 or c["rect"]["b"] > bottom + 1:
            raise RuntimeError(f"Message outside the panel at {draw['screen']}: {c['widget']} {c['rect']}")
    print(f"Lobby {draw['screen']}: {len(rows)} messages and {len(icons)} icons inside the chat panel.")


def main():
    exe = Path(sys.argv[1]).resolve(strict=True) if len(sys.argv) > 1 else DEFAULT
    folder = Path(tempfile.mkdtemp(prefix="dev29-lan-", dir=ROOT / "target"))
    print(folder, flush=True)
    clients = [start_client(exe, folder, "Host")]
    try:
        deadline = time.monotonic() + 45
        while not (folder / "Host/hosted.json").exists():
            if clients[0].poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("Hosting failed. Check Host/log.txt and UDP port 7290")
            time.sleep(.15)
        clients.append(start_client(exe, folder, "Guest"))
        for client in clients:
            if client.wait(timeout=100):
                raise RuntimeError(f"Client {client.pid} failed")
    finally:
        for client in clients:
            if client.poll() is None:
                client.terminate()
                client.wait(timeout=10)
    host, guest = (verify(folder / name) for name in ("Host", "Guest"))
    for i, (a, b) in enumerate(zip(host, guest), 1):
        if a != b:
            raise RuntimeError(f"Tick {i} differs, host {a}, guest {b}")
    print(f"Japan and Russia, opposing teams, {min(len(host), len(guest))} identical ticks.")


if __name__ == "__main__":
    main()
