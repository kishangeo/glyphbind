//! Keys of a real keyboard on an iPad or iPhone (USB codes from Glue.m) as the interface's events.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use egui::{Event, Key, Modifiers};

/// The events for "<USB code> <modifiers held>" (1 Shift, 2 Control, 4 Option, 8 Command).
pub fn events(line: &str) -> Vec<Event> {
    let mut n = line.split_whitespace().map(|v| v.parse::<usize>().unwrap_or(0));
    let (code, held) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
    let modifiers = Modifiers { shift: held & 1 > 0, ctrl: held & 2 > 0, alt: held & 4 > 0, mac_cmd: held & 8 > 0, command: held & 8 > 0 };
    let Some(key) = key(code) else { return vec![] };
    match key {
        Key::C if modifiers.command && !modifiers.shift => return vec![Event::Copy],
        Key::X if modifiers.command => return vec![Event::Cut],
        _ => {}
    }
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).to_vec()
}

fn key(code: usize) -> Option<Key> {
    use Key::*;
    const LETTERS: [Key; 26] = [A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z];
    const DIGITS: [Key; 10] = [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9, Num0];
    const FUNCTION: [Key; 12] = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
    Some(match code {
        0x04..=0x1D => LETTERS[code - 0x04],
        0x1E..=0x27 => DIGITS[code - 0x1E],
        0x3A..=0x45 => FUNCTION[code - 0x3A],
        0x28 | 0x58 => Enter,
        0x29 => Escape,
        0x2A => Backspace,
        0x2B => Tab,
        0x2C => Space,
        0x2D | 0x56 => Minus,
        0x2E => Equals,
        0x57 => Plus,
        0x2F => OpenBracket,
        0x30 => CloseBracket,
        0x31 => Backslash,
        0x33 => Semicolon,
        0x34 => Quote,
        0x35 => Backtick,
        0x36 => Comma,
        0x37 => Period,
        0x38 => Slash,
        0x4A => Home,
        0x4B => PageUp,
        0x4C => Delete,
        0x4D => End,
        0x4E => PageDown,
        0x4F => ArrowRight,
        0x50 => ArrowLeft,
        0x51 => ArrowDown,
        0x52 => ArrowUp,
        _ => return None,
    })
}

#[test]
fn usb_codes_become_keys() {
    assert!(matches!(events("9 8")[..], [Event::Key { key: Key::F, pressed: true, modifiers: Modifiers { command: true, .. }, .. }, Event::Key { pressed: false, .. }]));
    assert!(matches!(events("6 8")[..], [Event::Copy]));
    assert!(matches!(events("78 0")[..], [Event::Key { key: Key::PageDown, .. }, _]));
    assert!(matches!(events("39 0")[..], [Event::Key { key: Key::Num0, .. }, _]));
    assert!(events("999 0").is_empty() && events("").is_empty());
}
