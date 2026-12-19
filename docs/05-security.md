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
- Minecraft access token only in memory, never on disk.
- Never in logs, crash reports or URLs.
- Logout deletes tokens from the keychain.

### How the launcher handles them (2026-11-12)

- Only Microsoft refresh tokens are stored, one keychain item per Minecraft profile: service `eu.makomc.launcher`, item `microsoft-refresh-token.<profile UUID>`. Windows Credential Manager takes at most 2560 bytes per item, so a longer token is split into `microsoft-refresh-token.<UUID>.1`, `.2` … (2048 bytes each, at most 8). Each refresh rotates it; the new one replaces the old pieces. Removing an account deletes all its pieces. A refused refresh (`invalid_grant`) deletes them and drops the account from the list. The list itself (`accounts.json` in the launcher config folder) holds only UUID, name and which account is active, never a token. At most 8 accounts. The old single item `microsoft-refresh-token` is migrated on the next start: the launcher refreshes it, stores the new token under the profile UUID and deletes the old item.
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

- Every update is **signed** (the Tauri updater uses minisign / Ed25519 signatures). The public key is compiled into the launcher; the update is checked against it before it is kept.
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

## Backend

- Hosted in the EU (for example Hetzner). TLS everywhere.
- Minimal data (GDPR): Minecraft UUID, name, friends, purchases. No passwords (login is through Microsoft).
- IP addresses in logs only for a short time (for example 14 days).
- Encrypted database backups.
- Rate limiting against spam and attacks.
- We never see card data; Stripe handles it.

## Process

- `cargo audit` and `cargo deny` in CI (known vulnerabilities in dependencies).
- `security.txt` and an e-mail for reporting bugs.
- Bug bounty paid in cosmetics.
- Crash reports and usage statistics go to our own Worker, `telemetry.makoclient.com` (`services/telemetry-worker`, Cloudflare D1, rows deleted after 90 days). No third party, no IP address, no player name, account, server address or chat is stored.
  - Crash reports are sent automatically (founder decision 2026-11-18) and can be turned off in the launcher settings (`--no-crash-reports`). They carry the client version, OS, graphics card, the panic message, location and backtrace with tokens, the home folder and the user name removed, and no install id. A run that ends without a clean exit or a panic report (native or driver crash, kill) sends an "unexpected exit" report with no text.
  - The local crash report (`<config>/crash-reports/crash-<time>-client.txt`) is for the player and is never uploaded as a file. It adds the git commit, the graphics card and the last 200 client log lines. Each log line passes the token redaction, the text after "connecting to" is replaced by `<server>` and every IPv4 address by `<ip>`. Home folder and user name are replaced as for the telemetry text, and the report is cut to a fixed size. Panics on every thread and a lost graphics device write a report. The launcher offers to open or copy it after a crash.
  - Usage statistics and benchmark results only after consent: the launcher asks once ("Allow" or "No thanks", nothing pre-selected, "Allow" highlighted) and passes `--analytics` (founder decision 2026-11-19). A session summary holds a random install id, client and game version, the exact OS (Windows build and edition, macOS version, Linux distribution, version, kernel, desktop and display server), graphics card, play time in a single-player world and on a server, average FPS, 1 % low, the settings that affect speed, slow frame counts by cause, render distance and resolution (message version 2, 2026-12-11). Turning it off deletes the install id and queued summaries.
  - The client keeps a small outbox (`<config>/telemetry/outbox`, at most 50 files) and sends it on the next start. Debug and Dev builds never send.
- The website loads no third-party scripts, fonts or trackers.
- The Discord bot (`services/discord-worker` in `Jan1k1/mako-backend`, Cloudflare D1 `mako-discord`) stores only the Discord IDs of giveaway entries and the state of invite jobs; no email, no IP address, no names. The beta waitlist was closed on 2026-11-29 (`WAITLIST_CLOSED`) and its rows were deleted. The bot token is a Worker secret (`DISCORD_TOKEN`); every request is checked with the Ed25519 signature; the bot has only Manage Roles.
- Benchmark results go to our own Worker, `bench.makoclient.com` (`services/bench-worker`, D1 `mako-bench-eu` in the EU). Only with the usage statistics consent above (`--analytics`); with consent each finished run is sent automatically, with no second question. Without consent nothing is sent. See the next section.

## Benchmark results

Issue #292. The client sends one result per finished benchmark run to `https://bench.makoclient.com/v1/result` when the player has allowed usage statistics and benchmark results (founder decision 2026-11-19). A run without GPU timing, full view time, RAM size or refresh rate is not sent. Dev and debug builds never send. The hidden start (`Ctrl+Shift+B` on the Play page) is still not built.

- Sent: client version, OS name, CPU name and core count, RAM size, GPU name and driver, resolution, refresh rate, and the run results (FPS average, 1 % and 0.1 % lows, p99 and worst frame time, GPU ms, full view load time, render distance, run label `benchmark`). No nickname is sent yet.
- Stored: a random result id, the receive time (Unix seconds), those fields, and the runs as JSON text.
- Not stored: IP address, user agent, referrer, cookies or any other header, account name, Minecraft UUID, token, hardware ID or install id. The IP address is used only as the key of an in-memory rate limit (5 requests per minute), never written anywhere.
- Workers Logs are off for this Worker. Request bodies are never logged.
- The Worker refuses bodies over 8 KiB, unknown or missing fields and wrong types or ranges (400), and any content type except `application/json` (415). It sends no CORS headers, so browsers from other sites cannot post.
- Rows stay until the founder deletes them. No automatic deletion yet; add one before the results are shown publicly, and say so in this section.
