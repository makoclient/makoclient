# Vanilla 1.21.11 checklist

The same list as [the 1.8.9 checklist](13-vanilla-checklist.md), item for item, so the two versions can be compared. Rows marked **1.9+** have no 1.8.9 counterpart. [17-minecraft-1-21-11.md](17-minecraft-1-21-11.md) is the technical plan behind it.

Status: ✅ done · 🟡 partly · ⬜ not started. Parity column: how we prove it matches Java (trace = recorded 1.21.11 client trace in `mako-difftest`, server = test server, visual = side-by-side screenshot). Score: ✅ counts 1, 🟡 counts ½.

Rules from the 1.21.11 plan apply: packet layouts from public documentation only, no Mojang code or assets in the repo, and behaviour a server can see needs a `mako-difftest` check against real Java before it is ticked.

First filled in on 2026-12-10 from main at #229.

## Score

| Area | 1.8.9 | 1.21.11 |
| --- | --- | --- |
| 1. Movement and physics | 96 % | 44 % |
| 2. Combat | 86 % | 56 % |
| 3. World and blocks | 65 % | 62 % |
| 4. Entities | 97 % | 50 % |
| 5. Inventory and items | 82 % | 50 % |
| 6. HUD | 85 % | 70 % |
| 7. Screens and menus | 63 % | 55 % |
| 8. Sound | 93 % | 43 % |
| 9. Network and protocol | 88 % | 61 % |
| 10. Client basics | 86 % | 50 % |
| **All** | **83 %** | **55 %** |

Update the score when a row changes.

