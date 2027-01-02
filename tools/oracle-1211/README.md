# oracle-1211

Dev-only Fabric mod for the real Minecraft 1.21.11 client. It replays scripted
movement scenarios inside an integrated flat world and records a per-tick trace
that `crates/mako-difftest` replays to check parity of protocol 774.

It mirrors `tools/oracle-189`: same phase machine
(BOOT → WAIT_WORLD → SETUP → WAIT_SETUP → SETTLE → RUN → DONE), same output
shape `{ "scenario": ..., "version": "1.21.11", "ticks": [...] }`, and the same
connection-level packet capture.

## Build inputs

- Minecraft 1.21.11, official Mojang mappings (`loom.officialMojangMappings()`).
  Mojang mappings are used so no Yarn or Legacy Fabric licensing is involved.
- Fabric Loader `>=0.18.0`, Java 21 (toolchain and `options.release = 21`).
- Gradle wrapper: 9.4.0 (shared with oracle-189).
- Fabric Loom `1.13-SNAPSHOT` (`fabric-loom-remap`). If that snapshot ever
  disappears, bump `loom_version` in `gradle.properties` to the current
  `1.x-SNAPSHOT` — do not switch to a pinned old release, Loom snapshots are
  the only published form.

## Running

The Gradle `runClient` config passes two system properties:

- `-Dmako.oracle.scenarios=<dir>` — folder of `*.json` scenario files.
- `-Dmako.oracle.out=<dir>` — trace output folder.

```sh
./gradlew --no-daemon runClient \
  -PoracleScenarios=/abs/path/crates/mako-difftest/scenarios/1.21.11 \
  -PoracleOut=/abs/path/oracle-traces
```

On the headless runner the real client still opens a window, so wrap it in
Xvfb (same as oracle-189):

```sh
xvfb-run -a -s "-screen 0 1280x720x24" timeout 3600 ./gradlew --no-daemon runClient \
  -PoracleScenarios="$root/$SCENARIOS" -PoracleOut="$out"
```

The mod drives the client automatically: it deletes `saves/mako-oracle`,
creates a fresh flat (void preset) integrated world, runs every scenario file
in order, writes `<out>/<scenario>.json`, then stops the client. A line
starting with `[mako-oracle] FAILED` in the log means a scenario did not
complete; no JSON is written for it.

## Scenario format

Same skeleton as oracle-189, with modern block states:

```json
{
  "name": "walk_forward",
  "start": {"x": 0.5, "y": 4.0, "z": 0.5, "yaw": 0.0, "pitch": 0.0},
  "blocks": [{"from": [-6, 3, -6], "to": [6, 3, 60], "state": "minecraft:stone"}],
  "steps": [{"ticks": 40, "keys": "W"}, {"ticks": 15, "keys": ""}]
}
```

- `blocks[].state` is a full block-state string: `minecraft:stone`,
  `minecraft:water[level=0]`, `minecraft:oak_stairs[facing=east,half=bottom]`.
  Properties are applied by name through the block registry's `StateDefinition`.
- Item stacks use named ids: `"item": "minecraft:stone"`, enchantments are
  `"ench": [{"id": "minecraft:riptide", "level": 1}]` applied through
  `ItemStack.enchant`.
- Status effects use named ids: `"effect": "minecraft:speed"`.
- `attributes` (scenario level) adds transient modifiers to the player before the run, so the
  recorded start state carries them: `[{"name": "block_break_speed", "uuid": "a1", "amount": 1.0,
  "operation": "add_value"}]`. Names: `block_break_speed`, `mining_efficiency`,
  `submerged_mining_speed` and the ones an `events[].attribute` takes. Operations: `add_value`,
  `add_multiplied_base`, `add_multiplied_total`.
- `events[].server_block` may carry `"silent": true`: the integrated server changes the block
  without telling the client, so the client keeps showing the old state until its own prediction
  is corrected (a refused break or placement; record it with `received_wire`).
