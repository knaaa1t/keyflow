use std::error::Error;
use std::fmt;
use std::io;
use std::path::Path;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegSetValueExW,
};
use windows::core::PCWSTR;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "Keyflow";

#[derive(Debug)]
pub struct StartupError {
    operation: &'static str,
    source: io::Error,
}

impl fmt::Display for StartupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.operation, self.source)
    }
}

impl Error for StartupError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.source)
    }
}

pub fn configure(
    enabled: bool,
    project_root: &Path,
    executable: &Path,
) -> Result<(), StartupError> {
    let run_key = encode_wide(RUN_KEY);
    let mut key = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(run_key.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    };
    check_status("could not open the Windows startup registry key", status.0)?;

    let operation = if enabled {
        let value_name = encode_wide(VALUE_NAME);
        let command = startup_command(project_root, executable);
        let value = encode_registry_string(&command);
        let status =
            unsafe { RegSetValueExW(key, PCWSTR(value_name.as_ptr()), None, REG_SZ, Some(&value)) };
        check_status("could not register Keyflow at Windows startup", status.0)
    } else {
        let value_name = encode_wide(VALUE_NAME);
        let status = unsafe { RegDeleteValueW(key, PCWSTR(value_name.as_ptr())) };
        if status.0 == 2 {
            Ok(())
        } else {
            check_status("could not remove Keyflow from Windows startup", status.0)
        }
    };

    let close_status = unsafe { RegCloseKey(key) };
    operation?;
    check_status(
        "could not close the Windows startup registry key",
        close_status.0,
    )
}

fn startup_command(project_root: &Path, executable: &Path) -> String {
    let script = startup_script(project_root, executable);
    let encoded = base64_encode(
        &script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    format!(
        "powershell.exe -NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {encoded}"
    )
}

fn startup_script(project_root: &Path, executable: &Path) -> String {
    let root = powershell_literal(&project_root.to_string_lossy());
    let executable = powershell_literal(&executable.to_string_lossy());
    format!("Start-Process -FilePath {executable} -WorkingDirectory {root} -WindowStyle Hidden")
}

fn powershell_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn encode_registry_string(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn encode_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check_status(operation: &'static str, status: u32) -> Result<(), StartupError> {
    if status == 0 {
        Ok(())
    } else {
        Err(StartupError {
            operation,
            source: io::Error::from_raw_os_error(status as i32),
        })
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = *chunk.get(1).unwrap_or(&0);
        let third = *chunk.get(2).unwrap_or(&0);
        encoded.push(TABLE[(first >> 2) as usize] as char);
        encoded.push(TABLE[(((first & 0b11) << 4) | (second >> 4)) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            TABLE[(((second & 0b1111) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            TABLE[(third & 0b111111) as usize] as char
        } else {
            '='
        });
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::{base64_encode, powershell_literal, startup_command, startup_script};
    use std::path::Path;

    #[test]
    fn startup_command_launches_the_executable_without_a_window() {
        let root = Path::new("C:\\Users\\O'Neil\\keyflow");
        let executable = root.join("target\\release\\keyflow.exe");
        let command = startup_command(root, &executable);

        assert!(command.starts_with("powershell.exe "));
        assert!(command.contains("-WindowStyle Hidden"));
        assert!(command.contains("-EncodedCommand "));
    }

    #[test]
    fn startup_script_launches_the_executable_directly_from_the_project_directory() {
        let root = Path::new("C:\\Users\\O'Neil\\keyflow");
        let executable = root.join("target\\release\\keyflow.exe");
        let script = startup_script(root, &executable);

        assert!(
            script
                .contains("-FilePath 'C:\\Users\\O''Neil\\keyflow\\target\\release\\keyflow.exe'")
        );
        assert!(script.contains("-WorkingDirectory 'C:\\Users\\O''Neil\\keyflow'"));
        assert!(!script.contains("cargo"));
    }

    #[test]
    fn powershell_paths_escape_single_quotes() {
        assert_eq!(powershell_literal("C:\\O'Neil"), "'C:\\O''Neil'");
    }

    #[test]
    fn base64_encodes_padding_correctly() {
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
    }
}
