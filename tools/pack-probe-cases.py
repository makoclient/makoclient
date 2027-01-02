#!/usr/bin/env python3
"""Made-up resource packs and JSON files with the mistakes that people's packs hold.

    python3 -I tools/pack-probe-cases.py <resource pack folder> <folder for the texts>

PackProbe.java of both recorders has the real client read them and writes down what it makes of each. Nothing here is
taken from a real pack.
"""

import io
import pathlib
import sys
import zipfile

# One document for each kind of file. All hold the string "hello there", which the changes below aim at.
BASE = {
    "pack": '{"pack": {"pack_format": 1, "description": "hello there"}}',
    "animation": '{"animation": {"frametime": 3, "note": "hello there"}}',
    "model": '{"ambientocclusion": false, "note": "hello there", "textures": {"all": "block/stone"}, "parent": "block/cube_all"}',
    "lang": '{"first": "hello there", "second": "x"}',
    "blockstate": '{"variants": {"normal": {"model": "stone"}, "other": {"model": "hello there"}}}',
}


def swap(old, new):
    def change(text):
        assert old in text, (old, text)
        return text.replace(old, new, 1)

    return change


def string(raw):
    return swap('"hello there"', '"' + raw + '"')


def last(old, new):
    return lambda text: new.join(text.rsplit(old, 1))


# What is wrong in the file, for every kind of file.
SYNTAX = {
    "plain": lambda t: t,
    "raw_lf": string("hello\nthere"),
    "raw_crlf": string("hello\r\nthere"),
    "raw_crlf_at_the_end": string("hello there\r\n"),
    "raw_tab": string("hello\tthere"),
    "raw_control": string("hello\x01there"),
    "raw_nul": string("hello\x00there"),
    "raw_line_separator": string("hello\u2028there"),
    "trailing_comma": last("}", ",}"),
    "two_trailing_commas": last("}", ",,}"),
    "leading_comma": swap("{", "{,"),
    "double_comma": lambda t: t.replace(", ", ",, ", 1),
    "missing_comma": lambda t: t.replace(", ", " ", 1),
    "semicolon": lambda t: t.replace(", ", "; ", 1),
    "equals": lambda t: t.replace('": ', '" = '),
    "arrow": lambda t: t.replace('": ', '" => '),
    "missing_colon": lambda t: t.replace('": ', '" ', 1),
    "line_comment": swap("{", "{ // a note\n"),
    "block_comment": swap("{", "{ /* a note */"),
    "open_block_comment": lambda t: t + " /* a note",
    "hash_comment": swap("{", "{ # a note\n"),
    "comment_first": lambda t: "// a note\n" + t,
    "comment_last": lambda t: t + "\n// a note",
    "byte_order_mark": lambda t: "\ufeff" + t,
    "single_quotes": lambda t: t.replace('"', "'"),
    "bare_names": lambda t: bare_names(t),
    "bare_string": swap('"hello there"', "hello"),
    "bare_string_two_words": swap('"hello there"', "hello there"),
    "open_string": swap('"hello there"', '"hello there'),
    "text_after": lambda t: t + " more",
    "brace_after": lambda t: t + "}",
    "document_after": lambda t: t + "\n" + t,
    "blanks_after": lambda t: t + "\r\n\t \n",
    "nul_after": lambda t: t + "\x00",
    "missing_last_brace": lambda t: t[:-1],
    "missing_two_braces": lambda t: t[:-2],
    "text_before": lambda t: "x" + t,
    "guard_before": lambda t: ")]}'\n" + t,
    "unknown_escape": string("hello\\qthere"),
    "escaped_line_end": string("hello\\\nthere"),
    "escaped_single_quote": string("hello\\'there"),
    "short_unicode_escape": string("hello\\u12there"),
    "lone_surrogate": string("hello\\ud83dthere"),
    "surrogate_pair": string("hello\\ud83d\\ude00there"),
    "section_escape": string("\\u00a7ahello there"),
    "form_feed_between": swap("{", "{\x0c"),
    "hard_blank_between": swap("{", "{\u00a0"),
    "twice": swap('"hello there"', '"hello there", "first": "again", "first": "last"'),
    "section": string("\u00a7ahello there"),
    "emoji": string("hello \U0001f600 there"),
    "empty": lambda t: "",
    "blank": lambda t: " \n ",
    "null": lambda t: "null",
    "array": lambda t: "[]",
    "array_around": lambda t: "[" + t + "]",
    "no_fields": lambda t: "{}",
}


def bare_names(text):
    """Every name without its quotes."""
    out, rest = "", text
    while '"' in rest:
        before, name, after = rest.split('"', 2)
        out += before + (name if after.startswith(":") else '"' + name + '"')
        rest = after
    return out + rest


# The bytes, where UTF-8 is not it.
BYTES = {
    "section_latin1": lambda t: string("\u00a7ahello there")(t).encode("latin-1"),
    "cut_utf8": lambda t: string("hello\u00e9there")(t).encode().replace(b"\xa9", b""),
    "utf16_le": lambda t: b"\xff\xfe" + t.encode("utf-16-le"),
    "utf16_be": lambda t: b"\xfe\xff" + t.encode("utf-16-be"),
}


