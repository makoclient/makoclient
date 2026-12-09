# Minecraft 1.21.11 plan

Status: 2026-11-20. Slices 1–5, 7a (`mako-assets` version/report/JSON language helpers + `mako-launcher` Mojang downloader), and 8 (`mako-auth::PlayerCertificates` + `mako-protocol::v774::chat_sign`) are written alongside `mako-world-v774`, `mako-render::v774`, and the isolated `mako-physics-v774` foundation (Draft PR, awaiting a 1.21.11 Java oracle + `mako-difftest` before merge). GPU tile-table expansion beyond 1024 tiles and client `--game-version 1.21.11` wiring follow in Slice 7b.

## Status on main (2026-12-08)

1.8.9 is released, so 1.21.11 work resumes.

| Area | On main | Missing |
| --- | --- | --- |
| `mako-protocol::v774` | Handshake, login, encryption, compression, configuration, play entry, chunks, entities, HUD, containers, chat signing | Real client capture to check packet order; many play packets still skipped by id |
| `mako-world-v774` | World with `u32` states, per-dimension height, block, item and entity registries, entities, inventory, UI state | Merge decision with `mako-world` |
| `mako-physics-v774` | Math, `Aabb`, attributes, collision, player tick, combat foundation | 1.21.11 Java oracle and `mako-difftest` tests |
| `mako-render::v774` | Model baking, mesher, mob models, 4096-tile table (Slice 7b) | Wiring into the world renderer for a live 1.21.11 world |
| `mako-assets` | 1.21.11 paths, models, blockstates, language | Entity models and sounds |
| `mako-client` | `--game-version 1.21.11 --connect` opens a window with terrain and a real player (`v774_game.rs`, `v774_player.rs`): fixed 20 TPS physics, input and movement packets, teleports, abilities, velocity; `--freecam` keeps the old free camera; `--headless` keeps the old headless join | Server attributes and effects for the player, HUD, entities, inventory, death and respawn, singleplayer, integration into `App`, vanilla trace check |
| Integrated server | mako-integrated-server::v774: superflat world, login, configuration, play entry, chunk streaming, block break and place over in-process channels, opt-in TCP host | Terrain beyond flat, saves, physics and entities on the server |
| Launcher | Mojang downloader; `1.21.11` is `available` only in Dev builds (`dev` feature). Play there downloads the jar and assets, builds the reports with Mojang's server jar (Java 21+ on `PATH`, `JAVA_HOME` or `MAKO_JAVA`) and starts `mako-client --game-version 1.21.11` without `--connect` | Official release: enable after gameplay verification. No bundled Java yet |

Tracker: GitHub issue 21 (what is missing for 1.21.11) and issue 22 (rules for every version). This file is the technical plan behind them.

## Rules that stay the same

Everything in `CONTRIBUTING.md` applies. For this version in particular:

- Packet ids and field layouts come from public protocol documentation only (the Minecraft Wiki protocol pages and the PrismarineJS `minecraft-data` tables, MIT). Never from decompiled code.
- No Mojang code or assets in the repo. 1.21.11 assets are read at runtime from the player's own install or a launcher download.
- No code from ViaVersion, ViaFabricPlus, ViaProxy or other GPL projects. Azalea (MIT) may be used as a reference. Code taken from it needs a notice in `THIRD_PARTY_NOTICES.md`.
- Behaviour that a server can see (movement, combat, packet order) needs a `mako-difftest` test against real Java before merge.

## Facts checked

| Item | Value | Source |
| --- | --- | --- |
| Protocol number of 1.21.11 | 774 (1.21.9 and 1.21.10 are 773) | Minecraft Wiki protocol version numbers, `minecraft-data` `pc/1.21.11/version.json` |
| Next versions | 26.1 = 775, 26.2 = 776, 26.3 = 777 | same |
| Packet id tables | `minecraft-data` `pc/1.21.11/protocol.json`. The Minecraft Wiki packet page documents 26.3 (777) and has extra packets (for example Post Effects) that shift configuration ids, so it must not be used for 774 ids. | both |

