#[derive(Clone, Copy)]
pub(super) enum When {
    AnyBuff(&'static [&'static str]),
    WithoutBuff(&'static str),
    SpellLearned(u8),
    SpellCast {
        slot: u8,
        seconds: f32,
    },
    ClipPlays(u32),
    PlayingWithout {
        clips: &'static [u32],
        without: &'static [u32],
    },
    Form(u8),
    FormWithBuff {
        form: u8,
        buff: &'static str,
        after: f32,
    },
    Stacks {
        script: &'static str,
        at_least: f32,
        while_part_shows: Option<&'static str>,
    },
}

pub(super) enum Place {
    Bones(&'static [&'static str]),
    Screen,
}

#[derive(Clone, Copy)]
pub struct SpecialLook {
    pub(super) alias: &'static str,
    pub(super) skin: u32,
    pub(super) when: When,
    pub(super) effects: &'static [(&'static str, Place)],
    pub(super) shows: &'static [&'static str],
    pub(super) hides: &'static [&'static str],
    pub(super) rest_hides: &'static [&'static str],
}

impl SpecialLook {
    #[must_use]
    pub fn changes_parts(&self) -> bool {
        !(self.shows.is_empty() && self.hides.is_empty() && self.rest_hides.is_empty())
    }

    #[must_use]
    pub fn without_parts(&self) -> Option<Self> {
        (!self.effects.is_empty()).then_some(Self {
            shows: &[],
            hides: &[],
            rest_hides: &[],
            ..*self
        })
    }
}

const TAIL_CLAWS: Place = Place::Bones(&["L_TailClaw_SKN", "R_TailClaw_SKN"]);
const RIVEN_WEAPON: Place = Place::Bones(&["Buffbone_Glb_Weapon_1"]);
const RIVEN_FEATHERS: Place = Place::Bones(&[
    "L_Wing1", "R_Wing1", "L_Wing2", "R_Wing2", "L_Wing3", "R_Wing3", "L_Wing4", "R_Wing4",
    "L_Wing5", "R_Wing5", "L_Wing6", "R_Wing6",
]);

const fn effects_only(
    alias: &'static str,
    skin: u32,
    when: When,
    effects: &'static [(&'static str, Place)],
) -> SpecialLook {
    SpecialLook {
        alias,
        skin,
        when,
        effects,
        shows: &[],
        hides: &[],
        rest_hides: &[],
    }
}

