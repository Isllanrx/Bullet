# bullet-inject

Turns a set of mods into something the game loads: it checks them, fits them to the installed game, hands the
result to a provider before the game starts and undoes it afterwards.

## Where it sits in the flow

```text
mods chosen ──▶ compatibility check ──▶ merge with the game ──▶ patch placed ──▶ game runs ──▶ originals back
                (drop broken mods)      (build)                 (provider, during champion select)
```

The default provider on Windows is on-disk: it plans a patch of the game's archive slots, writes it into prepared
copies and undoes it after the game exits. No external injector runs. The LTK patcher providers are compiled only
with the opt-in `ltk` Cargo feature. Release builds leave it off: they are never probed or started, and nothing
about them shows in the interface. `cargo xtask check` still runs clippy with `--features ltk` so that code keeps
compiling.

## What is inside

| Folder or file | What it does | Read |
| --- | --- | --- |
| `src/build` | Checks and converts mods, merges them with the game | [README](src/build/README.md) |
| `src/build/overlay_builder` | Game index, merge, overlay WADs or in-memory plan | [README](src/build/overlay_builder/README.md) |
| `src/build/wadalign` | Fits entries into existing WAD slots, keeps plans, restores | [README](src/build/wadalign/README.md) |
| `src/provider` | Picks and runs a provider; on-disk arm, warm-up and restore | [README](src/provider/README.md) |
| `src/pipeline` | Order of one injection, timeouts, late path | [README](src/pipeline/README.md) |
| `src/injector` | Patcher processes, signature checks, the macOS patcher | [README](src/injector/README.md) |
| `src/ltf` | Stub of an optional private module | [provider](src/provider/README.md#the-stub-in-srcltf) |
| `src/error.rs` | `InjectError` | |
| `src/log_once.rs` | Lets a caller log a value only when it changes | |

## Rules for the whole crate

- A patch is in place before the game process exists. A game that has read its archives cannot be changed.
- Unchanged data keeps the game's bytes and header. The game checks its archives and rejects a copy that was
  recompressed or written with another header.
- Bullet never suspends the game or opens its threads. The anti-cheat refuses it even from an elevated process with
  the debug privilege, so it never worked in a match, and those calls are what antivirus heuristics weigh most.
- Anti-cheat tampering, process identity spoofing and arbitrary memory tampering are prohibited. The one place in
  this repository that writes to another process is the macOS patcher (`src/injector/macos_patcher`).
- No `unwrap` or `expect` outside tests (`lib.rs` denies both).

## Testing

```powershell
cargo test -p bullet-inject
```

- `tests/custom_skin_suite.rs` builds an overlay from synthetic data, and checks cancellation and cleanup.
- `tests/native_overlay_faithful.rs` is ignored by default. It builds an overlay from a real game install and checks
  that unchanged data is byte-identical and that each archive keeps the game's header.
  `BULLET_FAITHFUL_MODS`, `BULLET_FAITHFUL_MOD` and `BULLET_FAITHFUL_SECOND` choose the mods.

Anything that changes what happens inside the game still has to be confirmed in a real match.
