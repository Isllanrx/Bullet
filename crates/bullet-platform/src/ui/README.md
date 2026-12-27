# ui

Every window, the tray and the translated text. The other crates send data in and receive actions back.

In: view data from `bullet-app`, the client's language. Out: Slint windows, the tray icon, user actions.

## Where things are

| What | Where (from the crate root) |
| --- | --- |
| Slint components and theme | `ui/` (`app.slint` exports them, `theme.slint` holds colors), compiled by `build.rs` |
| Window code in Rust | `src/ui/pages/` |
| Desktop services | `src/ui/desktop/` |
| Translations | `src/ui/locale/i18n/`, one table per language |
| Language choice | `src/ui/locale/lang.rs` |

## Modules

| Module | What it holds |
| --- | --- |
| `pages/runtime/` | The one `bullet-ui` thread that owns the Slint event loop |
| `pages/overlay_model/`, `overlay_window/` | The selection window: model and filtering, then view, rendering and placement |
| `pages/panel/` | Control panel |
| `pages/welcome/` | Welcome and About window |
| `pages/star_gate/` | StarGate window |
| `pages/full_load/` | Full loading progress window |
| `pages/party_dialog/` | Party code and invite dialogs |
| `pages/notice/` | Styled message dialog |
| `pages/views.rs` | View data shared by the pages |
| `desktop/tray/`, `dialog.rs`, `shell.rs`, `clipboard.rs`, `hotkey.rs` | Tray, native dialogs, opening pages and folders, clipboard, the mark-a-problem shortcut (Ctrl+Shift+B, during a match) |

## Window and tray behavior

- The selection window keeps its size in logical pixels and scales it by the DPI of the monitor the client is on.
- A window the user hid stays hidden while the client only moves. It comes back with the next champion, when the
  client is minimized and restored, or in the next champion select.
- The tray icon is added again on `TaskbarCreated`, which the elevated process lets through the message filter.

## Adding a text

1. Add a field to `Text` in `src/ui/locale/i18n/mod.rs`.
2. Add its value to all 25 tables. A missing one does not compile. Keep every `{placeholder}` of the English text.
3. Pass it to the component: overlay labels in `pages/overlay_window/render.rs`, panel labels in `pages/panel/mod.rs`,
   the other windows in their page module. Declare the matching property in the `.slint` file.

The language is the one the user chose, else the client's, else the same language family (`es_MX` uses `es_ES`),
else English. Champion quotes exist in Portuguese only, so other languages show none.

## Rules that must not break

- UI calls go through the `bullet-ui` thread, which other threads reach with `slint::invoke_from_event_loop`.
  Windows are drawn by the software renderer, so nothing competes with the game for the GPU.
- The window trusts nothing it displays. Names are plain text and the window sends back only ids it was given.
- Logic is Rust, drawing is Slint: search, grid rows and selection toggling are functions in `overlay_model`
  with their own tests. A second click on the current pick clears it.
- `.slint` resources are embedded as files, because the other embedding mode drops the accessible properties.
- The selection window never takes focus by itself. Only a click in the search box does, and Enter or Escape gives it back.
- Controls keep accessible labels: screen readers and the headless tests find them by label.
- No text carries emoji or shouting capitals; a test checks it.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `The interface event loop stopped` | No window can open until restart; read the error before it |
| `Could not reach the overlay window` | The window was closed or the loop is gone |
| `Overlay update dropped: the overlay is already being updated; the window may show stale data` | Updates overlapping |
| `The tray window could not be created; Bullet will run without a tray icon` | Shell not ready |
| `The mark-a-problem shortcut is taken by another program; use the control panel button` | Another program registered the keys |
| `Skin tiles could not be decoded; their cards show no image` | Bad image from the catalog |

## Tests

Each page folder has tests; they use the headless Slint backend. Translation checks are in `locale/i18n/tests.rs`.
Tests that create real windows need a desktop session.

```powershell
cargo test -p bullet-platform overlay
cargo test -p bullet-platform i18n
```

Read next: [selection of bullet-app](../../../bullet-app/src/selection/README.md).
