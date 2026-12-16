use serde::Deserialize;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub settings: Settings,
    pub hotkeys: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub commands: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub start_with_windows: bool,
    pub minimize_to_tray: bool,
    pub logging: bool,
    #[serde(default = "default_command_palette_hotkey")]
    pub command_palette_hotkey: String,
}

fn default_command_palette_hotkey() -> String {
    "alt+ctrl+space".to_string()
}

#[derive(Debug)]
pub enum ConfigError {
    Read {
        path: String,
        source: std::io::Error,
    },
    Parse(toml::de::Error),
    Validation(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => {
                write!(
                    formatter,
                    "could not read configuration file '{path}': {source}"
                )
            }
            Self::Parse(source) => write!(formatter, "invalid configuration TOML: {source}"),
            Self::Validation(message) => write!(formatter, "invalid configuration: {message}"),
        }
    }
}

impl Error for ConfigError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            Self::Parse(source) => Some(source),
            Self::Validation(_) => None,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let contents = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.display().to_string(),
            source,
        })?;
        Self::parse(&contents)
    }

    pub fn parse(contents: &str) -> Result<Self, ConfigError> {
        let mut config: Self = toml::from_str(contents).map_err(ConfigError::Parse)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&mut self) -> Result<(), ConfigError> {
        validate_hotkey(&self.settings.command_palette_hotkey)?;
        let command_hotkey = canonical_hotkey(&self.settings.command_palette_hotkey);
        for (hotkey, target) in &self.hotkeys {
            if target.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "hotkey '{hotkey}' has an empty target"
                )));
            }
            validate_hotkey(hotkey)?;
            if canonical_hotkey(hotkey) == command_hotkey {
                return Err(ConfigError::Validation(format!(
                    "command_palette_hotkey '{}' duplicates an entry in [hotkeys]",
                    self.settings.command_palette_hotkey
                )));
            }
        }

        let mut normalized_commands = BTreeMap::new();
        for (alias, target) in &self.commands {
            let normalized_alias = alias.trim().to_ascii_lowercase();
            if normalized_alias.is_empty()
                || !normalized_alias
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            {
                return Err(ConfigError::Validation(format!(
                    "command alias '{alias}' may contain only letters, digits, '_' and '-'"
                )));
            }
            if normalized_alias == "exit" {
                return Err(ConfigError::Validation(
                    "'exit' is reserved to close the command prompt".to_string(),
                ));
            }
            if target.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "command alias '{alias}' has an empty target"
                )));
            }
            if normalized_commands
                .insert(normalized_alias.clone(), target.clone())
                .is_some()
            {
                return Err(ConfigError::Validation(format!(
                    "command alias '{alias}' duplicates another alias when case is ignored"
                )));
            }
        }
        self.commands = normalized_commands;
        Ok(())
    }
}

fn canonical_hotkey(hotkey: &str) -> String {
    let mut parts: Vec<_> = hotkey
        .split('+')
        .map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "control" => "ctrl".to_string(),
            "windows" => "win".to_string(),
            part => part.to_string(),
        })
        .collect();
    parts.sort();
    parts.join("+")
}

fn validate_hotkey(hotkey: &str) -> Result<(), ConfigError> {
    let parts: Vec<_> = hotkey.split('+').map(str::trim).collect();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
        return Err(ConfigError::Validation(format!(
            "hotkey '{hotkey}' must contain at least one modifier and one key, separated by '+'"
        )));
    }

    let mut has_key = false;
    let mut modifiers = 0u8;
    for (index, part) in parts.iter().enumerate() {
        let part = part.to_ascii_lowercase();
        let modifier = match part.as_str() {
            "alt" => Some(1),
            "ctrl" | "control" => Some(2),
            "shift" => Some(4),
            "win" | "windows" => Some(8),
            _ => None,
        };
        if let Some(modifier) = modifier {
            if index == parts.len() - 1 {
                return Err(ConfigError::Validation(format!(
                    "hotkey '{hotkey}' must end with a key, not a modifier"
                )));
            }
            if modifiers & modifier != 0 {
                return Err(ConfigError::Validation(format!(
                    "hotkey '{hotkey}' repeats modifier '{part}'"
                )));
            }
            modifiers |= modifier;
        } else if index == parts.len() - 1 && is_supported_key(&part) {
            has_key = true;
        } else {
            return Err(ConfigError::Validation(format!(
                "hotkey '{hotkey}' contains unsupported or misplaced component '{part}'"
            )));
        }
    }

    if !has_key {
        return Err(ConfigError::Validation(format!(
            "hotkey '{hotkey}' does not specify a supported key"
        )));
    }
    Ok(())
}

