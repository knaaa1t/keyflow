use std::error::Error;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

#[derive(Debug)]
pub enum LaunchError {
    InvalidTarget(String),
    NotFound(String),
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    ShellExecute {
        path: PathBuf,
        result: isize,
    },
    ShellExecuteUrl {
        url: String,
        result: isize,
    },
}

impl fmt::Display for LaunchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget(message) => write!(formatter, "invalid launch target: {message}"),
            Self::NotFound(target) => write!(formatter, "launch target was not found: '{target}'"),
            Self::Io { path, source } => {
                write!(formatter, "could not launch '{}': {source}", path.display())
            }
            Self::ShellExecute { path, result } => write!(
                formatter,
                "Windows could not open '{}'; ShellExecute returned {result}",
                path.display()
            ),
            Self::ShellExecuteUrl { url, result } => write!(
                formatter,
                "Windows could not open URL '{url}'; ShellExecute returned {result}"
            ),
        }
    }
}

impl Error for LaunchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResolvedTarget {
    File(PathBuf),
    Script(PathBuf),
}

pub struct Launcher {
    root: PathBuf,
}

impl Launcher {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, LaunchError> {
        let root = root
            .as_ref()
            .canonicalize()
            .map_err(|source| LaunchError::Io {
                path: root.as_ref().to_path_buf(),
                source,
            })?;
        if !root.is_dir() {
            return Err(LaunchError::InvalidTarget(format!(
                "'{}' is not a directory",
                root.display()
            )));
        }
        Ok(Self { root })
    }

    pub fn resolve_target(&self, target: &str) -> Result<ResolvedTarget, LaunchError> {
        let target = target.trim();
        if target.is_empty() {
            return Err(LaunchError::InvalidTarget(
                "target cannot be empty".to_string(),
            ));
        }

        let requested = Path::new(target);
        let candidates = if requested.is_absolute() {
            vec![requested.to_path_buf()]
        } else if has_path_separator(target) {
            vec![self.root.join(requested)]
        } else if requested.extension().is_some() {
            vec![
                self.root.join("shortcuts").join(requested),
                self.root.join(requested),
            ]
        } else {
            vec![
                self.root.join("shortcuts").join(format!("{target}.lnk")),
                self.root.join("shortcuts").join(format!("{target}.exe")),
                self.root.join("scripts").join(format!("{target}.kfs")),
            ]
        };

        for candidate in candidates {
            match candidate.metadata() {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(source) => {
                    return Err(LaunchError::Io {
                        path: candidate,
                        source,
                    });
                }
            }
            let canonical = candidate.canonicalize().map_err(|source| LaunchError::Io {
                path: candidate.clone(),
                source,
            })?;
            if !requested.is_absolute() && !canonical.starts_with(&self.root) {
                return Err(LaunchError::InvalidTarget(format!(
                    "'{}' resolves outside the project directory",
                    candidate.display()
                )));
            }
            return self.classify(canonical);
        }

        Err(LaunchError::NotFound(target.to_string()))
    }

    pub fn resolve_script(&self, script: &str) -> Result<PathBuf, LaunchError> {
        let script = script.trim();
        if script.is_empty() {
            return Err(LaunchError::InvalidTarget(
                "script path cannot be empty".to_string(),
            ));
        }

        let requested = Path::new(script);
        let scripts_root = self.root.join("scripts");
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else if has_path_separator(script) {
            self.root.join(requested)
        } else if requested.extension().is_some() {
            scripts_root.join(requested)
        } else {
            scripts_root.join(format!("{script}.kfs"))
        };

        let canonical = candidate.canonicalize().map_err(|source| LaunchError::Io {
            path: candidate.clone(),
            source,
        })?;
        let canonical_scripts_root =
            scripts_root
                .canonicalize()
                .map_err(|source| LaunchError::Io {
                    path: scripts_root,
                    source,
                })?;
        if !canonical.starts_with(canonical_scripts_root) {
            return Err(LaunchError::InvalidTarget(format!(
                "script '{}' must be inside the scripts directory",
                canonical.display()
            )));
        }
        let metadata = canonical.metadata().map_err(|source| LaunchError::Io {
            path: canonical.clone(),
            source,
        })?;
        if !metadata.is_file() || !has_extension(&canonical, "kfs") {
            return Err(LaunchError::InvalidTarget(format!(
                "'{}' is not a .kfs script file",
                canonical.display()
            )));
        }
        Ok(canonical)
    }