## What 1.21.11 needs next to 1.8.9

### Connection

| Topic | 1.8.9 (47) | 1.21.11 (774) |
| --- | --- | --- |
| States | handshake, status, login, play | handshake, status, login, **configuration**, play |
| Handshake | next state 1 or 2 | same layout; next state 3 (transfer) also exists |
| Status | request, response, ping, pong | same packets and ids |
| Login Start | name | name + player UUID (binary) |
| Encryption Request | server id, key, token | plus a "should authenticate" flag |
| Login Success | UUID as string, name | UUID as 16 bytes, name, properties array (name, value, optional signature) |
| After Login Success | play starts | client sends **Login Acknowledged**, then both sides switch to configuration |
| Login extras | none | Login Plugin Request/Response, Cookie Request/Response |
| Compression and encryption | zlib above the threshold, AES/CFB8 | no change found in the public docs; packet length stays a VarInt of at most 3 bytes (2,097,151) |
| Disconnect text | JSON string | login: JSON string. Configuration and play: NBT text component |

### Configuration state

Clientbound ids (774): 0x00 cookie request, 0x01 plugin message, 0x02 disconnect, 0x03 finish configuration, 0x04 keep alive, 0x05 ping, 0x06 reset chat, 0x07 registry data, 0x08 remove resource pack, 0x09 add resource pack, 0x0A store cookie, 0x0B transfer, 0x0C feature flags, 0x0D update tags, 0x0E known packs, 0x0F custom report details, 0x10 server links, 0x11 clear dialog, 0x12 show dialog, 0x13 code of conduct.

Serverbound ids (774): 0x00 client information, 0x01 cookie response, 0x02 plugin message, 0x03 acknowledge finish configuration, 0x04 keep alive, 0x05 pong, 0x06 resource pack response, 0x07 known packs, 0x08 custom click action, 0x09 accept code of conduct.

The client sends its brand (`minecraft:brand`), its client information and its known packs, answers keep alive and ping, and acknowledges Finish Configuration. Then the play state starts.

### Registries and data-component sync

- Registry Data carries one registry per packet (dimension types, biomes, damage types, painting variants, wolf variants and so on) as network NBT (nameless root compound). Entries may have no data when the client says it knows the pack.
- Known Packs: the client tells the server which data packs it already has. Slice 1 sends an empty list, so the server sends all data. Later we can send `minecraft:core` and read the data from the player's install to save bandwidth at join.
- Update Tags sends tag sets per registry (ids as VarInts into the registry order, so registries must be kept in order).
- Item stacks use data components instead of NBT (count, item id, components added and removed). This replaces `mako-protocol::slot` and the item parts of `mako-world::inventory` for this version.

### World and chunks

- Block states are flattened ids, not `id << 4 | meta`. The state list comes from the player's own 1.21.11 install (block state report) at runtime. We never commit it.
- Chunks are 16 x 16 columns with a variable number of sections. The height comes from the dimension type (overworld y -64 to 319, 24 sections). 1.8.9 code assumes 16 sections and y 0 to 255.
- Each section is two paletted containers: blocks (4096 cells) and biomes (64 cells, 4 x 4 x 4). Palette kinds: single value, indirect, direct. Bits per entry and long packing differ from 1.8.9. Entries do not span longs since 1.16.
- Chunk Data also carries heightmaps (NBT), block entities and the light arrays (the separate light packet is gone). Chunks arrive in batches (Chunk Batch Start/Finished), and the client answers with its wanted chunks per tick.
- Block hitboxes and models: JSON block models and block states from the player's install, instead of the hand-written 1.8.9 tables.

### Play state

All play ids and most layouts differ. Big ones: Login (Join Game) with a long list of fields, game profile and chat signing (secure chat, chat session, signed messages, system and player chat packets, command packets), entity metadata with serializer ids, entity spawn packet, entity position sync, attributes, effects, player info (bit set actions), set cursor item and container click with hashed components, bundle delimiter, chunk batch, ticking state, and the offhand and attack cooldown.

