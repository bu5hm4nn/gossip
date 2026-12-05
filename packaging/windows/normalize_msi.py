#!/usr/bin/env python3
"""Normalize an unsigned WiX MSI before platform signing (Windows only)."""
import argparse
import ctypes
from ctypes import wintypes as win
import hashlib
from pathlib import Path
import struct
import uuid


COMPOUND_FILE_MAGIC = bytes.fromhex("d0cf11e0a1b11ae1")
PLACEHOLDER = "{00000000-0000-0000-0000-000000000000}"


def normalize_storage_time(path):
    # The MSI API updates the root directory entry's OLE modification time
    # even when assigning fixed SummaryInformation timestamps. Locate the
    # root via the compound-file header and validate it before changing it.
    with path.open("r+b") as image:
        header = image.read(512)
        if len(header) != 512 or header[:8] != COMPOUND_FILE_MAGIC:
            raise ValueError("Expected an MSI compound file")
        major, byte_order, shift = struct.unpack_from("<HHH", header, 26)
        if byte_order != 0xFFFE or (major, shift) not in ((3, 9), (4, 12)):
            raise ValueError("Unexpected compound file header")
        sector = struct.unpack_from("<I", header, 48)[0]
        offset = (sector + 1) << shift
        image.seek(0, 2)
        if offset + 128 > image.tell():
            raise ValueError("Invalid root directory offset")
        image.seek(offset)
        root = image.read(128)
        if root[:22] != "Root Entry\0".encode("utf-16-le") or root[66] != 5:
            raise ValueError("Unexpected root directory entry")
        image.seek(offset + 100)
        image.write(bytes(16))  # Root creation and modification FILETIMEs.


def check(result, operation):
    if result:
        raise OSError(f"{operation} failed with Windows Installer error {result}")


def normalize_summary(api, path, package_code, timestamp):
    handle = win.UINT()
    check(api.MsiGetSummaryInformationW(0, str(path), 3, ctypes.byref(handle)), "Open summary")
    try:
        setter = api.MsiSummaryInfoSetPropertyW
        check(setter(handle.value, 9, 30, 0, None, package_code), "Set package code")
        for prop in (12, 13):
            check(setter(handle.value, prop, 64, 0, ctypes.byref(timestamp), None), "Set timestamp")
        check(api.MsiSummaryInfoPersist(handle.value), "Persist summary")
    finally:
        api.MsiCloseHandle(handle.value)
    normalize_storage_time(path)


def normalize(path, epoch):
    api = getattr(ctypes, "WinDLL")("msi")
    api.MsiGetSummaryInformationW.argtypes = (win.UINT, win.LPCWSTR, win.UINT, win.LPUINT)
    api.MsiSummaryInfoSetPropertyW.argtypes = (
        win.UINT, win.UINT, win.UINT, win.INT, win.LPFILETIME, win.LPCWSTR
    )
    ticks = (epoch + 11644473600) * 10000000
    if not 0 <= ticks < 2**63:
        raise ValueError("Invalid source timestamp")
    timestamp = win.FILETIME(ticks & 0xFFFFFFFF, ticks >> 32)

    # Different package contents must not share a PackageCode. Hash the whole
    # normalized MSI with a placeholder before assigning a content-based GUID.
    normalize_summary(api, path, PLACEHOLDER, timestamp)
    with path.open("rb") as image:
        digest = bytearray(hashlib.file_digest(image, "sha512").digest()[:16])
    # RFC 9562 custom UUID. Set the version and variant bits explicitly so
    # this also works with Python 3.11.
    digest[6] = (digest[6] & 0x0F) | 0x80
    digest[8] = (digest[8] & 0x3F) | 0x80
    package = uuid.UUID(bytes=bytes(digest))
    normalize_summary(api, path, "{" + str(package).upper() + "}", timestamp)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("epoch", type=int)
    args = parser.parse_args()
    normalize(args.image.resolve(), args.epoch)
