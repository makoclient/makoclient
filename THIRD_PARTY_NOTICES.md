# Third-party notices

## Tauri

The launcher uses Tauri 2, tauri-build and tauri-plugin-single-instance, licensed under MIT OR Apache-2.0. Their license texts are retained in `launcher/licenses/TAURI-MIT.txt` and `launcher/licenses/TAURI-APACHE-2.0.txt`.

Source and license: https://github.com/tauri-apps/tauri

Rust dependency versions and transitive dependencies are recorded in `Cargo.lock`; `cargo deny` checks their licenses and advisories. No source code from Minecraft or other client projects is incorporated in the launcher.

## Audio libraries

`mako-audio` uses cpal (Apache-2.0) for audio output and lewton (MIT OR Apache-2.0) for Ogg Vorbis decoding, plus crossbeam-queue (MIT OR Apache-2.0). No sound files are shipped; all sounds are read at runtime from the player's own Minecraft install.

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
