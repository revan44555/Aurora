#!/usr/bin/env python3
"""Check the Android string resources: every locale matches the default catalog.

For each res/values-<lang>/strings.xml under the app module this verifies, against
res/values/strings.xml:

- key parity: no key missing, no key the default does not have (a stale key would
  silently fall back to English forever, so it is reported as an error too);
- format arguments: the set of positional arguments (%1$s, %2$d, ...) matches the
  default's, so a translation may reorder them but never drop or invent one;
- plurals parity: every <plurals> name the default has must exist in each locale
  (and none may invent one), with matching arguments per shared quantity;
- no duplicates: a <string> or <plurals> name defined twice in one file would
  silently shadow itself.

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

# Android format specifiers: an optional position (%2$), flags, width, precision
# and a conversion (%s, %d, %.2f, %05d, %x). A literal percent (%%) is not one.
ARG = re.compile(r"%%|%(?:\d+\$)?[-#+ 0,(]*\d*(?:\.\d+)?[a-zA-Z]")
# A locale qualifier is a language (tr) with an optional region (pt-rBR); other
# values-* directories (values-night, ...) are not translations and are skipped.
LOCALE = re.compile(r"[a-z]{2,3}(?:-r[A-Z]{2})?")


def args(text: str) -> set[str]:
    """The format specifiers in a string, without literal percent signs."""
    return {match for match in ARG.findall(text) if match != "%%"}


def fail(message: str) -> None:
    print(f"i18n-check: {message}")
    sys.exit(1)


def read_catalog(path: Path) -> tuple[dict[str, set[str]], dict[str, dict[str, set[str]]]]:
    """A file's strings and plurals: {name: {args}} and {name: {quantity: {args}}}."""
    root = ET.parse(path).getroot()
    strings: dict[str, set[str]] = {}
    plurals: dict[str, dict[str, set[str]]] = {}
    for element in root.findall("string"):
        name = element.get("name")
        if name is None:
            fail(f"{path}: a <string> without a name")
        if name in strings or name in plurals:
            fail(f"{path}: {name} is defined more than once")
        strings[name] = args(element.text or "")
    for element in root.findall("plurals"):
        name = element.get("name")
        if name is None:
            fail(f"{path}: a <plurals> without a name")
        if name in strings or name in plurals:
            fail(f"{path}: {name} is defined more than once")
        items: dict[str, set[str]] = {}
        for item in element.findall("item"):
            quantity = item.get("quantity")
            if quantity is None:
                fail(f"{path}: plurals {name} has an item without a quantity")
            items[quantity] = args(item.text or "")
        if not items:
            fail(f"{path}: plurals {name} has no items")
        plurals[name] = items
    return strings, plurals


def main() -> None:
    default_path = APP_RES / DEFAULT / "strings.xml"
    if not default_path.is_file():
        fail(f"{default_path} is missing; the default catalog must exist")
    default_strings, default_plurals = read_catalog(default_path)
    if not default_strings and not default_plurals:
        fail(f"{default_path} defines no strings")

    locales = sorted(
        path for path in APP_RES.glob(f"{DEFAULT}-*/strings.xml")
        if LOCALE.fullmatch(path.parent.name.removeprefix(f"{DEFAULT}-"))
    )
    if not locales:
        count = len(default_strings) + len(default_plurals)
        print(f"i18n-check: {default_path} has {count} strings; no translations yet")
        return

    problems = 0

    def problem(message: str) -> None:
        nonlocal problems
        print(f"i18n-check: {message}")
        problems += 1

    for path in locales:
        language = path.parent.name.removeprefix(f"{DEFAULT}-")
        strings, plurals = read_catalog(path)

        for key in sorted(default_strings.keys() - strings.keys()):
            problem(f"{language}: missing {key}")
        for key in sorted(strings.keys() - default_strings.keys()):
            problem(f"{language}: {key} is not in the default catalog (stale?)")
        for key in sorted(default_strings.keys() & strings.keys()):
            if default_strings[key] != strings[key]:
                problem(
                    f"{language}: {key} format arguments differ"
                    f" (default {sorted(default_strings[key])}, translation {sorted(strings[key])})"
                )

        for name in sorted(default_plurals.keys() - plurals.keys()):
            problem(f"{language}: missing plurals {name}")
        for name in sorted(plurals.keys() - default_plurals.keys()):
            problem(f"{language}: plurals {name} is not in the default catalog (stale?)")
        for name in sorted(default_plurals.keys() & plurals.keys()):
            ours, theirs = default_plurals[name], plurals[name]
            for quantity in sorted(ours.keys() & theirs.keys()):
                if ours[quantity] != theirs[quantity]:
                    problem(
                        f"{language}: plurals {name} ({quantity}) format arguments differ"
                        f" (default {sorted(ours[quantity])}, translation {sorted(theirs[quantity])})"
                    )

    if problems:
        fail(f"{problems} problem(s) across {len(locales)} locale(s)")
    count = len(default_strings) + len(default_plurals)
    print(f"i18n-check: {count} strings match across {len(locales)} locale(s)")


if __name__ == "__main__":
    main()