## 1. Movement and physics

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Walk, sprint, sneak, jump, strafe | 🟡 | trace (15 scenarios) | |
| Water, lava, ladder, web, soul sand, slime, ice, honey, powder snow | 🟡 | | |
| Stairs, slabs, snow, fences (step-up, collision) | 🟡 | | |
| Knockback received (standing, sprinting, sneaking); explosions not yet | 🟡 | trace (`knockback_*`) | |
| Movement and Player Command packets (sprint action ids not checked) | 🟡 | | |
| Potion effects on movement (speed, slowness, jump boost, levitation, slow falling, blindness); effect and attribute arrival delays | ✅ | trace (`1.21.11-effects`, 14 scenarios) | |
| Using an item while moving (eat, drink, bow, crossbow, shield, spyglass, trident): `use_effects` slowdown, no sprint start while using (a running sprint goes on) | ✅ | trace (`1.21.11-use`, 16 scenarios) | |
| Sprint-hit slowdown and sprint reset | ✅ | trace (`sprint_hit*`, `walk_hit`) | |
| Creative flying | 🟡 | | |
| Attributes from Update Attributes reach the physics (movement speed without the server's sprint modifier, gravity, jump strength, step height, attack speed, ranges, safe fall); `scale` does not resize the hitbox yet | 🟡 | trace (`speed_added_while_walking`) | |
| Fall distance and damage hand-off | 🟡 | | |
| Riding (boats, minecarts, horses) | ⬜ | | |
| Entity pushing (players, mobs, boats, minecarts; team collision rules; spectators and riders are not pushed; baby and `scale` sizes not yet) | ✅ | trace (`1.21.11-push`) | |
| **1.9+** Swimming, crawling and the shrunken hitbox | ⬜ | | |
| **1.9+** Elytra gliding and firework boost | ⬜ | | |
| **1.9+** Riptide trident | ⬜ | | |

## 2. Combat

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Pick target under crosshair (entity interaction range attribute, creative +2, blocks in front) | ✅ | trace (`reach_*`) | |
| Attack packet and arm swing in vanilla order, miss swing, hold does not repeat | ✅ | trace (`cd_*`) | |
| **1.9+** Attack cooldown: charge, reset on attack, miss and held item change; attack indicator under the crosshair or next to the hotbar (`attackIndicator` option, full sprite on a living target); sweep damage, particle and sound come from the server | ✅ | trace (`cd_*`) | |
| Mobs and objects as targets with real hitbox sizes (baby and `scale` sizes not yet) | 🟡 | trace (`reach_mob_*`) | |
| Block digging on left click | 🟡 | | |
| Right click use in the air (use packet with sequence, release) | 🟡 | | |
| Eat, drink, bow draw and release: hold, retry every 4 ticks, release packet, server ends a meal (first-person eat and draw animations not yet) | 🟡 | trace (`1.21.11-use`) | |
| **1.9+** Shield block: raise delay (5 ticks), block angle, lower on release, off hand, axe cooldown with retry every 4 ticks (done); raised shield pose in the hand not yet | 🟡 | trace (`1.21.11-shield`) | |
| **1.9+** Off hand: swap (F), use from the off hand (done, `offhand_sword`), off-hand item drawn | 🟡 | trace (`1.21.11-shield`) | |
| Block placement on a face (sequence, cursor, inside-player check) | 🟡 | | |
| Directional placement (stairs, slabs, logs, doors, beds) | 🟡 | | |
| Right click on entities: Interact At then Interact for each hand, then the held item; armor stand takes Interact At, villager and wandering trader take Interact and swing (done); other types that act on the client (boats, minecarts, horses, item frames) are treated as doing nothing until traced | 🟡 | trace (`1.21.11-interact`) | |
| Right click on blocks with an action (doors, buttons, levers) | 🟡 | | |
| Hurt animation, red flash, damage tilt | 🟡 | | |
| Critical and enchanted hit particles (Animate action 4 and 5 and the Particle packet; the burst numbers are from the 1.8.9 system, not checked against a 1.21.11 trace). The client spawns none on its own hits (`crit_particles`) | 🟡 | | |
| Projectiles: arrows, snowballs, pearls, tridents | ⬜ | | |

## 3. World and blocks

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Chunk loading, block changes, explosions | ✅ | | |
| Block rendering (cubes, cutout, translucent) | ✅ | | |
| Non-cube block models from the player's blockstates and models | ✅ | | |
| Smooth lighting, ambient occlusion, sky and block light | 🟡 | | |
| Biome colours (grass, foliage, water) | 🟡 | | |
| Sky colour and fog from the biome | 🟡 | | |
| Weather (rain, snow, lightning) | ⬜ | | |
| Block breaking (progress, crack overlay, dig packets) | 🟡 | | |
| Block placing | 🟡 | | |
| Block outline (follows the block shape) | ✅ | | |
| Block entities: chests and beds as static quads (double chests, lids, signs, banners, skulls not yet) | 🟡 | | |
| Particles: break (also your own breaks), mining, and from the Particle packet crit, enchanted hit, sweep, damage indicator, smoke, explosion, cloud, flame, heart, block (walk, potion, item crack not yet) | 🟡 | | |
| Animated textures | 🟡 | | |

## 4. Entities

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Track spawn, move, look, teleport, destroy | ✅ | | |
| Interpolated movement | 🟡 | | |
| Player model: classic and slim (slim is drawn on the wide model), outer layers | 🟡 | | |
| Skins and capes | 🟡 | | |
| Name tags (players, custom-named mobs, armour stands; team colour and visibility; below-name line; no crosshair-only mob names, ASCII glyphs only) | 🟡 | | |
| Player list (add, remove, update, display name, listed) | 🟡 | | |
| Held items and armour on players (equipment packet): main and off hand items on players and mobs with the arm raised (vanilla `ArmPose.ITEM`); helmet, chestplate, leggings and boots of every material (leather dyed by `dyed_color` with its overlay, turtle helmet, copper) on players and humanoid mobs, from `textures/entity/equipment/humanoid*/`; not yet: armour trims, enchantment glint, custom `equippable` textures, a left-handed main arm | 🟡 | unit tests (hand position, armour boxes, materials) | |
| First person hand and held item | ✅ | | |
| Fire on burning entities and the fire overlay | ⬜ | | |
| View bobbing, equip dip, eat and block poses | ⬜ | | |
| Mob models | 🟡 | | |
| Objects: dropped items, XP orbs, arrows, item frames, paintings | 🟡 | | |
| Entity metadata parsed into per-entity state | 🟡 | | |
| Arm swing and hurt flash on others | 🟡 | | |

## 5. Inventory and items

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Slot and data component decoding | 🟡 | | |
| Hotbar selection and held item packet | ✅ | | |
| Item rendering in GUI (special models such as chests and beds are coloured squares) | 🟡 | | |
| Player inventory screen (armour, off hand, 2x2 crafting) | 🟡 | | |
| Containers: chest, ender chest, hopper, furnace, anvil, enchanting, brewing, smithing (all 1.21.11 menu layouts drawn from the player's jar; loom patterns, map previews, lectern and trading missing; singleplayer chests and barrels) | 🟡 | | |
| Click modes (pick up, place, shift-click, number keys, drag, double click) | 🟡 | | |
| Crafting (2x2 and table, recipe results) | 🟡 | | |
| Recipe book | ⬜ | | |
| Item tooltips (name, enchantments, lore, components) | 🟡 | | |
| Creative inventory (search, but no vanilla tabs) | 🟡 | | |

## 6. HUD (in game)

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Crosshair | ✅ | | |
| Hotbar with selected slot and off-hand slot | ✅ | | |
| Hearts (variants) and hunger | ✅ | | |
| Armour bar, air bubbles, effect icons | ✅ | | |
| XP bar and level | ✅ | | |
| Chat (font, colours, fade, input, signed chat, chat types, Delete Chat) | 🟡 | | |
| Chat hover and click events | ⬜ | | |
| Debug screen F3 | 🟡 | | |
| Held item name above the hotbar (rarity colours, custom and potion names; no italics) | ✅ | unit tests | |
| Titles and action bar | 🟡 | | |
| Boss bars (Boss Event packet; colours, notches, 100 ms ease; darken/fog flags ignored) | 🟡 | | |
| Scoreboard sidebar and teams (number formats, team-colour slots, 15 rows) | 🟡 | | |
| Tab list (list order, heads with hat, ping sprites, scores and hearts, header and footer; no spectator italics) | 🟡 | | |
| Mako HUD mods: keystrokes, CPS, FPS, ping, direction, coordinates, compass, sprint and sneak status, playtime, clock, server, memory, speed (armour, potions, item counter, block info, inventory, paper doll not yet; no mod menu in 1.21.11) | 🟡 | | |
| F1, F2, F3 combos, F11 | ✅ | | |

## 7. Screens and menus

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Pause menu | 🟡 | | |
| Title screen inside the client (today the launcher picks the version) | ⬜ | | |
| Singleplayer world list, create, delete, play | ✅ | | |
| Singleplayer survival loop (drops, pickup, death, respawn, day and night) | 🟡 | | |
| Singleplayer mobs and mob physics | ⬜ | | |
| Singleplayer terrain (own generator, one biome, no caves or structures) | 🟡 | | |
| Multiplayer server list (ping, MOTD, icons) | ⬜ | | |
| Direct connect | 🟡 | | |
| Connecting, disconnected and kicked screens | 🟡 | | |
| Death screen | ✅ | | |
| Options: FOV, sensitivity, invert mouse, fullscreen | ✅ | | |
| Options: video settings list (render distance, VSync, max framerate, brightness, GUI scale, smooth lighting, mipmaps, see-through leaves and particles take effect; the other entries are saved only) | 🟡 | | |
| Options: skin customization (parts and main hand sent in Client Information) | ✅ | | |
| Options: chat settings (visibility, opacity, background, width, heights, line spacing take effect; text size and delay are saved only) | 🟡 | | |
| Options: language (menus, chat and Client Information follow it; item and creative tab names stay English) | 🟡 | | |
| Options: controls (rebinding, toggle sneak and sprint, sprint window, invert X; debug binds are listed but F3 keys are fixed) | 🟡 | | |
| Options: sound volumes | ✅ | | |
| Resource packs | ⬜ | | |
| Settings saved to `options.txt` | ✅ | | |

## 8. Sound

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Sound engine (shared `mako-audio`) | ✅ | | |
| Sounds from the 1.21.11 asset index and `sounds.json` | ✅ | | |
| Own player: steps, jump, fall | ⬜ | | |
| Block break and place sounds | 🟡 | | |
| Positional audio (per-entry attenuation distance is ignored) | 🟡 | | |
| World events (doors, levels, records) | ⬜ | | |
| Music | ⬜ | | |

## 9. Network and protocol

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Offline login, compression, keep-alive, configuration state | ✅ | | |
| Online mode: Microsoft login, encryption, session join | ✅ | | |
| Every protocol 774 play packet id decodes (many are still skipped by id) | 🟡 | | |
| Signed chat: certificates, signed messages and commands, chat session | ✅ | | |
| Plugin channels and brand | 🟡 | | |
| Server resource packs (push and pop, consent prompt) | ⬜ | | |
| Mako server control channel (`mako:control`, `minecraft:register`; reset on a proxy server switch) | ✅ | unit test | |
| Respawn and dimension change | 🟡 | | |
| Real client packet capture to check packet order | ⬜ | | |

## 10. Client basics

| Item | Status | Parity | Who |
| --- | --- | --- | --- |
| Fullscreen | ✅ | | |
| Mouse: raw input, sensitivity, invert | ✅ | | |
| FPS limit and VSync from the options | ✅ | | |
| Inactivity FPS ("Reduce FPS when": minimized 10 FPS; AFK 30 FPS after a minute, 10 after ten) | ✅ | unit test | |
| Screenshots | ✅ | | |
| Crash handler and log file | 🟡 | | |
| Offered in release launcher builds (today Dev builds only) | ⬜ | | |
