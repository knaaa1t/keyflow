use crate::hotkeys::parse_virtual_key;
use crate::interpreter::{Automation, ExecutionControl};
use std::mem::size_of;
use std::time::Duration;
use windows::Win32::Foundation::{E_NOINTERFACE, HWND, LPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationValuePattern,
    TreeScope_Subtree, UIA_EditControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextW, IsWindowVisible,
};
use windows::core::{BOOL, BSTR};

const WINDOW_POLL_INTERVAL: Duration = Duration::from_millis(100);
const INPUT_POLL_INTERVAL: Duration = Duration::from_millis(150);

struct ComApartment;

impl ComApartment {
    fn initialize() -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct VerifiedInput {
    element: IUIAutomationElement,
    value_pattern: IUIAutomationValuePattern,
}

pub struct WindowsAutomation {
    automation: IUIAutomation,
    window: Option<(HWND, String)>,
    input: Option<VerifiedInput>,
    _apartment: ComApartment,
}

impl WindowsAutomation {
    pub fn new() -> windows::core::Result<Self> {
        let apartment = ComApartment::initialize()?;
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self {
            automation,
            window: None,
            input: None,
            _apartment: apartment,
        })
    }

    fn find_window(&self, title: &str) -> windows::core::Result<Option<HWND>> {
        let mut search = WindowSearch {
            title: title.to_string(),
            window: None,
        };
        unsafe {
            EnumWindows(
                Some(find_window_callback),
                LPARAM(&mut search as *mut WindowSearch as isize),
            )?;
        }
        Ok(search.window)
    }

    fn find_edit_input(&self, window: HWND) -> windows::core::Result<Option<VerifiedInput>> {
        let root = unsafe { self.automation.ElementFromHandle(window)? };
        let condition = unsafe { self.automation.CreateTrueCondition()? };
        let elements = unsafe { root.FindAll(TreeScope_Subtree, &condition)? };
        let length = unsafe { elements.Length()? };

        for index in 0..length {
            let element = unsafe { elements.GetElement(index)? };
            if unsafe { element.CurrentControlType()? } != UIA_EditControlTypeId
                || unsafe { element.CurrentIsEnabled()? }.0 == 0
                || unsafe { element.CurrentIsKeyboardFocusable()? }.0 == 0
                || unsafe { element.CurrentHasKeyboardFocus()? }.0 == 0
            {
                continue;
            }

            let value_pattern: IUIAutomationValuePattern =
                match unsafe { element.GetCurrentPatternAs(UIA_ValuePatternId) } {
                    Ok(pattern) => pattern,
                    Err(error) if error.code() == E_NOINTERFACE => continue,
                    Err(error) => return Err(error),
                };
            if unsafe { value_pattern.CurrentIsReadOnly()? }.0 != 0 {
                continue;
            }

            return Ok(Some(VerifiedInput {
                element,
                value_pattern,
            }));
        }
        Ok(None)
    }

    fn verify_target(&self, require_focus: bool) -> Result<(HWND, &VerifiedInput), String> {
        let (window, title) = self
            .window
            .as_ref()
            .ok_or_else(|| "WAIT_WINDOW must succeed before input commands".to_string())?;
        let input = self
            .input
            .as_ref()
            .ok_or_else(|| "WAIT_INPUT must succeed before TYPE or KEY".to_string())?;
        if !window_title_matches(*window, title) {
            return Err("the verified target window is no longer available".to_string());
        }
        let has_keyboard_focus = unsafe { input.element.CurrentHasKeyboardFocus() }
            .map_err(|error| error.to_string())?
            .0
            != 0;
        if unsafe { input.element.CurrentControlType() }.map_err(|error| error.to_string())?
            != UIA_EditControlTypeId
            || unsafe { input.element.CurrentIsEnabled() }
                .map_err(|error| error.to_string())?
                .0
                == 0
            || unsafe { input.element.CurrentIsKeyboardFocusable() }
                .map_err(|error| error.to_string())?
                .0
                == 0
            || unsafe { input.value_pattern.CurrentIsReadOnly() }
                .map_err(|error| error.to_string())?
                .0
                != 0
        {
            return Err("the verified UI Automation input control is no longer usable".to_string());
        }
        if require_focus && (unsafe { GetForegroundWindow() } != *window || !has_keyboard_focus) {
            return Err(
                "refusing to TYPE because the verified input control is not focused".to_string(),
            );
        }
        Ok((*window, input))
    }
}

