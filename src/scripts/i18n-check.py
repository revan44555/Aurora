#!/usr/bin/env python3
"""Check the Android string resources: every locale matches the default catalog.

For each res/values-<lang>/strings.xml under the app module this verifies, against
res/values/strings.xml:

- key parity: no key missing, no key the default does not have (a stale key would
  silently fall back to English forever, so it is reported as an error too);
- format arguments: the set of positional arguments (%1$s, %2$d, ...) matches the
  default's, so a translation may reorder them but never drop or invent one.

Run it plain: `python3 src/scripts/i18n-check.py`. CI runs it in the Verify
workflow's Android job, before Gradle, so a bad translation fails fast. See
docs/i18n.md for the whole recipe.
"""

import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

APP_RES = Path(__file__).resolve().parent.parent / "crates/capcraft-android/android/app/src/main/res"
DEFAULT = "values"

ARG = re.compile(r"%\d+\$[sd]")


def read_keys(path: Path) -> dict[str, set[str]]:
    root = ET.parse(path).getroot()
    keys: dict[str, set[str]] = {}
    for element in root.findall("string"):
        name = element.get("name")
        if name is None:
            fail(f"{path}: a <string> without a name")
        args = set(ARG.findall(element.text or ""))
        keys[name] = args
    return keys


def fail(message: str) -> None:
    print(f"i18n-check: {message}")
    sys.exit(1)


def main() -> None:
    default_path = APP_RES / DEFAULT / "strings.xml"
    if not default_path.is_file():
        fail(f"{default_path} is missing; the default catalog must exist")
    default = read_keys(default_path)
    if not default:
        fail(f"{default_path} defines no strings")

    locales = sorted(path for path in APP_RES.glob(f"{DEFAULT}-*/strings.xml"))
    if not locales:
        print(f"i18n-check: {default_path} has {len(default)} strings; no translations yet")
        return

    problems = 0
    for path in locales:
        language = path.parent.name.removeprefix(f"{DEFAULT}-")
        translated = read_keys(path)
        for key in sorted(default.keys() - translated.keys()):
            print(f"i18n-check: {language}: missing {key}")
            problems += 1
        for key in sorted(translated.keys() - default.keys()):
            print(f"i18n-check: {language}: {key} is not in the default catalog (stale?)")
            problems += 1
        for key in sorted(default.keys() & translated.keys()):
            if default[key] != translated[key]:
                print(
                    f"i18n-check: {language}: {key} format arguments differ"
                    f" (default {sorted(default[key])}, translation {sorted(translated[key])})"
                )
                problems += 1
    if problems:
        fail(f"{problems} problem(s) across {len(locales)} locale(s)")
    print(f"i18n-check: {len(default)} strings match across {len(locales)} locale(s)")


if __name__ == "__main__":
    main()
