# Offline Accounts

A Mako mod for Minecraft 1.8.9 and 1.21.11. It adds offline player names to the game's account switcher.

- Pick or type a name. Your next server join uses it.
- One click goes back to your Microsoft account.
- Your saved names stay after a restart. Your settings, mods and keys do not change.

This mod works only in the Dev build of Mako (cargo feature `mako-client/dev`). Other builds ignore it. It is not published.

## Pack

1. Run `wasm-tools parse mod.wat -o mod.wasm`.
2. Zip `manifest.json`, `mod.wasm` and `icon.png` into `offline-accounts.mpk`.

## Install

Use one of these:

- On the Mods page, press "Add Mako mod (.mpk)" and pick `offline-accounts.mpk`.
- Or put `offline-accounts.mpk` in `%APPDATA%\mako-client\peakstone\add`.

## Limits

- Mako still needs a Microsoft account that owns Minecraft.
- Offline names only work on servers in offline mode. Other servers refuse them.
