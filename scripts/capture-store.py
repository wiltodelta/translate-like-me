"""Capture one real window from a manually staged Mac App Store scenario in a VM."""

import argparse
import json
import os
import subprocess
from pathlib import Path

STORE = "com.wiltodelta.translatelikeme.mas"
EDITOR = "com.apple.TextEdit"
SHOTS = {
    "01-selection": EDITOR,
    "01-translation": EDITOR,
    "02-draft": EDITOR,
    "02-work": EDITOR,
    "02-friends": EDITOR,
    "03-result": STORE,
    "03-pasted": EDITOR,
    "04-general": STORE,
}


def owner(apps, target):
    running = [
        bundle
        for bundle, _ in apps
        if bundle.startswith("com.wiltodelta.translatelikeme")
    ]
    if running != [STORE]:
        raise SystemExit("Run only the Mac App Store release, without Bridge.")
    matches = [pid for bundle, pid in apps if bundle == target]
    if len(matches) != 1:
        raise SystemExit(f"Expected one running instance of {target}.")
    return matches[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shot", choices=SHOTS)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    default = (
        Path.home()
        / "Documents/GitHub/claude-config/skills/ui-audit-macos/scripts/macaudit.py"
    )
    audit = ["uv", "run", "-q", os.environ.get("MACAUDIT", str(default))]
    subprocess.run([*audit, "scope"], check=True)
    apps = json.loads(
        subprocess.check_output(
            [
                "osascript",
                "-l",
                "JavaScript",
                "-e",
                """
        ObjC.import('AppKit')
        JSON.stringify($.NSWorkspace.sharedWorkspace.runningApplications.js.map(
            app => [ObjC.unwrap(app.bundleIdentifier) || '', app.processIdentifier]))
    """,
            ]
        )
    )
    pid = owner(apps, SHOTS[args.shot])
    data = json.loads(subprocess.check_output([*audit, "windows", "--pid", str(pid)]))
    layer = 3 if args.shot == "03-result" else 0
    windows = [w for w in data["windows"] if w["onscreen"] and w["layer"] == layer]
    if len(windows) != 1:
        raise SystemExit(f"Leave just the requested window visible. Found {windows}")
    destination = args.output / f"{args.shot}.png"
    if destination.exists():
        raise SystemExit(f"Already captured {destination}")
    args.output.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        ["screencapture", "-x", "-o", f"-l{windows[0]['id']}", destination], check=True
    )


if __name__ == "__main__":
    main()