pub(super) const LOOKS: [SpecialLook; 18] = [
    effects_only(
        "MasterYi",
        9,
        When::AnyBuff(&["Highlander"]),
        &[
            ("e_buff", Place::Bones(&["Buffbone_Cstm_Sword1_Loc"])),
            ("e_buff_bottom", Place::Bones(&["Buffbone_Cstm_Sword1_Loc"])),
            ("r_buff_run", Place::Bones(&["Buffbone_Glb_Ground_Loc"])),
        ],
    ),
    effects_only(
        "Kaisa",
        40,
        When::AnyBuff(&["KaisaEAttackSpeed", "KaisaRShield"]),
        &[("z_hud_main", Place::Screen)],
    ),
    effects_only(
        "Evelynn",
        7,
        When::AnyBuff(&["EvelynnE"]),
        &[("e_buf", TAIL_CLAWS)],
    ),
    effects_only(
        "Evelynn",
        15,
        When::SpellLearned(2),
        &[("e_empowered_buf", TAIL_CLAWS)],
    ),
    effects_only(
        "Evelynn",
        31,
        When::AnyBuff(&["EvelynnE"]),
        &[("e_buf", TAIL_CLAWS)],
    ),
    effects_only(
        "Samira",
        30,
        When::ClipPlays(0xc0bb_8a9e),
        &[(
            "r_lvl3_illustration",
            Place::Bones(&["Buffbone_Glb_Channel_Loc"]),
        )],
    ),
    SpecialLook {
        alias: "Irelia",
        skin: 37,
        when: When::Stacks {
            script: "ireliapassivestacks",
            at_least: 4.0,
            while_part_shows: Some("Weapon_MAT"),
        },
        effects: &[(
            "p_blades_stacks_4",
            Place::Bones(&[
                "Sword1_Skn",
                "Sword2_Skn",
                "Sword3_Skn",
                "Sword4_Skn",
                "Sword5_Skn",
                "Sword6_Skn",
            ]),
        )],
        shows: &["Disc_MAT"],
        hides: &[],
        rest_hides: &[],
    },
    SpecialLook {
        alias: "Lillia",
        skin: 46,
        when: When::Stacks {
            script: "LilliaPranceStack",
            at_least: 4.0,
            while_part_shows: None,
        },
        effects: &[
            (
                "istaffglow_update4",
                Place::Bones(&["Buffbone_Glb_Weapon_1"]),
            ),
            ("passive_head_glow", Place::Bones(&["Head"])),
        ],
        shows: &[
            "UltRibbon",
            "UltCloud",
            "UltBody",
            "UltClothes",
            "UltWeapon",
            "UltLegsLeft",
            "UltLegsRight",
            "UltFlower",
            "UltBodyoutline",
            "Growth02",
            "Growth03",
        ],
        hides: &[
            "Body",
            "Legs",
            "Chain",
            "Flower",
            "Horn",
            "Lantern",
            "LegsLeft",
            "LegsRight",
            "Chain02",
            "Sleeves",
            "Growth01",
        ],
        rest_hides: &[],
    },
    SpecialLook {
        alias: "Senna",
        skin: 56,
        when: When::SpellCast {
            slot: 3,
            seconds: 10.0,
        },
        effects: &[],
        shows: &[
            "Form2_Basegun",
            "Form2_Diamond",
            "Form2_Gun_Barrel_Top",
            "Form2_Gun_Barrel_Down",
            "Crown_Ice",
        ],
        hides: &[
            "Basegun",
            "Diamond",
            "Gun_Barrel_Top",
            "Gun_Barrel_Down",
            "Crown",
        ],
        rest_hides: &[],
    },
    SpecialLook {
        alias: "Ashe",
        skin: 17,
        when: When::SpellCast {
            slot: 3,
            seconds: 10.0,
        },
        effects: &[],
        shows: &[
            "TransformCollar_Mat",
            "TransformCape_Mat",
            "TransformBow_Mat",
            "Transform_Mat",
        ],
        hides: &[
            "Body_Mat",
            "Bow_Mat",
            "Cape_Mat",
            "Collar_Mat",
            "Hat_Mat",
            "String_Mat",
            "MechaHawk_Mat",
        ],
        rest_hides: &[
            "Transform_Mat",
            "TransformBow_Mat",
            "TransformCape_Mat",
            "TransformCollar_Mat",
            "MechaHawk_Mat",
        ],
    },
    effects_only(
        "Riven",
        16,
        When::WithoutBuff("RivenFengShuiEngine"),
        &[("idle_wings_glow", RIVEN_FEATHERS)],
    ),
    SpecialLook {
        alias: "Riven",
        skin: 16,
        when: When::AnyBuff(&["RivenFengShuiEngine"]),
        effects: &[
            ("r_weaponglow", RIVEN_WEAPON),
            ("p_ult", RIVEN_WEAPON),
            ("idle_wings_glow_ult", RIVEN_FEATHERS),
        ],
        shows: &["Ult", "Ult_Sword"],
        hides: &["Champ", "Nor_Sword"],
        rest_hides: &[],
    },
    effects_only(
        "Riven",
        16,
        When::AnyBuff(&["RivenPassiveAABoost", "RivenFeint"]),
        &[("p_ult", RIVEN_WEAPON)],
    ),
    effects_only(
        "Kayn",
        2,
        When::Form(2),
        &[
            ("z_idle_chest", Place::Bones(&["C_Buffbone_Glb_Chest_Loc"])),
            ("z_idle_scythe", Place::Bones(&["C_Scythe_Eyeball"])),
            ("z_idle_shoulder_r", Place::Bones(&["R_ShoulderPad"])),
            ("z_idle_shoulder_l", Place::Bones(&["L_ShoulderPad"])),
        ],
    ),
    effects_only(
        "Kayn",
        2,
        When::FormWithBuff {
            form: 0,
            buff: "KaynR",
            after: 0.3789,
        },
        &[("primary_r_playeronly", Place::Bones(&["True_World"]))],
    ),
    effects_only(
        "Kayn",
        2,
        When::FormWithBuff {
            form: 1,
            buff: "KaynR",
            after: 0.3789,
        },
        &[("assassin_r_playeronly", Place::Bones(&["True_World"]))],
    ),
    effects_only(
        "Kayn",
        2,
        When::FormWithBuff {
            form: 2,
            buff: "KaynR",
            after: 0.3789,
        },
        &[("slayer_r_playeronly", Place::Bones(&["True_World"]))],
    ),
    SpecialLook {
        alias: "Lucian",
        skin: 72,
        when: When::PlayingWithout {
            clips: &[
                0xa75d_185e,
                0xac82_079e,
                0x8ba4_0955,
                0x6508_b51a,
                0x6e7b_313d,
                0x424c_22de,
                0x37c3_6f8f,
                0xc8a9_aef5,
                0x29e7_7a89,
                0xedf7_a97b,
                0x68a1_6b99,
                0x8652_389e,
                0xe095_d601,
                0x692d_d3ea,
                0x6d19_5b8b,
            ],
            without: &[
                0x56b1_e924,
                0x59b1_eddd,
                0x9654_058d,
                0x6545_0bad,
                0xb2f6_3868,
                0xb5f6_3d21,
                0xb4f6_3b8e,
            ],
        },
        effects: &[("p_buff01", Place::Bones(&["root"]))],
        shows: &["HalfAlt_Body"],
        hides: &[],
        rest_hides: &[],
    },
];
