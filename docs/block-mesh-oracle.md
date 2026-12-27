# Block mesh oracle (1.8.9)

Checks that Mako draws the blocks, block entities, mobs, players, objects, items in menus and the sky of 1.8.9 like the
real client, moves them and the camera the same way, and gives the same particles and sounds.

```bash
tools/block-mesh-189.sh            # compare; records first if there is no recording
tools/block-mesh-189.sh --record   # record again: opens the real client for about a minute
```

The recording and all pictures go to `oracle-traces/`. They hold Mojang data: never commit them.

## What it compares

`tools/oracle-189` starts the real client, places test scenes and writes down what the client builds from them.
`crates/mako-difftest/tests/mesh_189` builds and draws the same world with Mako.

| Check | Compares |
| --- | --- |
| Blocks | Position, texture, texture coordinate, colour, light, render layer and diagonal of every quad |
| Mip levels | Every texture at every mip level |
| Light | The 16×16 light texture over dimension, time, gamma, torch flicker and night vision |
| Pixels | Views of the scenes, drawn with the matrices, fog and light of the real client |
| Block entities | Two views of each chest, sign, skull, banner, beacon beam, end portal, enchanting table book and spawner |
| Moving blocks | Blocks pushed and pulled by pistons |
| Mobs | Two views of each mob on its own: variants, babies, poses, hurt and dying, armour and held items |
| Players | Skins, armour, held items, capes, poses and stuck arrows |
| Objects | Boats, minecarts, dropped items, arrows, thrown things, frames and maps in them, armor stands, TNT and other objects |
| Items in menus | Every item as a slot shows it, plain and enchanted |
| Sky | Views of sky, sun, moon, stars, clouds, fog and darkness near bosses |
| Camera | Place, direction and field of view, from the eyes and from outside |
| Lightning and leashes | Views of each |
| Movement | Position and pose per tick of entities that get the same packets, and carts on each shape of rail |
| Particles | Kind, place and speed of every particle from blocks, mobs, objects, splashes, spawners, bone meal, explosions, dispensers, potions and eyes of ender, with the same random numbers |
| Sounds | Name, place, volume and pitch of the sounds made along with those particles |
| Block traits | Which blocks have a solid top and which stop water |

The scenes hold every block state on its own, random mixes, connecting blocks, liquids, plants and generated terrain.
Each is built with several smooth lighting and graphics settings.

Not covered:

- how particles look and move once they exist (`particles_189.rs` compares part of that)
- sounds that follow an entity (guardian beam, minecarts), which we do not play yet
- compasses in menus, and moving blocks there beyond their first picture

The pose checks set each pose themselves. The movement check covers how our client gets from one to the next.

Known difference: a furnace minecart smokes for us as long as the server says it is lit. The real client only shows that
for a cart the player fuelled.

Known difference: the real client draws blocks that mobs carry with mipmaps and we do not, so they shimmer less there from
afar. The recording turns those mipmaps off to compare the rest.

Known difference: with the eye below the clouds the real client draws clouds before the terrain and we draw them after.

Capes bend in eight pieces on purpose. The capes of the real client are stiff.

## Finding a difference

- `oracle-traces/block-mesh-189-report.txt` lists the differing blocks by kind.
- `MAKO_MESH_SCENE=<name>` limits a run to one scene. `MAKO_MESH_CELL="x y z"` prints both sides of one block.
- `oracle-traces/*-pixels-189/` have our picture, the real one and the difference for each view.

## Limits

The block check allows for rounding only. The pixel check cannot ask for equal pictures: OpenGL and wgpu round the
edges of triangles and texels differently. A view fails when too many pixels differ, or when pixels differ together
with all their neighbours, because that is a patch and not an edge. The limits are in `pictures.rs`.

## Behaviour of the real client worth knowing

- **Light of a cell** is kept as its first reader saw it, and liquids read it differently. The build order (x, then y,
  then z) therefore decides some light values.
- **Smooth light** goes to the corners of a quad by their number, not their position, so the corner order shows.
- **Colours** are rounded down at every step, up to 1.2/255 below the exact value on leaves.
- **The light texture** has 8 bits per colour and is blended between its texels. The End ignores sky light. Night vision
  dims light that is already at its brightest, which turns it blue.
- **Hair-thin gaps** of 0.01 and 0.005 sixteenths keep fire and iron bars in front of the block behind them.
- **Translucent quads** are sorted from far to near in each section. The nearest 15 sections are sorted again when the
  camera has moved more than one block.
- **Glowing eyes** look up their light past the edge of the light texture, where the card blends in the black border. They
  come out half as bright.
- **Mobs** show the insides of their boxes, because the client does not cull them.
- **Normals** are brought back to their length by `GL_RESCALE_NORMAL`, which is off after an item was drawn. The armour
  of a baby zombie that holds something is therefore brighter.
- **Mooshroom mushrooms** show the inner sides of their sheets.
- **Lights in menus** add up to more than full brightness and are cut off only after the tint.
- **Leaves in menus and hands** have fixed colours, whatever the biome.
- **Slime** draws its outside first, which hides the inner cube in menus.
- **A player with a fishing line out**, seen from outside, holds a plain cast rod, whatever the real item is.
- **Recording:** sections full of liquid overflow the client's build buffers and kill its build thread, so
  `ChunkBuilds` enlarges them first.
