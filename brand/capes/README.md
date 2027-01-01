# Reward capes

| Cape | Intended recipient | In-game texture (64 × 32) | HD artwork |
| --- | --- | --- | --- |
| Mako Beta (bug reporter) | Players who report a bug (claim code) | [Beta](../../crates/mako-client/assets/capes/mako-beta.png) | [Waves, 600 × 960](bug-reporter/cape-waves.png), [animated](bug-reporter/cape-waves.gif) |
| Pizza Orbit | M00nNeo only, who chose the design (claim code) | [Pizza Orbit](../../crates/mako-client/assets/capes/pizza-orbit.png) | [600 × 960](pizza-orbit/cape.png), [animated](pizza-orbit/cape.gif) |
| Ember Crown | One friend of the founder (private: not in the Store or the Locker until claimed; claim code only) | [Ember Crown](../../crates/mako-client/assets/capes/ember-crown.png) | [Source, 512 × 256 (the texture at 8×)](ember-crown/source-512x256.png) |

The Contributor cape is not in this folder. The server delivers it, and we give it by hand to people who contribute.

The client draws the back of a cape on a 10 × 16 pixel face. Own capes can also ship an HD animated front face: `tools/cape-frames.py` turns the animated preview into the frame grid the client uses (`crates/mako-client/assets/capes/*-hd.png`). A cape with HD art is never drawn with its small picture: until the HD art is ready, a tile is empty and a player wears no cape.

- Lists (Locker and Store) show a still first frame. There is room for 48 faces on screen at once (6.6 MiB of GPU memory).
- Players and previews show the animation. There is room for 13 different HD capes in view at once, in the band of the entity sheet that both versions read, so this takes no extra GPU memory. A 14th is not drawn until a place is free.
- The frames of the animated capes are kept in memory up to 48 MiB; a cape that would go past that shows its first frame only.

## Adding a cape without a client update

The capes above are built into the client. New capes are published to the cape catalog on `https://api.makoclient.com/cosmetics/catalog.json`; the game loads it at every start and caches it for offline starts. A catalog cape with the item id of a built-in cape replaces the built-in art.

1. Make a folder with three files:
   - `cape.json`:

     ```json
     {
       "item": "night_sky",
       "label": "Night Sky",
       "hint": "Designed by a creator",
       "locked": "Ask the creator for a code",
       "about": "Stars over a quiet sea. Made by a creator for their viewers.",
       "order": 40,
       "category": "cape",
       "tags": ["animated", "hd", "limited"],
       "added": "2026-12-04",
       "creator": "night_creator",
       "collection": "winter_2026",
       "source": "coins",
       "price_coins": 1200
     }
     ```

     `item` is the id the backend grants (1 to 64 characters of `a-z`, `0-9` and `_`). `label` is at most 40 characters, `hint` and `locked` 120, `about` 600. `order` sorts the Locker and Store (built-in capes use 10, 20, ...; the default is 1000). The Store names the item "`label` cape".

     The Store fields are all optional. `category` is `cape` or `hat` (hats are 3D models, see [../cosmetics/hats/README.md](../cosmetics/hats/README.md); other model categories reuse the same format later). `tags` are up to 16 ids such as `animated`, `hd`, `limited`, a season or colours. `added` is a `YYYY-MM-DD` date. `creator` and `collection` are ids from the creator and collection lists below, or `null`. `source` is `code` (default, claim code only), `coins`, `free` or `private` (shown only to players who own it); `price_coins` is a whole number of Mako Coins when `source` is `coins` and `null` otherwise. A normal cape costs about 1000 coins, an HD animated one 1200 to 1500. Mako Beta, Contributor and Pizza Orbit stay code only (`price_coins` null). The catalog only carries the price: balances and buying are in the backend.
   - `texture.png`: the 64 × 32 cape texture (at most 64 KiB).
   - `hd.png` (optional): the HD frame grid from `python3 tools/cape-frames.py cape.gif hd.png` (150 × 240 frames, at most 256 frames and 8 MiB). The script writes the frame time into the PNG as `frame_ms`; pass `-FrameMs` to override it.
2. Check it without uploading: `tools\publish-cosmetics.ps1 path\to\folder -DryRun`. This reads the live catalog and prints the new one.
3. Publish: `tools\publish-cosmetics.ps1 path\to\folder`. It uploads the PNGs to the R2 bucket `mako-cosmetics` as `cosmetics/files/<sha256>.png` and rewrites `cosmetics/catalog.json`. Running it again for the same item replaces that cape.
4. Make a claim code for the item (`services/account-worker/tools/codes.mjs` in the private backend).

Remove a cape from the catalog with `tools\publish-cosmetics.ps1 -Remove <item>`. Its files stay in R2.

### Collections and creators

The Store groups items into collections and shows creator pages. Both live in the same catalog.

- **Collection:** a folder with `collection.json` and an optional `banner.png` (at most 2048 × 1024 and 1 MiB). Publish with `tools\publish-cosmetics.ps1 -Collection path\to\folder [-DryRun]`, remove with `-RemoveCollection <id>`.

  ```json
  { "id": "winter_2026", "title": "Winter 2026", "subtitle": "Capes for the cold season", "items": ["night_sky"], "order": 10 }
  ```

  `title` is at most 60 characters, `subtitle` 120.
- **Creator:** a folder with `creator.json`, an optional `avatar.png` (at most 512 × 512 and 256 KiB) and an optional `banner.png` (as above). Publish with `-Creator path\to\folder [-DryRun]`, remove with `-RemoveCreator <id>`.

  ```json
  {
    "id": "night_creator",
    "name": "Night Creator",
    "links": { "youtube": "https://www.youtube.com/@example", "twitch": "https://www.twitch.tv/example" },
    "since": "2026-12-01",
    "items": ["night_sky"]
  }
  ```

  `name` is at most 40 characters. `links` may have `youtube`, `tiktok`, `twitch` and `discord`; each must be an `https` link on that platform's own domain (no port, no user name, at most 200 characters). The script and the client both reject other links.

Pictures are uploaded like cape files, named by their SHA-256. Ids are 1 to 64 characters of `a-z`, `0-9` and `_`.

One-time setup before the first publish: `npx wrangler login`, `npx wrangler r2 bucket create mako-cosmetics`, then the next `tools\publish-updates.ps1` deploys the `mako-updates` Worker with the R2 binding (`tools/updates-worker/wrangler.jsonc`). Until then the catalog address answers 404 and the game uses its built-in capes.

## Artwork

The bug reporter cape concept has [600 × 960 artwork](bug-reporter/cape.png), a [4.5-second animated preview](bug-reporter/cape.gif), and a [static 64 × 32 game texture](bug-reporter/texture.png). The wave variant has [600 × 960 artwork](bug-reporter/cape-waves.png), a [4.5-second animated preview](bug-reporter/cape-waves.gif), and a [static 64 × 32 game texture](bug-reporter/texture-waves.png).

Older artwork: [Beta concept](../concepts/beta-cape-concept.webp), [Invited concept](../concepts/invited-cape.webp), [HD](hd/).