- `steps[].keys` are the same `WASDJNRLCUVM` letters as oracle-189
  (W forward, S back, A left, D right, J jump, N sneak, R sprint, L attack-held,
  C attack-click, U use-held, V use-click, M pick-block). A step may instead
  carry `"input": <0..127>` — the protocol-774 `ServerboundPlayerInputPacket`
  bitmask (bit0 forward, bit1 back, bit2 left, bit3 right, bit4 jump, bit5
  sneak, bit6 sprint) — which overrides the movement letters.
- Flags: `creative`, `adventure`, `spectator`, `fall` (record fall distance
  and health, reset it on setup), `wire` (add `wire` hex to packet entries),
  `loose` (skip setup block verification), `projectiles` (each tick, every arrow and trident in the
  client world as `projectiles[]`: id, type, position, motion and synced data like the vehicle state), `items` (with
  `projectiles`: dropped items and experience orbs too), `elytra`, `riptide`, `swim`
  (movement-mode markers understood by the replay side), `held_state`,
  `probe` ([x, y, z] positions whose block states are recorded per tick),
  `hand` (per tick `hand`: both first-person hand heights and their previous
  values, the drawn items, the held items with a component fingerprint
  without durability, and the lagging view angles).
- `attribute_values` (a list of attribute names): each tick the value the client itself works out for
  them, and the effects it has with their amplifiers (`1.21.11-attribute-values`).
- `frame_times` (per tick `frame`, the number of the drawn frame it ran in, `millis` since the
  run began, and `partial_tick`); with the event field `stall_ms`, which holds the client thread
  that long, it records how the client catches up after a slow frame
  (`1.21.11-stall`).
- `events[]`: `tick`, `held_slot`, `effect`, `remove_effect`, `abilities`
  (allow/flying/fly_speed/walk_speed/invulnerable), `attribute`
  (name/uuid/amount/operation/remove), `gamemode`, `velocity` ([x, y, z]
  applied client-side), `mount` (spawn an oak boat and ride it),
  `server_mount` (same fields as `mount`: the server spawns the vehicle and
  seats the player, so Set Passengers and the teleport come from the server),
  `server_dismount` (`true`: the server takes the player off).
  `server_vehicle` (same fields as `mount`: the server spawns a vehicle and seats
  nobody; each tick the client's copy is recorded as `client_vehicle` with its
  fall distance and status), `server_ride` (`true`: the server seats the player on
  the vehicle from `server_vehicle`, so a ride starts after the vehicle has stood
  on the client for a while).
- `entities[]`: `type` `player` | `mob` | `object`, `name` (entity type id
  for mob/object), `x`, `y`, `z`. Spawned client-side so attack/use packets
  have a real target. `baby` and `scale` set the target's age and scale
  attribute where the entity supports them; `server_mob` accepts the same
  fields and applies them before the server adds the entity. `floating` sets
  no gravity; `saddled`, `harnessed` and `tamed` control mount equipment or
  state; `passenger` is an entity type seated on the target; `facing` controls
  a hanging entity direction id; and `item` fills an item frame.
- `mount`: `name` (entity type id), `x`, `y`, `z`, `yaw`, `saddled`, `tamed`.
- `ui` with `hold_keys` or `release_keys`: X key names (`Shift_L`) pressed on the display
  itself with `xdotool`. The game then sees the key as held, for example for a shift-click in the chat;
  `press` and `shift` only send one event.
  `hold_buttons` and `release_buttons` do the same with the mouse (1 left, 2 middle, 3 right; a press of 4 or 5 is a notch of the wheel up or down).
- `display_input`: only these keys and buttons play the scene, `steps[].keys` press nothing. Every tick
  gets a `display`: the binds the game counts as held (`held`), the `camera` and in `events` what the window reported
  since the tick before (`key` or `button`, `action` 1 press, 0 release, 2 repeat, all as GLFW counts them)
  with the number of packets that had arrived by then.
