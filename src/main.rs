mod commands;
mod config;
mod hotkeys;
mod interpreter;
mod launcher;
mod prompt;
mod startup;
mod windows_api;

use std::error::Error;
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;
use windows::Win32::System::Threading::CREATE_NEW_CONSOLE;

const COMMAND_PROMPT_ARG: &str = "--command-prompt";

fn main() -> Result<(), Box<dyn Error>> {
    let project_root = std::env::current_dir()?;
    if std::env::args_os().nth(1).as_deref() == Some(OsStr::new(COMMAND_PROMPT_ARG)) {
        return run_command_prompt(&project_root);
    }

    let executable = std::env::current_exe()?;
    let config = config::Config::load(&project_root.join("config/config.toml"))?;
    startup::configure(
        config.settings.start_with_windows,
        &project_root,
        &executable,
    )?;
    prompt::detach_startup_console()?;
    let launcher = launcher::Launcher::new(&project_root)?;
    let automation = windows_api::WindowsAutomation::new()?;
    let mut interpreter =
        interpreter::ScriptEngine::new(launcher, automation, Duration::from_secs(300));
    let command_palette_hotkey =
        (!config.commands.is_empty()).then_some(config.settings.command_palette_hotkey.as_str());
    let (manager, registration_failures) =
        hotkeys::HotkeyManager::register(&config.hotkeys, command_palette_hotkey)?;
    for failure in &registration_failures {
        eprintln!("Warning: {failure}");
    }
    if manager.registered_count() == 0 {
        return Err("no configured hotkeys could be registered".into());
    }
    let mut command_prompt: Option<Child> = None;
    manager.run(|action| match action {
        hotkeys::HotkeyAction::Launch(target) => {
            if let Err(error) =
                interpreter.execute_target(target, interpreter::CancellationToken::default())
            {
                eprintln!("{error}");
            }
        }
        hotkeys::HotkeyAction::CommandPrompt => {
            if let Some(child) = command_prompt.as_mut() {
                match child.try_wait() {
                    Ok(None) => return,
                    Ok(Some(_)) => command_prompt = None,
                    Err(error) => {
                        eprintln!("Could not check the command prompt process: {error}");
                        return;
                    }
                }
            }

            let mut child_command = Command::new(&executable);
            child_command
                .arg(COMMAND_PROMPT_ARG)
                .current_dir(&project_root)
                .creation_flags(CREATE_NEW_CONSOLE.0);
            match child_command.spawn() {
                Ok(child) => command_prompt = Some(child),
                Err(error) => eprintln!("Could not open command prompt: {error}"),
            }
        }
    })?;
    Ok(())
}

fn run_command_prompt(project_root: &Path) -> Result<(), Box<dyn Error>> {
    let config = config::Config::load(&project_root.join("config/config.toml"))?;
    let launcher = launcher::Launcher::new(project_root)?;
    let automation = windows_api::WindowsAutomation::new()?;
    let mut interpreter =
        interpreter::ScriptEngine::new(launcher, automation, Duration::from_secs(300));
    prompt::run(&config.commands, |target| {
        interpreter
            .execute_target(target, interpreter::CancellationToken::default())
            .map_err(|error| error.to_string())
    })?;
    Ok(())
}
