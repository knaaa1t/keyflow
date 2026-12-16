use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

struct Registration {
    id: i32,
    expression: String,
    action: HotkeyAction,
}

pub struct HotkeyManager {
    registrations: Vec<Registration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyAction {
    Launch(String),
    CommandPrompt,
}

#[derive(Debug)]
pub enum HotkeyError {
    InvalidExpression {
        expression: String,
        reason: String,
    },
    Registration {
        expression: String,
        source: windows::core::Error,
    },
    MessageLoop(io::Error),
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidExpression { expression, reason } => {
                write!(formatter, "invalid hotkey '{expression}': {reason}")
            }
            Self::Registration { expression, source } => {
                write!(
                    formatter,
                    "could not register hotkey '{expression}': {source}"
                )
            }
            Self::MessageLoop(source) => write!(formatter, "Windows message loop failed: {source}"),
        }
    }
}

impl Error for HotkeyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Registration { source, .. } => Some(source),
            Self::MessageLoop(source) => Some(source),
            Self::InvalidExpression { .. } => None,
        }
    }
}

impl HotkeyManager {
    pub fn register(
        hotkeys: &BTreeMap<String, String>,
        command_palette_hotkey: Option<&str>,
    ) -> Result<(Self, Vec<HotkeyError>), HotkeyError> {
        let mut manager = Self {
            registrations: Vec::with_capacity(hotkeys.len()),
        };
        let mut failures = Vec::new();

        for (index, (expression, target)) in hotkeys.iter().enumerate() {
            let (modifiers, virtual_key) = parse_hotkey(expression)?;
            let id = i32::try_from(index + 1).map_err(|_| HotkeyError::InvalidExpression {
                expression: expression.clone(),
                reason: "too many configured hotkeys".to_string(),
            })?;

            let flags = modifiers | MOD_NOREPEAT;
            let result = unsafe { RegisterHotKey(None::<HWND>, id, flags, virtual_key) };
            record_registration(
                &mut manager,
                &mut failures,
                id,
                expression,
                HotkeyAction::Launch(target.clone()),
                result,
            );
        }

        if let Some(expression) = command_palette_hotkey {
            let (modifiers, virtual_key) = parse_hotkey(expression)?;
            let id =
                i32::try_from(hotkeys.len() + 1).map_err(|_| HotkeyError::InvalidExpression {
                    expression: expression.to_string(),
                    reason: "too many configured hotkeys".to_string(),
                })?;
            let flags = modifiers | MOD_NOREPEAT;
            let result = unsafe { RegisterHotKey(None::<HWND>, id, flags, virtual_key) };
            record_registration(
                &mut manager,
                &mut failures,
                id,
                expression,
                HotkeyAction::CommandPrompt,
                result,
            );
        }

        Ok((manager, failures))
    }

    pub fn registered_count(&self) -> usize {
        self.registrations.len()
    }

    pub fn run(&self, mut on_hotkey: impl FnMut(&HotkeyAction)) -> Result<(), HotkeyError> {
        let mut message = MSG::default();
        loop {
            let result = unsafe { GetMessageW(&mut message, None::<HWND>, 0, 0) };
            match result.0 {
                -1 => return Err(HotkeyError::MessageLoop(io::Error::last_os_error())),
                0 => return Ok(()),
                _ if message.message == WM_HOTKEY => {
                    let id = message.wParam.0 as i32;
                    if let Some(registration) = self.registrations.iter().find(|item| item.id == id)
                    {
                        on_hotkey(&registration.action);
                    }
                }
                _ => {}
            }
        }
    }
}

fn record_registration(
    manager: &mut HotkeyManager,
    failures: &mut Vec<HotkeyError>,
    id: i32,
    expression: &str,
    action: HotkeyAction,
    result: windows::core::Result<()>,
) {
    match result {
        Ok(()) => manager.registrations.push(Registration {
            id,
            expression: expression.to_string(),
            action,
        }),
        Err(source) => failures.push(HotkeyError::Registration {
            expression: expression.to_string(),
            source,
        }),
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        for registration in &self.registrations {
            if let Err(error) = unsafe { UnregisterHotKey(None::<HWND>, registration.id) } {
                eprintln!(
                    "Could not unregister hotkey '{}': {error}",
                    registration.expression
                );
            }
        }
    }
}

