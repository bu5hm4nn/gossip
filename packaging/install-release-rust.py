#!/usr/bin/env python3
"""Install the release compiler into a fresh, explicitly selected RUSTUP_HOME."""

import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib
from urllib.parse import urlsplit
from urllib.request import urlopen

VERSION = "1.100.1"
DIST = "https://static.rust-lang.org"
MANIFEST_SHA256 = "5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273"
TARGETS = (
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
)
COMPONENTS = ("cargo", "rustc", "rust-std")


def fetch(url, destination, expected):
    address = urlsplit(url)
    if address.scheme != "https" or address.netloc != "static.rust-lang.org":
        raise ValueError(f"Unexpected Rust distribution URL: {url}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with urlopen(url, timeout=60) as response, destination.open("wb") as output:
        digest = hashlib.sha256()
        while data := response.read(1024 * 1024):
            digest.update(data)
            output.write(data)
    if digest.hexdigest() != expected:
        raise ValueError(f"SHA-256 mismatch for {url}")


def install(target, home, extra_std=None):
    home = home.resolve()
    if home.exists():
        raise ValueError(f"Release toolchain requires a fresh directory: {home}")
    with tempfile.TemporaryDirectory(prefix="gossip-rust-dist-") as mirror:
        mirror = Path(mirror).resolve()
        manifest_name = f"channel-rust-{VERSION}.toml"
        manifest = mirror / "dist" / manifest_name
        fetch(f"{DIST}/dist/{manifest_name}", manifest, MANIFEST_SHA256)
        (manifest.parent / (manifest_name + ".sha256")).write_text(
            f"{MANIFEST_SHA256}  {manifest_name}\n", encoding="ascii"
        )
        packages = tomllib.loads(manifest.read_text(encoding="utf-8"))["pkg"]
        components = [(name, target) for name in COMPONENTS]
        if extra_std and extra_std != target:
            components.append(("rust-std", extra_std))
        for name, triple in components:
            archive = packages[name]["target"][triple]
            url = archive["xz_url"]
            path = urlsplit(url).path
            if not path.startswith("/dist/") or ".." in Path(path).parts:
                raise ValueError(f"Unexpected Rust archive path: {path}")
            fetch(url, mirror / path.lstrip("/"), archive["xz_hash"])
        # rustup reads only the local mirror whose manifest and components we checked.
        home.mkdir(parents=True)
        env = os.environ.copy()
        env.pop("RUSTUP_TOOLCHAIN", None)
        env.update(RUSTUP_HOME=str(home), RUSTUP_DIST_SERVER=mirror.as_uri())
        command = ["rustup", "toolchain", "install", f"{VERSION}-{target}", "--profile", "minimal", "--no-self-update"]
        if target == "x86_64-pc-windows-msvc":
            command.append("--force-non-host")
        if extra_std and extra_std != target:
            command.extend(["--target", extra_std])
        # Callers use stdout as the verified toolchain path; rustup also writes
        # its installation summary to stdout.
        subprocess.run(command, env=env, check=True, stdout=2)
    print(home / "toolchains" / f"{VERSION}-{target}" / "bin")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=TARGETS)
    parser.add_argument("rustup_home", type=Path, help="new directory for the verified toolchain")
    parser.add_argument("--extra-std", choices=TARGETS, help="verify and install an additional target standard library")
    arguments = parser.parse_args()
    install(arguments.target, arguments.rustup_home, arguments.extra_std)
