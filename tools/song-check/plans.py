"""Writes the plans, the answers of the service and the cover. None of the words are from a real song."""
import json
import math
import os
import sys

from PIL import Image

folder = sys.argv[1]
os.makedirs(folder, exist_ok=True)

side = 640
cover = Image.new("RGB", (side, side))
pixels = []
for y in range(side):
    for x in range(side):
        u, v = x / side - 0.5, y / side
        if v > 0.62:
            wave = 14 * math.sin(v * 60 + math.sin(u * 22))
            rgb = (46 + wave, 33 + wave, 92 + wave)
        elif math.hypot(u, v - 0.55) < 0.24:
            rgb = (255, 242 - v * 140, 115)
        else:
            rgb = (90 + v * 255, 41 + v * 115, 107)
        pixels.append(tuple(max(0, min(255, int(part))) for part in rgb))
cover.putdata(pixels)
cover.save(os.path.join(folder, "cover art.png"))
art = "file://" + folder.replace(" ", "%20") + "/cover%20art.png"

LINES = [
    (12.0, "Paper lanterns over the harbor"),
    (16.0, "Every window hums a little light"),
    (20.0, ""),
    (22.0, "We are somewhere between the rain and the early morning train"),
    (27.5, "Stay"),
    (30.5, "Příliš žluťoučký kůň zpívá do noci"),
    (35.0, "星をかぞえて歩く"),
    (39.0, "And the tide keeps all our names"),
    (44.0, "One more lantern, one more mile"),
    (49.0, "Every window hums a little light"),
    (55.0, "Paper lanterns over the harbor"),
]
lrc = "\n".join(f"[{int(at // 60):02}:{at % 60:05.2f}] {words}" for at, words in LINES)


def entry(title, artist, length, words):
    return {
        "id": 1,
        "trackName": title,
        "artistName": artist,
        "albumName": "Check",
        "duration": length,
        "instrumental": False,
        "plainLyrics": None,
        "syncedLyrics": words,
    }


answers = {
    "Paper Lanterns | Night Ferry": [
        entry("Paper Lanterns", "Night Ferry", 260.0, "[00:01.00] the wrong recording"),
        entry("Paper Lanterns", "Night Ferry", 201.0, lrc),
    ],
}
json.dump(answers, open(os.path.join(folder, "answers.json"), "w", encoding="utf-8"))

songs = {
    "a": {"title": "Paper Lanterns", "artists": ["Night Ferry"], "length": 200.0, "from": 10.0, "art": art},
    "b": {
        "title": "A Very Long Title That Does Not Fit Into the Box at All",
        "artists": ["Somebody", "Somebody Else"],
        "length": 185.0,
        "from": 42.0,
        "art": "https://example.com/cover.jpg",
    },
    "c": {
        "title": "Night Ferry - Paper Lanterns (Official Video)",
        "artists": ["Harbor Channel"],
        "length": 200.0,
        "from": 38.0,
    },
}
MENU = os.environ.get("MENU", "")
steps = [
    (1.2, "shot", "01-box-first"),
    (5.0, "shot", "02-first-line"),
    (6.3, "shot", "03-change"),
    (8.5, "shot", "04-second-line"),
    (11.3, "shot", "05-pause-in-the-song"),
    (15.5, "shot", "06-long-line"),
    (19.5, "shot", "07-short-line"),
    (23.5, "shot", "08-czech"),
    (27.5, "shot", "09-japanese"),
    (30.0, "status", "Paused"),
    (34.0, "shot", "10-paused"),
    (35.0, "status", "Playing"),
    (38.5, "shot", "11-again"),
    (40.0, "song", "b"),
    (44.0, "shot", "12-no-lyrics"),
    (46.0, "song", "c"),
    (52.0, "shot", "13-video-title"),
    (53.0, "run", "xdotool mousemove_relative -- 420 0"),
    (53.6, "shot", "14-looked-away"),
    (57.0, "shot", "15-in-front-again"),
    (58.0, "run", "xdotool key Shift_R"),
    (60.5, "shot", "16-mod-menu"),
    (61.5, "run", "xdotool key Escape"),
    (63.0, "leave", ""),
    (67.0, "shot", "17-player-closed"),
    (68.5, "end", ""),
]
json.dump({"songs": songs, "first": "a", "steps": steps}, open(os.path.join(folder, "plan.json"), "w", encoding="utf-8"))
short = [
    (5.0, "shot", "01-first-line"),
    (8.5, "shot", "02-second-line"),
    (15.5, "shot", "03-long-line"),
    (23.5, "shot", "04-czech"),
    (25.0, "end", ""),
]
json.dump({"songs": songs, "first": "a", "steps": short}, open(os.path.join(folder, "short.json"), "w", encoding="utf-8"))