### Physics and combat

- Movement: input-based since 1.21.2 (player input packet), new step height and sprint rules, swimming and crawling pose, elytra, riptide, bubble columns, honey and powder snow, sneaking height 1.5, 0.6 x 1.8 box, and attribute-driven speed.
- Combat: 1.9 attack cooldown, sweep, critical hit rules, shields, off hand and swap, mace, spears, end crystals.
- All of it must match vanilla bit for bit (Java float order, no FMA). A 1.21.11 oracle (a dev-only tool that records the real game, as for 1.8.9) is needed first.

### Assets and launcher

- The launcher lists 1.21.11 with `available: false` and protocol 774. `--game-version` is passed to the game but the game ignores it today.
- The launcher must download the 1.21.11 client jar and its asset index for the player's own account, the same way as for 1.8.9, and the game reads textures, sounds, language files and the block and item model data from it.
- Entity models: 1.21.11 has entity models as code too. We build them from the public layouts.

## How versions are separated in the code

Decision (2026-11-13, see `decisions.md`):

1. **Shared core, thin version modules.** Pure transport stays shared: `codec` (VarInt, strings, UUID), `frame` (compression), `crypto` (AES/CFB8, session hash), `status` parsing. Each version has its own module for packet types: today the 1.8.9 types sit at the crate top level (`packet`, `play`), and 1.21.11 lives in `mako_protocol::v774`. The 1.8.9 files move into `v47` later, when it is cheap, not now.
2. **`ProtocolVersion`** (`version.rs`) maps a game version id (`1.8.9`, `1.21.11`) to its protocol number. The launcher's `--game-version` and the server list ping use it.
3. **Events are the border.** A version module turns its packets into the same kind of events the game core consumes (`ServerEvent` today). The game core does not know the version.
4. **`mako-world` and `mako-physics` need a decision before slice 3.** `BlockState(u16)` with `id << 4 | meta`, `WORLD_HEIGHT = 256` and 16 sections are 1.8.9 facts. See "Open decision" below.

## Slices

