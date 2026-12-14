//! Trigger conversion between Quorb combinations and XDG portal triggers.

use std::collections::BTreeMap;

use super::BoundShortcut;

#[derive(Debug, Clone, Copy, Default)]
struct Modifiers {
    ctrl: bool,
    alt: bool,
    shift: bool,
    logo: bool,
}

fn apply_modifier(mods: &mut Modifiers, token: &str) -> bool {
    match token.to_ascii_uppercase().as_str() {
        "CTRL" | "CONTROL" => mods.ctrl = true,
        "ALT" | "OPTION" => mods.alt = true,
        "SHIFT" => mods.shift = true,
        "SUPER" | "META" | "COMMAND" | "CMD" | "WIN" | "LOGO" => mods.logo = true,
        _ => return false,
    }
    true
}

fn format_portal_trigger(mods: Modifiers, key: &str) -> String {
    let mut parts = Vec::with_capacity(5);
    if mods.ctrl {
        parts.push("CTRL");
    }
    if mods.alt {
        parts.push("ALT");
    }
    if mods.shift {
        parts.push("SHIFT");
    }
    if mods.logo {
        parts.push("LOGO");
    }
    parts.push(key);
    parts.join("+")
}

fn format_quorb_trigger(mods: Modifiers, key: &str) -> String {
    let mut parts = Vec::with_capacity(5);
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.logo {
        parts.push("Super");
    }
    parts.push(key);
    parts.join("+")
}

fn function_key(token: &str) -> Option<String> {
    let upper = token.to_ascii_uppercase();
    let number = upper.strip_prefix('F')?;
    if number.is_empty() || number.starts_with('0') {
        return None;
    }
    let value: u8 = number.parse().ok()?;
    if (1..=24).contains(&value) {
        Some(format!("F{value}"))
    } else {
        None
    }
}

/// Converts a saved Quorb combination (`Ctrl+Alt+U`) to the portal
/// `preferred_trigger` syntax (`CTRL+ALT+u`).
pub(crate) fn quorb_to_portal_trigger(combo: &str) -> Option<String> {
    let mut mods = Modifiers::default();
    let mut key = None;
    for raw in combo.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            return None;
        }
        if apply_modifier(&mut mods, token) {
            continue;
        }
        if key.is_some() {
            return None;
        }
        key = Some(quorb_key_to_portal(token)?);
    }
    let key = key?;
    Some(format_portal_trigger(mods, &key))
}

/// Converts a portal trigger / `trigger_description` back to the Quorb
/// combination format. A description that does not follow the XDG trigger
/// syntax returns `None`; callers keep the raw description in that case.
pub(crate) fn from_portal_trigger(trigger: &str) -> Option<String> {
    let mut mods = Modifiers::default();
    let mut key = None;
    for raw in trigger.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            return None;
        }
        if apply_modifier(&mut mods, token) {
            continue;
        }
        if key.is_some() {
            return None;
        }
        key = Some(portal_key_to_quorb(token)?);
    }
    let key = key?;
    Some(format_quorb_trigger(mods, &key))
}

fn quorb_key_to_portal(token: &str) -> Option<String> {
    let mut chars = token.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_lowercase().to_string());
        }
        if ch.is_ascii_digit() {
            return Some(ch.to_string());
        }
        return None;
    }
    if let Some(function) = function_key(token) {
        return Some(function);
    }
    let mapped = match token.to_ascii_uppercase().as_str() {
        "BACKQUOTE" => "grave",
        "BACKSLASH" => "backslash",
        "BRACKETLEFT" => "bracketleft",
        "BRACKETRIGHT" => "bracketright",
        "COMMA" => "comma",
        "EQUAL" => "equal",
        "MINUS" => "minus",
        "PERIOD" => "period",
        "QUOTE" => "apostrophe",
        "SEMICOLON" => "semicolon",
        "SLASH" => "slash",
        "BACKSPACE" => "BackSpace",
        "CAPSLOCK" => "Caps_Lock",
        "ENTER" | "RETURN" => "Return",
        "SPACE" => "space",
        "TAB" => "Tab",
        "DELETE" => "Delete",
        "END" => "End",
        "HOME" => "Home",
        "INSERT" => "Insert",
        "PAGEDOWN" => "Page_Down",
        "PAGEUP" => "Page_Up",
        "PRINTSCREEN" => "Print",
        "SCROLLLOCK" => "Scroll_Lock",
        "ARROWDOWN" | "DOWN" => "Down",
        "ARROWLEFT" | "LEFT" => "Left",
        "ARROWRIGHT" | "RIGHT" => "Right",
        "ARROWUP" | "UP" => "Up",
        "NUMLOCK" => "Num_Lock",
        "ESCAPE" | "ESC" => "Escape",
        "PAUSE" | "PAUSEBREAK" => "Pause",
        "NUMPAD0" | "NUM0" => "KP_0",
        "NUMPAD1" | "NUM1" => "KP_1",
        "NUMPAD2" | "NUM2" => "KP_2",
        "NUMPAD3" | "NUM3" => "KP_3",
        "NUMPAD4" | "NUM4" => "KP_4",
        "NUMPAD5" | "NUM5" => "KP_5",
        "NUMPAD6" | "NUM6" => "KP_6",
        "NUMPAD7" | "NUM7" => "KP_7",
        "NUMPAD8" | "NUM8" => "KP_8",
        "NUMPAD9" | "NUM9" => "KP_9",
        "NUMPADADD" | "NUMADD" | "NUMPADPLUS" | "NUMPLUS" => "KP_Add",
        "NUMPADDECIMAL" | "NUMDECIMAL" => "KP_Decimal",
        "NUMPADDIVIDE" | "NUMDIVIDE" => "KP_Divide",
        "NUMPADENTER" | "NUMENTER" => "KP_Enter",
        "NUMPADEQUAL" | "NUMEQUAL" => "KP_Equal",
        "NUMPADMULTIPLY" | "NUMMULTIPLY" => "KP_Multiply",
        "NUMPADSUBTRACT" | "NUMSUBTRACT" => "KP_Subtract",
        _ => return None,
    };
    Some(mapped.to_owned())
}

