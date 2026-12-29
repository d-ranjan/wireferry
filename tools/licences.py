"""Collects the licences of everything inside the phone app, which its About page links to.

    python -I tools\\licences.py

Writes LICENCES.txt, which is committed: run this again after changing the
engine's or the bridge's libraries. The texts come from each library's own
files (`cargo vendor` puts them in a temporary folder); libraries with the same
text share one.
"""
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import textwrap

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "LICENCES.txt"
LICENCE_FILE = re.compile(r"(?i)^(licen[sc]e|copying|unlicense|notice)")

# From `gradlew :app:dependencies --configuration releaseRuntimeClasspath`: all
# under the Apache License 2.0 (JNA: that or the LGPL).
ANDROID = [
    "AndroidX and Jetpack Compose (Google)",
    "Guava's ListenableFuture (Google)",
    "Java Native Access",
    "JSpecify",
    "Kotlin, its coroutines and annotations (JetBrains)",
    "Material Symbols (Google)",
]


def libraries():
    """(name, version, licence) of what is compiled into the app, ours left out."""
    listing = subprocess.run(
        ["cargo", "tree", "--locked", "-p", "wireferry-android", "--target", "aarch64-linux-android",
         "-e", "normal,no-proc-macro", "--prefix", "none", "--no-dedupe", "--format", "{p}|{l}"],
        cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8",
    ).stdout
    found = set()
    for line in listing.splitlines():
        package, licence = line.rsplit("|", 1)
        name, version = package.split()[:2]
        if not name.startswith("wireferry"):
            found.add((name, version.lstrip("v"), licence))
    return sorted(found)


def chosen_files(folder, licence):
    """One is enough where the library offers a choice."""
    files = sorted(entry for entry in folder.iterdir() if entry.is_file() and LICENCE_FILE.match(entry.name))
    if " AND " not in licence:
        for wanted in ("mit", "apache"):
            named = [entry for entry in files if wanted in entry.name.lower()]
            if named and wanted in licence.lower():
                notices = [entry for entry in files if entry.name.lower().startswith("notice")]
                return named[:1] + (notices if wanted == "apache" else [])
    return files


def paragraphs(text):
    """One line each, so that the same text wrapped differently is one text."""
    out = []
    for block in re.split(r"\n\s*\n", text.replace("\r\n", "\n").replace("\f", "\n\n")):
        lines = [line.strip() for line in block.splitlines() if line.strip()]
        joined = ""
        for line in lines:
            own_line = re.match(r"(?i)(copyright|\(c\)|©|[-*•] |https?://)", line)
            joined += ("\n" if own_line else " ") + line if joined else line
        if joined:
            out.append(joined)
    return "\n\n".join(out)


def textwrapped(text):
    return "\n".join(textwrap.fill(line, 80) if line else "" for line in text.split("\n"))


def main():
    texts = {}
    missing = []

    def add(name, text):
        text = paragraphs(text)
        key = re.sub(r"\W+", " ", text).lower()
        texts.setdefault(key, (text, []))[1].append(name)

    with tempfile.TemporaryDirectory() as temporary:
        vendor = pathlib.Path(temporary) / "vendor"
        subprocess.run(
            ["cargo", "vendor", "--locked", "--quiet", "--versioned-dirs", str(vendor)],
            cwd=ROOT, check=True, stdout=subprocess.DEVNULL,
        )
        apache = None
        for name, version, licence in libraries():
            files = chosen_files(vendor / f"{name}-{version}", licence)
            if not files:
                missing.append((name, version, licence))
            for file in files:
                text = file.read_text(encoding="utf-8", errors="replace")
                add(f"{name} {version}", text)
            # Most offer MIT too, which was taken above.
            for file in (vendor / f"{name}-{version}").glob("LICENSE-APACHE*"):
                text = file.read_text(encoding="utf-8", errors="replace")
                if apache is None and "END OF TERMS AND CONDITIONS" in text:
                    apache = text
        apache = apache or sys.exit("no Apache licence found")
        for name in ANDROID:
            add(name, apache)

        standard = {
            "MIT": next((text for text, names in texts.values() if text.lstrip().startswith("Permission is hereby")), None),
            "Apache-2.0": apache,
            # UniFFI's packages come without the text.
            "MPL-2.0": "This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. "
            "You can obtain one at https://mozilla.org/MPL/2.0/. "
            "The source code is at https://github.com/mozilla/uniffi-rs.",
        }
        for name, version, licence in list(missing):
            for kind, text in standard.items():
                if kind in licence and text:
                    add(f"{name} {version}", text)
                    missing.remove((name, version, licence))
                    break

    for name, version, licence in missing:
        print(f"no licence text for {name} {version}: {licence}", file=sys.stderr)

    blocks = [
        "The licences of the libraries inside WireFerry for Android. WireFerry's own is in LICENSE.",
        "SQLite\n\nThe authors of SQLite have dedicated its code to the public domain.",
    ]
    for text, names in sorted(texts.values(), key=lambda entry: entry[1][0].lower()):
        blocks.append(", ".join(dict.fromkeys(names)) + "\n\n" + textwrapped(text))
    OUT.write_text(f"\n\n{'=' * 80}\n\n".join(blocks) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT.relative_to(ROOT)}: {len(blocks)} texts, {os.path.getsize(OUT) // 1024} KB")
    if missing:
        sys.exit(1)


if __name__ == "__main__":
    main()
