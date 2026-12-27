# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/) and
versions follow [Semantic Versioning](https://semver.org/). Detailed notes for each build are on the
[Releases](https://github.com/Isllanrx/Bullet/releases) page.

## [Unreleased]

Notes for the build being tested are on its pre-release on the [Releases](https://github.com/Isllanrx/Bullet/releases) page.

## [1.30] — 2026-12-24

### Fixed

- The skin loads on the first attempt on a slow drive.
- A large custom skin no longer takes the room the champion's base data needs.
- A skin is generated from the installed game before an old library package is used.
- In lobby-pick modes, the skin armed in the lobby survives the short champion select.
- The in-client **Join** button joins the party, and picks survive a reconnect.

### Changed

- The GitHub star is checked every five days instead of on every start.

## [1.29] — 2026-12-23

### Added

- Party badge in the in-client panel.

### Changed

- The permission prompt is asked once.

## [1.28] — 2026-12-23

### Changed

- Bullet's window and the in-client panel follow the League client's design.

## [1.27] — 2026-12-23

### Fixed

- The game folder seen while the game was running is remembered, so the next start prepares the game files.

## [1.26] — 2026-12-23

### Fixed

- Arming no longer reads the original game archives again; they are read ahead after startup.
- TFT picks work with nothing equipped.
- The in-client panel fits the window.

## [1.25] — 2026-12-22

### Added

- TFT cosmetics reach the match, and more tools are available inside the client.

### Fixed

- An abandoned arm no longer leaves game files prepared.

### Changed

- The LTK patcher path is no longer part of the released build.
- The license is now [MITNC-1.0](LICENSE).

## [1.24] — 2026-12-19

### Fixed

- Skins written into the game's archives work, and the original bytes are restored during the match.
- A damaged prepared copy of a game file is repaired instead of blocking every skin.

## [1.23] — 2026-12-16

### Added

- The default log is enough to diagnose a failure.

### Changed

- The first skin after champion select is armed sooner.
- The README warned at this release that Bullet was not functional.

## [1.22] — 2026-12-15

### Added

- The installer offers all 25 languages Bullet supports and starts Bullet in the chosen one.

### Fixed

- The installer no longer hangs on "Installing the injector", which also blocked the PowerShell install and the
  self-update to 1.21.
- The PowerShell install works on PCs that have `gpg` on `PATH`.
- The update question no longer promises a Windows prompt that never appears; an offline update check is retried
  after 15 minutes.
- Setup refuses Windows older than 10.

## [1.21] — 2026-12-15

### Added

- TFT tacticians, booms, portals and arenas.
- Map-aware sound and voice-over, and the skin name on the loading screen in every language.

### Fixed

- The skin applies on the first try, and reconnecting arms it again after a skin change.
- Elementalist Lux keeps her voice lines and cycles forms with `Ctrl+5`; multi-form skins load whole.
- Skins work on the Tencent (WeGame) client and other non-English clients.
- The League client no longer stutters while opening or in the lobby.

### Security

- Party mode rejects replayed messages; the relay limits join time and connections per address.

## [1.20] — 2026-12-13

### Fixed

- Support for the Tencent (WeGame) League client.

## [1.19] — 2026-12-13

### Fixed

- A skin whose borrowed file names differ in length now loads.

## [1.18] — 2026-12-12

### Fixed

- The game archive that lends room to a skin is found under the name the game uses.

## [1.17] — 2026-12-12

### Added

- Skins are written into prepared copies of the game's own archives before the match.
- A new notice dialog, 25 interface languages, a reworked interface and a mods hub with ten categories.

### Changed

- More room is found for a skin, an oversized mesh is trimmed, and the game's archives are no longer all scanned.

## [1.16] — 2026-11-22

### Added

- Install from a Windows command line, and repair feedback in the interface.

### Fixed

- The Mod Manager installation is found in more places.

### Changed

- Bullet asks for administrator rights when it starts.

## [1.15] — 2026-11-21

### Added

- In-client interface.
- Identity cosmetics shared in party mode, and TFT cosmetics.
- macOS support.

### Fixed

- Exalted skins with several forms.

## [1.14] — 2026-11-20

### Changed

- The bridge to the Mod Manager injector moved to an optional private module.

## [1.13] — 2026-11-20

### Fixed

- Models of skins loaded as the default skin are rebuilt so their structure matches, and events of the source skin
  are cleaned.

## [1.12] — 2026-11-17

Includes 1.11, published only as a pre-release.

### Changed

- Releases ship without a code signature, and `install.ps1` no longer refuses an unsigned installer.
- Faster cold start on hard drives, a quieter match end and lighter `Ctrl+5` effects.

## [1.10] — 2026-11-17

### Added

- Bullet asks for a GitHub star on the repository before it starts.

### Changed

- Injection goes through the Mod Manager bridge.

### Fixed

- Skins numbered relative to the champion load correctly.

## [1.9] — 2026-10-22

Includes the changes tagged 1.7 and 1.8, which have no published release.

### Added

- First macOS build of the platform layer.

### Fixed

- Problems found by an audit of injection, injector installation, party mode and shutdown.
- Game data with eight-byte hash values is read.
- An injector that only serves Mod Manager is refused.

## [1.6] — 2026-10-21

### Added

- Friends in the same lobby share skins without a room code.
- The skin can be changed on the reconnect screen.

### Changed

- New control panel and one visual style in every window.

### Fixed

- Failures reach the log with their cause.
- A lost connection to the client is retried with increasing delay.

### Security

- A release must carry a signed checksum file.

## [1.5] — 2026-10-14

### Added

- Bullet asks to update and installs a release after verifying its signature.
- Install from a terminal with one command.
- The log names the injector build and reports a late hook.

### Fixed

- A teammate's pick no longer re-arms the injector.
- Party reconnection starts again with a short delay after a stable session.

## [1.4] — 2026-10-11

### Added

- Custom mods broken by a patch are repaired at startup: when a patch adds a skin and renames the files skins
  share (`<Champion>_Multi_Skins_*.bin`, or the older `DATA/<Champion>_Skins_*.bin`), each reference is pointed at
  its single successor in the installed game and the mod file is updated in place; the original is kept under
  `state\mod_originals`. Texture and mesh paths the patch renamed (a variant suffix such as
  `.SKINS_Yone_Skin74` dropped, or a `.dds`/`.tex` twin) are pointed at the file the game has now. The scan runs
  at background priority and waits while a champion select or match is running. A mod that cannot be fully
  matched is left untouched and left out, as before.
- Unpacked WAD folders inside a mod are now checked before injection, like packed ones.
- A tray notice and a **Custom mods** line in the control panel tell how many mods were adjusted or left out;
  **Restore original mods** in the panel puts the kept originals back (only for files that are still the
  repaired ones) and leaves those files unrewritten.
- `.modpkg` mods are checked at startup too, and the startup check reports asset formats (models, skeletons,
  animations, textures, sound banks) the installed game no longer uses.

### Fixed

- A skin form picked with `Ctrl+5` (such as one of Viego's Revenant swords) no longer goes back to the first
  form when the champion walks or casts, and its ability, basic attack and idle effects, part materials and
  gear-picked animations follow the form too (Viego Revenant, Diana, Katarina, Sett, Morgana and the other skins
  whose forms the game switches by gear).
- Skins whose forms each have their own model (Elementalist Lux's ten elements) now cycle with `Ctrl+5` too: the
  forms are merged into one model generated from the installed game, each with its own texture. A player who owns
  the skin in the same match keeps the original model.
- Switching form with `Ctrl+5` plays that form's own transformation (animation, effects, sound and voice line) when
  the skin has one, and ability sounds and voice lines follow the form on skins whose sounds change with the form.
- A skin generated once is reused while the game and Bullet are unchanged, so champion select no longer regenerates
  heavy skins (such as Spirit Blossom Morgana) and the patcher is ready before the game starts. Picking the same skin
  again while it is being generated waits for that generation instead of failing.
- A saved skin (pinned or last used) is no longer restored over a custom skin selected for the champion, and
  picking a custom skin drops a saved skin restored a moment before.
- `cargo xtask mod-audit`: runs that repair on copies of mods and checks each one entry by entry against the
  original and the installed game.

## [1.3] — 2026-10-06

### Added

- Skin selection in lobby-pick modes, with both champions armed together.
- Pin a skin per champion and group the presets in profiles.

### Changed

- Bullet's windows are drawn with Slint.
- The injector is trusted by its publisher's signature.
- The next version number is chosen by the release workflow.

### Fixed

- A crash with custom mods.
- Upgrading keeps the built overlay.

## [1.2.1] — 2026-10-02

First published build of the 1.2 changes.

### Changed

- The HUD indicators of skin forms are removed from generated skin data.

## [1.2] — 2026-09-30

### Added

- Control panel: click the tray icon for options, party, folders and a diagnostics list (injector, game,
  client, injector DLL deadline).
- A random skin is rolled when your champion locks in with none chosen (can be turned off in the panel).
- New version notice: a Windows notification and a download link in the panel when a new release is out.
  Nothing is downloaded or installed automatically; `BULLET_UPDATE_CHECK=0` turns the check off.
- Diagnostics for skin reports: every generated skin and overlay archive is recorded field by field, the match is
  followed through the game's local live data, and when a match ends the logs, records and the screenshots taken
  in that match (F12) are zipped into the logs folder. `Ctrl+Shift+B` marks a problem during a match without
  leaving the game. Nothing reads or writes the game's memory, and other players' names are never written.
- Skins with several forms (a sword per class, an outfit per stage) cycle them in game with `Ctrl+5`, when each
  form has a part of its own; the form's materials and lasting effects follow it.

### Fixed

- Every generated skin is consistent with the slot it takes: the skin names itself and its resources by the
  slot's keys, and a chroma loaded as the default skin no longer claims to be a chroma of another skin.
- Chromas keep their companions (Zoe's orbs, Syndra's spheres, Nasus's ultimate, Ivern's totem, Fizz's
  bait, Anivia's wall) even when the League client does not answer: the parent skin is read from the game.
- After creating a party, the control panel says "Party created" with the room count instead of the same
  line a joined room shows, so the disabled Create and Join buttons no longer look like a frozen window.
- Zed's shadow and the companions of 895 other skins (Shaco, Syndra, Taliyah, Yorick and more) now take the
  skin's look: files a map also holds are changed in the map too.
- Skins keep their own animations; the default skin's animation graph is no longer replaced.
- Chromas are loaded as the game loads its default skin.
- Orianna's ball and every other companion character follow the chosen skin.
- Every skin tier the client lists can be chosen (such as Immortalized Legend), and Rift Classic offers every
  Classic skin, including Wukong's.
- Champion names, forms and companions are read from your installed client instead of fixed tables.
- Opening Bullet a second time shows the control panel instead of a blocking message.
- Fallen God-King and God-King Garen spin with their own animation on E instead of standing still.
- The game is never hooked while it is already loading (that could crash it); the skin loads on the reconnect
  instead.
- The first champion select after a patch no longer waits for the champion's files to be scanned: every champion
  is indexed in the background once per patch, and simultaneous builds share one scan.
- Chroma previews no longer hold the selection: they are fetched together as soon as the champion's list opens,
  and a click on a skin is taken at once even while previews are still arriving.
- Clicking Create several times while a party window was open no longer opens several rooms and windows.
- The first champion select after a patch no longer freezes the selection window while a map archive is
  prepared.

### Security

- The released `bullet.exe` links the C runtime statically again (it needed the Visual C++ runtime installed)
  and no longer carries paths of the machine that built it; its PE checksum is set.
- Bullet no longer suspends the game or asks for the debug privilege.
- Bullet refuses to start without the audited injector and says where to put it.
- Hardened the game file parsers against malformed data found by fuzzing.
- The installer's version details are complete, and releases are code-signed once signing is enabled.

## [1.1] — 2026-09-28

### Added

- Chroma preview when hovering a chroma in the selection window.
- The selection window can be resized from its corner; wide windows show skins in columns.
- Optional automatic match accept, toggled from the tray (off by default).

### Fixed

- Legendary and mythic skins keep their own animations and effects (for example God-King Garen's E).
- The search box in the selection window receives typing again, and search ignores accents.
- The About window no longer cuts its subtitle or shows an empty item, and can be resized.

### Security

- Releases ship the provenance bundle (`.sigstore.json`) next to the installer for offline verification.
- Party mode refuses to start instead of crashing if the system random generator fails.
- Cryptography and WebSocket dependencies updated (`sha2` 0.11, `chacha20poly1305` 0.11,
  `tokio-tungstenite` 0.30).

## [1.0.0] — 2026-09-25

First public release.

### Added

- Skin selection in Bullet's own window, attached to the League client. No client plugins.
- Store skins generated from the installed game on each patch, including companion characters.
- Native, byte-faithful overlay builder: unchanged archive entries keep the game's exact bytes, which the
  current patch requires.
- Injector armed during champion select, before the game process exists.
- Custom `.fantome` mods in ten categories, with a compatibility check that drops mods broken by a patch.
- Classic Rift models generated from the installed game.
- Party mode: teammates see each other's skins through an encrypted relay that cannot read the content.
- Tray application with English, Portuguese and Spanish, start with Windows, single instance.
- Installer and uninstaller with an install audit, file details and a manifest that runs Bullet without
  administrator rights.

### Security

- Runs unelevated; never writes to the game folder.
- Injector binaries verified by SHA-256 against audited builds before use.
- CI with CodeQL, secret scanning, dependency review, `cargo deny`, workflow auditing, OpenSSF Scorecard,
  pinned actions and build provenance attestations for every installer.

### Known limitations

- The Mod Manager injector is not bundled in the installer. Users copy it from Mod Manager 1.21.0 or 1.22.0, which ship
  the audited build, or from the direct download linked in the README.

- Proven in live matches for Draft and Ranked; other modes are still being validated.
- The injector DLL refuses game builds made after 2026-10-04 07:00 UTC; a refreshed DLL is needed then.

[1.30]: https://github.com/Isllanrx/Bullet/releases/tag/v1.30
[1.29]: https://github.com/Isllanrx/Bullet/releases/tag/v1.29
[1.28]: https://github.com/Isllanrx/Bullet/releases/tag/v1.28
[1.27]: https://github.com/Isllanrx/Bullet/releases/tag/v1.27
[1.26]: https://github.com/Isllanrx/Bullet/releases/tag/v1.26
[1.25]: https://github.com/Isllanrx/Bullet/releases/tag/v1.25
[1.24]: https://github.com/Isllanrx/Bullet/releases/tag/v1.24
[1.23]: https://github.com/Isllanrx/Bullet/releases/tag/v1.23
[1.22]: https://github.com/Isllanrx/Bullet/releases/tag/v1.22
[1.21]: https://github.com/Isllanrx/Bullet/releases/tag/v1.21
[1.20]: https://github.com/Isllanrx/Bullet/releases/tag/v1.20
[1.19]: https://github.com/Isllanrx/Bullet/releases/tag/v1.19
[1.18]: https://github.com/Isllanrx/Bullet/releases/tag/v1.18
[1.17]: https://github.com/Isllanrx/Bullet/releases/tag/v1.17
[1.16]: https://github.com/Isllanrx/Bullet/releases/tag/v1.16
[1.15]: https://github.com/Isllanrx/Bullet/releases/tag/v1.15
[1.14]: https://github.com/Isllanrx/Bullet/releases/tag/v1.14
[1.13]: https://github.com/Isllanrx/Bullet/releases/tag/v1.13
[1.12]: https://github.com/Isllanrx/Bullet/releases/tag/v1.12
[1.10]: https://github.com/Isllanrx/Bullet/releases/tag/v1.10
[1.9]: https://github.com/Isllanrx/Bullet/releases/tag/v1.9
[1.6]: https://github.com/Isllanrx/Bullet/releases/tag/v1.6
[1.5]: https://github.com/Isllanrx/Bullet/releases/tag/v1.5
[1.4]: https://github.com/Isllanrx/Bullet/releases/tag/v1.4
[1.3]: https://github.com/Isllanrx/Bullet/releases/tag/v1.3
[1.2.1]: https://github.com/Isllanrx/Bullet/releases/tag/v1.2.1
[1.2]: https://github.com/Isllanrx/Bullet/releases/tag/v1.2
[1.1]: https://github.com/Isllanrx/Bullet/releases/tag/v1.1
[1.0.0]: https://github.com/Isllanrx/Bullet/releases/tag/v1.0.0
