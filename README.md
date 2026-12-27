<p align="center">
  <img src="assets/bullet.png" width="96" alt="Bullet">
</p>

<h1 align="center">Bullet</h1>

<p align="center">
  Open-source League of Legends skin changer and custom mod manager (<code>.fantome</code> / <code>.modpkg</code>) for Windows and macOS, written in Rust.
</p>

> [!IMPORTANT]
> **Bullet is functional.** Open Bullet first, wait for its loading to finish, and only then start League of
> Legends. If the game is already open, Bullet arms nothing and waits for it to close.

<p align="center">
  <a href="https://github.com/Isllanrx/Bullet/actions/workflows/ci.yml"><img src="https://github.com/Isllanrx/Bullet/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Isllanrx/Bullet/releases/latest"><img src="https://img.shields.io/github/v/release/Isllanrx/Bullet?sort=semver" alt="Release"></a>
  <a href="https://github.com/Isllanrx/Bullet/releases/latest"><img src="https://img.shields.io/github/downloads/Isllanrx/Bullet/total?label=downloads&color=brightgreen" alt="Downloads"></a>
  <a href="https://github.com/Isllanrx/Bullet/stargazers"><img src="https://img.shields.io/github/stars/Isllanrx/Bullet?style=flat&color=c8aa6e" alt="GitHub Stars"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20x64%20%C2%B7%20macOS-0078D4" alt="Platform">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.0-red.svg" alt="License: MITNC-1.0"></a>
  <a href="https://discord.gg/e2dH2nUjd9"><img src="https://img.shields.io/badge/Discord-Installation%20Guide%20%26%20Community-5865F2?logo=discord&logoColor=white" alt="Discord"></a>
</p>

<p align="center">
  <a href="https://github.com/Isllanrx/Bullet/releases/latest"><b>Download</b></a> ·
  <a href="https://discord.gg/e2dH2nUjd9"><b>Installation Guide (Discord)</b></a> ·
  <a href="https://github.com/Isllanrx/Bullet/wiki"><b>Technical Wiki</b></a> ·
  <a href="https://github.com/Isllanrx/Bullet/issues"><b>Issues</b></a>
</p>