- `rejoin`: with `display_input`. After the last tick, which has to leave the game menu open, the player
  leaves the world by the menu's button and opens it again. The trace gets a `rejoin`: for every tick until
  2 seconds after the player is back the `screen`, `in_world`, `display` and `input`. A `load_options`
  event after the last step runs when that is over.
- `dies`: the player may die although no event has `respawn`: a key presses the button, or the game rule
  skips the death screen.
- `widgets`: the buttons and text boxes of the open screen when they change: place, label, state and text
  (`1.21.11-screens-command-block`).
- `all_packets`: list the class name of every serverbound packet the recorder
  does not classify (as `other`), not only in combat scenarios.
- `play_packets`: also list the clientbound packets that change the own player or its blocks
  (slots, health, experience, attributes, entity data, block updates and so on) as `recv_*` with their `wire`
  bytes, in the order the client handled them. `latency_ms` holds every packet of the integrated
  server back that long, so the client acts before an answer arrives.
- `piston_box` (`[x0, y0, z0, x1, y1, z1]`): each tick `cells`, the blocks of the box that changed on
  the client since the last tick, and `moving`, the block entity of every moving piston block in it: the
  state it holds, how far it is at partial tick 0 and 1, the way it goes and the boxes a player bumps
  into. The event `client_block_event` (`pos`, `block`, `type`, `param`) gives the client a Block Event
  the server never sent, so no block updates follow (`1.21.11-pistons`). Each tick also has the `clock`,
  the world's age as the client counts it. The event `client_clock` gives the client an Update Time that
  sets it back or on by that many ticks (`1.21.11-pistons-clock`).
- `piston_probe` writes `piston-probe.json`: what a piston does with every state of every block
  (`PistonProbe`). `block_report` (a list of block names) writes their states with their numbers to
  `blocks.json`.
