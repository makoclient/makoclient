# Security

Security is a core promise. It is designed in from the start, not added later.

## Threats

What attackers in the Minecraft scene really go after:

| Threat | Example |
| --- | --- |
| Token theft | A fake mod or "client" sends the token to an attacker, who then plays as the victim. |
| Fake installer | Someone spreads a "Mako Client" with malware (RAT). |
| Hijacked update | An attacker pushes a fake update. |
| Malicious mod | A store mod steals tokens or files. |
| Malicious server | A server sends broken packets to crash or take over the client. |
| Backend breach | Someone steals the database. |
| Payment fraud | Stolen cards, chargebacks. |

## Tokens

- Refresh token only in the **OS keychain** (`keyring` crate):
  - Windows: Credential Manager,
  - Linux: Secret Service (GNOME Keyring, KWallet),
  - macOS: Keychain.
- One exception on Windows: if the Credential Manager takes no more entries, the refresh token goes into a file that Windows encrypts for the signed-in Windows user (DPAPI).
- Minecraft access token only in memory, never on disk.
- Never in logs, crash reports or URLs.
- Logout deletes tokens from the keychain.

### How the launcher handles them (2026-11-12)

- Only Microsoft refresh tokens are stored, one keychain item per Minecraft profile: service `eu.makomc.launcher`, item `microsoft-refresh-token.<profile UUID>`. Windows Credential Manager takes at most 2560 bytes per item, so a longer token is split into `microsoft-refresh-token.<UUID>.1`, `.2` … (2048 bytes each, at most 8). Each refresh rotates it; the new one replaces the old pieces. Removing an account deletes all its pieces. A refused refresh (`invalid_grant`) deletes them and drops the account from the list. The list itself (`accounts.json` in the launcher config folder) holds only UUID, name and which account is active, never a token. At most 8 accounts. The old single item `microsoft-refresh-token` is migrated on the next start: the launcher refreshes it, stores the new token under the profile UUID and deletes the old item.
- The Windows Credential Manager has a limit for all programs together. When it is full, every write fails with error 8, on some computers because other programs left hundreds of entries. Then the launcher writes the same items as files into `sign-in` in its config folder, one per item, encrypted with `CryptProtectData`. Only the same Windows user can decrypt them, and the item name is part of the encryption, so a file can't be used for another account. The launcher tries the Credential Manager first on every write and deletes the file once that works. Other programs of the same Windows user can decrypt such a file, as they can also read the Credential Manager. Without either place the launcher says that the sign-in was not saved.
- Microsoft access token, Xbox tokens, XSTS token and the Minecraft access token live only in memory (`mako_auth::Secret`: wiped on drop, `Debug` and `Display` print `<redacted>`). Error messages are fixed texts and never contain response bodies.
- The webview never sees a token. It gets the name, UUID, the device code and an 8×8 head image (a `data:` URL made in Rust, so the CSP stays closed).
- The launcher passes the session to `mako-client --session-from-stdin` as one JSON line with the name, UUID and access token. It keeps stdin open for the account channel when the game signals support. Without that signal, it closes stdin after a short timeout so older builds can finish reading the session. Command lines and environment variables can be read by other processes of the user (on Linux `/proc/<pid>/cmdline` by every user), a pipe only by the two processes. The game reads at most 32 KiB, validates name, UUID and token, and keeps the token in memory.
- Account channel (in-game account switcher): the same stdin pipe and the game's stdout carry one JSON line per message. The game asks `{"type":"accounts","id"}` or `{"type":"switch","id","uuid"}`; requests never hold a token. The launcher answers with the account list (UUID, name, active, at most 8) or with a fresh session for the chosen account, refreshed from that account's keychain item, as `{"type":"session","id","session"}`. Every line is limited to 32 KiB and validated; serialized lines are wiped from memory after writing. The refresh token never leaves the launcher. Game stdout lines that are not requests go to the client log through the usual redaction. The game logs only names and ids; tests run the channel under a logger that fails on any token-shaped line. Account changes (add, remove) happen only in the launcher; removing an account deletes all its keychain pieces.
- The game sends the token only to `sessionserver.mojang.com` (session join for online-mode servers). The launcher sends tokens only to `login.microsoftonline.com`, `user.auth.xboxlive.com`, `xsts.auth.xboxlive.com` and `api.minecraftservices.com`. All over HTTPS with the platform TLS, no redirects followed, replies limited to 256 KiB.
- Tests use local mock servers only.

## Login to our backend

Our backend **never** receives a Microsoft or Minecraft token.

Flow (the same trick Minecraft servers use):
1. The backend sends the client a random server ID.
2. The client tells Mojang "I am joining" with that ID (`sessionserver.mojang.com/session/minecraft/join`).
3. The backend asks Mojang whether the player really joined (`hasJoined`).
4. Mojang confirms → the backend knows who the player is. It issues its own short-lived token for our backend only.

Marketing: "We never see your password or your token."

## Updates

