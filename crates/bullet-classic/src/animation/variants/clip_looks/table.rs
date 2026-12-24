pub(super) const RUN_HOMEGUARD: u32 = 0x9056_3b89;
const RUN_FAST: u32 = 0xa6f6_7bd9;
pub(super) const RUN_HASTE: u32 = 0x26aa_b29a;
pub(super) const RUN_ULT: u32 = 0x1ed1_de36;
pub(super) const RUN_PASSIVE: u32 = 0xe955_3d50;
const RUN: u32 = 0x2acd_4eca;
const SPELL4: u32 = 0xb7f6_4047;
const LUCIAN_TURN: u32 = 0x5924_61a7;
const LUCIAN_CHANNEL: u32 = 0xb5b5_425a;

pub(super) enum When {
    Buff(&'static str),
    Homeguard,
    Form(u8),
    Playing(&'static [u32]),
    JustCast {
        seconds: f32,
    },
    BuffUnlessPlaying {
        buff: &'static str,
        clips: &'static [u32],
        unless: u32,
    },
    Always,
}

pub(super) enum Plays {
    Usual,
    Clip(u32),
    UsualAfter(u32),
    UsualUntilSpeed(f32, u32),
    Reworked(&'static Rework),
}

pub(super) struct Rework {
    pub(super) tick: Option<f32>,
    pub(super) starts: &'static [(u32, f32)],
    pub(super) effects: &'static [(u32, u32, u32)],
    pub(super) sounds: &'static [(u32, &'static str)],
}

pub(super) struct Change {
    pub(super) clip: u32,
    pub(super) during: Plays,
    pub(super) otherwise: Plays,
}

pub struct ClipLook {
    pub(super) alias: &'static str,
    pub(super) skin: u32,
    pub(super) when: When,
    pub(super) changes: &'static [Change],
    pub(super) mid_play: bool,
}

const DARIUS_AXE: [Change; 2] = [
    Change {
        clip: 0xd991_9b4c,
        during: Plays::Usual,
        otherwise: Plays::UsualAfter(0x8f45_a031),
    },
    Change {
        clip: 0x160b_54db,
        during: Plays::Usual,
        otherwise: Plays::UsualAfter(0x2b4d_079c),
    },
];

const fn instead(clip: u32, during: u32) -> Change {
    Change {
        clip,
        during: Plays::Clip(during),
        otherwise: Plays::Usual,
    }
}

const KAYN_2_ASSASSIN: [Change; 10] = [
    instead(0x56b1_e924, 0x5c92_74a8),
    instead(0x59b1_eddd, 0x052f_f86b),
    instead(0x58b1_ec4a, 0xb281_f9f2),
    instead(0xbd28_bd4d, 0x7ab6_d2db),
    instead(0x6cdf_d479, 0xd245_09f5),
    instead(0x1df6_07e5, 0x229f_a389),
    instead(0x8b6d_38d9, 0x8ddb_26c9),
    instead(0xf760_e2a4, 0xb43d_fcf4),
    instead(0xca5c_de0d, 0x9bfb_b29b),
    instead(0x9f77_283f, 0x0d67_5749),
];

const KAYN_2_SLAYER: [Change; 10] = [
    instead(0x56b1_e924, 0x2df4_c6bb),
    instead(0x59b1_eddd, 0x35bd_13e0),
    instead(0x58b1_ec4a, 0xaae8_40c1),
    instead(0xbd28_bd4d, 0x535f_eb70),
    instead(0x6cdf_d479, 0xb6c0_f1c4),
    instead(0x1df6_07e5, 0x2ba0_2c4c),
    instead(0x8b6d_38d9, 0x5d4d_4968),
    instead(0xf760_e2a4, 0x97af_1037),
    instead(0xca5c_de0d, 0xc17e_2830),
    instead(0x9f77_283f, 0x1573_ab32),
];

const KAYN_20_ASSASSIN: [Change; 7] = [
    instead(0x56b1_e924, 0x5c92_74a8),
    instead(0x59b1_eddd, 0x052f_f86b),
    instead(0x58b1_ec4a, 0xb281_f9f2),
    instead(0x6cdf_d479, 0xbdfc_317f),
    instead(0x1df6_07e5, 0xf986_8f73),
    instead(0xf760_e2a4, 0xc9c9_4928),
    instead(0xca5c_de0d, 0x9bfb_b29b),
];

const KAYN_20_SLAYER: [Change; 7] = [
    instead(0x56b1_e924, 0x2df4_c6bb),
    instead(0x59b1_eddd, 0x35bd_13e0),
    instead(0x58b1_ec4a, 0xaae8_40c1),
    instead(0x6cdf_d479, 0x3fd7_055c),
    instead(0x1df6_07e5, 0x5e42_cde8),
    instead(0xf760_e2a4, 0x72ad_673b),
    instead(0xca5c_de0d, 0xc17e_2830),
];

const EKKO_RUN: [Change; 2] = [
    instead(RUN_HASTE, RUN_PASSIVE),
    instead(0xbc1e_f3fb, RUN_PASSIVE),
];

const fn homeguard(clip: u32) -> Change {
    Change {
        clip,
        during: Plays::Clip(RUN_HOMEGUARD),
        otherwise: Plays::Usual,
    }
}

const YASUO_MOVES: [u32; 67] = [
    0x56b1_e924,
    0x59b1_eddd,
    0x58b1_ec4a,
    0x53b1_e46b,
    0x730f_bce4,
    0x21c2_52a4,
    0xa432_c30d,
    0xf815_289c,
    0x4e29_720f,
    0x18d5_b1ae,
    0x9dd9_dc06,
    0x56f6_d84b,
    0x120a_a0ea,
    0xb99d_8609,
    0x08b0_f422,
    0x7814_85c4,
    0xaec9_ef19,
    0x3108_4864,
    0xc21e_3446,
    0xb695_ccbe,
    0x5a81_bdb0,
    0xa8db_e66b,
    0x9f77_283f,
    0x6b01_d0e8,
    0x401f_f3c4,
    0x5933_5068,
    0xa6f6_7bd9,
    0x4f00_d30c,
    0xfb8f_4ae2,
    0x3421_f5bd,
    0x0c4d_3736,
    0xf1b6_fdb7,
    0xcbc7_8130,
    0x26aa_b29a,
    0x9056_3b89,
    0x49b9_08d9,
    0x091e_37b8,
    0x300c_9a9c,
    0xf337_510f,
    0x34df_d7e6,
    0xc29a_362b,
    0xc39a_37be,
    0xc49a_3951,
    0xb329_a867,
    0x3717_9eeb,
    0x1df6_07e5,
    0xae92_aef7,
    0xb5f6_3d21,
    0x7b1c_a9e4,
    0x5a7f_b1dc,
    0x3a49_5dde,
    0xcd12_c5c1,
    0xa56d_84cb,
    0x7edf_aad7,
    0x822d_5260,
    0x3f58_9716,
    0xb4f6_3b8e,
    0xbc9c_8463,
    0x2acd_4eca,
    0x6dc4_9811,
    0x86b7_dee4,
    0x2116_d5e1,
    0x294b_ef88,
    0x4f62_db84,
    0xbcf8_4a8e,
    0xf636_cdf6,
    0x97bd_f774,
];

const YASUO_SLOW_LANDING: Rework = Rework {
    tick: Some(0.057),
    starts: &[
        (0x161b_58e4, 20.0),
        (0x03d4_b82e, 27.0),
        (0x78c7_c40f, 17.0),
    ],
    effects: &[],
    sounds: &[],
};

const VAYNE_LEGEND: Rework = Rework {
    tick: None,
    starts: &[],
    effects: &[(0x644a_2e70, 0xf12f_ce8d, 0x0ffc_c620)],
    sounds: &[(0x9688_21ce, "Play_sfx_Vayne_Taunt3D")],
};

const YASUO_LAST_BREATH: [Change; 1] = [Change {
    clip: 0xb7f6_4047,
    during: Plays::Reworked(&YASUO_SLOW_LANDING),
    otherwise: Plays::Usual,
}];

pub(super) const LOOKS: [ClipLook; 17] = [
    ClipLook {
        alias: "Darius",
        skin: 15,
        when: When::Buff("DariusNoxianTacticsONH"),
        changes: &DARIUS_AXE,
        mid_play: false,
    },
    ClipLook {
        alias: "Darius",
        skin: 64,
        when: When::Buff("DariusNoxianTacticsONH"),
        changes: &DARIUS_AXE,
        mid_play: false,
    },
    ClipLook {
        alias: "Lucian",
        skin: 8,
        when: When::Homeguard,
        changes: &[homeguard(RUN_FAST), homeguard(RUN_HASTE)],
        mid_play: false,
    },
    ClipLook {
        alias: "MasterYi",
        skin: 11,
        when: When::Homeguard,
        changes: &[homeguard(RUN_HASTE)],
        mid_play: false,
    },
    ClipLook {
        alias: "MasterYi",
        skin: 11,
        when: When::Buff("Highlander"),
        changes: &[Change {
            clip: RUN_HASTE,
            during: Plays::Clip(RUN_ULT),
            otherwise: Plays::Usual,
        }],
        mid_play: false,
    },
    ClipLook {
        alias: "Kayn",
        skin: 2,
        when: When::Form(2),
        changes: &KAYN_2_SLAYER,
        mid_play: false,
    },
    ClipLook {
        alias: "Kayn",
        skin: 2,
        when: When::Form(1),
        changes: &KAYN_2_ASSASSIN,
        mid_play: false,
    },
    ClipLook {
        alias: "Kayn",
        skin: 20,
        when: When::Form(2),
        changes: &KAYN_20_SLAYER,
        mid_play: false,
    },
    ClipLook {
        alias: "Kayn",
        skin: 20,
        when: When::Form(1),
        changes: &KAYN_20_ASSASSIN,
        mid_play: false,
    },
    ClipLook {
        alias: "Ekko",
        skin: 19,
        when: When::Buff("EkkoPassiveSpeed"),
        changes: &EKKO_RUN,
        mid_play: true,
    },
    ClipLook {
        alias: "Ekko",
        skin: 56,
        when: When::Buff("EkkoPassiveSpeed"),
        changes: &EKKO_RUN,
        mid_play: true,
    },
    ClipLook {
        alias: "Brand",
        skin: 4,
        when: When::JustCast { seconds: 1.0 },
        changes: &[Change {
            clip: RUN,
            during: Plays::Clip(0x1807_3913),
            otherwise: Plays::UsualUntilSpeed(365.0, RUN_FAST),
        }],
        mid_play: false,
    },
    ClipLook {
        alias: "Lucian",
        skin: 72,
        when: When::Playing(&[LUCIAN_TURN, SPELL4, 0x5c91_8382]),
        changes: &[Change {
            clip: LUCIAN_CHANNEL,
            during: Plays::Usual,
            otherwise: Plays::UsualAfter(LUCIAN_TURN),
        }],
        mid_play: false,
    },
    ClipLook {
        alias: "Lucian",
        skin: 72,
        when: When::Playing(&[LUCIAN_CHANNEL]),
        changes: &[Change {
            clip: SPELL4,
            during: Plays::Usual,
            otherwise: Plays::UsualAfter(LUCIAN_TURN),
        }],
        mid_play: false,
    },
    ClipLook {
        alias: "Yasuo",
        skin: 9,
        when: When::BuffUnlessPlaying {
            buff: "YasuoQ1",
            clips: &YASUO_MOVES,
            unless: 0x7044_7cc8,
        },
        changes: &YASUO_LAST_BREATH,
        mid_play: false,
    },
    ClipLook {
        alias: "Yasuo",
        skin: 87,
        when: When::BuffUnlessPlaying {
            buff: "YasuoQ1",
            clips: &YASUO_MOVES,
            unless: 0x7044_7cc8,
        },
        changes: &YASUO_LAST_BREATH,
        mid_play: false,
    },
    ClipLook {
        alias: "Vayne",
        skin: 64,
        when: When::Always,
        changes: &[Change {
            clip: 0xbc9c_8463,
            during: Plays::Reworked(&VAYNE_LEGEND),
            otherwise: Plays::Usual,
        }],
        mid_play: false,
    },
];