> [!NOTE]
> **On-disk WAD alignment engine active.** Official skins, chromas, Exalted forms (`Ctrl+5`), TFT cosmetics,
> localized loading-screen titles, and custom `.fantome`/`.modpkg` mods are aligned into the installed game
> archives ahead of match start and automatically restored when the game exits (including crash recovery).
> The released Windows installer includes an optional private module that this repository does not contain; see
> [Build from Source](#build-from-source).

> [!WARNING]
> **Educational Project & Disclaimer:** Bullet is developed strictly for **educational and research purposes**. It is provided as is, without warranty of any kind. The author takes **no responsibility** for any account penalties, bans, damages, or consequences resulting from using or misusing this software. You use it at your own risk.

---

## Overview

Bullet reads your installed League of Legends archives (`DATA/FINAL/Champions/*.wad.client`) to generate and load skins, chromas, Exalted forms (`Ctrl+5`), TFT cosmetics, and custom mods locally. The chosen skin is written into the game's own WAD archives before the match starts and the original files are restored when the game exits.

<p align="center">
  <img src="assets/urgot-select.png" alt="Bullet in Champion Select" width="49%">
  <img src="assets/urgot-ingame.png" alt="Bullet In-Game Preview" width="49%">
</p>

## Installation

> **Step-by-step installation tutorial:** Full setup instructions and support are inside our **[Discord server](https://discord.gg/e2dH2nUjd9)**.

### Windows (10 / 11 x64)

Download [`Bullet-Setup-<version>-x64.exe`](https://github.com/Isllanrx/Bullet/releases/latest) or run in **PowerShell**:

```powershell
irm https://raw.githubusercontent.com/Isllanrx/Bullet/main/install.ps1 | iex
```

The installer lets you pick its language (all 25 languages Bullet supports) and Bullet starts in the language you
picked. The PowerShell command downloads the latest release, checks the signature of `SHA256SUMS` (when OpenSSL 3 is
available, as in Git for Windows), checks the installer's SHA-256 against it and installs it
silently. Bullet is not code-signed, so Windows SmartScreen may warn the first time.

**Updates:** Bullet checks GitHub for a new release and asks **Update now / Not now**. Updating downloads the
installer, verifies it against the signed `SHA256SUMS`, closes Bullet, installs and reopens it.

### macOS (Intel `x86_64` & Apple Silicon)

Install the Xcode Command Line Tools first (`xcode-select --install`); some dependencies compile C code. Then run in
**Terminal**:

```bash
command -v cargo >/dev/null 2>&1 || curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y && source "$HOME/.cargo/env"; cargo install --git https://github.com/Isllanrx/Bullet.git bullet-app --locked && bullet
```

This builds from the public source, so it has Bullet's own window but not the in-client interface (see
[Build from Source](#build-from-source)).

## Features

- **Skins, Chromas & Forms (`Ctrl+5`):** Skins and chromas generated from your installed game, including Exalted, Ultimate and Hall of Legends forms, plus localized loading-screen names.
- **Window & In-Client Modes:** Use Bullet's desktop window, or, in the released Windows installer, the in-client carousel with no external plugin loader.
- **Customize Identity & TFT:** Summoner Icons, Borders, Banners, Titles, Tokens, and TFT Tacticians, Booms, Portals, and Arenas.
- **Custom Mods (`.fantome`, `.modpkg`, `.zip`):** Import and repair custom skins, maps, HUDs, fonts, and announcers.
- **Party Mode:** Skin and identity sync in rooms of up to 10 players (only your team's picks are used), encrypted end to end with `XChaCha20-Poly1305` under a key shared by the invite or derived from the League lobby.
- **All Regions & Languages:** Works across Riot servers, TFT (integrated and standalone) and Classic Rift (JADE). It supports the folder layout and languages of the Chinese (Tencent/WeGame) client, and a user reported skins showing in a match with it. Available in 25 languages: English, Português (BR), Español, Français, Deutsch, Italiano, Polski, Русский, Türkçe, 한국어, 日本語, 简体中文, 繁體中文, Tiếng Việt, ไทย, Bahasa Indonesia, العربية, Nederlands, Svenska, Čeština, Magyar, Română, Ελληνικά, Українська and हिन्दी.
- **Privacy & Retention:** Zero telemetry. All logs, caches, and preferences stay local to the current desktop user (`%LOCALAPPDATA%\Bullet`); Party Mode sends only encrypted blobs through a relay, which keeps rooms in memory; if the relay cannot be reached directly, its address is looked up through public DNS-over-HTTPS resolvers (Google, Cloudflare, Quad9). Bullet connects to GitHub (update check and star confirmation) and, in party mode, to the relay. Browsing or importing community mods from the client contacts `runeforge.dev` or `divineskins.gg`. A skin library download from GitHub happens only if you set `BULLET_SKIN_SYNC`.

## FAQ

**Where is the full installation tutorial?**
Inside our Discord server: **[discord.gg/e2dH2nUjd9](https://discord.gg/e2dH2nUjd9)**.

**Does Bullet modify my League of Legends installation?**
Only while a match is armed. Bullet writes the chosen skin into the game's WAD archives under `DATA/FINAL` before
the game starts and restores the original bytes when the game exits, including after a crash. If anything ever looks
wrong, **League of Legends → Settings → Repair** revalidates the installation.

**Does it require Administrator privileges or Pengu Loader?**
No third party loader or external manager is required: Bullet uses its built-in on-disk WAD alignment engine. On Windows, Bullet asks for administrator rights when it starts, and the installer copies it into `Program Files\Bullet`. Per-user state and caches are created inside the desktop user's `%LOCALAPPDATA%\Bullet` on first launch. On Tencent/WeGame installs where the League client runs elevated, Bullet automatically detects the layout and adapts.

**Why does Bullet ask me to sign in to GitHub?**
Before starting, Bullet confirms that your GitHub account has starred this repository. A confirmation is trusted for
five days.

**Can other players see my skin?**
Only locally, unless you and your friends enable **Party Mode** inside Bullet.

**Where can I read how Bullet works internally?**
Check the **[Technical Wiki](https://github.com/Isllanrx/Bullet/wiki)**.

## Build from Source

Windows needs the Rust toolchain (1.88 or newer) plus the Visual Studio Build Tools with the Windows SDK; the
installer needs Inno Setup 6.

```powershell
cargo xtask check
cargo xtask package
```

`crates/bullet-inject/src/ltf` in this repository is a stub for an optional private module. The stub reports that the
module is not linked, so a Windows build from this repository alone refuses to apply a skin and has no in-client
interface. `cargo xtask installer` also needs the module's tools in `dist\tools` and stops without them.

## License

[MITNC-1.0 License](LICENSE) · [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)

<p>
  <a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-dark.svg" alt="Made with Slint" height="44"></a>
</p>
