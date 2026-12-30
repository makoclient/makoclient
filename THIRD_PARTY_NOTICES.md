# Third-party notices

## Tauri

The launcher uses Tauri 2, tauri-build and tauri-plugin-single-instance, licensed under MIT OR Apache-2.0. Their license texts are retained in `launcher/licenses/TAURI-MIT.txt` and `launcher/licenses/TAURI-APACHE-2.0.txt`.

Source and license: https://github.com/tauri-apps/tauri

Rust dependency versions and transitive dependencies are recorded in `Cargo.lock`; `cargo deny` checks their licenses and advisories. No source code from Minecraft or other client projects is incorporated in the launcher.

## Audio libraries

`mako-audio` uses cpal (Apache-2.0) for audio output and lewton (MIT OR Apache-2.0) for Ogg Vorbis decoding, plus crossbeam-queue (MIT OR Apache-2.0). No sound files are shipped; all sounds are read at runtime from the player's own Minecraft install. The Slint launcher reuses the same crate to play the click, hover and launch sounds that a `.makotheme` brings with it; the launcher ships no sounds either.

## Poppins

The self-hosted Poppins font files are distributed under the SIL Open Font License 1.1. The full notice is retained alongside the fonts in `launcher/assets/fonts/OFL.txt` and `web/assets/fonts/OFL.txt`.

## Tektur

The launcher brand font, Tektur (copyright 2023 The Tektur Project Authors, https://github.com/hyvyys/Tektur), is distributed under the SIL Open Font License 1.1 with no Reserved Font Name. The bundled file `launcher/assets/fonts/tektur-latin-variable.woff2` is the Latin subset of the variable font as packaged by Fontsource (`@fontsource-variable/tektur` 5.3.0). The full notice is retained in `launcher/assets/fonts/Tektur-OFL.txt`. The in-game wordmark uses `crates/mako-render/assets/fonts/Tektur-SemiBold.ttf`, a static instance of that file at weight 650 and width 100 made with fontTools; its notice is in `crates/mako-render/assets/fonts/Tektur-OFL.txt`. The Slint launcher uses `launcher/assets/fonts/Tektur-Variable.ttf`, `Poppins-Regular.ttf` and `Poppins-SemiBold.ttf`, unchanged from the upstream Google Fonts repository (`ofl/tektur`, `ofl/poppins`); their notices are the same `Tektur-OFL.txt` and `OFL.txt`.

The launcher artwork, logo and icons are our own.

## GitHub mark

The website's GitHub icon is the mark from Primer Octicons (copyright GitHub Inc., MIT License, https://github.com/primer/octicons), used only to link to our GitHub repository as GitHub's logo guidelines allow.

## Distribution logos

The Linux distribution logos on the download page (`web/download.html`) come from Simple Icons 16.39.0 (https://simpleicons.org, CC0-1.0). The logos are trademarks of their owners and are shown only to say which systems Mako runs on. The Windows mark on that page is our own drawing of four squares.

The Rust logo on the home page is from the same Simple Icons release (CC0-1.0); Rust and the Rust logo are trademarks of the Rust Foundation, shown only to say Mako is written in Rust. The Discord logo in the website's navigation is from the same release (CC0-1.0) and links to our Discord server; it is a trademark of Discord Inc.

## tauri-plugin-updater

`mako-launcher-core::update_feed` follows the behaviour of `tauri-plugin-updater` 2.14 (MIT OR Apache-2.0, https://github.com/tauri-apps/plugins-workspace): the manifest shape, the platform key order, the NSIS arguments for the passive install mode and the quoting of the restart arguments (adapted from the Rust standard library, MIT OR Apache-2.0). The code is our own rewrite on `reqwest` and `minisign-verify`. Copyright (c) 2019-present Tauri Programme within The Commons Conservancy; the license texts are retained in `launcher/licenses/TAURI-MIT.txt` and `launcher/licenses/TAURI-APACHE-2.0.txt`.

## minecraft-data

Packet ids and field layouts for the 1.21.11 (protocol 774) codecs in `mako-protocol::v774` are checked against minecraft-data `pc/1.21.11/protocol.json` (MIT License, https://github.com/PrismarineJS/minecraft-data). The file is data-only reference material read outside the repository. Two tables are incorporated (Copyright (c) 2015 PrismarineJS, MIT License): the entity hitbox widths and heights in `crates/mako-world-v774/src/sizes.rs` come from minecraft-data `pc/1.21.11/entities.json`, and the hardness of the blocks in `crates/mako-physics-v774/src/dig_table.rs` from `pc/1.21.11/blocks.json`. No minecraft-data code is incorporated. Field semantics that the data leaves ambiguous are cross-checked against the public Minecraft Wiki protocol documentation.

## cubiomes

The 1.21.11 world generator in `crates/mako-integrated-server/src/v774/worldgen/` follows algorithms from cubiomes (copyright 2020 Cubitect, MIT License, https://github.com/Cubitect/cubiomes, commit e61f905): the Xoroshiro128++ seeding and bounded integers (`rng.h`), the permutation setup, sampling and octave setup of the Perlin noises (`noise.c`), the per-name seeding, spline evaluation and blended noise (`biomenoise.c`), the climate quantizing and biome distance with its tie rule (`biomenoise.c` `sampleBiomeNoise`, `get_np_dist`, `get_resulting_node`), the per-block biome zoom (`layers.c` `getVoronoiSHA`, `voronoiAccess3D`), and in `decorate/random.rs` the Java-style Xoroshiro draws (`rng.h`), the population seed (`finders.c`) and the 2D simplex noise (`noise.c`). The test tables `worldgen/testdata/cubiomes_climate.txt`, `cubiomes_zoom.txt`, `cubiomes_lookup.txt` and `cubiomes_biomes.txt` were printed by cubiomes. No game code or game data is included; the worldgen JSON is read at runtime from the player's own jar.

MIT License: Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions: The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