fn portal_key_to_quorb(token: &str) -> Option<String> {
    let mut chars = token.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_uppercase().to_string());
        }
        if ch.is_ascii_digit() {
            return Some(ch.to_string());
        }
        return None;
    }
    if let Some(function) = function_key(token) {
        return Some(function);
    }
    let mapped = match token.to_ascii_uppercase().as_str() {
        "GRAVE" | "BACKQUOTE" => "Backquote",
        "BACKSLASH" => "Backslash",
        "BRACKETLEFT" => "BracketLeft",
        "BRACKETRIGHT" => "BracketRight",
        "COMMA" => "Comma",
        "EQUAL" => "Equal",
        "MINUS" => "Minus",
        "PERIOD" => "Period",
        "APOSTROPHE" | "QUOTE" => "Quote",
        "SEMICOLON" => "Semicolon",
        "SLASH" => "Slash",
        "BACKSPACE" => "Backspace",
        "CAPS_LOCK" | "CAPSLOCK" => "CapsLock",
        "RETURN" | "ENTER" => "Enter",
        "SPACE" => "Space",
        "TAB" => "Tab",
        "DELETE" => "Delete",
        "END" => "End",
        "HOME" => "Home",
        "INSERT" => "Insert",
        "PAGE_DOWN" | "PAGEDOWN" => "PageDown",
        "PAGE_UP" | "PAGEUP" => "PageUp",
        "PRINT" | "PRINTSCREEN" => "PrintScreen",
        "SCROLL_LOCK" | "SCROLLLOCK" => "ScrollLock",
        "DOWN" | "ARROWDOWN" => "Down",
        "LEFT" | "ARROWLEFT" => "Left",
        "RIGHT" | "ARROWRIGHT" => "Right",
        "UP" | "ARROWUP" => "Up",
        "NUM_LOCK" | "NUMLOCK" => "NumLock",
        "ESCAPE" | "ESC" => "Escape",
        "PAUSE" | "PAUSEBREAK" => "Pause",
        "KP_0" => "Numpad0",
        "KP_1" => "Numpad1",
        "KP_2" => "Numpad2",
        "KP_3" => "Numpad3",
        "KP_4" => "Numpad4",
        "KP_5" => "Numpad5",
        "KP_6" => "Numpad6",
        "KP_7" => "Numpad7",
        "KP_8" => "Numpad8",
        "KP_9" => "Numpad9",
        "KP_ADD" => "NumpadAdd",
        "KP_DECIMAL" => "NumpadDecimal",
        "KP_DIVIDE" => "NumpadDivide",
        "KP_ENTER" => "NumpadEnter",
        "KP_EQUAL" => "NumpadEqual",
        "KP_MULTIPLY" => "NumpadMultiply",
        "KP_SUBTRACT" => "NumpadSubtract",
        _ => return None,
    };
    Some(mapped.to_owned())
}

