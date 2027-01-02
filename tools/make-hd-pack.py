#!/usr/bin/env python3
"""Writes the resource pack of the HD held item scenarios: pictures drawn here, none of the game's."""

import pathlib
import struct
import sys
import zipfile
import zlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/mako-difftest/fixtures/mako-hd-pack.zip"


def png(side, pixel):
    rows = b"".join(
        b"\0" + b"".join(bytes(pixel(x, y)) for x in range(side)) for y in range(side)
    )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", side, side, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


def blade(side, colour):
    """A diagonal blade with an outline one texel wide and stripes two texels wide."""

    def pixel(x, y):
        across = abs(x + y - (side - 1))
        half = max(side // 8, 2)
        if across > half:
            return (0, 0, 0, 0)
        if across >= half - 1:
            return (20, 20, 20, 255)
        if across == 0:
            return (255, 255, 255, 255)
        shade = 255 if (x - y) // 2 % 2 == 0 else 150
        return (*(c * shade // 255 for c in colour), 255)

    return png(side, pixel)


def ball(side, colour):
    """A disc with a checker of single texels."""

    def pixel(x, y):
        dx, dy = 2 * x + 1 - side, 2 * y + 1 - side
        if dx * dx + dy * dy > (side * 3 // 4) ** 2:
            return (0, 0, 0, 0)
        shade = 255 if (x + y) % 2 == 0 else 160
        return (*(c * shade // 255 for c in colour), 255)

    return png(side, pixel)


FILES = {
    "pack.mcmeta": b'{"pack":{"min_format":75,"max_format":75,"description":"Mako HD test pack"}}',
    "assets/minecraft/textures/item/diamond_sword.png": blade(32, (60, 220, 210)),
    "assets/minecraft/textures/item/netherite_sword.png": blade(64, (150, 90, 160)),
    "assets/minecraft/textures/item/golden_apple.png": ball(32, (250, 200, 40)),
}



def sheet(side, colour, frames):
    """Cells with a one-texel edge and one-texel stripes in a corner, fast to draw at any size."""
    cell = max(side // 4, 2)

    def row(kind):
        out = bytearray()
        for x in range(side):
            edge = x % cell == 0 or kind == "edge"
            stripe = kind == "stripes" and x < side // 2 and x % 2 == 0
            shade = 60 if edge else 255 if stripe else 190 if (x // cell) % 2 == 0 else 150
            out += bytes((*(c * shade // 255 for c in colour), 255))
        return b"\0" + bytes(out)

    rows = {kind: row(kind) for kind in ("edge", "stripes", "plain")}

    def kind(y):
        return "edge" if y % cell == 0 else "stripes" if y < side // 2 else "plain"

    packer = zlib.compressobj(1)
    data = bytearray()
    for frame in range(frames):
        for y in range(side):
            data += packer.compress(rows[kind((y + frame * cell) % side)])
    data += packer.flush()

    def chunk(name, body):
        return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))

    header = struct.pack(">IIBBBBB", side, side * frames, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", bytes(data)) + chunk(b"IEND", b"")


def block_files(side, jar):
    """A texture of `side` for every block texture the jar names."""
    with zipfile.ZipFile(jar) as game:
        names = set(game.namelist())
        old = any(name.startswith("assets/minecraft/textures/blocks/") for name in names)
        yield "pack.mcmeta", b'{"pack":{"pack_format":1,"description":"Mako HD test pack"}}' if old else FILES["pack.mcmeta"]
        folder = "assets/minecraft/textures/blocks/" if old else "assets/minecraft/textures/block/"
        for name in sorted(names):
            if not name.startswith(folder) or not name.endswith(".png"):
                continue
            width, height = struct.unpack(">II", game.read(name)[16:24])
            frames = height // width if name + ".mcmeta" in names else 1
            seed = zlib.crc32(name.encode())
            colour = [96 + (seed >> shift) % 160 for shift in (0, 8, 16)]
            yield name, sheet(side, colour, frames)


def write(out, files):
    with zipfile.ZipFile(out, "w") as pack:
        for name, data in files:
            info = zipfile.ZipInfo(name, (2027, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            pack.writestr(info, data)


# Without arguments: the held item pack. With SIZE JAR OUT: a block pack of that size, never committed.
if len(sys.argv) == 4:
    write(sys.argv[3], block_files(int(sys.argv[1]), sys.argv[2]))
else:
    write(OUT, FILES.items())
