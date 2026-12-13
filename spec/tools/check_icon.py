#!/usr/bin/env python3
"""Does the Windows executable actually carry the icon?

`build.rs` asks the resource compiler for an icon, and a build script that "worked" is not the same thing as a binary
with an icon group in its resource section: the resource compiler can be absent, the `.ico` can be unreadable, and the
build can still succeed with nothing attached. This reads the PE file and says what is in it.

    python3 spec/tools/check_icon.py proxtrace.exe

It prints the whole resource tree, every type by id and size, because the interesting failure is not "no icon" but
"an icon with the wrong shape": one bitmap instead of a group, a group whose frames are all 256, a group under a name
instead of an id. The exit code still says yes or no, but the log says why.

Exits 0 if there is an icon group with at least four frames, 1 otherwise. Run on the release job, because it is the
only place a Windows binary exists.
"""

import struct
import sys

# The names matter for reading a log, not for the check. Anything not listed is printed as a bare id.
RESOURCE_TYPES = {
    1: "RT_CURSOR",
    2: "RT_BITMAP",
    3: "RT_ICON",
    4: "RT_MENU",
    5: "RT_DIALOG",
    6: "RT_STRING",
    9: "RT_ACCELERATOR",
    10: "RT_RCDATA",
    12: "RT_GROUP_CURSOR",
    14: "RT_GROUP_ICON",
    16: "RT_VERSION",
    24: "RT_MANIFEST",
}


def u16(data, at):
    return struct.unpack_from("<H", data, at)[0]


def u32(data, at):
    return struct.unpack_from("<I", data, at)[0]


def sections(data):
    """(name, virtual address, virtual size, raw pointer, raw size) per section, which is all an RVA needs."""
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
    """The offset of the root of the resource tree, or None if the optional header has no resource directory."""
    pe = u32(data, 0x3C)
    optional = pe + 24
    magic = u16(data, optional)
    # The data directories start after the fixed part of the optional header, which is 112 bytes for PE32+ and 96
    # for PE32. Resources are directory entry 2.
    directory = optional + (112 if magic == 0x20B else 96)
    rva = u32(data, directory + 2 * 8)
    if rva == 0:
        return None
    return to_offset(rva, table)


def directory(data, base, offset):
    """One level of the resource tree: [(name, is_directory, child offset)] where child offsets are root-relative."""
    at = base + offset
    named = u16(data, at + 12)
    ids = u16(data, at + 14)
    out = []
    for index in range(named + ids):
        entry = at + 16 + index * 8
        name = u32(data, entry)
        child = u32(data, entry + 4)
        # A name field with the top bit set is an offset into the string table, not an id. The id is only meaningful
        # for the type and name levels; at the language level it is a language id.
        out.append((name & 0x7FFFFFFF, bool(child & 0x80000000), child & 0x7FFFFFFF))
    return out


def payload(data, base, offset, table):
    """(offset in the file, size) for a leaf of the tree: the language level points at an image resource data entry."""
    at = base + offset
    rva = u32(data, at)
    size = u32(data, at + 4)
    return to_offset(rva, table), size


def group_frames(data, at, size):
    """The frames a GRPICONDIR names: width, height, and the RT_ICON id each one stands for."""
    count = u16(data, at + 4)
    frames = []
    for index in range(count):
        entry = at + 6 + index * 14
        width = data[entry] or 256
        height = data[entry + 1] or 256
        icon_id = u16(data, entry + 12)
        frames.append((width, height, icon_id))
    return frames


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

    types = [entry for entry in directory(data, root, 0) if entry[1]]
    if not types:
        print(f"no icon in {path}: the resource directory is empty")
        print(f"sections: {names}")
        return 1

    icon_ids = []
    groups = []
    print(f"resource types in {path}:")
    for type_id, _, offset in sorted(types):
        label = RESOURCE_TYPES.get(type_id, "unnamed")
        names_at_type = [entry for entry in directory(data, root, offset) if entry[1]]
        sizes = []
        for name_id, _, name_offset in names_at_type:
            for language_id, is_directory, language_offset in directory(data, root, name_offset):
                if is_directory:
                    continue
                _, size = payload(data, root, language_offset, table)
                sizes.append(size)
                if type_id == 3:
                    icon_ids.append(name_id)
                elif type_id == 14:
                    at, _ = payload(data, root, language_offset, table)
                    groups.append(group_frames(data, at, size))
        print(f"  {type_id:>3} {label:<15} {len(names_at_type)} entr"
              f"{'y' if len(names_at_type) == 1 else 'ies'}, {sum(sizes)} bytes")
    print(f"sections: {names}")

    if not icon_ids or not groups:
        print(f"no icon group in {path}: RT_ICON entries {len(icon_ids)}, RT_GROUP_ICON groups {len(groups)}")
        print("an exe with RT_ICON and no RT_GROUP_ICON shows the default icon: the group is what names the frames")
        return 1

    for frames in groups:
        listed = ", ".join(f"{width}x{height} (icon {icon_id})" for width, height, icon_id in sorted(frames))
        print(f"icon group: {len(frames)} frames: {listed}")
        missing = [icon_id for _, _, icon_id in frames if icon_id not in icon_ids]
        if missing:
            print(f"the group names icon ids that are not in RT_ICON: {missing}")
            return 1
        if len(frames) < 4:
            print("the group has fewer than four frames, which means Windows will be scaling one bitmap")
            return 1
    print(f"ok: {path} carries the icon")
    return 0


if __name__ == "__main__":
    sys.exit(main())
