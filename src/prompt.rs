use std::collections::BTreeMap;
use std::ffi::c_void;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    AllocConsole, FreeConsole, GetConsoleWindow, GetStdHandle, ReadConsoleW, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleTitleW, WriteConsoleW,
};
use windows::core::PCWSTR;

struct ConsoleSession {
    input: HANDLE,
    output: HANDLE,
    owns_console: bool,
}

impl ConsoleSession {
    fn open() -> windows::core::Result<Self> {
        let owns_console = unsafe { GetConsoleWindow() }.0.is_null();
        if owns_console {
            unsafe { AllocConsole()? };
        }
        let mut session = Self {
            input: HANDLE::default(),
            output: HANDLE::default(),
            owns_console,
        };
        session.input = unsafe { GetStdHandle(STD_INPUT_HANDLE)? };
        session.output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE)? };
        let title = encode_wide("Keyflow command");
        unsafe { SetConsoleTitleW(PCWSTR(title.as_ptr()))? };
        Ok(session)
    }

    fn write(&self, text: &str) -> windows::core::Result<()> {
        let buffer = encode_wide(text);
        let mut offset = 0;
        while offset < buffer.len() {
            let mut written = 0;
            unsafe {
                WriteConsoleW(self.output, &buffer[offset..], Some(&mut written), None)?;
            }
            if written == 0 {
                return Err(windows::core::Error::from_win32());
            }
            offset += written as usize;
        }
        Ok(())
    }

    fn read_line(&self) -> windows::core::Result<Option<String>> {
        let mut buffer = [0u16; 512];
        let mut read = 0;
        unsafe {
            ReadConsoleW(
                self.input,
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len() as u32,
                &mut read,
                None,
            )?;
        }
        let read = read as usize;
        if read == buffer.len() && !buffer[..read].contains(&(b'\n' as u16)) {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf16_lossy(&buffer[..read])
                .trim_matches(['\r', '\n'])
                .to_string(),
        ))
    }
}

impl Drop for ConsoleSession {
    fn drop(&mut self) {
        if self.owns_console {
            if let Err(error) = unsafe { FreeConsole() } {
                eprintln!("Could not close the Keyflow command console: {error}");
            }
        }
    }
}

pub fn detach_startup_console() -> windows::core::Result<()> {
    if !unsafe { GetConsoleWindow() }.0.is_null() {
        unsafe { FreeConsole()? };
    }
    Ok(())
}

pub fn run(
    commands: &BTreeMap<String, String>,
    mut execute: impl FnMut(&str) -> Result<(), String>,
) -> windows::core::Result<()> {
    let console = ConsoleSession::open()?;
    console
        .write("Keyflow command prompt. Press Enter on an empty line or type exit to close.\r\n")?;

    loop {
        console.write("keyflow> ")?;
        let Some(input) = console.read_line()? else {
            console.write("Input is too long; closing the prompt.\r\n")?;
            return Ok(());
        };
        let alias = input.trim().to_ascii_lowercase();
        if alias.is_empty() || alias == "exit" || alias.starts_with('\u{1b}') {
            return Ok(());
        }

        match commands.get(&alias) {
            Some(target) => match execute(target) {
                Ok(()) => console.write("Started.\r\n")?,
                Err(error) => console.write(&format!("Error: {error}\r\n"))?,
            },
            None => console.write("Unknown alias. Try again.\r\n")?,
        }
    }
}

fn encode_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