1. **Connection (done):** `ProtocolVersion`, server list ping with a version, `v774` handshake, login (with encryption and compression), login acknowledged, configuration state up to Finish Configuration, registries and tags stored. Tests against a fake server; passed against the real 1.21.11 server on 2026-11-20 (`examples/configure.rs`).
2. **Play entry (done):** `v774::play` and `PlaySession`: Login (Join Game), Synchronize Player Position with Confirm Teleport, keep alive, ping/pong, disconnect, system chat as plain text, the chunk batch handshake (Chunk Batch Received with a fixed 10 chunks per tick) and Player Loaded after the first batch that follows the first position. Start Configuration is acknowledged and the configuration state runs again (registries and tags are replaced). Other play packets are skipped by id. `examples/play.rs` stayed connected to the real 1.21.11 server for 40 s (two keep alives answered, 117 chunks) on 2026-11-20. Player chat (signed) is not decoded yet.
3. **World model (done):** `mako-protocol::v774` decodes Chunk Data (heightmaps, sections with single, indirect and direct palettes, block entities, light masks and arrays), Unload Chunk, Block Update, Section Blocks Update (packed 22/22/20 section coords + VarLong records), Update Light, Block Entity Data, Respawn, view/simulation distance, chunk cache center, spawn position, time, game events, abilities, health, experience and held slot, and encodes core serverbound movement/input/abilities/slot/swing/command/respawn packets; `ConfiguredSession::dimension_info` reads both `min_y` and `height`. `mako-world-v774` stores block states (`u32`), 4×4×4 biome sections, sky/block nibble light sections across `[min_y - 16, min_y + height + 16)`, block entities, incremental block/section/light updates, dimension reset, and `BlockRegistry` parsed at runtime from `reports/blocks.json` (sorted variant keys + render classification, never committed); `ItemRegistry` reads `reports/items.json` default components (stack size, damage, food/equippable flags), `EntityTypeRegistry` reads the `minecraft:entity_type` section of `reports/registries.json` (ids + names only — vanilla reports carry no entity dimensions), and `RegistryLookups` resolves the server-sent `minecraft:item`/`minecraft:block`/`minecraft:entity_type` order plus Update Tags into id→name and tag→member lookups consumed by `World`, `EntityStore` and `InventoryState`. Since 1.21.5 a paletted container no longer sends its data length; it follows from the bits per entry. On the real 1.21.11 server the spawn chunk of a flat world read as 24 sections with bedrock, dirt, dirt, grass.
4. **Rendering of 1.21.11 terrain (mesher done):** `mako-assets` handles 1.21.11 `minecraft:` model/texture namespaces, `multipart` blockstates (`When` with `OR`/`AND`/pipe values), order-independent `variants` resolution, multi-axis element rotations, `bake_variants`, and `*_leaves` opaque synthesis for Fast graphics. `mako-render::v774` implements `ModelSetV774` (baking every `BlockRegistry` state plus liquid quads and full-face occlusion flags) and `MesherV774` (`SectionMesh` emission from `mako-world-v774` sections, cross-chunk culling, nibble sky/block lighting, AO, pass separation, and cave connectivity). Remaining for full display: GPU tile table beyond 1024 tiles and client wiring (Slice 7).
5. **Entities, items and inventory (done):** `mako-protocol::v774::entities` decodes `LpVec3` velocity, entity spawn/destroy/move/rotate/head/teleport/sync/velocity/passengers/attributes/effects/hurt/event, `PlayerInfoUpdate`/`Remove` (8 action bits including list order and hat), `OpenScreen`/`CloseContainer`/`AcknowledgeBlockChange`, and encodes `ContainerClick` (`HashedSlot`), `CloseContainer`, `Interact`, `PlayerAction`, `PlayerCommand`, `UseItemOn` and `UseItem`. `mako-protocol::v774::hud` covers player/disguised/deleted chat, serverbound chat/command envelopes and `ClientInformation`, boss bars, scoreboard/teams, titles, tab list, sounds, world border, ticking, events and difficulty. `mako-protocol::v774::slot` covers full 1.21.11 `Slot` items across all 104 data components (`0..=103`), container/cursor/player inventory/cooldown/equipment packets and `SetCreativeModeSlot`. `mako-protocol::v774::metadata` covers all 39 `EntityDataValue` serializers (`0..=38`), all 115 `Particle` variants (`0..=114`) and `SetEntityData`. `mako-world-v774` tracks entities (`metadata`, `equipment`, attributes, effects), `PlayerList`, `UiState` and `InventoryState` (`PLAYER_MENU_SLOTS`, open containers, cursor, cooldowns).
6. **Movement, then combat (foundation merged, oracle + difftests pending):** isolated crate `crates/mako-physics-v774` implements 65,536-entry Java-order sine math, `Aabb`, `Pose` (`Standing`, `Crouching`, `Swimming`, `FallFlying`, `SpinAttack`, `Sleeping`, `Dying`), 1.21.11 `PlayerAttributes`, `WorldCollider` + swept collision/step-up (`CollisionWorld`), `Player::tick` + `PlayerInput`/`MovePacket`/`ClientTickEnd`, and 1.21.11 combat (`AttackCooldown`, crits, sprint knockback, sweep, mace smash, spear kinetic bonus, shield cone, reach). Nothing uses it yet; it must pass a 1.21.11 Java oracle and `mako-difftest` suite bit for bit before the client uses it.
7. **Launcher and client wiring (7a downloader done, 7b client pending):** `mako-assets` resolves `default_root`, `version_jar_path`/`version_json_path`, `asset_index_for_version`, `blocks_report_path`, and `read_language_json`. `mako-launcher::download` fetches Mojang `version_manifest_v2.json`, version metadata, client jar, asset index, and deduplicated asset objects over HTTPS allowlisted Mojang hosts with SHA-1 verification and atomic replacement (`versions.rs` keeps `1.21.11` with `available: false` until Slice 6 and 7b finish). Slice 7b (2026-12-08): the block tile table now holds 4096 tiles (the packed vertex format has 12 bits per tile) and lives in a read-only storage buffer instead of a uniform buffer, so it no longer depends on the uniform size limit. `mako-client --game-version 1.21.11 --connect <host[:port]>` runs a headless 1.21.11 session (configuration, play entry, chunk batches, chat to the log) through `mako-protocol::v774`; it opens no window. Remaining: a windowed 1.21.11 game loop (world, mesher, physics and input wired into `App`), and enabling `1.21.11` in the launcher after gameplay verification.
8. **Secure chat and online servers (done):** `mako-auth::Auth::fetch_certificates` fetches Mojang RSA key pairs (`PlayerCertificates` with redacted `SecretBytes` private DER and RFC 3339 timestamps) from `POST /player/certificates`; `PlayerCertificates::to_chat_keys` converts the bundle into `v774::ChatKeys` (v2 signature → `key_signature`; `signature_v1` and `refresh_after_ms` stay on the auth side, the latter driving `needs_refresh_at` refresh decisions). `ConnectOptions.chat_keys` feeds `ConfiguredSession` → `PlaySession`: a `ChatSessionUpdate` is announced on Joined only when keys exist, expired keys are never announced and chat falls back to unsigned packets, and `PlaySession::needs_certificate_refresh`/`update_chat_keys` let a caller rotate keys mid-session (refetch through `fetch_certificates`, convert, call `update_chat_keys`). `mako-protocol::v774::chat_sign` implements `ChatSigner` (RSA-SHA256 signing for `ChatSessionUpdate`, `ChatMessage`, and `ChatCommandSigned` across chained message indices), `LastSeenTracker` (20-slot ring buffer, bitset, Java-compatible `compute_last_seen_checksum`, `ChatAck`), `SignatureCache`, and signature verification. Still open: no adapter produces real certificates yet — the client does not drive the v774 session, the `GameSession` launcher handoff does not carry certificates, and `fetch_certificates` has no caller outside tests.
9. **Integrated server (2026-12-08, first slice):** mako-integrated-server::v774 speaks the real 774 protocol in-process. FlatWorld stores the classic superflat layers (bedrock, 2 dirt, grass) in mako_world_v774::Sections and encodes Chunk Data (paletted containers, MOTION_BLOCKING and WORLD_SURFACE heightmaps, sky light from the column top). Session is a state machine over unframed packet payloads: handshake (774 only, status refused), Login Start to Login Success, Login Acknowledged, brand, feature flags and Known Packs, registry data (dimension type with min_y and height, one biome without data), Finish Configuration, then Login (creative), abilities, spawn, time, Synchronize Player Position, game event 13, chunk center and radius, and one chunk batch (nearest first, radius = the smaller of the server and the client view distance). Movement packets re-center the chunks (unload and load the edge). Player Action start-destroy and Use Item On change the world within 8 blocks, answer with Block Update and Acknowledge Block Change, and broadcast to every player. LocalServer runs it on a thread (50 ms tick, keep alive every 15 s) with a LocalConnection per client over crossbeam channels. Placing uses the held item: the session tracks the hotbar from Set Creative Mode Slot and Set Held Slot and maps the item id to a block state through ServerConfig::item_blocks (item_blocks() builds it from the item and block reports; without a map it places place_state). TcpHost is the opt-in friends host: it wraps LocalServer with framed TCP (offline mode, no encryption or compression), binds to 127.0.0.1 by default (HostConfig::lan(port) binds  .0.0.0) and turns away players beyond max_players (8). Missing: no Player Chat, entities, health, inventory or physics on the server; the registry set is only what our own client reads (a vanilla client would need every synchronized registry, and the dimension type fields are not checked against a real client); no saves; the server also answers the server list ping (version 774, motd, players online and max).

