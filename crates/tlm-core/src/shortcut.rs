use serde::{Deserialize, Serialize};
use tlm_platform::{NSEVENT_FLAG_COMMAND, NSEVENT_FLAG_CONTROL, NSEVENT_FLAG_OPTION, NSEVENT_FLAG_SHIFT};

// Carbon modifier constants matching `<HIToolbox/Events.h>`.
pub const CMD_KEY: u32 = 1 << 8; // 256
pub const SHIFT_KEY: u32 = 1 << 9; // 512
pub const OPTION_KEY: u32 = 1 << 11; // 2048
pub const CONTROL_KEY: u32 = 1 << 12; // 4096

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyCombo {
    #[serde(rename = "keyCode")]
    pub key_code: i32,
    pub modifiers: i32,
}

pub const fn is_option_only(combo: KeyCombo) -> bool {
    (combo.key_code == 58 || combo.key_code == 61) && combo.modifiers == (OPTION_KEY as i32)
}

pub const fn carbon_modifiers_from_nsevent(flags: u64) -> u32 {
    let mut mods = 0u32;
    if (flags & NSEVENT_FLAG_COMMAND) != 0 {
        mods |= CMD_KEY;
    }
    if (flags & NSEVENT_FLAG_OPTION) != 0 {
        mods |= OPTION_KEY;
    }
    if (flags & NSEVENT_FLAG_CONTROL) != 0 {
        mods |= CONTROL_KEY;
    }
    if (flags & NSEVENT_FLAG_SHIFT) != 0 {
        mods |= SHIFT_KEY;
    }
    mods
}

pub const fn nsevent_modifiers_from_carbon(modifiers: i32) -> u64 {
    let mods = modifiers as u32;
    let mut flags = 0u64;
    if (mods & CONTROL_KEY) != 0 {
        flags |= NSEVENT_FLAG_CONTROL;
    }
    if (mods & OPTION_KEY) != 0 {
        flags |= NSEVENT_FLAG_OPTION;
    }
    if (mods & SHIFT_KEY) != 0 {
        flags |= NSEVENT_FLAG_SHIFT;
    }
    if (mods & CMD_KEY) != 0 {
        flags |= NSEVENT_FLAG_COMMAND;
    }
    flags
}

pub fn modifier_glyph_prefix(modifiers: i32) -> String {
    let mods = modifiers as u32;
    let mut result = String::new();
    if (mods & CONTROL_KEY) != 0 {
        result.push('⌃');
    }
    if (mods & OPTION_KEY) != 0 {
        result.push('⌥');
    }
    if (mods & SHIFT_KEY) != 0 {
        result.push('⇧');
    }
    if (mods & CMD_KEY) != 0 {
        result.push('⌘');
    }
    result
}

pub const fn fixed_key_label(code: i32) -> Option<&'static str> {
    match code {
        0 => Some("A"),
        1 => Some("S"),
        2 => Some("D"),
        3 => Some("F"),
        4 => Some("H"),
        5 => Some("G"),
        6 => Some("Z"),
        7 => Some("X"),
        8 => Some("C"),
        9 => Some("V"),
        11 => Some("B"),
        12 => Some("Q"),
        13 => Some("W"),
        14 => Some("E"),
        15 => Some("R"),
        16 => Some("Y"),
        17 => Some("T"),
        18 => Some("1"),
        19 => Some("2"),
        20 => Some("3"),
        21 => Some("4"),
        22 => Some("6"),
        23 => Some("5"),
        24 => Some("="),
        25 => Some("9"),
        26 => Some("7"),
        27 => Some("-"),
        28 => Some("8"),
        29 => Some("0"),
        30 => Some("]"),
        31 => Some("O"),
        32 => Some("U"),
        33 => Some("["),
        34 => Some("I"),
        35 => Some("P"),
        37 => Some("L"),
        38 => Some("J"),
        39 => Some("'"),
        40 => Some("K"),
        41 => Some(";"),
        42 => Some("\\"),
        43 => Some(","),
        44 => Some("/"),
        45 => Some("N"),
        46 => Some("M"),
        47 => Some("."),
        50 => Some("`"),
        96 => Some("F5"),
        97 => Some("F6"),
        98 => Some("F7"),
        99 => Some("F3"),
        100 => Some("F8"),
        101 => Some("F9"),
        103 => Some("F11"),
        109 => Some("F10"),
        111 => Some("F12"),
        118 => Some("F4"),
        120 => Some("F2"),
        122 => Some("F1"),
        123 => Some("←"),
        124 => Some("→"),
        125 => Some("↓"),
        126 => Some("↑"),
        _ => None,
    }
}

pub fn menu_key_equivalent(combo: KeyCombo) -> Option<(String, u64)> {
    let label = fixed_key_label(combo.key_code)?;
    if label.len() == 1 && label.is_ascii() {
        Some((
            label.to_ascii_lowercase(),
            nsevent_modifiers_from_carbon(combo.modifiers),
        ))
    } else {
        None
    }
}
