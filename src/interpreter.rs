use crate::commands::{Command, LocatedCommand, ParseError, parse_script};
use crate::launcher::{LaunchError, Launcher, ResolvedTarget};
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_SCRIPT_DEPTH: usize = 16;
const SLEEP_SLICE: Duration = Duration::from_millis(25);

#[derive(Clone, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

pub struct ExecutionControl {
    deadline: Instant,
    cancellation: CancellationToken,
}

impl ExecutionControl {
    fn new(timeout: Duration, cancellation: CancellationToken) -> Self {
        let deadline = Instant::now()
            .checked_add(timeout)
            .unwrap_or_else(Instant::now);
        Self {
            deadline,
            cancellation,
        }
    }

    pub fn check(&self) -> Result<(), ControlError> {
        if self.cancellation.is_cancelled() {
            return Err(ControlError::Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(ControlError::TimedOut);
        }
        Ok(())
    }

    pub fn pause(&self, duration: Duration) -> Result<(), ControlError> {
        let requested_end = Instant::now()
            .checked_add(duration)
            .unwrap_or(self.deadline);
        let end = requested_end.min(self.deadline);
        loop {
            self.check()?;
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            std::thread::sleep(remaining.min(SLEEP_SLICE));
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ControlError {
    Cancelled,
    TimedOut,
}

impl fmt::Display for ControlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(formatter, "script execution was cancelled"),
            Self::TimedOut => write!(formatter, "script execution timed out"),
        }
    }
}

impl Error for ControlError {}

pub trait Automation {
    fn wait_window(&mut self, title: &str, control: &ExecutionControl) -> Result<(), String>;

    fn wait_input(&mut self, control: &ExecutionControl) -> Result<(), String>;

    fn type_text(&mut self, text: &str, control: &ExecutionControl) -> Result<(), String>;

    fn send_key(&mut self, key: &str, control: &ExecutionControl) -> Result<(), String>;
}

#[derive(Debug)]
pub struct ScriptError {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}

impl ScriptError {
    fn at(path: &Path, line: Option<usize>, message: impl Into<String>) -> Self {
        Self {
            path: path.to_path_buf(),
            line,
            message: message.into(),
        }
    }

    fn from_parse(path: &Path, error: ParseError) -> Self {
        Self::at(path, Some(error.line), error.message)
    }

    fn from_launch(path: &Path, line: Option<usize>, error: LaunchError) -> Self {
        Self::at(path, line, error.to_string())
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(
                formatter,
                "{}:{line}: {}",
                self.path.display(),
                self.message
            ),
            None => write!(formatter, "{}: {}", self.path.display(), self.message),
        }
    }
}

impl Error for ScriptError {}

pub struct ScriptEngine<A: Automation> {
    launcher: Launcher,
    automation: A,
    timeout: Duration,
}

impl<A: Automation> ScriptEngine<A> {
    pub fn new(launcher: Launcher, automation: A, timeout: Duration) -> Self {
        Self {
            launcher,
            automation,
            timeout,
        }
    }

    pub fn execute_target(
        &mut self,
        target: &str,
        cancellation: CancellationToken,
    ) -> Result<(), ScriptError> {
        let resolved = self
            .launcher
            .resolve_target(target)
            .map_err(|error| ScriptError::from_launch(Path::new(target), None, error))?;
        match resolved {
            ResolvedTarget::File(path) => self
                .launcher
                .launch_file(&path)
                .map_err(|error| ScriptError::from_launch(&path, None, error)),
            ResolvedTarget::Script(path) => {
                let control = ExecutionControl::new(self.timeout, cancellation);
                self.run_file(&path, &mut Vec::new(), &control)
            }
        }
    }

    fn run_file(
        &mut self,
        path: &Path,
        stack: &mut Vec<PathBuf>,
        control: &ExecutionControl,
    ) -> Result<(), ScriptError> {
        control
            .check()
            .map_err(|error| ScriptError::at(path, None, error.to_string()))?;
        if stack.iter().any(|entry| entry == path) {
            return Err(ScriptError::at(path, None, "recursive RUN cycle detected"));
        }
        if stack.len() >= MAX_SCRIPT_DEPTH {
            return Err(ScriptError::at(
                path,
                None,
                format!("maximum nested RUN depth ({MAX_SCRIPT_DEPTH}) exceeded"),
            ));
        }

        let source = std::fs::read_to_string(path).map_err(|error| {
            ScriptError::at(path, None, format!("could not read script: {error}"))
        })?;
        let commands =
            parse_script(&source).map_err(|error| ScriptError::from_parse(path, error))?;
        stack.push(path.to_path_buf());
        let result = self.run_commands(path, &commands, stack, control);
        stack.pop();
        result
    }

