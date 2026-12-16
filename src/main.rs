mod commands;
mod config;
mod hotkeys;
mod interpreter;
mod launcher;
mod prompt;
mod startup;
mod windows_api;

use std::error::Error;
use std::time::Duration;

fn main() -> Result<(), Box<dyn Error>> {
    let project_root = std::env::current_dir()?;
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
    manager.run(|action| match action {
        hotkeys::HotkeyAction::Launch(target) => {
            if let Err(error) =
                interpreter.execute_target(target, interpreter::CancellationToken::default())
            {
                eprintln!("{error}");
            }
        }
        hotkeys::HotkeyAction::CommandPrompt => {
            if let Err(error) = prompt::run(&config.commands, |target| {
                interpreter
                    .execute_target(target, interpreter::CancellationToken::default())
                    .map_err(|error| error.to_string())
            }) {
                eprintln!("Could not open command prompt: {error}");
            }
        }
    })?;
    Ok(())
}
