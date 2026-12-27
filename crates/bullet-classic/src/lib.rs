#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod animation;
mod audio;
mod binary;
mod generation;
mod mesh;

pub use animation::{
    bone_effects, camera_effects, clip_alias, clip_effects, clip_family, clip_looks, effect_keys,
    effects, fixed_looks, form_clips, form_gear, form_graph, form_marker, form_mesh, form_state,
    form_trace, form_transition, form_vfx, forms, gear_toggle, paired_effects, part_family,
    part_join, special_looks, variants, vfx_markers,
};
pub use audio::{form_sound, sound_bank};
pub use generation::{builder, client_data, generator, loading_name, tft};
pub use mesh::{mesh_merge, skeleton, skinned_mesh};

pub mod error;