    pub(crate) fn launch_file(&self, path: &Path) -> Result<(), LaunchError> {
        if has_blocked_script_extension(path) {
            return Err(LaunchError::InvalidTarget(format!(
                "script-like file '{}' cannot be opened; use a .kfs script instead",
                path.display()
            )));
        }

        if has_extension(path, "exe") {
            Command::new(path)
                .spawn()
                .map(|_| ())
                .map_err(|source| LaunchError::Io {
                    path: path.to_path_buf(),
                    source,
                })
        } else {
            let wide_path = encode_wide(path.as_os_str());
            let verb = encode_wide(std::ffi::OsStr::new("open"));
            let result = unsafe {
                ShellExecuteW(
                    None,
                    PCWSTR(verb.as_ptr()),
                    PCWSTR(wide_path.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            let code = result.0 as isize;
            if code <= 32 {
                return Err(LaunchError::ShellExecute {
                    path: path.to_path_buf(),
                    result: code,
                });
            }
            Ok(())
        }
    }

    pub(crate) fn open_url(&self, url: &str) -> Result<(), LaunchError> {
        validate_http_url(url).map_err(LaunchError::InvalidTarget)?;
        let wide_url = encode_wide(std::ffi::OsStr::new(url));
        let verb = encode_wide(std::ffi::OsStr::new("open"));
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(wide_url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = result.0 as isize;
        if code <= 32 {
            return Err(LaunchError::ShellExecuteUrl {
                url: url.to_string(),
                result: code,
            });
        }
        Ok(())
    }

    fn classify(&self, path: PathBuf) -> Result<ResolvedTarget, LaunchError> {
        let metadata = path.metadata().map_err(|source| LaunchError::Io {
            path: path.clone(),
            source,
        })?;
        if !metadata.is_file() {
            return Err(LaunchError::InvalidTarget(format!(
                "'{}' is not a file",
                path.display()
            )));
        }
        if has_extension(&path, "kfs") {
            let scripts_root =
                self.root
                    .join("scripts")
                    .canonicalize()
                    .map_err(|source| LaunchError::Io {
                        path: self.root.join("scripts"),
                        source,
                    })?;
            if !path.starts_with(scripts_root) {
                return Err(LaunchError::InvalidTarget(format!(
                    "script '{}' must be inside the scripts directory",
                    path.display()
                )));
            }
            Ok(ResolvedTarget::Script(path))
        } else {
            Ok(ResolvedTarget::File(path))
        }
    }
}

pub(crate) fn validate_http_url(url: &str) -> Result<(), String> {
    let (scheme, remainder) = url
        .split_once("://")
        .ok_or_else(|| "URL must be an absolute http:// or https:// address".to_string())?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err("only http:// and https:// URLs are supported".to_string());
    }
    if url.chars().any(|character| {
        character.is_ascii_control()
            || character.is_ascii_whitespace()
            || matches!(character, '\\' | '"' | '<' | '>' | '|')
    }) {
        return Err("URL contains whitespace or an unsupported character".to_string());
    }

    let authority = remainder
        .split(|character| matches!(character, '/' | '?' | '#'))
        .next()
        .unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err("URL must contain a host and cannot contain user information".to_string());
    }

    let (host, port, is_ipv6) = if let Some(bracket_end) = authority.strip_prefix('[') {
        let (host, suffix) = bracket_end
            .split_once(']')
            .ok_or_else(|| "URL contains an invalid IPv6 host".to_string())?;
        host.parse::<std::net::Ipv6Addr>()
            .map_err(|_| "URL contains an invalid IPv6 host".to_string())?;
        let port = if suffix.is_empty() {
            None
        } else {
            Some(
                suffix
                    .strip_prefix(':')
                    .ok_or_else(|| "URL contains an invalid port".to_string())?,
            )
        };
        (host, port, true)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        (host, port, false)
    };

    if host.is_empty() {
        return Err("URL host cannot be empty".to_string());
    }
    if !is_ipv6 && !valid_dns_or_ipv4_host(host) {
        return Err("URL contains an invalid host".to_string());
    }
    if let Some(port) = port {
        let number = port
            .parse::<u16>()
            .map_err(|_| "URL port must be between 1 and 65535".to_string())?;
        if number == 0 {
            return Err("URL port must be between 1 and 65535".to_string());
        }
    }
    Ok(())
}

fn valid_dns_or_ipv4_host(host: &str) -> bool {
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }

    let host = host.strip_suffix('.').unwrap_or(host);
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn has_path_separator(value: &str) -> bool {
    value.contains(['\\', '/'])
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

fn has_blocked_script_extension(path: &Path) -> bool {
    [
        "bat", "cmd", "com", "hta", "js", "jse", "ps1", "scr", "vbe", "vbs", "wsf", "wsh",
    ]
    .iter()
    .any(|extension| has_extension(path, extension))
}

fn encode_wide(value: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::{LaunchError, Launcher, ResolvedTarget, validate_http_url};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock is after Unix epoch")
                .as_nanos();
            let parent = std::env::temp_dir().join(format!("keyflow-test-{unique}"));
            let path = parent.join("project");
            fs::create_dir_all(path.join("scripts")).expect("create scripts directory");
            fs::create_dir_all(path.join("shortcuts")).expect("create shortcuts directory");
            Self(parent)
        }

        fn root(&self) -> PathBuf {
            self.0.join("project")
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolves_named_scripts_and_shortcuts() {
        let directory = TestDirectory::new();
        fs::write(directory.root().join("scripts/example.kfs"), "EXIT\n").expect("write script");
        fs::write(directory.root().join("shortcuts/example.lnk"), []).expect("write shortcut");
        let launcher = Launcher::new(directory.root()).expect("create launcher");

        assert_eq!(
            launcher.resolve_target("example").expect("resolve target"),
            ResolvedTarget::File(
                directory
                    .root()
                    .canonicalize()
                    .expect("canonical root")
                    .join("shortcuts/example.lnk")
            )
        );
        assert!(matches!(
            launcher.resolve_target("scripts/example.kfs"),
            Ok(ResolvedTarget::Script(_))
        ));
    }

    #[test]
    fn prevents_relative_path_escape() {
        let directory = TestDirectory::new();
        let outside = directory.0.join("outside.txt");
        fs::write(&outside, "outside").expect("write outside file");
        let outside_script = directory.0.join("outside.kfs");
        fs::write(&outside_script, "EXIT\n").expect("write outside script");
        let launcher = Launcher::new(directory.root()).expect("create launcher");
        let relative = format!("../{}", outside.file_name().unwrap().to_string_lossy());

        assert!(matches!(
            launcher.resolve_target(&relative),
            Err(LaunchError::InvalidTarget(_))
        ));
        assert!(matches!(
            launcher.resolve_target(&outside_script.to_string_lossy()),
            Err(LaunchError::InvalidTarget(_))
        ));
        fs::remove_file(outside).expect("remove outside test file");
    }

    #[test]
    fn validates_supported_web_urls() {
        assert!(validate_http_url("https://example.com/path?q=1#top").is_ok());
        assert!(validate_http_url("http://127.0.0.1:8080/").is_ok());
        assert!(validate_http_url("https://[::1]:8443").is_ok());
        assert!(validate_http_url("file:///C:/Windows").is_err());
        assert!(validate_http_url("https:///missing-host").is_err());
        assert!(validate_http_url("https://example.com:70000").is_err());
        assert!(validate_http_url("https://example.com/path with spaces").is_err());
        assert!(validate_http_url("https://user@example.com").is_err());
    }
}
