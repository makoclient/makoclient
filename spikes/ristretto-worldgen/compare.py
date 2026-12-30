import gzip
import json
import pathlib
import struct
import sys
import zlib

import numpy as np

SCALAR = {1: ">b", 2: ">h", 3: ">i", 4: ">q", 5: ">f", 6: ">d"}
ARRAY = {7: ">i1", 11: ">i4", 12: ">i8"}


def nbt(data):
    pos = 3 + struct.unpack_from(">H", data, 1)[0]

    def text():
        nonlocal pos
        size = struct.unpack_from(">H", data, pos)[0]
        pos += 2 + size
        return data[pos - size:pos].decode("utf-8", "replace")

    def value(tag):
        nonlocal pos
        if tag in SCALAR:
            out = struct.unpack_from(SCALAR[tag], data, pos)[0]
            pos += struct.calcsize(SCALAR[tag])
            return out
        if tag in ARRAY:
            count = struct.unpack_from(">i", data, pos)[0]
            out = np.frombuffer(data, ARRAY[tag], count, pos + 4)
            pos += 4 + out.nbytes
            return out
        if tag == 8:
            return text()
        if tag == 9:
            inner, count = struct.unpack_from(">bi", data, pos)
            pos += 5
            return [value(inner) for _ in range(count)]
        out = {}
        while True:
            inner = data[pos]
            pos += 1
            if inner == 0:
                return out
            key = text()
            out[key] = value(inner)

    return value(10)


def chunks(world):
    found = {}
    for path in pathlib.Path(world, "region").glob("*.mca"):
        raw = path.read_bytes()
        for slot in range(1024 if len(raw) >= 8192 else 0):
            offset = int.from_bytes(raw[slot * 4:slot * 4 + 3], "big") * 4096
            if not offset:
                continue
            size, kind = struct.unpack_from(">IB", raw, offset)
            body = raw[offset + 5:offset + 4 + size]
            tag = nbt(gzip.decompress(body) if kind == 1 else zlib.decompress(body) if kind == 2 else body)
            if tag["Status"] == "minecraft:full":
                found[tag["xPos"], tag["zPos"]] = tag
    return found


def unpack(box, count, least):
    names = [json.dumps(p, sort_keys=True) for p in box["palette"]]
    if len(names) == 1 or "data" not in box:
        return np.full(count, names[0], object)
    bits = max(least, (len(names) - 1).bit_length())
    per = 64 // bits
    longs = box["data"].astype(np.uint64)
    shifts = (np.arange(per) * bits).astype(np.uint64)
    index = ((longs[:, None] >> shifts) & np.uint64((1 << bits) - 1)).reshape(-1)[:count]
    return np.array(names, object)[index.astype(int)]


def compare(first, second):
    shared = first.keys() & second.keys()
    out = {"full_chunks": [len(first), len(second)], "compared": len(shared), "chunks_with_other_blocks": 0,
           "other_blocks": 0, "chunks_with_other_biomes": 0}
    for key in shared:
        a = {s["Y"]: s for s in first[key]["sections"] if "block_states" in s}
        b = {s["Y"]: s for s in second[key]["sections"] if "block_states" in s}
        blocks = 0 if a.keys() == b.keys() else 4096 * len(a.keys() ^ b.keys())
        biomes = False
        for y in a.keys() & b.keys():
            blocks += int(np.count_nonzero(unpack(a[y]["block_states"], 4096, 4) != unpack(b[y]["block_states"], 4096, 4)))
            biomes |= bool(np.any(unpack(a[y]["biomes"], 64, 1) != unpack(b[y]["biomes"], 64, 1)))
        out["chunks_with_other_blocks"] += blocks > 0
        out["other_blocks"] += blocks
        out["chunks_with_other_biomes"] += biomes
    return out


worlds = [chunks(path) for path in sys.argv[1:]]
for path, world in zip(sys.argv[2:], worlds[1:]):
    print(sys.argv[1], "against", path, json.dumps(compare(worlds[0], world)))
