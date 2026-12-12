"""Start a custom battle, click the Corps HQ icons, and inspect the real HUD."""
import json
from pathlib import Path
import sys
import tempfile

from verify_lan import DEFAULT, ROOT, click, start_client


FIRST = "Game/ControlPanel/ActionButtons/ActionButtonsButton"


def view(label):
    # Move clear of the button so its hover preview cannot be confused with
    # a real queue entry or with the normal state of the main grid.
    return [{"move_at": [.4, .45]}, {"wait": .2}, {"dump": label + ".json"}, {"shot": label + ".png"}]


def steps():
    actions = [{"wait": .8}]
    for button in ["MainMenuInterface/MainMenu/MainMenuButtonSinglePlayer",
                   "SinglePlayerMenu/SinglePlayerMenuButtonCustom", "StagingMenu/MapButton",
                   "StagingFileDialog/SelectButton", "StagingMenu/ActionPanel/LaunchButton"]:
        actions.extend([click(button), {"wait": .75}])
    actions += [{"until_state": "Battle"}, {"wait": .75}, click("LoadingScreen/ReadyButton"),
                {"wait": 1}, {"look_at": "own_corps"}, {"wait": .8},
                {"click_actor": "own_corps"}, {"wait": .4}]
    actions += view("main") + [click(FIRST)] + view("recruit")
    actions += [click(FIRST), {"wait": .4}] + view("queued")
    # Confirm that the return is functional and not just a stale image.
    return actions + [click(FIRST)] + view("reopened") + [{"exit": True}]


def inspect(work, name):
    commands = json.loads((work / f"{name}.json").read_text(encoding="utf-8"))["commands"]
    grid, queue = [], []
    for c in commands:
        texture = Path(c.get("texture") or "").stem
        if not texture.startswith("Icon"):
            continue
        if "/ActionButtons/ActionButtonsButton" in c["widget"]:
            grid.append(texture)
        elif "/CurrentButton/" in c["widget"]:
            queue.append(texture)
    return grid, queue


def verify(work):
    main, _ = inspect(work, "main")
    recruit, _ = inspect(work, "recruit")
    queued, current = inspect(work, "queued")
    reopened, _ = inspect(work, "reopened")
    if main[:1] != ["IconCommission"] or recruit[:1] != ["IconHQInfantry"]:
        raise RuntimeError(f"Unexpected starting grids {main}, {recruit}")
    if current != ["IconHQInfantry"]:
        raise RuntimeError(f"Expected Infantry HQ in production, found {current}")
    if queued != main or reopened != recruit:
        raise RuntimeError(f"Wrong action buttons after purchase {queued}, after reopening {reopened}")
    print("Infantry HQ queued, Corps HQ grid restored and recruitment reopened.")


if __name__ == "__main__":
    exe = Path(sys.argv[1]).resolve(strict=True) if len(sys.argv) > 1 else DEFAULT
    folder = Path(tempfile.mkdtemp(prefix="dev29-hq-", dir=ROOT / "target"))
    print(folder, flush=True)
    client = start_client(exe, folder, "Solo", steps())
    try:
        if client.wait(timeout=90):
            raise RuntimeError("Game exited with an error")
    finally:
        if client.poll() is None:
            client.terminate()
            client.wait(timeout=10)
    verify(folder / "Solo")
