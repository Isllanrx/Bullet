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
    JustCast { seconds: f32 },
}

pub(super) enum Plays {
    Usual,
    Clip(u32),
    UsualAfter(u32),
    UsualUntilSpeed(f32, u32),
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

pub(super) const LOOKS: [ClipLook; 14] = [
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
];
