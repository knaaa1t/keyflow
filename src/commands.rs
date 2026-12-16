use crate::hotkeys::parse_virtual_key;
use crate::launcher::validate_http_url;
use std::fmt;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Open(String),
    OpenUrl(String),
    Wait(Duration),
    WaitWindow(String),
    WaitInput,
    Type(String),
    Key(String),
    Run(String),
    Exit,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LocatedCommand {
    pub line: usize,
    pub command: Command,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

pub fn parse_script(source: &str) -> Result<Vec<LocatedCommand>, ParseError> {
    let mut commands = Vec::new();
    for (index, source_line) in source.lines().enumerate() {
        let line = source_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let command_end = line.find(char::is_whitespace).unwrap_or(line.len());
        let name = &line[..command_end];
        let arguments = line[command_end..].trim();
        let invalid = |message: String| ParseError {
            line: index + 1,
            message,
        };

        let command = match name {
            "OPEN" => Command::Open(parse_path(arguments).map_err(invalid)?),
            "OPEN_URL" => {
                let url = parse_quoted(arguments).map_err(invalid)?;
                validate_http_url(&url).map_err(invalid)?;
                Command::OpenUrl(url)
            }
            "WAIT" => {
                if arguments.is_empty() || arguments.chars().any(char::is_whitespace) {
                    return Err(invalid(
                        "WAIT requires one integer duration in milliseconds".into(),
                    ));
                }
                let milliseconds = arguments
                    .parse::<u64>()
                    .map_err(|_| invalid("WAIT duration must be a non-negative integer".into()))?;
                Command::Wait(Duration::from_millis(milliseconds))
            }
            "WAIT_WINDOW" => {
                let title = parse_quoted(arguments).map_err(invalid)?;
                if title.trim().is_empty() {
                    return Err(invalid("WAIT_WINDOW title cannot be empty".into()));
                }
                Command::WaitWindow(title)
            }
            "WAIT_INPUT" => {
                require_no_arguments(arguments, "WAIT_INPUT").map_err(invalid)?;
                Command::WaitInput
            }
            "TYPE" => Command::Type(parse_quoted(arguments).map_err(invalid)?),
            "KEY" => {
                if arguments.is_empty() || arguments.chars().any(char::is_whitespace) {
                    return Err(invalid(
                        "KEY requires exactly one supported key name".into(),
                    ));
                }
                if parse_virtual_key(&arguments.to_ascii_lowercase()).is_none() {
                    return Err(invalid(format!("unsupported KEY value '{arguments}'")));
                }
                Command::Key(arguments.to_ascii_lowercase())
            }
            "RUN" => Command::Run(parse_path(arguments).map_err(invalid)?),
            "EXIT" => {
                require_no_arguments(arguments, "EXIT").map_err(invalid)?;
                Command::Exit
            }
            _ => {
                return Err(invalid(format!(
                    "unknown command '{name}'; command names are uppercase"
                )));
            }
        };
        commands.push(LocatedCommand {
            line: index + 1,
            command,
        });
    }
    Ok(commands)
}

fn require_no_arguments(arguments: &str, command: &str) -> Result<(), String> {
    if arguments.is_empty() {
        Ok(())
    } else {
        Err(format!("{command} does not accept arguments"))
    }
}

fn parse_path(arguments: &str) -> Result<String, String> {
    if arguments.is_empty() {
        return Err("expected a file or script path".into());
    }
    let path = if arguments.starts_with('"') {
        parse_quoted(arguments)?
    } else {
        arguments.to_string()
    };
    if path.trim().is_empty() {
        return Err("path cannot be empty".into());
    }
    Ok(path)
}

fn parse_quoted(arguments: &str) -> Result<String, String> {
    let Some(body) = arguments.strip_prefix('"') else {
        return Err("expected a double-quoted string".into());
    };

    let mut value = String::new();
    let mut chars = body.chars();
    loop {
        match chars.next() {
            Some('"') => {
                if !chars.as_str().trim().is_empty() {
                    return Err("unexpected text after quoted argument".into());
                }
                return Ok(value);
            }
            Some('\\') => match chars.next() {
                Some('"') => value.push('"'),
                Some('\\') => value.push('\\'),
                Some('n') => value.push('\n'),
                Some('r') => value.push('\r'),
                Some('t') => value.push('\t'),
                Some(other) => return Err(format!("unsupported escape sequence '\\{other}'")),
                None => return Err("incomplete escape sequence".into()),
            },
            Some(character) => value.push(character),
            None => return Err("missing closing double quote".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, parse_script};
    use std::time::Duration;

    #[test]
    fn parses_commands_and_quoted_escapes() {
        let parsed = parse_script(
            r#"
# comments and blank lines are ignored
OPEN "shortcuts/example app.lnk"
OPEN_URL "https://example.com/"
WAIT 15
WAIT_WINDOW "Example"
WAIT_INPUT
TYPE "line one\nline \"two\""
KEY ENTER
RUN scripts/child.kfs
EXIT
"#,
        )
        .expect("script should parse");

        assert_eq!(parsed.len(), 9);
        assert_eq!(
            parsed[1].command,
            Command::OpenUrl("https://example.com/".into())
        );
        assert_eq!(parsed[2].command, Command::Wait(Duration::from_millis(15)));
        assert_eq!(
            parsed[5].command,
            Command::Type("line one\nline \"two\"".into())
        );
        assert_eq!(parsed[6].command, Command::Key("enter".into()));
    }

    #[test]
    fn rejects_malformed_commands_with_line_numbers() {
        let error = parse_script("WAIT 10\nTYPE unquoted").expect_err("TYPE must be quoted");
        assert_eq!(error.line, 2);
        assert!(parse_script("wait 10").is_err());
        assert!(parse_script("WAIT_INPUT extra").is_err());
        assert!(parse_script("KEY unknown").is_err());
        assert!(parse_script("OPEN_URL \"file:///C:/Windows\"").is_err());
    }

    #[test]
    fn bundled_open_site_example_parses() {
        let parsed = parse_script(include_str!("../scripts/open-site.kfs"))
            .expect("bundled example script should parse");
        assert_eq!(
            parsed[0].command,
            Command::OpenUrl("https://example.com".into())
        );
    }
}
