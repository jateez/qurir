//! GPUI keystrokes to vim key presses.

use gpui::Keystroke;
use qurir_vim::{Key, KeyPress};

/// `None` for keys vim doesn't use (Alt/Win combinations, F-keys, lone modifiers).
pub fn to_key_press(stroke: &Keystroke) -> Option<KeyPress> {
    let mods = &stroke.modifiers;
    if mods.alt || mods.platform {
        return None;
    }
    let named = match stroke.key.as_str() {
        "enter" => Some(Key::Enter),
        "escape" => Some(Key::Esc),
        "backspace" => Some(Key::Backspace),
        "delete" => Some(Key::Delete),
        "tab" if mods.shift => Some(Key::BackTab),
        "tab" => Some(Key::Tab),
        "left" => Some(Key::Left),
        "right" => Some(Key::Right),
        "up" => Some(Key::Up),
        "down" => Some(Key::Down),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        _ => None,
    };
    if let Some(key) = named {
        return Some(KeyPress { key, ctrl: mods.control, shift: mods.shift });
    }
    if mods.control {
        let c = if stroke.key == "space" { ' ' } else { single_char(&stroke.key)? };
        return Some(KeyPress { shift: mods.shift, ..KeyPress::ctrl(c.to_ascii_lowercase()) });
    }
    let text = match (&stroke.key_char, stroke.key.as_str()) {
        (Some(text), _) => text.as_str(),
        (None, "space") => " ",
        (None, key) => key,
    };
    single_char(text).map(KeyPress::char)
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}
