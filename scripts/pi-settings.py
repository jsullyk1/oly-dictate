"""Inspect and update dictation registrations without replacing other Pi settings."""

import argparse
import json
import os
import shutil
import stat
import tempfile
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("action", choices=("check", "register", "uninstall"))
parser.add_argument("settings", type=Path)
parser.add_argument("--extension")
parser.add_argument("--legacy", action="append", default=[])
parser.add_argument("--bundle", action="append", default=[], type=Path)
parser.add_argument("--keep-bundle", type=Path)
args = parser.parse_args()

settings = args.settings.resolve()
try:
    config = json.loads(settings.read_text(encoding="utf-8"))
except FileNotFoundError:
    config = {}
except ValueError as error:
    raise SystemExit(f"Cannot read {settings}: {error}") from error
if not isinstance(config, dict):
    raise SystemExit(f"Cannot read {settings}: expected a JSON object")
paths = config.get("extensions", [])
if not isinstance(paths, list) or not all(isinstance(p, str) for p in paths):
    raise SystemExit(f"Cannot read {settings}: expected an array of extension paths")


def resolve_extension(path):
    return (args.settings.parent / Path(path).expanduser()).resolve()


installed = {resolve_extension(path) for path in paths}
bundles = {
    (root / ".pi/extensions/dictate.ts").resolve(): root for root in args.bundle
}
remove = {resolve_extension(path) for path in args.legacy} | bundles.keys()
if args.action == "check":
    if installed & remove:
        print("conflict")
    raise SystemExit(0)

updated = [path for path in paths if resolve_extension(path) not in remove]
if args.action == "register":
    if not args.extension:
        parser.error("register requires --extension")
    extension = resolve_extension(args.extension)
    if all(resolve_extension(path) != extension for path in updated):
        updated.append(args.extension)

if updated != paths:
    config["extensions"] = updated
    settings.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(
        dir=settings.parent, mode="w", encoding="utf-8", delete=False
    ) as file:
        temporary = Path(file.name)
        try:
            if settings.exists():
                temporary.chmod(stat.S_IMODE(settings.stat().st_mode))
            json.dump(config, file, indent=2, ensure_ascii=False)
            file.write("\n")
            file.close()
            os.replace(temporary, settings)
        finally:
            temporary.unlink(missing_ok=True)

if args.action == "uninstall":
    keep = args.keep_bundle.resolve() if args.keep_bundle else None
    for extension, root in bundles.items():
        if extension in installed and root.exists():
            # Unregister aliases without deleting their targets or the new bundle.
            if root.is_symlink() or root.resolve() == keep:
                print(f"Unregistered {root}; left bundle files in place.")
            else:
                shutil.rmtree(root)
                print(f"Uninstalled {root}")
