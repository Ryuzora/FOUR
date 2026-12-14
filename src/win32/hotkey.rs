//! Global hotkey parser and `RegisterHotKey` wrapper.
//!
//! Uses Windows' native `RegisterHotKey` API (never a low-level keyboard hook)
//! so there is zero global keystroke overhead while FOUR is hidden.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey, VK_SPACE,
};

pub const HOTKEY_ID_TOGGLE: i32 = 1;

/// Parsed hotkey combination ready for `RegisterHotKey`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeySpec {
    pub modifiers: HOT_KEY_MODIFIERS,
    pub vk: u32,
}

impl HotkeySpec {
    /// Parses a human-readable hotkey string such as `"Alt+Space"`, `"Ctrl+Shift+K"`, or `"Win+Alt+Space"`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut modifiers = MOD_NOREPEAT;
        let mut vk: Option<u32> = None;

        for raw_part in spec.split('+') {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "alt" => modifiers |= MOD_ALT,
                "ctrl" | "control" => modifiers |= MOD_CONTROL,
                "shift" => modifiers |= MOD_SHIFT,
                "win" | "super" | "meta" => modifiers |= MOD_WIN,
                "space" => vk = Some(u32::from(VK_SPACE.0)),
                key if key.len() == 1 => {
                    let b = key.as_bytes()[0].to_ascii_uppercase();
                    if b.is_ascii_alphanumeric() {
                        vk = Some(u32::from(b));
                    } else {
                        return Err(format!("Unsupported hotkey character: '{part}'"));
                    }
                }
                other => return Err(format!("Unsupported hotkey token: '{other}'")),
            }
        }

        let vk = vk.ok_or_else(|| format!("Hotkey '{spec}' is missing a main key"))?;
        if modifiers == MOD_NOREPEAT {
            return Err(format!(
                "Hotkey '{spec}' must include at least one modifier (Alt, Ctrl, Shift, or Win)"
            ));
        }

        Ok(Self { modifiers, vk })
    }
}

pub fn register(hwnd: HWND, id: i32, spec: HotkeySpec) -> Result<(), String> {
    // SAFETY: `hwnd` is a valid window owned by the current thread.
    unsafe { RegisterHotKey(Some(hwnd), id, spec.modifiers, spec.vk) }
        .map_err(|e| format!("RegisterHotKey failed (hotkey may already be in use): {e}"))
}

pub fn unregister(hwnd: HWND, id: i32) {
    // SAFETY: Unregistering a hotkey previously registered on `hwnd` is safe.
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_alt_space() {
        let spec = HotkeySpec::parse("Alt+Space").unwrap();
        assert_eq!(spec.modifiers, MOD_ALT | MOD_NOREPEAT);
        assert_eq!(spec.vk, u32::from(VK_SPACE.0));
    }

    #[test]
    fn parses_multi_modifier_letter() {
        let spec = HotkeySpec::parse("Ctrl + Shift + k").unwrap();
        assert_eq!(spec.modifiers, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT);
        assert_eq!(spec.vk, u32::from(b'K'));
    }

    #[test]
    fn rejects_hotkey_without_modifier() {
        assert!(HotkeySpec::parse("Space").is_err());
    }
}
