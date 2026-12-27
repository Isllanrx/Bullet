# bullet-platform

The operating system layer: everything that touches Windows or macOS, and every window. All Win32 calls live in
this crate, so the rest of Bullet can be read and tested as ordinary Rust.

## Where it sits in the flow

At startup this crate answers the practical questions:

- **Where is the game?** A running game or client process, then the folder the user chose, then the one the Riot
  Client registered, then the folder last seen. Bullet never assumes a drive letter, folder name, region or language.
- **Where does Bullet keep its data?** Under the signed-in user's `%LOCALAPPDATA%\Bullet`. The user is resolved
  through the Windows API, not a guessed path.
- **Where are the engine files?** `BULLET_TOOLS_DIR`, `tools` beside the executable, the install folder and the
  data folder.
- **Which game build is installed?** It reads the build timestamp from the game executable, so a patch is
  detected and stale caches are thrown away.

During a session it provides the selection window, the tray icon, dialogs and process control.

## What is inside

| Module | Purpose |
| --- | --- |
| [`league/`](src/league/README.md) | Finding the game, its build, the client window |
| [`os/`](src/os/README.md) | Single instance, files, preferences, processes, elevation, signatures |
| [`ui/`](src/ui/README.md) | Windows, tray, dialogs, translations |
| `error.rs` | `PlatformError` |
| `ui/` (crate root) | The `.slint` files, compiled by `build.rs` |

## Design notes

- **No hardcoded locations.** Every path is discovered at runtime, because Bullet runs on machines with different
  setups.
- **Text is never hardcoded in one language.** Anything the user reads goes through the translation tables. The
  selection window uses the client's language; dialogs that can open before the client runs use the Windows
  language.
- **Bullet's own window needs nothing inside the client.** It follows the client's position and size.

## Testing

```powershell
cargo test -p bullet-platform
```

The tests that create real windows need a desktop session (or a virtual display when run under Wine).
