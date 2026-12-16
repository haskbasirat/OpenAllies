"""Observe a supplied Expanded 16.1 recording with isolated client settings."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from reference import OUTPUT, ROOT, VERSION, audit, digest, film, require
from native import recording_hashes


# Each camera target is in map coordinates. The original screenshots have
# application time and an order sequence, not exact simulation frame IDs.
# These times are first estimates within the observed order windows.
VIEWS = [
    (0, 250, 1.5, (337.32, 135.56)),
    (1, 393, 1.5, (337.32, 135.56)),
    (2, 475, 1.5, (337.32, 135.56)),
    (3, 710, 1.5, (337.32, 135.56)),
    (4, 2043, .8, (354.21, 130.11)),
    (5, 2893, 1.1, (356.154, 156.486)),
    (6, 4512, 2.0, (356.30, 124.35)),
    (7, 5405, 1.6, (336.81, 87.35)),
]


# Full game IDs and definition names from the v16.1 organization records.
FIRST_HQ = "own_org:9ff:regiment_ger_hq_infantry"
SECOND_HQ = "own_org:a08:regiment_ger_hq_infantry"
RECON = "own_org:ad7:regiment_ger_infantry_recon"


def player_input(frame):
    # Reproduce the local selection/hover, which is absent from a film's
    # network commands. Never add, change or cancel any simulation order.
    return {
        0: [{"move_actor": "own_corps"}],
        1: [{"move_at": [.60, .57]}],
        2: [{"click_actor": "own_corps"}],
        3: [{"click_at": [.60, .57]}],
        4: [{"move_actor": FIRST_HQ}],
        5: [{"click_actor": FIRST_HQ}, {"move_at": [.42, .27]}],
        6: [{"click_actor": SECOND_HQ}, {"key": "P"}, {"move_world": [361, 139]}],
        7: [{"move_at": [.53, .35]}],
    }.get(frame, [])


def steps(index, views, player, extended=False):
    actions = [{"wait": 1.2}, {"click": "MainMenuInterface/MainMenu/MainMenuButtonFilm"},
               {"wait": 1.3}, {"click": "StagingFileLoadSavedDialog/SelectButton"},
               {"until_state": "Battle"}, {"wait": .7}, {"click": "LoadingScreen/ReadyButton"},
               {"wait": .25}]
    if not player:
        actions += [{"click": "Game/ControlPanel/ActionButtons/ActionButtonsButton"}]
    actions += [{"move_at": [.41, .91]}]
    for frame, tick, zoom, point in views:
        label = f"ref{frame:02}"
        actions += [{"film_speed_exponent": 4}]
        # Restore normal playback sufficiently early to hit the requested
        # tick exactly. A match with a different animation phase is unverified.
        actions += [{"until_tick": tick - 60}, {"film_speed_exponent": 0}]
        if player and frame == 7:
            # The original player selected 2775 before panning to Agrinion.
            # Never select a replacement unit if that recorded ID is missing.
            actions += [{"key": "Escape"}, {"look_at": RECON}, {"wait": .25},
                        {"click_actor": RECON}, {"wait": .15}]
        actions += [{"look_at_point": list(point)}, {"zoom": zoom}]
        if player:
            actions += [{"until_tick": tick - 15}] + player_input(frame)
        actions += [{"until_tick": tick}, {"stats": label, "scene": True, "scenery": frame == 5},
                    {"shot": label + ".png"}, {"dump": label + ".json"}]
    actions += [{"film_speed_exponent": 4}]
    # This clock advances at replay speed. The separate control takes
    # nearly 960 simulated seconds, well past the two shorter runs.
    return actions + [{"until_box": 1200 if extended else 600}, {"shot": f"end{index}.png"}, {"exit": True}]


def extended_reference(source):
    movie, labels = recording_hashes(1, True)
    return {**source, "case": "extended", "recorded_with": "v16",
            "films": [source["films"][0], movie], "text_tables": [source["text_tables"][0], labels]}


def run(exe, index, views, player=False, extended=False):
    source = audit()
    if extended:
        if index != 1 or views or player:
            raise ValueError("The separate control is observer-only in slot 1")
        source = extended_reference(source)
        original = OUTPUT / "native-40/game/Profile/data/Films/LastFilm_1.RFM"
        require(original, source["films"][1])
        require(original.with_suffix(".TGI"), source["text_tables"][1])
    else:
        original = film(index)
    OUTPUT.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix=f"current-{index}-", dir=OUTPUT))
    print(work, flush=True)
    home = work / "original/data/Films"
    home.mkdir(parents=True)
    for path in (original, original.with_suffix(".TGI")):
        shutil.copyfile(path, home / path.name)
    settings = work / "profile/AxisAlliesRust"
    settings.mkdir(parents=True)
    (settings / "settings.json").write_text(json.dumps({
        "lan_name": "Player", "uvars": {"AudioMainVolume": "0", "AudioMusicVolume": "0"}
    }), encoding="utf-8")
    script = work / "input.json"
    script.write_text(json.dumps(steps(index, views, player, extended)), encoding="utf-8")
    env = dict(os.environ, APPDATA=str(settings.parent), AA_GAME_ROOT=str(ROOT.parent),
               AA_BEVY_VSYNC="1", AA_BEVY_WINDOW="1600x900", AA_UI_SCRIPT=str(script),
               AA_FILM_ORIGINAL_PERSONAL=str(work / "original"), RUST_LOG="info,wgpu=error,naga=error")
    for key in ("AA_EXPANDED_VERSION", "AA_BEVY_START", "AA_FILM_SYNC", "AA_PLAY_DATA_CACHE", "AA_QA_FILM_PLAYER"):
        env.pop(key, None)
    if player:
        env["AA_QA_FILM_PLAYER"] = "0"
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    log_path = work / "run.log"
    binary = digest(exe)
    with log_path.open("wb") as log:
        subprocess.run([exe], cwd=work, env=env, stdout=log, stderr=log, timeout=200, check=True,
                       startupinfo=startup, creationflags=subprocess.CREATE_NO_WINDOW)
    text = log_path.read_text(encoding="utf-8", errors="replace")
    if digest(exe) != binary:
        raise RuntimeError("The tested executable changed during observation")
    if f"Expanded game version {VERSION} " not in text:
        raise RuntimeError("UI did not confirm the current game version")
    if player and "script: viewing recorded commands with player 0 HUD" not in text:
        raise RuntimeError("Missing player-view confirmation")
    if not re.search(rf"film: launch .*LastFilm_{index}\.RFM", text):
        raise RuntimeError("The requested original film never opened")
    if any(token in text for token in ("script: widget ", "panicked at", "ERROR ")):
        raise RuntimeError(f"Client or script error in {log_path}")
    end = re.search(r"END_OF_FILM out_of_sync=(\w+) at tick (\d+).*checkpoints_checked: (\d+), checkpoints_matched: (\d+)", text)
    if not end or not (work / f"end{index}.png").is_file():
        raise RuntimeError(f"No end-of-film evidence in {work}")
    shots = {int(i): json.loads(data) for i, data in re.findall(r"scene ref(\d+): (\{[^\r\n]*\})", text)}
    for frame, tick, _, _ in views:
        if frame not in shots or not (work / f"ref{frame:02}.png").is_file():
            raise RuntimeError(f"Missing capture {frame}")
        if shots[frame]["tick"] != tick:
            raise RuntimeError(f"Missed tick {tick} for frame {frame}")
        if shots[frame]["view"] != 0 or shots[frame]["observer"] == player:
            raise RuntimeError(f"Unexpected camera seat in frame {frame}")
        shots[frame]["sha256"] = digest(work / f"ref{frame:02}.png")
        shots[frame]["hud_sha256"] = digest(work / f"ref{frame:02}.json")
    mismatch = re.search(r"first_mismatch_details: Some\(CheckpointMismatch \{ record: (\d+)", text)
    failures = [line.split("script: ", 1)[1] for line in text.splitlines() if "script: no " in line]
    result = dict(source=source, binary=binary, film=index, player=player, camera_samples=shots, out_of_sync=end[1]=="true",
                  input_failures=failures, script_sha256=digest(script), log_sha256=digest(log_path),
                  end_tick=int(end[2]), checked=int(end[3]), matched=int(end[4]),
                  first_mismatch=int(mismatch[1]) if mismatch else None)
    (work / "run.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(result["matched"], "/", result["checked"], "first mismatch", result["first_mismatch"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--film", type=int, choices=[0, 1], default=0)
    parser.add_argument("--player", action="store_true", help="Use the recorded player's HUD and selection")
    parser.add_argument("--extended", action="store_true", help="Use the longer Southern Europe control in its own profile")
    parser.add_argument("--views", type=Path, help="Camera calibration list of [frame, tick, zoom, [x,y]]")
    args = parser.parse_args()
    selected = json.loads(args.views.read_text(encoding="utf-8")) if args.views else VIEWS
    if args.extended and (args.player or args.views):
        parser.error("--extended requires the observer view with no camera overrides")
    index = 1 if args.extended else args.film
    run(args.exe.resolve(strict=True), index, [] if index else selected, args.player, args.extended)