def pack(fields):
    return '{"pack": {' + fields + "}}"


def pack_format(value):
    return pack('"pack_format": ' + value + ', "description": "hello there"')


def description(value):
    return pack('"pack_format": 1, "description": ' + value)


# What a pack.mcmeta holds.
PACK = {
    "format_missing": pack('"description": "hello there"'),
    "format_string": pack_format('"1"'),
    "format_string_word": pack_format('"one"'),
    "format_string_blank": pack_format('" 1"'),
    "format_bare_word": pack_format("one"),
    "format_one_point_zero": pack_format("1.0"),
    "format_one_and_a_half": pack_format("1.5"),
    "format_exponent": pack_format("1e0"),
    "format_leading_zero": pack_format("01"),
    "format_plus": pack_format("+1"),
    "format_hex": pack_format("0x1"),
    "format_zero": pack_format("0"),
    "format_negative": pack_format("-1"),
    "format_two": pack_format("2"),
    "format_current": pack_format("75"),
    "format_huge": pack_format("99999999999"),
    "format_nan": pack_format("NaN"),
    "format_true": pack_format("true"),
    "format_null": pack_format("null"),
    "format_array": pack_format("[1]"),
    "format_object": pack_format("{}"),
    "description_missing": pack('"pack_format": 1'),
    "description_empty": description('""'),
    "description_number": description("5"),
    "description_decimal": description("5.50"),
    "description_true": description("true"),
    "description_null": description("null"),
    "description_text": description('{"text": "hello there", "color": "red"}'),
    "description_extra": description('{"text": "hello ", "extra": ["there"]}'),
    "description_translate": description('{"translate": "gui.done"}'),
    "description_translate_unknown": description('{"translate": "no.such.key"}'),
    "description_object_unknown": description('{"words": "hello there"}'),
    "description_object_empty": description("{}"),
    "description_list": description('["hello ", "there"]'),
    "description_list_empty": description("[]"),
    "description_list_nested": description('[["hello "], {"text": "there"}]'),
    "section_missing": "{}",
    "section_null": '{"pack": null}',
    "section_list": '{"pack": []}',
    "section_string": '{"pack": "hello there"}',
    "section_upper_case": '{"Pack": {"pack_format": 1, "description": "hello there"}}',
    "section_last": '{"author": {"name": "x"}, "pack": {"pack_format": 1, "description": "hello there"}}',
    "fields_at_the_top": '{"pack_format": 1, "description": "hello there"}',
    "language_broken": '{"language": 5, "pack": {"pack_format": 1, "description": "hello there"}}',
    "overlays_broken": '{"overlays": 5, "pack": {"pack_format": 1, "description": "hello there"}}',
    "filter_broken": '{"filter": 5, "pack": {"pack_format": 1, "description": "hello there"}}',
    "supported_formats": pack('"pack_format": 1, "supported_formats": [1, 99], "description": "hello there"'),
    "supported_formats_broken": pack('"pack_format": 1, "supported_formats": "x", "description": "hello there"'),
}



def animation(fields):
    return '{"animation": {' + fields + "}}"


# What a texture's .mcmeta holds. The answer is how long each frame stays.
ANIMATION = {
    "time_missing": animation(""),
    "time_string": animation('"frametime": "3"'),
    "time_string_word": animation('"frametime": "slow"'),
    "time_decimal": animation('"frametime": 3.7'),
    "time_zero": animation('"frametime": 0'),
    "time_negative": animation('"frametime": -3'),
    "time_null": animation('"frametime": null'),
    "time_true": animation('"frametime": true'),
    "interpolate_string": animation('"frametime": 3, "interpolate": "true"'),
    "interpolate_number": animation('"frametime": 3, "interpolate": 1'),
    "interpolate_upper_case": animation('"frametime": 3, "interpolate": TRUE'),
    "frames": animation('"frametime": 3, "frames": [0, 2, 1]'),
    "frames_empty": animation('"frametime": 3, "frames": []'),
    "frames_null": animation('"frametime": 3, "frames": null'),
    "frames_trailing_comma": animation('"frametime": 3, "frames": [0, 2, 1,]'),
    "frames_double_comma": animation('"frametime": 3, "frames": [0, 2,, 1]'),
    "frames_leading_comma": animation('"frametime": 3, "frames": [, 2, 1]'),
    "frames_semicolons": animation('"frametime": 3, "frames": [0; 2; 1]'),
    "frames_missing_comma": animation('"frametime": 3, "frames": [0, 2 1]'),
    "frames_open": animation('"frametime": 3, "frames": [0, 2, 1'),
    "frames_strings": animation('"frametime": 3, "frames": ["0", "2"]'),
    "frames_decimal": animation('"frametime": 3, "frames": [0, 2.7]'),
    "frames_negative": animation('"frametime": 3, "frames": [0, -1]'),
    "frames_number": animation('"frametime": 3, "frames": 2'),
    "frames_with_times": animation('"frametime": 3, "frames": [{"index": 1, "time": 5}, {"index": 2}, 0]'),
    "frames_with_bad_time": animation('"frametime": 3, "frames": [{"index": 1, "time": "5"}, 0]'),
    "frames_with_zero_time": animation('"frametime": 3, "frames": [{"index": 1, "time": 0}, 0]'),
    "frames_without_index": animation('"frametime": 3, "frames": [{"time": 5}, 0]'),
    "section_null": '{"animation": null}',
    "section_list": '{"animation": []}',
    "section_missing": '{"texture": {"blur": true}}',
    "texture_broken": '{"texture": 5, "animation": {"frametime": 3}}',
}