- Every update is **signed** (minisign / Ed25519 signatures, the same for the Tauri launcher and the Slint one). The public key is compiled into the launcher; the update is checked against it before it is kept.
- The Windows private key stays offline: in a password manager, never in the repo, on a server or in CI. Losing it means players must reinstall by hand. Linux updates have a separate key (since 2026-12-02) that lives only as a GitHub Actions secret in the `linux-release` environment, usable only by `v*` tags, so CI can sign the AppImages; it cannot sign a Windows update, and a takeover of the GitHub account could sign a Linux update, so the account needs 2FA. Details: [launcher.md](launcher.md#linux-self-update-2026-12-02). Setup and rollback: [launcher.md](launcher.md#updates-2026-11-10).
- HTTPS only. A plain `http` endpoint is refused by the launcher and by the plugin in release builds. Only a local test build (config override that is never shipped) allows it.
- The client rejects updates without a valid signature. The signature also names the version it was made for (`requireSignedVersion`), so a tampered `latest.json` cannot pair a new version number with an older signed build. Older or equal versions are never installed.
- The request carries only the target, the CPU architecture and the current version, in the URL. No player name, UUID, machine id or token.
- Nothing is installed while the game runs. The player starts the install ("Restart to update").
- Delta updates (Windows NSIS install): `latest.json` links a per-file list (`files-<target>.json`) signed with the same key. The launcher checks that signature before reading the list, requires the list's version and target to match the offered update, rejects unsafe or duplicate paths and non-https URLs, and checks every downloaded file against the signed size and SHA-256 before it is staged. Staged files are checked again just before the swap. Files are swapped by rename with a backup and a journal, so a failed swap, a crash mid-swap or a start that never completes is rolled back. Any delta failure falls back to the full signed installer. Details: [launcher.md](launcher.md#delta-updates-2026-11-23).
- Rollback: publish the last good build again under a new, higher version number.

## Code signing

- **Windows:** a code-signing certificate. Without it, SmartScreen and antiviruses warn about an unknown `.exe`. Reputation grows with downloads.
  - Price and availability: to check (roughly 100–400 EUR/year, or Azure Trusted Signing).
  - Issued to an adult or a company, so to the founder's father.
- **Linux:** sign the AppImage (GPG) and publish SHA-256 checksums.
- **macOS:** Apple Developer account + notarization (later).
- One official download source: the Mako website. Repeat it in videos: "only download from makoclient.com".

## Mods: WASM sandbox (proposal)

Native mods (like Horizon's `.hnmod`) are normal programs with full access to the PC. They can steal tokens. So:

- Mods run in a **WASM sandbox** (`wasmtime`).
- A mod sees only what we allow (HUD, input, game state).
- No access to files, network or tokens.
- Store mods are signed and reviewed.

Marketing: "A mod can never steal your account."

## Protection against malicious servers

- Rust protects memory, but still:
  - limits on packet size, NBT depth and string length,
  - fuzzing of packet decoders (`cargo-fuzz`),
  - `unsafe` only in small, reviewed modules.

## Guests of an open world (1.21.11)

"Start LAN World" opens a port that everybody in the same network can reach. What the host does with who comes (#1306) is what the real 1.21.11 client does, recorded in `scenarios/1.21.11-lan-guests`:

- The host asks every guest for encryption, with a key pair that is made anew for each world, and asks Mojang (`hasJoined`) which account the guest has. The guest gets the ID and the skin from Mojang's answer. The ID its own game sends is never used.
- **A guest whom Mojang does not know gets in too.** That is so in the real game: without an account, with a wrong one, and also when Mojang does not answer within 5 seconds. Such a guest gets an ID made from the name it gave.
- What is saved for a guest with an account belongs to that account. Nobody else gets it, also not under the same name.
- What is saved for a guest without an account belongs to whoever gives that name. **This is the risk that stays:** in a network with people you do not trust, a name alone says nothing, and a guest without an account can lose their items to another one. A world is open only after a click, and only until it is closed.
- Nobody gets in under the name or with the account of the player whose world it is.
- Items that guests left in a world before guests were checked (development builds of December 2026) were saved by name only, so nobody can say whose they are. Nobody gets them. The files stay in the world's `players` folder, and the log names the file when a guest of that name joins.
- A guest has 30 seconds to say who it is. At most 32 guests do that at the same time, at most 8 of them from one address. Each has a thread of its own, so a slow or silent guest, or a session service that hangs, does not hold up the game or the other guests.
- What a guest writes reaches the others only as text: at most 256 characters, and the few characters nobody can type in the game (`§`, line breaks and other control characters) send the guest away. So does writing too fast: about ten lines or commands at once, or two a second for ten seconds. Both are what the real host does (runs 52818416406 and 52818421797). The player whose world it is, and guests who may use commands, can write as fast as they like, as there.
- How a guest looks reaches the others only as what the host knows: a guest names a slot, a pose or a swing, never the packet the others get. A stack a guest holds up can carry a lot (names, lore, books), so one over 64 KiB is shown to the others without all that, and is told only when it changes, at most once a tick. Swings are told at most five in a tick and then not for three ticks. The host tells poses by itself, from where the player stands, once a tick.
- In Creative a guest makes items out of nothing, as in the real game, but none that the game does not know, none above the item's stack limit and none over 512 KiB. The slot then keeps what it held. A stack on the ground goes to everybody in one packet, and a packet holds at most 2 MiB. A window that would not fit shows its largest stacks (over 16 KiB) without their data; the stacks themselves stay as they are. A packet that is still too large is left out and logged; before, it ended the game of the player whose world it is, and again at every start.
- The host's own skin comes from Mojang with its signature, as its game got it, and is asked for only when the first guest is in.
- The host does not check chat signatures and hands none on. A line always carries the account the guest joined with, so nobody can write in the name of another. The real client shows a grey bar beside a line without a signature, so a guest sees it beside every line (run 52824022613).
- `--host --lan` on the command line, a flat world for development that is not saved, does not check its guests.

## Backend

- Our own server at OVH in France, behind Cloudflare. Players reach it only over HTTPS.
- Minimal data (GDPR); the full list is in [data-we-send.md](data-we-send.md). No passwords (login is through Microsoft).
- No IP addresses in logs or in the database.
- One database backup a day, deleted after about two weeks.
- Rate limiting against spam and attacks.
- We never see card data; Stripe handles it.

## Process

- `cargo audit` and `cargo deny` in CI (known vulnerabilities in dependencies).
- `security.txt` and an e-mail for reporting bugs.
- Bug bounty paid in cosmetics.
- Crash reports and usage statistics go to our own server, `api.makoclient.com` (rows deleted after 90 days). No third party, no IP address, no player name, account, server address or chat is stored.
  - Crash reports are sent automatically (founder decision 2026-11-18) and can be turned off in the launcher settings (`--no-crash-reports`). They carry the client version, OS, graphics card, the panic message, location and backtrace with tokens, the home folder and the user name removed, and no install id. A run that ends without a clean exit or a panic report (native or driver crash, kill) sends an "unexpected exit" report with no text.
  - The local crash report (`<config>/crash-reports/crash-<time>-client.txt`) is for the player and is never uploaded as a file. It adds the git commit, the graphics card and the last 200 client log lines. Each log line passes the token redaction, the text after "connecting to" and that server's address in every later line are replaced by `<server>` (the join code names the server, so text from a server cannot push it out; a server the player is transferred to counts too), and every IPv4 address by `<ip>`. Home folder and user name are replaced as for the telemetry text, and the report is cut to a fixed size. Panics on every thread and a lost graphics device write a report. The launcher offers to open or copy it after a crash.
  - Usage statistics and benchmark results only after consent: the launcher asks once ("Allow" or "No thanks", nothing pre-selected, "Allow" highlighted) and passes `--analytics` (founder decision 2026-11-19). A session summary holds a random install id, client and game version, the exact OS (Windows build and edition, macOS version, Linux distribution, version, kernel, desktop and display server), graphics card, play time in a single-player world and on a server, average FPS, 1 % low, the settings that affect speed, slow frame counts by cause, render distance and resolution (message version 2, 2026-12-11). Turning it off deletes the install id and queued summaries.
  - The client keeps a small outbox (`<config>/telemetry/outbox`, at most 50 files) and sends it on the next start. Debug and Dev builds never send.
- The website loads no third-party scripts, fonts or trackers.
- The Discord bot runs on the same server. What it stores is row 9 in [data-we-send.md](data-we-send.md).
- Benchmark results go to our own server, `api.makoclient.com`. Only with the usage statistics consent above (`--analytics`); with consent each finished run is sent automatically, with no second question. Without consent nothing is sent. See the next section.

## Benchmark results

Issue #292. The client sends one result per finished benchmark run to `https://api.makoclient.com/v1/result` when the player has allowed usage statistics and benchmark results (founder decision 2026-11-19). A run without GPU timing, full view time, RAM size or refresh rate is not sent. Dev and debug builds never send. The hidden start (`Ctrl+Shift+B` on the Play page) is still not built.

- Sent: client version, OS name, CPU name and core count, RAM size, GPU name and driver, resolution, refresh rate, and the run results (FPS average, 1 % and 0.1 % lows, p99 and worst frame time, GPU ms, full view load time, render distance, run label `benchmark`). No nickname is sent yet.
- Stored: a random result id, the receive time (Unix seconds), those fields, and the runs as JSON text.
- Not stored: IP address, user agent, referrer, cookies or any other header, account name, Minecraft UUID, token, hardware ID or install id. The IP address is used only as the key of an in-memory rate limit (5 requests per minute), never written anywhere.
- Request bodies are never logged.
- The server drops fields it does not know and refuses missing fields and wrong types or ranges.
- Results are deleted after 90 days.