impl Automation for WindowsAutomation {
    fn wait_window(&mut self, title: &str, control: &ExecutionControl) -> Result<(), String> {
        loop {
            control.check().map_err(|error| error.to_string())?;
            let window = self.find_window(title).map_err(|error| error.to_string())?;
            control.check().map_err(|error| error.to_string())?;
            if let Some(window) = window {
                self.window = Some((window, title.to_string()));
                self.input = None;
                return Ok(());
            }
            control
                .pause(WINDOW_POLL_INTERVAL)
                .map_err(|error| error.to_string())?;
        }
    }

    fn wait_input(&mut self, control: &ExecutionControl) -> Result<(), String> {
        let (window, title) = self
            .window
            .as_ref()
            .ok_or_else(|| "WAIT_WINDOW must succeed before WAIT_INPUT".to_string())?;
        let window = *window;
        let title = title.clone();
        loop {
            control.check().map_err(|error| error.to_string())?;
            if !window_title_matches(window, &title) {
                return Err("the verified target window is no longer available".to_string());
            }
            let input = self
                .find_edit_input(window)
                .map_err(|error| error.to_string())?;
            control.check().map_err(|error| error.to_string())?;
            if let Some(input) = input {
                self.input = Some(input);
                return Ok(());
            }
            control
                .pause(INPUT_POLL_INTERVAL)
                .map_err(|error| error.to_string())?;
        }
    }

    fn type_text(&mut self, text: &str, control: &ExecutionControl) -> Result<(), String> {
        control.check().map_err(|error| error.to_string())?;
        let (_, input) = self.verify_target(true)?;
        let value = BSTR::from(text);
        unsafe { input.value_pattern.SetValue(&value) }.map_err(|error| error.to_string())?;
        control.check().map_err(|error| error.to_string())
    }

    fn send_key(&mut self, key: &str, control: &ExecutionControl) -> Result<(), String> {
        control.check().map_err(|error| error.to_string())?;
        let (window, input) = self.verify_target(false)?;
        let virtual_key =
            parse_virtual_key(key).ok_or_else(|| format!("unsupported key '{key}'"))?;
        unsafe { input.element.SetFocus() }.map_err(|error| error.to_string())?;
        control.check().map_err(|error| error.to_string())?;
        if unsafe { GetForegroundWindow() } != window
            || unsafe { input.element.CurrentHasKeyboardFocus() }
                .map_err(|error| error.to_string())?
                .0
                == 0
        {
            return Err(
                "refusing to send KEY because the verified target does not have focus".into(),
            );
        }

        let key_events = [
            keyboard_input(virtual_key, KEYBD_EVENT_FLAGS(0)),
            keyboard_input(virtual_key, KEYEVENTF_KEYUP),
        ];
        let inserted = unsafe {
            SendInput(
                &key_events,
                i32::try_from(size_of::<INPUT>()).expect("INPUT size fits in i32"),
            )
        };
        if inserted != key_events.len() as u32 {
            let release = if inserted == 1 {
                unsafe {
                    SendInput(
                        &key_events[1..],
                        i32::try_from(size_of::<INPUT>()).expect("INPUT size fits in i32"),
                    )
                }
            } else {
                0
            };
            return Err(format!(
                "Windows accepted {inserted} of {} key events; key-release recovery accepted {release}",
                key_events.len(),
            ));
        }
        control.check().map_err(|error| error.to_string())
    }
}

fn keyboard_input(key: u32, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(key as u16),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

struct WindowSearch {
    title: String,
    window: Option<HWND>,
}

unsafe extern "system" fn find_window_callback(hwnd: HWND, data: LPARAM) -> BOOL {
    let search = unsafe { &mut *(data.0 as *mut WindowSearch) };
    if unsafe { IsWindowVisible(hwnd) }.0 == 0 {
        return BOOL(1);
    }

    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if length <= 0 {
        return BOOL(1);
    }
    let current_title = String::from_utf16_lossy(&buffer[..length as usize]);
    if search.window.is_none() && current_title.eq_ignore_ascii_case(&search.title) {
        search.window = Some(hwnd);
    }
    BOOL(1)
}

fn window_title_matches(window: HWND, expected: &str) -> bool {
    if unsafe { IsWindowVisible(window) }.0 == 0 {
        return false;
    }
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    length > 0
        && String::from_utf16_lossy(&buffer[..length as usize]).eq_ignore_ascii_case(expected)
}

#[cfg(test)]
mod tests {
    use super::window_title_matches;

    #[test]
    fn empty_titles_are_never_a_verified_window() {
        assert!(!window_title_matches(
            windows::Win32::Foundation::HWND::default(),
            "Example"
        ));
    }
}
