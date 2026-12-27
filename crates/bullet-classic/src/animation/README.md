# animation

Rebuilds what the game does for a skin because of its id: form change, looks tied to a spell, effects. In: the
skin's bins and animation graph from the installed game. Out: a changed skin bin, graph, mesh and bank in the mod.

## Form change (`Ctrl+5`)

Decided in `generation/generator/forms/form_models.rs` and `generator/cycle/`, in this order. A refusal keeps the first
form and is the `form_cycle` value of the generation log.

1. Fewer than two gears, identical gears, or a default skin with gears of its own (the game switches those): `no_forms`.
2. Forms with another mesh or skeleton are merged into one model; if not possible: `model_refused` or `mesh_swap`.
3. No mesh, no marker part, or a mesh that cannot take markers (31 parts, 65535 vertices): `no_mesh`,
   `no_marker_part`, `mesh_rejects_markers`. A mesh over 31 parts first makes room, in this order and only as far as
   needed: neighbouring parts that always appear together are joined, then twins the forms would both copy, then parts
   hidden at the start that no file ever draws leave the mesh.
4. No graph, the default skin's graph, or a graph that fails the checks (clip limit, keys): `no_animation_graph`,
   `default_skin_graph`, `graph_rejects_cycle`.
5. Otherwise `added`: every clip is copied per form and `Toggle` (what `Ctrl+5` plays) walks the forms. One invisible
   marker part per extra form remembers the choice, so walking and spells cannot change it. Effects are gated per form
   with a stencil reference (42 to 48, 54, 55, 57), and sounds switch `gear_N`.

## Looks tied to a spell, in order

Skipped for `form_variant` builds; step 3 only when no cycle was added.

1. `variants/clip_family.rs`: unused clip variants follow the buff of the one spell they explain.
2. `variants/effects/effect_keys/`: default effect names point at the skin's own effect.
3. `variants/part_family.rs`: a hidden second look shows while the ultimate's buff lasts.
4. Camera and paired-bone effects, then `bone_effects.rs` for the spell found in step 1.
5. `fixed_looks/`, `special_looks/` and `clip_looks/` tables, applied only if the install still has every name. A skin
   whose forms cycle keeps only the effects of its special look: its parts belong to the forms.

## Modules

| Module | What it does |
| --- | --- |
| `skin_forms/forms.rs`, `skin_forms/form_trace` | Gear keys, baking one form, removing HUD gear icons; debug trace |
| `gear/gear_toggle`, `gear/form_gear` | Parts and drivers of a gear; materials, idle effects and what cannot follow |
| `parts/form_marker`, `parts/form_mesh`, `parts/part_join` | Marker parts; forms with own model; joining parts to make room |
| `graph/form_graph`, `graph/form_state` | The cycle in the graph; conditions that hold a form |
| `transition/form_transition` | The transformation clip of each form |
| `clips/form_clips`, `clips/clip_alias` | Clip events per form; missing spell clip names aliased to the skin's variant |
| `vfx/form_vfx`, `vfx/clip_effects`, `vfx/vfx_markers` | Per-form effects, clip effect keys, stencil markers |
| `variants/mod.rs` | Each spell's script and buffs from the character record |
| `variants/clip_looks`, `variants/clip_family.rs`, `variants/part_family.rs` | Clips and parts that follow a state |
| `variants/effects/` | Effect names, camera, paired, bone, fixed and special looks |

## Rules that must not break

- Nothing is guessed: a variant is shown only when the game's data ties it to one state.
- Shared bins and the default skin's graph are not rewritten.
- A form that cannot follow (another model, scale, whole-model texture, server script state) stays as the first shows
  it and is logged.

## When it fails

`Ctrl+5 cycles the skin's forms in game` on success. `In-game form cycling not added; the skin keeps its first form`,
`Some of this skin's form changes cannot follow Ctrl+5 and stay as the first form shows them`,
`Spell states unreadable; looks tied to spells are not brought back` and
`The installed game no longer matches this skin's special look; it goes without it` name the problem.
`BULLET_LOG=debug` shows why a step found nothing.

## Tests

`cargo test -p bullet-classic form_graph` (module names are the filters). `cargo xtask skin-audit` lists what each
skin's cycle cannot carry.
