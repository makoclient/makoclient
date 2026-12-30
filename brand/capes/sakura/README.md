# Sakura cape prototypes

Five pixel-art designs for one calm sakura cape. The maintainer picks one. None of them is in the game yet.

![All five on a player](on-player.webp)

| No. | Design | Game size (150 × 240) | 4K (2400 × 3840) |
| --- | --- | --- | --- |
| 1 | Sakura tree at a lake | [1-tree.png](1-tree.png) | [1-tree-4k.png](1-tree-4k.png) |
| 2 | Katana in front of the moon | [2-sword.png](2-sword.png) | [2-sword-4k.png](2-sword-4k.png) |
| 3 | Gate in the water | [3-gate.png](3-gate.png) | [3-gate-4k.png](3-gate-4k.png) |
| 4 | Black cat on a branch | [4-kitty.png](4-kitty.png) | [4-kitty-4k.png](4-kitty-4k.png) |
| 5 | Blossoms at night | [5-night.png](5-night.png) | [5-night-4k.png](5-night-4k.png) |

## Style

- One calm sky, a dark shape in front, and pink mostly in the flowers.
- Muted colours. The first versions were too bright, too pink and too full.
- The main thing stands on one side and the moon on the other. Nothing big in the middle.
- Sakura blossoms only: no cherry fruit, no bows, no photo look.

All art is our own and comes from `draw.py`. The skins in the preview are our own too.

## Make the pictures again

Needs Python with `numpy` and `opencv-python`, and Blender 5.2 for the player preview.

```
python draw.py .
python skins.py skins
blender -b --factory-startup -P player.py -- <this folder> <skins folder> <raw.png> 3600 48
python lineup.py <raw.png> <preview.png>
```

## Next steps

1. The maintainer picks a number.
2. Optional: a short loop with falling petals (the game plays HD capes with up to 256 frames).
3. Make `texture.png` (64 × 32), `hd.png` and `cape.json`, then publish as described in [../README.md](../README.md).
