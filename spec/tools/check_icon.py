#!/usr/bin/env python3
"""Does the Windows executable actually carry the icon?

`build.rs` asks the resource compiler for an icon, and a build script that "worked" is not the same thing as a binary
with an icon group in its resource section: the resource compiler can be absent, the `.ico` can be unreadable, and the
build can still succeed with nothing attached. This reads the PE file and says what is in it.

    python3 spec/tools/check_icon.py proxtrace.exe

Exits 0 if there is an icon group with at least four sizes, 1 otherwise. Run on the release job, because it is the only
place a Windows binary exists.
"""

import struct
import sys


def u16(data, at):
    return struct.unpack_from("<H", data, at)[0]


def u32(data, at):
    return struct.unpack_from("<I", data, at)[0]


def sections(data):
    """(virtual address, virtual size, raw pointer, raw size) per section, which is all an RVA needs."""
    pe = u32(data, 0x3C)
    count = u16(data, pe + 6)
    optional_size = u16(data, pe + 20)
    table = pe + 24 + optional_size
    out = []
    for index in range(count):
        at = table + index * 40
        name = data[at:at + 8].rstrip(b"\0").decode("ascii", "replace")
        virtual_size, virtual_address, raw_size, raw_pointer = struct.unpack_from("<IIII", data, at + 8)
        out.append((name, virtual_address, virtual_size, raw_pointer, raw_size))
    return out


def to_offset(rva, table):
    for _, virtual_address, virtual_size, raw_pointer, raw_size in table:
        span = max(virtual_size, raw_size)
        if virtual_address <= rva < virtual_address + span:
            return raw_pointer + (rva - virtual_address)
    raise ValueError(f"rva 0x{rva:x} is in no section")


def resource_root(data, table):
    pe = u32(data, 0x3C)
    optional = pe + 24
    magic = u16(data, optional)
    directory = optional + (112 if magic == 0x20B else 96)
    rva = u32(data, directory + 2 * 8)
    if rva == 0:
        return None
    return to_offset(rva, table)


def entries(data, base):
    """One level of the resource tree: [(id, is_directory, offset)]."""
    named = u16(data, base + 12)
    ids = u16(data, base + 14)
    out = []
    for index in range(named + ids):
        at = base + 16 + index * 8
        name = u32(data, at)
        offset = u32(data, at + 4)
        out.append((name & 0x7FFFFFFF, bool(offset & 0x80000000), offset & 0x7FFFFFFF))
    return out


def icon_group(data, base, at):
    """The sizes the group icon names, read out of the GRPICONDIR."""
    header = base + at
    count = u16(data, header + 4)
    sizes = []
    for index in range(count):
        entry = header + 6 + index * 14
        width = data[entry] or 256
        height = data[entry + 1] or 256
        sizes.append((width, height))
    return sizes


def main():
    if len(sys.argv) != 2:
        print("usage: check_icon.py <proxtrace.exe>")
        return 2
    path = sys.argv[1]
    try:
        data = open(path, "rb").read()
    except OSError as error:
        print(f"cannot read {path}: {error}")
        return 1
    if data[:2] != b"MZ":
        print(f"{path} is not a Windows executable")
        return 1

    table = sections(data)
    names = ", ".join(section[0] for section in table)
    root = resource_root(data, table)
    if root is None:
        print(f"no icon in {path}: the executable has no resource directory at all")
        print(f"sections: {names}")
        return 1

    icons = []
    groups = []
    for name, is_directory, offset in entries(data, root):
        if not is_directory:
            continue
        if name == 3:      # RT_ICON
            icons.append(offset)
        elif name == 14:   # RT_GROUP_ICON
            for _, group_is_directory, group_offset in entries(data, root + offset):
                if group_is_directory:
                    continue
                for _, language_is_directory, language_offset in entries(data, root + group_offset):
                    if language_is_directory:
                        continue
                    groups.append(icon_group(data, root, language_offset))

    if not icons or not groups:
        print(f"no icon in {path}: RT_ICON entries {len(icons)}, RT_GROUP_ICON groups {len(groups)}")
        print(f"sections: {names}")
        return 1

    for sizes in groups:
        listed = ", ".join(f"{width}x{height}" for width, height in sorted(sizes))
        print(f"icon group: {len(sizes)} frames ({listed})")
        print(f"RT_ICON entries: {len(icons)}")
    if not any(len(sizes) >= 4 for sizes in groups):
        print("the icon group has fewer than four frames, which means Windows will be scaling one bitmap")
        return 1
    print(f"ok: {path} carries the icon")
    return 0


if __name__ == "__main__":
    sys.exit(main())