    fn run_commands(
        &mut self,
        path: &Path,
        commands: &[LocatedCommand],
        stack: &mut Vec<PathBuf>,
        control: &ExecutionControl,
    ) -> Result<(), ScriptError> {
        for located in commands {
            control
                .check()
                .map_err(|error| ScriptError::at(path, Some(located.line), error.to_string()))?;
            match &located.command {
                Command::Open(target) => {
                    match self.launcher.resolve_target(target).map_err(|error| {
                        ScriptError::from_launch(path, Some(located.line), error)
                    })? {
                        ResolvedTarget::File(file) => {
                            self.launcher.launch_file(&file).map_err(|error| {
                                ScriptError::from_launch(path, Some(located.line), error)
                            })?
                        }
                        ResolvedTarget::Script(script) => {
                            return Err(ScriptError::at(
                                path,
                                Some(located.line),
                                format!(
                                    "'{}' is a script; use RUN rather than OPEN",
                                    script.display()
                                ),
                            ));
                        }
                    }
                }
                Command::OpenUrl(url) => self
                    .launcher
                    .open_url(url)
                    .map_err(|error| ScriptError::from_launch(path, Some(located.line), error))?,
                Command::Wait(duration) => control.pause(*duration).map_err(|error| {
                    ScriptError::at(path, Some(located.line), error.to_string())
                })?,
                Command::WaitWindow(title) => self
                    .automation
                    .wait_window(title, control)
                    .map_err(|message| ScriptError::at(path, Some(located.line), message))?,
                Command::WaitInput => self
                    .automation
                    .wait_input(control)
                    .map_err(|message| ScriptError::at(path, Some(located.line), message))?,
                Command::Type(text) => self
                    .automation
                    .type_text(text, control)
                    .map_err(|message| ScriptError::at(path, Some(located.line), message))?,
                Command::Key(key) => self
                    .automation
                    .send_key(key, control)
                    .map_err(|message| ScriptError::at(path, Some(located.line), message))?,
                Command::Run(script) => {
                    let nested = self.launcher.resolve_script(script).map_err(|error| {
                        ScriptError::from_launch(path, Some(located.line), error)
                    })?;
                    self.run_file(&nested, stack, control)?;
                }
                Command::Exit => return Ok(()),
            }
            control
                .check()
                .map_err(|error| ScriptError::at(path, Some(located.line), error.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Automation, CancellationToken, ExecutionControl, ScriptEngine};
    use crate::launcher::Launcher;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct TestProject {
        root: PathBuf,
    }

    impl TestProject {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock is after Unix epoch")
                .as_nanos();
            let root = std::env::temp_dir().join(format!("keyflow-script-test-{unique}"));
            fs::create_dir_all(root.join("scripts")).expect("create scripts directory");
            Self { root }
        }

        fn script(&self, name: &str, source: &str) {
            fs::write(self.root.join("scripts").join(name), source).expect("write script");
        }
    }

    impl Drop for TestProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Clone, Default)]
    struct MockAutomation {
        typed: Arc<Mutex<Vec<String>>>,
    }

    impl Automation for MockAutomation {
        fn wait_window(&mut self, _title: &str, _control: &ExecutionControl) -> Result<(), String> {
            Ok(())
        }

        fn wait_input(&mut self, _control: &ExecutionControl) -> Result<(), String> {
            Ok(())
        }

        fn type_text(&mut self, text: &str, _control: &ExecutionControl) -> Result<(), String> {
            self.typed
                .lock()
                .map_err(|error| error.to_string())?
                .push(text.to_string());
            Ok(())
        }

        fn send_key(&mut self, _key: &str, _control: &ExecutionControl) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn run_is_sequential_and_exit_stops_only_current_script() {
        let project = TestProject::new();
        project.script("child.kfs", "EXIT\nTYPE \"not reached\"\n");
        project.script("parent.kfs", "RUN child.kfs\nTYPE \"parent resumed\"\n");
        let automation = MockAutomation::default();
        let typed = Arc::clone(&automation.typed);
        let mut engine = ScriptEngine::new(
            Launcher::new(&project.root).expect("create launcher"),
            automation,
            Duration::from_secs(2),
        );

        engine
            .execute_target("parent", CancellationToken::default())
            .expect("run parent script");
        assert_eq!(*typed.lock().expect("lock output"), ["parent resumed"]);
    }

    #[test]
    fn rejects_recursive_scripts_and_honors_timeout_and_cancellation() {
        let project = TestProject::new();
        project.script("loop.kfs", "RUN loop.kfs\n");
        project.script("wait.kfs", "WAIT 1000\n");
        let mut recursion_engine = ScriptEngine::new(
            Launcher::new(&project.root).expect("create launcher"),
            MockAutomation::default(),
            Duration::from_secs(2),
        );

        let recursion = recursion_engine
            .execute_target("loop", CancellationToken::default())
            .expect_err("recursive invocation is blocked");
        assert!(recursion.message.contains("recursive RUN cycle"));

        let mut engine = ScriptEngine::new(
            Launcher::new(&project.root).expect("create launcher"),
            MockAutomation::default(),
            Duration::from_millis(15),
        );
        let timeout = engine
            .execute_target("wait", CancellationToken::default())
            .expect_err("long wait times out");
        assert!(timeout.message.contains("timed out"));

        let cancellation = CancellationToken::default();
        cancellation.cancel();
        let cancelled = engine
            .execute_target("wait", cancellation)
            .expect_err("cancelled script stops");
        assert!(cancelled.message.contains("cancelled"));
    }

    #[test]
    fn cancellation_interrupts_an_active_wait() {
        let project = TestProject::new();
        project.script("wait.kfs", "WAIT 1000\n");
        let mut engine = ScriptEngine::new(
            Launcher::new(&project.root).expect("create launcher"),
            MockAutomation::default(),
            Duration::from_secs(2),
        );
        let cancellation = CancellationToken::default();
        let cancellation_from_thread = cancellation.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(15));
            cancellation_from_thread.cancel();
        });

        let error = engine
            .execute_target("wait", cancellation)
            .expect_err("active wait should be cancelled");
        canceller.join().expect("join canceller");
        assert!(error.message.contains("cancelled"));
    }
}