PLAIN = BASE["pack"].encode()

# A pack's assets/minecraft/lang/en_us.json, laid over the game's own.
WORDS = {
    "plain": '{"gui.done": "Ready", "probe.word": "hello"}',
    "trailing_comma": '{"gui.done": "Ready", "probe.word": "hello",}',
    "comment": '{"gui.done": "Ready", // a note\n"probe.word": "hello"}',
    "no_json": "gui.done=Ready",
    "empty": "",
    "number": '{"gui.done": "Ready", "probe.word": 5, "gui.cancel": "Stop"}',
    "true": '{"gui.done": "Ready", "probe.word": true, "gui.cancel": "Stop"}',
    "null": '{"gui.done": "Ready", "probe.word": null, "gui.cancel": "Stop"}',
    "object": '{"gui.done": "Ready", "probe.word": {"a": "b"}, "gui.cancel": "Stop"}',
    "list": '{"gui.done": "Ready", "probe.word": ["a"], "gui.cancel": "Stop"}',
}


def archive(files):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as pack_file:
        for name, data in files:
            # A fixed date, so that every run writes the same file. ZipInfo turns no "\\" into "/" on Linux.
            pack_file.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), data)
    return out.getvalue()


# How the files lie in the resource pack folder: a zip, or the files of a folder.
LAYOUT = {
    "layout_zip.zip": archive([("pack.mcmeta", PLAIN), ("assets/minecraft/lang/x.txt", b"x")]),
    "layout_no_assets.zip": archive([("pack.mcmeta", PLAIN)]),
    "layout_no_mcmeta.zip": archive([("assets/minecraft/lang/x.txt", b"x")]),
    "layout_in_a_folder.zip": archive([("inner/pack.mcmeta", PLAIN), ("inner/assets/minecraft/lang/x.txt", b"x")]),
    "layout_zip_in_a_zip.zip": archive([("inner.zip", archive([("pack.mcmeta", PLAIN)]))]),
    "layout_upper_case_name.zip": archive([("PACK.MCMETA", PLAIN)]),
    "layout_dot_name.zip": archive([("./pack.mcmeta", PLAIN)]),
    "layout_slash_name.zip": archive([("/pack.mcmeta", PLAIN)]),
    "layout_upper_case_end.ZIP": archive([("pack.mcmeta", PLAIN)]),
    "layout_other_end.rar": archive([("pack.mcmeta", PLAIN)]),
    "layout \u043f\u043e\u0442\u0435\u0440\u044f\u043d\u043d\u0430\u044f \u00a7a!.zip": archive([("pack.mcmeta", PLAIN)]),
    "layout_bytes_before.zip": b"some bytes" + archive([("pack.mcmeta", PLAIN)]),
    "layout_bytes_after.zip": archive([("pack.mcmeta", PLAIN)]) + b"some bytes",
    "layout_cut.zip": archive([("pack.mcmeta", PLAIN), ("x.txt", b"x")])[:-30],
    "layout_not_a_zip.zip": b"some bytes",
    "layout_empty.zip": b"",
    "layout_folder": {"pack.mcmeta": PLAIN},
    "layout_folder_no_mcmeta": {"assets/minecraft/lang/x.txt": b"x"},
    "layout_folder_in_a_folder": {"inner/pack.mcmeta": PLAIN},
    "layout_folder_end.zip": {"pack.mcmeta": PLAIN},
}


def texts(kind):
    base = BASE[kind]
    found = {name: change(base).encode() for name, change in SYNTAX.items()}
    found.update((name, change(base)) for name, change in BYTES.items())
    if kind == "pack":
        found.update((name, text.encode()) for name, text in PACK.items())
    if kind == "animation":
        found.update((name, text.encode()) for name, text in ANIMATION.items())
    return found


def main():
    packs, out = (pathlib.Path(path) for path in sys.argv[1:3])
    packs.mkdir(parents=True, exist_ok=True)
    for kind in BASE:
        folder = out / kind
        folder.mkdir(parents=True, exist_ok=True)
        for name, data in texts(kind).items():
            (folder / name).write_bytes(data)
            if kind == "pack":
                (packs / f"{name}.zip").write_bytes(archive([("pack.mcmeta", data)]))
    for name, text in WORDS.items():
        words = ("assets/minecraft/lang/en_us.json", text.encode())
        (packs / f"words_{name}.zip").write_bytes(archive([("pack.mcmeta", PLAIN), words]))
    for name, content in LAYOUT.items():
        if isinstance(content, bytes):
            (packs / name).write_bytes(content)
            continue
        for path, data in content.items():
            target = packs / name / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)


if __name__ == "__main__":
    main()