- `send`: stacks the server sends without having them, so with any count: `kind` (`content`, `slot`,
  `inventory`, `cursor`), `container` (the open menu instead of the player's own) and `items`.
- `send_close`: the server sends a Close Container with this window number, whatever is open.
  `send_mode`: it sends Game Event 3 with this game mode alone, without the abilities.
- `client_passengers`: Set Passengers packet bodies (hex; `{player}` and `{tag}` stand for ids) the server sends, to
  seat somebody where no command does, as on a player.
- `mob_use`: every mob with `tag` uses the item in `hand` (`main`, `off`), or stops (`stop`).
- `steps[].attack_clicks` and `use_clicks` add clicks to the first tick of a step, for two clicks
  in one tick. `still_held` says that `L` or `U` was already down in the step before, so the first
  tick has no new click. `click_early` gives the clicks of the first tick before the packets
  that arrive between the ticks, for a click that meets an opening screen.
- `inventory` slots are 0..26, the three main inventory rows (the recorder
  writes them into `Inventory` slots 9..35, matching the player menu order);
  `hotbar` slots are 0..8, `armor` slots are 0..3 (feet, legs, chest, head).
- `look` feeds the mouse frame by frame, through the window's own callbacks, and records where the
  player looks after every frame. It needs `free_look`, or the recorder sets the look on every tick.
  Fields: `sensitivity` (0 to 1), `invert_x`, `invert_y`, `smooth`, `from` (the first tick) and
  `frames`. A frame has `events` (reports of `[dx, dy]`), then a `key` or a mouse `button`, then
  `after` (more reports); `stall_ms` makes it slow, `after_tick` waits for the frame after a tick.
  `down` and `up` press a mouse button and let go of it in different frames; with a `down` in it the
  steps leave the attack and use keys alone (`1.21.11-toggle-keys`).
  In the trace, `look` of a tick lists the frames before it: `yaw` and `pitch` as bits, `fed` (the
  number of the frame fed after it), `grabbed`, `screen`, and how many `packets` of the tick came
  first.

## Trace format

Same as oracle-189. Each tick entry has `tick`, `x`, `y`, `z`, `motion_*`,
`yaw`, `pitch` as raw IEEE bits in hex, plus `on_ground`, `sprinting`,
`sneaking`, `collided_horizontally`, and `packets` (serverbound packets sent
that tick). 1.21.11 adds `pose` (enum name such as `STANDING`, `CROUCHING`,
`SWIMMING`, `FALL_FLYING`, `SPIN_ATTACK`), `eye_height`, `bb_width`,
`bb_height`, `input` (the bitmask the client last sent), and
`attack_progress` (raw bits of `getAttackStrengthScale(0.5f)`). When `fall`
is set, `fall_distance` is the raw f64 bits (it is a double now, not float).

Packet entries classify into `ground` / `position` / `look` /
`position_look` (the four `ServerboundMovePlayerPacket` variants), `input`
(with `bits`), `action` (sprint/sneak/elytra start-stop via
`ServerboundPlayerCommandPacket`), `dig` (`ServerboundPlayerActionPacket`
with `pos`, `face`, `sequence`), `swing`, `use_item`, `use`, `use_entity`,
`click_window`, `close_window`, `creative_action`, `client_status`,
`held_item`, `abilities`, `steer` (`ServerboundMoveVehiclePacket`, always
with `wire`), `paddle` (`ServerboundPaddleBoatPacket`, always with `wire`).
While the player rides, each tick also has `vehicle`: position, motion, yaw,
pitch and ground of the vehicle, plus id and type, and for living mounts
health, movement speed, jump strength and step height. A tick where the
player was on a vehicle the scenario spawned but no longer is has
`left_vehicle`. Entries
that carry `wire` contain the packet payload re-serialized through the
packet's `STREAM_CODEC`, excluding the varint packet id — same convention as
oracle-189's `write(PacketByteBuf)`.

The first entry (`tick: -1`) mirrors oracle-189: `bounds` (the player AABB),
`entity_id`, `effects`, `attributes`, `abilities`, and `last_sent` — the
values `LocalPlayer` compares against when deciding which move packet to
emit (`xLast`, `yLast`, `zLast`, `yRotLast`, `xRotLast`, `lastSprinting`,
`inSneakingPose`, `lastOnGround`, `lastHorizontalCollision`,
`ticksSinceLastPositionPacketSent`, `lastPlayerInput`).

## Draws of entities that are not alive

A scenario with `"record_draws": true` records, per tick, `draws`: for every non-living entity in the
last frame before the tick ended, its age, position, light and shadow radius, and every call its
renderer made (model, model part, custom geometry, item, flame) with the render type, light, overlay,
tint and pose matrix. It records no vertices or texture coordinates: sizes are measured from frames and
texture files. Scenarios: `crates/mako-difftest/scenarios/1.21.11-shots-thrown` and the
`1.21.11-shots-thrown-*` folders next to it.

`"record_draw_frames": true` records `draw_frames`: for every frame and not only the last one of a tick,
where each of those entities was from the camera and how far into the tick (`partial_tick`).

`"fov": 50` sets the field of view of a screenshot run (70 without it). A fake player's
`"use": "main"|"off"` in an `update` makes it use the item in that hand once, for example to cast a
fishing rod.

## Entity state

A scenario with `"entity_state": true` records, per tick, `entity_state` for every
non-local entity within 48 blocks: each synched data entry as wire bytes (`meta`,
with a default flag), plus decoded flags, pose, health, equipment, swing
(`swing_time`, arm, progress) and hurt (`hurtTime`, `deathTime`). Entity packets
(add, set data, animate, damage event, equipment, entity event, remove) are
recorded as `recv_*`. The event `{"tick": N, "server_swing": {"tag": "x", "hand": "main"|"off"}}`
makes tagged mobs swing on the server. Scenarios: `crates/mako-difftest/scenarios/1.21.11-entity-state`
(traces) and `1.21.11-entity-state-shots` (frames).

## Block log

`block_log` writes down what happens to the blocks of a box on the integrated server, in the order it happens,
to `<scenario>.block-log.json`. Without the field nothing of it runs. Scenes:
`crates/mako-difftest/scenarios/1.21.11-block-changes`; reader: `crates/mako-difftest/tests/block_log`.

```json
"block_log": {
  "box": [-3, 3, 3, 5, 7, 6],
  "ticks": 40,
  "updates": true,
  "random_tick_speed": 0,
  "at": [
    {"tick": 5, "commands": ["setblock -1 4 4 minecraft:air"]},
    {"tick": 6, "random_tick": {"pos": [1, 4, 4], "times": 60, "seed": 2}}
  ]
}
```

- `ticks`: the log begins with the first step and lasts this many ticks of the server. The client and the server
  tick on their own, so give the steps a few ticks more.
- `updates`: also the neighbour and shape updates that changed nothing. Without it a long scene of water stays small.
- `random_tick_speed`: the game rule while the log runs, 0 when it is missing, so nothing grows by chance. While the
  scene is set up it is always 0. With a number the random ticks are in the log, but fall on other blocks in every run.
- `at`: what happens right after a tick of the server (1 to `ticks` - 1), for a timing that is the same in every
  run. `commands` run as the console; a mistyped one looks in the log like one that did nothing. `random_tick` gives the block at `pos` that many random ticks, with a random
  source of its own that starts from `seed`, so they end the same in every run.
  `events` and the player's own clicks work too, but a tick earlier or later from run to run.
- `settle`: give the scene enough time before the log. What still waits when it begins is not in it, so its `run`
  comes without an `ask`.

The file has the fields above, `clock` (the world's age when the log began), `start` and `end` (every state in the
box but air, with its cells as `x y z` or `x0..x1 y z`) and `log`, a list of lines. To read one:

```sh
python3 -c "import json,sys; print(*json.load(open(sys.argv[1]))['log'],sep='\n')" torch_support.block-log.json
```

`@5` says that the following lines belong to tick 5. Every other line begins with its depth: a line of depth 2
happened inside the last line of depth 1 before it, which is how the log shows causes. Lines outside `tick` came
after that tick, from a command or the player; `@0` is what came before the first tick. A line about a cell outside
the box is there only as the cause of something inside. So with every line, something asked for at `@5` with a delay of 2
runs at `@7`. Names have no `minecraft:`.

| Line | Meaning |
| --- | --- |
| `tick`, `block_entities`, `entity pig`, `command ...` | the part of the tick, only when something in the box follows |
| `set x y z old new flags` | a block changes; `flags` is the third argument of `Level.setBlock`; `refused` at the end: the server did not do it |
| `same x y z state flags` | a block is set to what it is, and something follows |
| `chunk x y z old new number` | a change that did not go through `Level.setBlock`; the number is the third argument of `LevelChunk.setBlockState` |
| `ask x y z block delay priority`, `ask_fluid ...` | a scheduled tick is asked for; `waits` at the end: one was already waiting for this block, and that one stays |
| `run x y z block`, `run_fluid ...` | a scheduled tick runs |
| `random x y z block`, `random_fluid ...` | a random tick runs |
| `ask_event x y z block a b` | a block event is asked for (pistons, note blocks) |
| `event x y z block a b` | a block event runs; `refused` at the end: the game answered no |
| `update x y z from` | the block there is told of a change; `from` is the block named in the call, not always one right beside it (dust) |
| `shape x y z side [state]` | the block there looks at its neighbour on that side, and wants to become `state` |
| `spawn x y z entity [item count]` | an entity comes into the world, for example a drop |
| `level_event x y z type data` | a level event, for example 2001, a block that breaks |
| `! ...` | the recorder missed something: the recording is not usable |

After every tick the recorder compares the whole box with its log and writes `! missed` when they disagree, and
at once when the server refuses a change that happened all the same. A change that goes past both `Level.setBlock`
and the chunk and is undone in the same tick leaves no trace.
The line of a change is written when the change is asked for, so what the change leads to comes after it.
Not in the log: sounds, what block entities hold, and what a comparator reads.

## Block pick probe

`"block_pick_probe": true` writes `block-pick-probe.json`: which face and point of a block the crosshair is on,
for 48 rays into every block state (`BlockPickProbe`).

## Block place probe

`"block_place_probe": true` asks the client, after the scenario, what it predicts when each block item is
placed next to every block, every block state and with many view angles, and writes `block-place-probe.json`
(about 200 MB, 10 minutes). `block_place_items` limits it to some items. `tools/gen-support-table.py` turns
the records of `1.21.11-block-place-probe` and `-dark` into the client's table and the test's record.

`"block_place_around": true` asks what a placed block takes from its neighbours and what it changes in them
(`block-place-around.json`, `tools/gen-around-record.py`). `block_place_cases` is a list of single placings
(`item`, `yaw`, `pitch`, `face`, `sneak`, `food`, `height` of the hit in the cell, and `blocks` by their place from the target cell, up to two away); every cell that
changes is written to `block-place-cases.json`.

## Mixin interception points

- `MinecraftMixin` → `net.minecraft.client.Minecraft.tick()` at HEAD and
  TAIL (input applied at HEAD, snapshot collected at TAIL).
- `ConnectionMixin` → `net.minecraft.network.Connection.send(Packet,
  ChannelFutureListener, boolean)` at HEAD — the single funnel every
  serverbound packet passes through, matching oracle-189's
  `ClientConnection.send` hook.
- `LocalPlayerAccessor` → `net.minecraft.client.player.LocalPlayer`
  last-sent fields listed above.
- `MultiPlayerGameModeAccessor` →
  `net.minecraft.client.multiplayer.MultiPlayerGameMode` dig-state fields
  (`isDestroying`, `destroyDelay`, `destroyProgress`, `destroyBlockPos`),
  reset between scenarios.
- `MinecraftAccessor` → `net.minecraft.client.Minecraft.rightClickDelay`,
  reset with the player's active item use between scenarios.
- `BlockLog*Mixin` → for `block_log` only, each at the start and the return of a method: `ServerLevel.tick`,
  `tickBlock`, `tickFluid`, `tickNonPassenger`, `blockEvent`, `doBlockEvent`, `addFreshEntity` and `levelEvent`,
  `Level.setBlock` and `tickBlockEntities`, `LevelChunk.setBlockState`, `LevelTicks.schedule`,
  `BlockStateBase.randomTick`, `handleNeighborChanged` and `updateShape`, `FluidState.randomTick`.

## Likely first-build fixes

Gradle cannot be run on this machine, so these Mojang mapping calls are the
most probable compile or runtime issues on the first real build:

- `WorldOpenFlows.createFreshLevel(String, LevelSettings, WorldOptions,
  Function<HolderLookup.Provider, WorldDimensions>, Screen)` — signature is
  confirmed against 1.21.11 mappings, but the trailing `Screen` argument is
  passed `mc.screen` and could need a different fallback screen.
- `WorldDimensions.withOverworld(Map, Holder<DimensionType>,
  ChunkGenerator)` — overload verified on 1.21.11; if it moved, build the
  stem map manually with `new LevelStem(holder, chunkGenerator)` and
  `Level.OVERWORLD`.
- `LocalPlayer` last-sent field names are the 1.21.11 official names
  (`xLast`, `yLast`, `zLast`, `yRotLast`, `xRotLast`, `lastOnGround`,
  `lastHorizontalCollision`, `inSneakingPose`, `lastSprinting`,
  `ticksSinceLastPositionPacketSent`, `lastPlayerInput`) — not the older
  `lastX`/`lastBaseY`/`lastYaw` yarn-style names.
- `ServerLevel.getEntities().getAll()` returns `Iterable<Entity>` in
  1.21.11 — used only for stray-entity cleanup during setup.
- `ServerPlayerGameMode.setGameModeForPlayer(GameType, GameType)` takes the
  new mode first and the previous mode second.
- `ServerGamePacketListenerImpl.teleport(double, double, double, float,
  float)` is the modern name for the old `requestTeleport`.
- `GameRules` keys are the 1.21.11 renamed constants `GameRules.SPAWN_MOBS`
  and `GameRules.ADVANCE_TIME` with `set(GameRule<T>, T, MinecraftServer)`.
- `Options` key fields are `keyUp`, `keyDown`, `keyLeft`, `keyRight`,
  `keyJump`, `keyShift`, `keySprint`, `keyAttack`, `keyUse`, `keyPickItem`;
  `KeyMapping.setDown(boolean)`/`KeyMapping.click(InputConstants.Key)`/
  `KeyMapping.releaseAll()` replace the 1.8.9 `KeyBinding` calls.
- Packet `wire` serialization reflects each packet's `STREAM_CODEC`
  static field into a `RegistryFriendlyByteBuf`; if a packet lacks that
  field the trace will throw — add a `write(FriendlyByteBuf)` fallback in
  `packetWire` if needed.
- `Identifier` is the renamed `ResourceLocation` in these mappings;
  `Identifier.parse` / `Identifier.fromNamespaceAndPath` are used.

## Screenshots

A scenario step with `"screenshot": "<name>"` saves the real client's frame on the last tick of that
step (854x480, GUI scale 2, FOV 70, clear noon, no view bobbing) as
`screenshots/<scenario>-<name>.png`, plus `<scenario>-<name>.state.json` (health, food, air, armour,
effects). `"tab": true` on a step holds the player list key. `events[].commands` run vanilla commands
on the integrated server as the console (write targets as `@p` or `@a`); `cleanup` commands run when
the scenario ends. Run the "Oracle traces" workflow with `screenshots` ticked; the frames are only in
the artifact. They contain Mojang textures and must never be committed (`.gitignore` and
`tools/check-no-oracle-shots.sh` in CI guard that).

Compare with our client (dev build, 1.21.11 game files, a display):

```sh
cargo build -p mako-client --features dev
MAKO_MINECRAFT_DIR=<dir with versions/1.21.11 and reports> python3 -I tools/oracle-compare.py \
  --run <workflow run id> --client target/debug/mako-client \
  --wrapper "gamescope --backend headless -W 854 -H 480 -w 854 -h 480 -r 30 --"
```

It prints a per-region difference table and writes side-by-side PNGs to the gitignored
`oracle-compare/`. Known gaps: our hosted world is not the oracle's stone platform (compare HUD
regions, not the world), our hosted server fills the hotbar with its own kit, and the 1.21.11 client
does not draw titles yet.

## Data packs in the world

A folder `datapack/<name>` next to the scenario files is copied into the world's `datapacks` folder after the world opens, found with `/reload` and turned on with `/datapack enable "file/<name>"` (the run waits about 10 s for both). Used by `1.21.11-shots-ui3` to give the real server its own advancement trees (the pack replaces the vanilla roots with display-less ones). The server lays the tree out itself and orders siblings by hash, so use chains.

A folder `worldpack/<name>` is there before the world is created, so it can hold what `/reload` does not read again, such as dialogs.

## Packs and files with mistakes

`1.21.11-packs-read` and `1.8.9-packs-read` (with `tools/oracle-189`) have the real client read the resource packs and JSON files that `tools/pack-probe-cases.py` makes up, and write `pack-probe.json`: which packs the resource pack screen lists and with what text, and what the client reads from each animation, model, block state and language file. A new case goes into that script; the tests in `crates/mako-assets` take it from the recording.
