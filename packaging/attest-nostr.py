#!/usr/bin/env python3
"""Draft an unsigned NIP-82 rebuild claim for one Gossip executable."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import time

APP_ID = "com.github.bu5hm4nn.gossip"
NAMESPACE = "gossip.build-attestation.v1"
MIME = {
    "darwin-arm64": "application/x-mach-binary",
    "darwin-x86_64": "application/x-mach-binary",
    "linux-aarch64": "application/x-executable",
    "linux-x86_64": "application/x-executable",
    "windows-aarch64": "application/vnd.microsoft.portable-executable",
    "windows-x86_64": "application/vnd.microsoft.portable-executable",
}


def draft(executable, commit, target, version, created_at):
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Provide the full lowercase Git commit used for the build")
    if not version.strip():
        raise ValueError("Provide the NIP-82 release version")

    sha256 = hashlib.sha256()
    sha512 = hashlib.sha512()
    with executable.open("rb") as file:
        for chunk in iter(lambda: file.read(64 * 1024), b""):
            sha256.update(chunk)
            sha512.update(chunk)

    return {
        "kind": 3063,
        "created_at": created_at,
        "tags": [
            ["i", APP_ID],
            ["version", version],
            ["f", target],
            ["m", MIME[target]],
            ["commit", commit],
            ["x", sha256.hexdigest()],
            ["sha512", sha512.hexdigest()],
            ["L", NAMESPACE],
            ["l", "rebuild", NAMESPACE],
        ],
        "content": "",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commit", required=True, help="full source commit used for the build")
    parser.add_argument("--target", choices=sorted(MIME), required=True, help="NIP-82 platform ID")
    parser.add_argument("--version", required=True, help="NIP-82 release version, not a branch name")
    parser.add_argument("executable", type=Path, help="locally built executable (not an installer)")
    parser.add_argument("output", type=Path, help="new unsigned event JSON file")
    args = parser.parse_args()
    try:
        event = draft(args.executable, args.commit, args.target, args.version, int(time.time()))
        with args.output.open("x", encoding="utf-8", newline="\n") as file:
            json.dump(event, file, indent=2)
            file.write("\n")
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