fn is_supported_key(key: &str) -> bool {
    if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() {
        return true;
    }
    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|value| value.parse::<u8>().ok())
    {
        return (1..=24).contains(&number);
    }
    matches!(
        key,
        "space"
            | "enter"
            | "tab"
            | "escape"
            | "esc"
            | "backspace"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "up"
            | "down"
            | "left"
            | "right"
    )
}

#[cfg(test)]
mod tests {
    use super::{Config, ConfigError};

    const VALID_CONFIG: &str = r#"
[settings]
start_with_windows = true
minimize_to_tray = true
logging = false

[hotkeys]
"alt+ctrl+4" = "discord"
"alt+ctrl+5" = "scripts/browser.kfs"
"#;

    #[test]
    fn parses_valid_configuration() {
        let config = Config::parse(VALID_CONFIG).expect("configuration should parse");
        assert!(config.settings.start_with_windows);
        assert_eq!(config.hotkeys.len(), 2);
    }

    #[test]
    fn bundled_config_example_parses_without_enabling_startup() {
        let config = Config::parse(include_str!("../config/config.example.toml"))
            .expect("example configuration should parse");
        assert!(!config.settings.start_with_windows);
        assert_eq!(
            config.commands.get("site").map(String::as_str),
            Some("open-site")
        );
    }

    #[test]
    fn rejects_unknown_settings() {
        let invalid = VALID_CONFIG.replace("logging = false", "logging = false\nunknown = true");
        let error = Config::parse(&invalid).expect_err("unknown setting should fail");
        assert!(matches!(error, ConfigError::Parse(_)));
    }

    #[test]
    fn rejects_invalid_hotkey_and_empty_target() {
        let invalid_hotkey = VALID_CONFIG.replace("alt+ctrl+4", "ctrl+madeup");
        assert!(matches!(
            Config::parse(&invalid_hotkey),
            Err(ConfigError::Validation(_))
        ));

        let repeated_modifier = VALID_CONFIG.replace("alt+ctrl+4", "ctrl+control+4");
        assert!(matches!(
            Config::parse(&repeated_modifier),
            Err(ConfigError::Validation(_))
        ));

        let empty_target = VALID_CONFIG.replace("\"discord\"", "\"  \"");
        assert!(matches!(
            Config::parse(&empty_target),
            Err(ConfigError::Validation(_))
        ));
    }

    #[test]
    fn normalizes_command_aliases_and_rejects_conflicting_palette_hotkey() {
        let with_commands =
            format!("{VALID_CONFIG}\n[commands]\nTG = \"telegram\"\nds = \"discord\"\n");
        let config = Config::parse(&with_commands).expect("command aliases should parse");
        assert_eq!(
            config.commands.get("tg").map(String::as_str),
            Some("telegram")
        );
        assert_eq!(
            config.commands.get("ds").map(String::as_str),
            Some("discord")
        );

        let duplicate_hotkey = VALID_CONFIG.replace(
            "\"alt+ctrl+5\" = \"scripts/browser.kfs\"",
            "\"alt+ctrl+5\" = \"scripts/browser.kfs\"\n\"ctrl+alt+space\" = \"discord\"",
        );
        assert!(matches!(
            Config::parse(&duplicate_hotkey),
            Err(ConfigError::Validation(_))
        ));
    }
}
