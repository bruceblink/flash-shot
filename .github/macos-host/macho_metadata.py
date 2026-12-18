"""Inspect the linked ARM64 Mach-O deployment metadata without launching it."""

import struct

MAGIC_64 = 0xFEEDFACF
CPU_ARM64 = 0x0100000C
MH_EXECUTE = 2
LC_BUILD_VERSION = 0x32
LC_VERSION_MIN_MACOSX = 0x24
DEPLOYMENT_COMMANDS = {LC_BUILD_VERSION, LC_VERSION_MIN_MACOSX, 0x25, 0x2F, 0x30}
DYLIB_COMMANDS = {
    0xC: "required",
    0x80000018: "weak",
    0x8000001F: "reexport",
    0x80000023: "upward",
    0x20: "lazy",
}
LC_RPATH = 0x8000001C
MAX_LOAD_COMMAND_BYTES = 16 * 1024 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def version(value):
    require(value >> 16 > 0, "missing deployment or SDK version")
    return f"{value >> 16}.{(value >> 8) & 255}.{value & 255}"


def command_string(command, minimum_offset):
    require(len(command) >= minimum_offset, "truncated string load command")
    offset, = struct.unpack_from("<I", command, 8)
    require(minimum_offset <= offset < len(command), "invalid load command string offset")
    tail = command[offset:]
    end = tail.find(b"\0")
    require(end > 0, "missing or empty load command string")
    return tail[:end].decode("utf-8")


def deployment(command_id, command):
    if command_id == LC_BUILD_VERSION:
        require(len(command) >= 24, "truncated LC_BUILD_VERSION")
        platform, minimum, sdk, tools = struct.unpack_from("<IIII", command, 8)
        require(platform == 1, "Mach-O build platform is not macOS")
        require(len(command) == 24 + tools * 8, "invalid LC_BUILD_VERSION tool count")
        source = "LC_BUILD_VERSION"
    else:
        require(command_id == LC_VERSION_MIN_MACOSX, "non-macOS deployment command")
        require(len(command) == 16, "invalid LC_VERSION_MIN_MACOSX size")
        minimum, sdk = struct.unpack_from("<II", command, 8)
        source = "LC_VERSION_MIN_MACOSX"
    require(minimum <= sdk, "deployment target exceeds linked SDK")
    return {"command": source, "platform": "macOS", "minimum_os": version(minimum),
            "sdk": version(sdk)}


def inspect_macho(binary):
    with binary.open("rb") as stream:
        header = stream.read(32)
        require(len(header) == 32, "truncated Mach-O header")
        magic, cpu, subtype, filetype, ncmds, sizeofcmds, _, _ = struct.unpack("<8I", header)
        require(magic == MAGIC_64 and cpu == CPU_ARM64 and filetype == MH_EXECUTE,
                "expected thin little-endian ARM64 Mach-O executable")
        require(0 < ncmds <= sizeofcmds // 8 and sizeofcmds <= MAX_LOAD_COMMAND_BYTES,
                "invalid load command count or byte size")
        commands = stream.read(sizeofcmds)
        require(len(commands) == sizeofcmds, "truncated Mach-O load commands")
    cursor = 0
    targets, dependencies, rpaths = [], [], []
    for _ in range(ncmds):
        require(cursor + 8 <= len(commands), "truncated load command header")
        command_id, command_size = struct.unpack_from("<II", commands, cursor)
        require(command_size >= 8 and command_size % 8 == 0
                and cursor + command_size <= len(commands), "invalid load command size")
        command = commands[cursor:cursor + command_size]
        if command_id in DEPLOYMENT_COMMANDS:
            targets.append(deployment(command_id, command))
        elif command_id in DYLIB_COMMANDS:
            dependencies.append({"kind": DYLIB_COMMANDS[command_id],
                                 "install_name": command_string(command, 24)})
        elif command_id == LC_RPATH:
            rpaths.append(command_string(command, 12))
        cursor += command_size
    require(cursor == sizeofcmds, "load command size mismatch")
    require(len(targets) == 1, "expected exactly one macOS deployment declaration")
    return {"cpu_subtype": subtype, "deployment": targets[0],
            "dynamic_dependencies": dependencies, "rpaths": rpaths}
