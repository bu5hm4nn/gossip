#!/usr/bin/env python3
"""Compare an independent build receipt with a CI candidate; write a statement to sign."""

import argparse
import hashlib
from pathlib import Path
import re

SCOPES = {
    "linux": "amd64 Debian package bytes",
    "macos": "Apple Silicon Gossip.app paths, modes, and file bytes before release signing",
    "macos-intel": "Intel macOS Gossip.app paths, modes, and file bytes before release signing",
    "windows": "Windows x64 gossip.exe bytes before release signing",
    "windows-arm64": "Windows ARM64 gossip.exe bytes before release signing",
}


def statement(commit, platform, receipt, candidate):
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Provide the full source commit SHA")
    inputs = (candidate / f"{platform}-build-a.txt").read_text(encoding="utf-8")
    if [line for line in inputs.splitlines() if line.startswith("source=")] != [f"source={commit}"]:
        raise ValueError("CI build inputs do not identify the selected source commit")
    local = receipt.read_bytes().replace(b"\r\n", b"\n")
    reference = (candidate / f"{platform}-payload.sha512").read_bytes().replace(b"\r\n", b"\n")
    if not local.strip() or local != reference:
        raise ValueError("Local and CI payload receipts differ; do not attest")
    file_hash = re.compile(rb"(?:[0-7]{3,4} )?[0-9a-f]{128} [ *][^\r\n]+")
    directory = re.compile(rb"[0-7]{3,4} Gossip\.app(?:/[^\r\n]+)?/")
    lines = local.splitlines()
    if not any(file_hash.fullmatch(line) for line in lines) or any(
        not file_hash.fullmatch(line)
        and not (platform.startswith("macos") and directory.fullmatch(line))
        for line in lines
    ):
        raise ValueError("Expected a SHA-512 payload receipt; do not attest")
    digest = hashlib.sha512(local).hexdigest()
    return (
        "Gossip build attestation v2\n"
        f"Source: {commit}\n"
        f"Platform: {platform}\n"
        f"Scope: {SCOPES[platform]}\n"
        f"Receipt SHA-512 (LF): {digest}\n"
        "I independently rebuilt this source and obtained the matching payload receipt below.\n\n"
    ).encode("utf-8") + local


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("commit")
    parser.add_argument("platform", choices=SCOPES)
    parser.add_argument("local_receipt", type=Path)
    parser.add_argument("ci_candidate", type=Path, help="extracted verified-release artifact")
    parser.add_argument("output", type=Path, help="new attestation file (not signed)")
    args = parser.parse_args()
    try:
        data = statement(args.commit, args.platform, args.local_receipt, args.ci_candidate)
        with args.output.open("xb") as output:
            output.write(data)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