/// Extracts the desktop-assigned triggers from a portal response. Known XDG
/// triggers are converted back to Quorb format; an unfamiliar description is
/// kept verbatim so the UI can still show what the desktop reported.
pub(crate) fn extract_triggers(shortcuts: &[BoundShortcut]) -> BTreeMap<String, String> {
    shortcuts
        .iter()
        .map(|shortcut| {
            let trigger = from_portal_trigger(&shortcut.trigger_description)
                .unwrap_or_else(|| shortcut.trigger_description.clone());
            (shortcut.id.clone(), trigger)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_quorb_combinations_to_the_xdg_trigger_syntax() {
        assert_eq!(
            quorb_to_portal_trigger("Ctrl+Alt+U").as_deref(),
            Some("CTRL+ALT+u")
        );
        assert_eq!(
            quorb_to_portal_trigger("Ctrl+Alt+I").as_deref(),
            Some("CTRL+ALT+i")
        );
        assert_eq!(
            quorb_to_portal_trigger("Alt+Super+I").as_deref(),
            Some("ALT+LOGO+i")
        );
        assert_eq!(
            quorb_to_portal_trigger("Ctrl+Shift+1").as_deref(),
            Some("CTRL+SHIFT+1")
        );
        assert_eq!(
            quorb_to_portal_trigger("Ctrl+F5").as_deref(),
            Some("CTRL+F5")
        );
        assert_eq!(
            quorb_to_portal_trigger("Ctrl+Alt+Return").as_deref(),
            Some("CTRL+ALT+Return")
        );
        assert_eq!(
            quorb_to_portal_trigger("Ctrl+Enter").as_deref(),
            Some("CTRL+Return")
        );
        assert_eq!(quorb_to_portal_trigger("Alt+Up").as_deref(), Some("ALT+Up"));
    }

    #[test]
    fn converts_portal_triggers_back_to_quorb_combinations() {
        assert_eq!(
            from_portal_trigger("CTRL+ALT+u").as_deref(),
            Some("Ctrl+Alt+U")
        );
        assert_eq!(
            from_portal_trigger("ALT+LOGO+i").as_deref(),
            Some("Alt+Super+I")
        );
        assert_eq!(
            from_portal_trigger("CTRL+SHIFT+1").as_deref(),
            Some("Ctrl+Shift+1")
        );
        assert_eq!(from_portal_trigger("CTRL+F5").as_deref(), Some("Ctrl+F5"));
        assert_eq!(
            from_portal_trigger("CTRL+ALT+Return").as_deref(),
            Some("Ctrl+Alt+Enter")
        );
        assert_eq!(
            from_portal_trigger("Ctrl+Alt+u").as_deref(),
            Some("Ctrl+Alt+U")
        );
    }

    #[test]
    fn trigger_conversion_round_trips_common_combinations() {
        for combo in [
            "Ctrl+Alt+U",
            "Ctrl+Alt+I",
            "Ctrl+Alt+R",
            "Ctrl+Shift+1",
            "Alt+Super+I",
            "Ctrl+F5",
            "F24",
            "Ctrl+Space",
            "Ctrl+Alt+Up",
            "Ctrl+Alt+PageUp",
            "Ctrl+Alt+Minus",
        ] {
            let portal = quorb_to_portal_trigger(combo).expect(combo);
            assert_eq!(
                from_portal_trigger(&portal).as_deref(),
                Some(combo),
                "{combo} -> {portal}"
            );
        }
    }

    #[test]
    fn rejects_invalid_triggers() {
        assert_eq!(quorb_to_portal_trigger(""), None);
        assert_eq!(quorb_to_portal_trigger("Ctrl+Alt+"), None);
        assert_eq!(quorb_to_portal_trigger("Ctrl+Alt+NoSuchKey"), None);
        assert_eq!(quorb_to_portal_trigger("Ctrl"), None);
        assert_eq!(from_portal_trigger(""), None);
        assert_eq!(from_portal_trigger("CTRL+ALT+NoSuchKey"), None);
        assert_eq!(from_portal_trigger("CTRL+NUM+a"), None);
    }

    fn bound(id: &str, trigger: &str) -> BoundShortcut {
        BoundShortcut {
            id: id.into(),
            description: "desc".into(),
            trigger_description: trigger.into(),
        }
    }

    #[test]
    fn extracts_registered_triggers_from_the_portal_response() {
        let response = vec![
            bound("toggle", "CTRL+ALT+u"),
            bound("refresh", "CTRL+SHIFT+r"),
        ];
        let triggers = extract_triggers(&response);
        assert_eq!(
            triggers.get("toggle").map(String::as_str),
            Some("Ctrl+Alt+U")
        );
        assert_eq!(
            triggers.get("refresh").map(String::as_str),
            Some("Ctrl+Shift+R")
        );
    }
}