fn parse_hotkey(expression: &str) -> Result<(HOT_KEY_MODIFIERS, u32), HotkeyError> {
    let parts: Vec<_> = expression.split('+').map(str::trim).collect();
    let key = parts
        .last()
        .copied()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let invalid = |reason: &str| HotkeyError::InvalidExpression {
        expression: expression.to_string(),
        reason: reason.to_string(),
    };

    if parts.len() < 2 || parts[..parts.len() - 1].iter().any(|part| part.is_empty()) {
        return Err(invalid("expected one or more modifiers followed by a key"));
    }

    let mut modifiers = HOT_KEY_MODIFIERS(0);
    for modifier in &parts[..parts.len() - 1] {
        modifiers |= match modifier.to_ascii_lowercase().as_str() {
            "alt" => MOD_ALT,
            "ctrl" | "control" => MOD_CONTROL,
            "shift" => MOD_SHIFT,
            "win" | "windows" => MOD_WIN,
            _ => return Err(invalid(&format!("unsupported modifier '{modifier}'"))),
        };
    }

    if modifiers.0 == 0 {
        return Err(invalid("at least one modifier is required"));
    }
    let virtual_key =
        parse_virtual_key(&key).ok_or_else(|| invalid(&format!("unsupported key '{key}'")))?;
    Ok((modifiers, virtual_key))
}

pub(crate) fn parse_virtual_key(key: &str) -> Option<u32> {
    if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(key.as_bytes()[0].to_ascii_uppercase() as u32);
    }
    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|value| value.parse::<u32>().ok())
    {
        if (1..=24).contains(&number) {
            return Some(0x70 + number - 1);
        }
    }
    match key {
        "space" => Some(0x20),
        "enter" => Some(0x0D),
        "tab" => Some(0x09),
        "escape" | "esc" => Some(0x1B),
        "backspace" => Some(0x08),
        "delete" => Some(0x2E),
        "insert" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "up" => Some(0x26),
        "down" => Some(0x28),
        "left" => Some(0x25),
        "right" => Some(0x27),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HotkeyAction, HotkeyError, HotkeyManager, parse_hotkey, parse_virtual_key,
        record_registration,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT};

    #[test]
    fn maps_modifiers_and_keys() {
        assert_eq!(
            parse_hotkey("alt+ctrl+4").expect("supported hotkey"),
            (MOD_ALT | MOD_CONTROL, b'4' as u32)
        );
        assert_eq!(parse_virtual_key("f12"), Some(0x7B));
        assert_eq!(parse_virtual_key("pageup"), Some(0x21));
        assert_eq!(MOD_NOREPEAT.0, 0x4000);
    }

    #[test]
    fn rejects_unknown_modifiers_and_keys() {
        assert!(parse_hotkey("hyper+a").is_err());
        assert!(parse_hotkey("ctrl+unknown").is_err());
    }

    #[test]
    fn registration_conflicts_do_not_discard_successful_hotkeys() {
        let mut manager = HotkeyManager {
            registrations: Vec::new(),
        };
        let mut failures = Vec::new();
        record_registration(
            &mut manager,
            &mut failures,
            1,
            "alt+ctrl+4",
            HotkeyAction::Launch("discord".into()),
            Ok(()),
        );
        record_registration(
            &mut manager,
            &mut failures,
            2,
            "alt+ctrl+5",
            HotkeyAction::Launch("browser".into()),
            Err(windows::core::Error::from_win32()),
        );

        assert_eq!(manager.registered_count(), 1);
        assert_eq!(failures.len(), 1);
        assert!(matches!(
            &failures[0],
            HotkeyError::Registration { expression, .. } if expression == "alt+ctrl+5"
        ));
        manager.registrations.clear();
    }
}
