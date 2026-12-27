# audio

Makes each form of a skin sound like itself. In: the sound banks the skin bin names and the number of forms. Out: a
bank with one extra event per form, the graph that fires it on entry and the skin bin that lists it.

The base-skin voice and effect banks are a different job, done by `generation/generator/baseskin/`.

## Modules

| Module | What it does |
| --- | --- |
| `sound_bank` | Reads and writes a Wwise bank and appends objects, leaving the original objects byte for byte |
| `form_sound` | Finds the switch groups that hold a `gear_N` value for the forms, adds a set-switch event per form, fires it when the form is entered and lists it in the skin bin |

## Rules that must not break

- Original objects of a bank are never rewritten; only new ones are appended.
- A bank that takes no switches is left as the game ships it. Every form then keeps the first form's sounds.
- Sounds are added only when the form cycle was built; see [animation](../animation/README.md).

## When it fails

| Log line | Meaning |
| --- | --- |
| `Each form sets the skin's gear sound switches` (debug) | Done |
| `No sound bank takes per-form switches; every form keeps the first form's sounds` (debug) | The skin has no such switch group |
| `The skin's sound banks could not be listed` | The skin bin could not be read |
| `Sound bank left as the game ships it` | That bank failed to parse or rewrite |
| `Form sounds not added; every form keeps the first form's sounds` | The graph or skin bin could not take the events |

The `form_sound_events` field of `Ctrl+5 cycles the skin's forms in game` counts what was added.

## Tests

```powershell
cargo test -p bullet-classic sound
```

`sound_bank/tests.rs` and `form_sound/tests.rs` cover parsing and event insertion. Whether a sound is heard is only
proved in a match.

Next: `generation/generator/cycle/form_audio.rs` calls this module.