Client wiring (2026-12-08): mako-client --game-version 1.21.11 without --connect starts the in-process server (774_host.rs: reads the block and item reports from the player's install for the flat blocks and the item-to-block map, falls back to default ids) and joins it through 774_game over a TCP socket bound to 127.0.0.1 on a free port, so the game loop is the same as for a remote server. --host [--host-port <port>] [--lan] opens the same world on a fixed port (default 25565) for friends; --lan binds all interfaces. --connect still joins a remote server and cannot be combined with --host. Not in-process channels yet: mako-protocol::v774::PlaySession is bound to TcpStream, so a channel transport needs a transport trait there first.

## Movement difftest and how to record traces

The recorder is `tools/oracle-1211` (Fabric mod, Mojang mappings, runs the real 1.21.11 client from the player's own install; nothing from Minecraft is committed). Scenarios live in `crates/mako-difftest/scenarios/1.21.11` (15 movement scenarios plus `00_warmup`, which the first run needs because the client does not tick the player until the world has loaded, so its trace is not committed: walk, sprint jump, strafe and turns, sneak at an edge, ice, blue ice, soul sand, honey, slab step, cobweb, water, swim sprint, wall hits, fall). Traces go to `crates/mako-difftest/traces/1.21.11/<name>.json`.

The test is `crates/mako-difftest/tests/movement_1211.rs`:

- `scenarios_are_well_formed_and_run_on_the_rust_player` runs always. It parses every scenario and runs `mako-physics-v774` over it.
- `movement_matches_vanilla_1_21_11_tick_for_tick` runs on the traces recorded on 2026-12-08 (the real 1.21.11 client in CI, all 15 scenarios match bit for bit). It replays each scenario and compares, per tick, position, motion, yaw, pitch, eye height (raw bits), on-ground, sprinting, horizontal collision, pose, input bits, fall distance (when recorded) and the move and input packets the client would send.

How to record (needs Java 21 and a display; use Xvfb on Linux):

1. Option A, on GitHub: run the `Oracle traces` workflow (`oracle: oracle-1211`, `scenarios: crates/mako-difftest/scenarios/1.21.11`). Download the artifact.
2. Option B, local: `cd tools/oracle-1211 && ./gradlew --no-daemon runClient -PoracleScenarios=<abs path to the scenarios folder> -PoracleOut=<abs path to crates/mako-difftest/traces/1.21.11>`.
3. Check that the log has no `[mako-oracle] FAILED` line and that one JSON file per scenario was written (the first, `warmup.json`, is thrown away).
4. Copy the traces except `warmup.json`, run `cargo test -p mako-difftest --test movement_1211`, and fix `mako-physics-v774` where it differs. Never edit a trace by hand.

The test world maps block names to physics by hand (stone, air, water, lava, cobweb, ice, packed ice, blue ice, soul sand, honey, slime, stone slab). A scenario with another block fails loudly until the map is extended. Combat, elytra, riptide and vehicles have no scenarios yet.

## Decision: separate world for 1.21.11 (2026-11-20)

The founder asked for a separate place for the 1.21.11 world and left the details to the agent. Chosen: option B for now.

- New crate `crates/mako-world-v774` holds the 1.21.11 world: block state ids as plain `u32`, per-dimension minimum y and height, sections stored as one value when uniform, else a palette with one byte per block (or full ids past 256 states).
- `mako-world`, `mako-physics` and the 1.8.9 mesher stay unchanged, so the 1.8.9 closed beta (early December 2026) carries no risk from this work.
- Cost, as before: the renderer, physics and features that read the world will need a second path for 1.21.11. When 1.21.11 is playable, merging both worlds (old option A) is decided again with real numbers.

## Not verified yet

- Packet order at the start of the configuration state (brand, client information, known packs) is written from public descriptions. It must be compared with a real client capture, ideally in the oracle, before it counts as vanilla.
- Everything in this plan about play packets is from general knowledge and must be checked against the public tables when each slice starts.
