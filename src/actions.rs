//! The actions offered in the sidebar, carried out with `dotnet ef` on a background thread.

use std::{cell::RefCell, fmt, fs, path::PathBuf};

use serde::Deserialize;

use crate::{
    helper_project::{HelperProject, Main},
    process::{self, CancelToken, Stream},
    profile::Profile,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Create a migration and show its apply script.
    Create {
        name: String,
    },
    List,
    Script(ScriptMode),
    Optimize,
    RemoveLast,
    /// Remove the last migration, create it again as `name`, and show its apply script.
    RecreateLast {
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptMode {
    Full,
    Unapplied,
    ApplyLast,
    RollbackLast,
}

impl Action {
    /// Shown while the action runs.
    pub fn title(&self) -> String {
        match self {
            Self::Create { name } => format!("Creating migration '{name}'"),
            Self::List => "Listing migrations".into(),
            Self::Script(_) => "Generating script".into(),
            Self::Optimize => "Generating optimized model".into(),
            Self::RemoveLast => "Removing last migration".into(),
            Self::RecreateLast { name } => format!("Recreating last migration as '{name}'"),
        }
    }
}

impl ScriptMode {
    fn title(self) -> &'static str {
        match self {
            Self::Full => "Full migration script",
            Self::Unapplied => "Unapplied migrations script",
            Self::ApplyLast => "Apply script",
            Self::RollbackLast => "Rollback script",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    /// Progress messages and warnings from `dotnet ef`.
    Important,
    Verbose,
    /// The actual result of a command.
    Data,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub title: String,
    pub sql: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Log(Level, String),
    Script(Script),
    Finished(Outcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    /// The log says why.
    Failed,
    Cancelled,
}

#[derive(Debug)]
enum Error {
    Cancelled,
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Cancelled."),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

type Result<T = ()> = std::result::Result<T, Error>;

fn failed(message: impl Into<String>) -> Error {
    Error::Failed(message.into())
}

fn required(value: &Option<String>, what: &str) -> Result {
    match value.as_deref().map(str::trim) {
        None | Some("") => Err(failed(format!(
            "{what} cannot be empty. Edit the profile to set it."
        ))),
        Some(_) => Ok(()),
    }
}

/// Builds the project and returns the full names of the DbContexts in it. Uses only the project
/// path and the versions from `profile`. The error includes what the build complained about.
pub fn list_contexts(
    profile: &Profile,
    cancel: &CancelToken,
) -> std::result::Result<Vec<String>, String> {
    let profile = Profile {
        db_context_full_name: None,
        ..profile.clone()
    };
    explain(|send| Session::new(&profile, Main::Idle, cancel, send)?.contexts())
}

/// Builds the project and connects to the database the way `dotnet ef` would.
pub fn test_connection(profile: &Profile, cancel: &CancelToken) -> std::result::Result<(), String> {
    explain(|send| {
        required(&profile.db_context_full_name, "DbContext full name")?;
        Session::new(profile, Main::Connect, cancel, send)?.connect()
    })
}

/// Puts the errors that `work` logs into the error it returns, along with EF Core packages that do
/// not fit together. Those fail in ways that do not hint at the cause.
fn explain<T>(work: impl FnOnce(&dyn Fn(Event)) -> Result<T>) -> std::result::Result<T, String> {
    let errors = RefCell::new(Vec::new());
    let mismatch = RefCell::new(None);
    let result = work(&|event| {
        if let Event::Log(_, line) = &event
            && let Some(found) = version_mismatch(line)
        {
            mismatch.replace(Some(found.to_owned()));
        }
        if let Event::Log(Level::Error, line) = event {
            let line = line.trim().to_owned();
            // MSBuild repeats its errors in a summary.
            if !line.is_empty() && !errors.borrow().contains(&line) {
                errors.borrow_mut().push(line);
            }
        }
    });
    result.map_err(|err| {
        let mut errors = errors.take();
        errors.push(err.to_string());
        if let Some(mismatch) = mismatch.take() {
            errors.push(format!(
                "\nThe EF Core packages do not fit together, which may be the cause. Choose an \
                 EntityFrameworkCore.Design version that matches your project.\n{mismatch}"
            ));
        }
        errors.join("\n")
    })
}

/// What NuGet says when a package is newer than another one allows.
fn version_mismatch(line: &str) -> Option<&str> {
    let (_, message) = line.split_once("warning NU1608: ")?;
    // MSBuild adds the project in brackets.
    Some(message.split(" [").next().unwrap_or(message).trim())
}

/// Runs `action` to completion. `Event::Finished` is always the last event sent.
pub fn execute(action: &Action, profile: &Profile, cancel: &CancelToken, send: &dyn Fn(Event)) {
    let log = |level, text: &str| send(Event::Log(level, text.to_owned()));
    log(
        Level::Info,
        &format!("Started operation: {}.", action.title()),
    );

    let session = required(&profile.db_context_full_name, "DbContext full name")
        .and_then(|()| Session::new(profile, Main::Idle, cancel, send));
    let result = session.and_then(|mut session| {
        let result = session.perform(action);
        if let Err(err) = session.helper.delete() {
            log(
                Level::Error,
                &format!("Could not delete the temporary helper project: {err}"),
            );
        }
        result
    });

    log(Level::Info, "");
    let outcome = match result {
        Ok(()) => {
            log(Level::Info, "Finished operation.");
            Outcome::Succeeded
        }
        Err(Error::Cancelled) => {
            log(Level::Important, "Operation cancelled.");
            Outcome::Cancelled
        }
        Err(Error::Failed(message)) => {
            log(Level::Error, &message);
            log(Level::Error, "Operation failed.");
            Outcome::Failed
        }
    };
    send(Event::Finished(outcome));
}

/// One helper project, restored once and shared by all the steps of an action.
struct Session<'a> {
    profile: &'a Profile,
    cancel: &'a CancelToken,
    send: &'a dyn Fn(Event),
    dotnet: PathBuf,
    helper: HelperProject,
    restored: bool,
    /// Whether the build output matches the code. Adding or removing a migration clears it.
    built: bool,
}

impl<'a> Session<'a> {
    fn new(
        profile: &'a Profile,
        main: Main,
        cancel: &'a CancelToken,
        send: &'a dyn Fn(Event),
    ) -> Result<Self> {
        required(&profile.db_context_csproj_path, "DbContext .csproj path")?;

        let dotnet = process::find_dotnet().ok_or_else(|| {
            failed("Could not find 'dotnet'. Install the .NET SDK, or set DOTNET_ROOT to its location.")
        })?;
        let helper = HelperProject::create(profile, main)
            .map_err(|err| failed(format!("Could not create the helper project: {err}")))?;
        Ok(Self {
            profile,
            cancel,
            send,
            dotnet,
            helper,
            restored: false,
            built: false,
        })
    }

    fn perform(&mut self, action: &Action) -> Result {
        match action {
            Action::Create { name } => {
                self.create(name)?;
                self.script(ScriptMode::ApplyLast)
            }
            Action::List => self.ef(&["migrations", "list"], None),
            Action::Script(mode) => self.script(*mode),
            Action::Optimize => self.ef(&["dbcontext", "optimize"], None),
            Action::RemoveLast => self.remove_last(),
            Action::RecreateLast { name } => {
                self.remove_last()?;
                self.create(name)?;
                self.script(ScriptMode::ApplyLast)
            }
        }
    }

    fn connect(&mut self) -> Result {
        self.prepare()?;
        let framework = self.profile.runtime_version.as_deref().unwrap_or_default();
        let program = format!("bin/Debug/{}/HelperProject.dll", framework.trim());
        let mut reason = Vec::new();
        let result = self.run(&[&program], "connecting", &mut |stream, line| {
            if stream == Stream::Stderr && !line.trim().is_empty() {
                reason.push(line);
            }
        });
        match result {
            Err(Error::Failed(_)) if !reason.is_empty() => Err(failed(reason.join("\n"))),
            result => result,
        }
    }

    fn contexts(&mut self) -> Result<Vec<String>> {
        let mut json = String::new();
        self.ef(&["dbcontext", "list", "--json"], Some(&mut json))?;
        let contexts: Vec<Context> = serde_json::from_str(&json)
            .map_err(|err| failed(format!("Could not read the DbContext list: {err}")))?;
        let mut names: Vec<_> = contexts.into_iter().map(|c| c.full_name).collect();
        names.sort();
        Ok(names)
    }

    fn create(&mut self, name: &str) -> Result {
        let mut args = vec!["migrations", "add", name, "--json"];
        let profile = self.profile;
        if let Some(dir) = profile.migrations_dir.as_deref().map(str::trim)
            && !dir.is_empty()
        {
            args.extend(["--output-dir", dir]);
        }
        self.ef(&args, None)?;
        self.built = false;
        Ok(())
    }

    fn remove_last(&mut self) -> Result {
        self.ef(&["migrations", "remove", "--json"], None)?;
        self.built = false;
        Ok(())
    }

    fn script(&mut self, mode: ScriptMode) -> Result {
        let migrations = if mode == ScriptMode::Full {
            Vec::new()
        } else {
            let mut json = String::new();
            self.ef(&["migrations", "list", "--json"], Some(&mut json))?;
            serde_json::from_str(&json)
                .map_err(|err| failed(format!("Could not read the migration list: {err}")))?
        };

        let range = script_range(mode, &migrations).map_err(failed)?;
        let (title, sql) = match range {
            None => (
                mode.title().to_owned(),
                "-- No matching migrations.\n".to_owned(),
            ),
            Some(range) => {
                // A file rather than stdout: it is always UTF-8, whatever the console code page.
                let output = self.helper.file("script.sql");
                let output_arg = output.to_string_lossy().into_owned();
                let mut args = vec!["migrations", "script"];
                args.extend(range.iter().map(String::as_str));
                args.extend(["--output", &output_arg]);
                self.ef(&args, None)?;
                let sql = fs::read_to_string(&output)
                    .map_err(|err| failed(format!("Could not read the generated script: {err}")))?;
                let title = match (mode, migrations.last()) {
                    (ScriptMode::ApplyLast | ScriptMode::RollbackLast, Some(last)) => {
                        format!("{}: {}", mode.title(), last.name)
                    }
                    _ => mode.title().to_owned(),
                };
                (title, sql.trim_start_matches('\u{feff}').to_owned())
            }
        };
        (self.send)(Event::Script(Script { title, sql }));
        Ok(())
    }

    fn log(&self, level: Level, text: impl Into<String>) {
        (self.send)(Event::Log(level, text.into()));
    }

    fn prepare(&mut self) -> Result {
        if !self.restored {
            self.dotnet(&["restore"])?;
            self.dotnet(&["tool", "restore"])?;
            self.restored = true;
        }
        if !self.built {
            self.dotnet(&["build", "--no-restore"])?;
            self.built = true;
        }
        Ok(())
    }

    fn dotnet(&self, args: &[&str]) -> Result {
        let description = format!("dotnet {}", args.join(" "));
        self.log(Level::Info, format!("Running '{description}'..."));
        self.run(args, &description, &mut |stream, line| {
            let level = build_output_level(stream, &line);
            self.log(level, line);
        })
    }

    /// Runs `dotnet ef`. Result lines go to `data` when given, and to the log otherwise.
    fn ef(&mut self, command: &[&str], mut data: Option<&mut String>) -> Result {
        self.prepare()?;
        let description = format!("dotnet ef {}", command[..2].join(" "));
        self.log(Level::Info, format!("Running '{description}'..."));

        let helper = self.helper.path().to_string_lossy();
        let field = |value: &'a Option<String>| value.as_deref().unwrap_or_default().trim();
        let mut args = vec!["tool", "run", "dotnet-ef"];
        args.extend(command);
        args.extend(["-v", "--prefix-output", "--no-build"]);
        let context = field(&self.profile.db_context_full_name);
        if !context.is_empty() {
            args.extend(["--context", context]);
        }
        args.extend(["--project", field(&self.profile.db_context_csproj_path)]);
        args.extend(["--startup-project", &helper]);

        self.run(&args, &description, &mut |stream, line| {
            let (level, text) = match stream {
                Stream::Stdout => classify(&line),
                Stream::Stderr => (build_output_level(stream, &line), line.as_str()),
            };
            match &mut data {
                Some(data) if level == Level::Data => {
                    data.push_str(text);
                    data.push('\n');
                }
                _ => self.log(level, text),
            }
        })
    }

    fn run(
        &self,
        args: &[&str],
        description: &str,
        on_line: &mut dyn FnMut(Stream, String),
    ) -> Result {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut command = process::dotnet_command(&self.dotnet, self.helper.path());
        command.args(args);
        let status = process::run(&mut command, self.cancel, on_line)
            .map_err(|err| failed(format!("Could not run '{description}': {err}")))?;
        if status.success() {
            Ok(())
        } else if self.cancel.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Err(failed(format!("'{description}' failed ({status}).")))
        }
    }
}

/// MSBuild reports problems as `file(1,2): error CS1002: ...`, and not always on stderr.
fn build_output_level(stream: Stream, line: &str) -> Level {
    if line.contains(": error ") {
        Level::Error
    } else if line.contains(": warning ") {
        Level::Important
    } else {
        match stream {
            Stream::Stdout => Level::Info,
            Stream::Stderr => Level::Error,
        }
    }
}

/// Splits off the prefix that `dotnet ef --prefix-output` puts on every line.
fn classify(line: &str) -> (Level, &str) {
    const PREFIXES: [(&str, Level); 5] = [
        ("error:   ", Level::Error),
        ("warn:    ", Level::Important),
        ("info:    ", Level::Important),
        ("data:    ", Level::Data),
        ("verbose: ", Level::Verbose),
    ];
    PREFIXES
        .into_iter()
        .find_map(|(prefix, level)| Some((level, line.strip_prefix(prefix)?)))
        .unwrap_or((Level::Info, line))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Context {
    full_name: String,
}

#[derive(Debug, Deserialize)]
struct Migration {
    id: String,
    name: String,
    /// `None` when EF Core could not reach the database, or is too old to report it.
    #[serde(default)]
    applied: Option<bool>,
}

/// The `from`/`to` arguments for `dotnet ef migrations script`, or `None` if there is nothing to do.
fn script_range(
    mode: ScriptMode,
    migrations: &[Migration],
) -> std::result::Result<Option<Vec<String>>, &'static str> {
    /// What `dotnet ef` calls the state before the first migration.
    const EMPTY_DATABASE: &str = "0";
    let state_before = |index: usize| match index.checked_sub(1) {
        None => EMPTY_DATABASE.to_owned(),
        Some(previous) => migrations[previous].id.clone(),
    };
    let last = migrations.len().checked_sub(1);

    Ok(match mode {
        ScriptMode::Full => Some(Vec::new()),
        ScriptMode::ApplyLast => last.map(|i| vec![state_before(i), migrations[i].id.clone()]),
        ScriptMode::RollbackLast => last.map(|i| vec![migrations[i].id.clone(), state_before(i)]),
        ScriptMode::Unapplied => {
            if migrations.iter().any(|m| m.applied.is_none()) {
                return Err(
                    "Cannot tell which migrations are applied. Check that the database is \
                            reachable and that EF Core is version 5 or newer.",
                );
            }
            migrations
                .iter()
                .position(|m| m.applied == Some(false))
                .map(|first| vec![state_before(first)])
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn migrations(applied: &[Option<bool>]) -> Vec<Migration> {
        applied
            .iter()
            .enumerate()
            .map(|(i, &applied)| Migration {
                id: format!("{}_M", i + 1),
                name: "M".into(),
                applied,
            })
            .collect()
    }

    fn range(mode: ScriptMode, applied: &[Option<bool>]) -> Option<Vec<String>> {
        script_range(mode, &migrations(applied)).unwrap()
    }

    #[test]
    fn full_script_takes_no_arguments() {
        assert_eq!(range(ScriptMode::Full, &[]), Some(vec![]));
    }

    #[test]
    fn last_migration_scripts() {
        let (yes, no) = (Some(true), Some(false));
        let strings = |items: [&str; 2]| Some(items.map(String::from).to_vec());
        assert_eq!(
            range(ScriptMode::ApplyLast, &[yes, no]),
            strings(["1_M", "2_M"])
        );
        assert_eq!(
            range(ScriptMode::RollbackLast, &[yes, no]),
            strings(["2_M", "1_M"])
        );
        assert_eq!(range(ScriptMode::ApplyLast, &[no]), strings(["0", "1_M"]));
        assert_eq!(
            range(ScriptMode::RollbackLast, &[no]),
            strings(["1_M", "0"])
        );
        // Whether they are applied does not matter here.
        assert_eq!(range(ScriptMode::ApplyLast, &[None]), strings(["0", "1_M"]));
        assert_eq!(range(ScriptMode::ApplyLast, &[]), None);
        assert_eq!(range(ScriptMode::RollbackLast, &[]), None);
    }

    #[test]
    fn unapplied_script_starts_after_the_last_applied_migration() {
        let (yes, no) = (Some(true), Some(false));
        let from = |id: &str| Some(vec![id.to_owned()]);
        assert_eq!(range(ScriptMode::Unapplied, &[yes, no, no]), from("1_M"));
        assert_eq!(range(ScriptMode::Unapplied, &[no, no]), from("0"));
        assert_eq!(range(ScriptMode::Unapplied, &[yes, yes]), None);
        assert_eq!(range(ScriptMode::Unapplied, &[]), None);
        assert!(script_range(ScriptMode::Unapplied, &migrations(&[None, None])).is_err());
    }

    #[test]
    fn build_problems_stand_out_on_either_stream() {
        let level = build_output_level;
        let error = "/a/Shop.cs(5,9): error CS1002: ; expected [/a/Shop.csproj]";
        let warning = "/a/Shop.csproj : warning NU1903: Package 'x' has a vulnerability";
        assert_eq!(level(Stream::Stdout, error), Level::Error);
        assert_eq!(level(Stream::Stderr, warning), Level::Important);
        assert_eq!(level(Stream::Stdout, "    0 Error(s)"), Level::Info);
        assert_eq!(level(Stream::Stderr, "Boom"), Level::Error);
    }

    #[test]
    fn finds_version_mismatches() {
        let message = "Detected package version outside of dependency constraint: A 9.0.0 requires \
                       B (>= 9.0.0 && <= 9.0.999) but version B 10.0.1 was resolved.";
        let line = format!("/a/H.csproj : warning NU1608: {message} [/a/H.csproj]");
        assert_eq!(version_mismatch(&line), Some(message));
        assert_eq!(version_mismatch("/a : warning NU1903: Package 'x'"), None);
    }

    #[test]
    fn classifies_prefixed_output() {
        assert_eq!(classify("data:      \"id\""), (Level::Data, "  \"id\""));
        assert_eq!(classify("verbose: Using x"), (Level::Verbose, "Using x"));
        assert_eq!(classify("error:   Boom"), (Level::Error, "Boom"));
        assert_eq!(
            classify("Build succeeded."),
            (Level::Info, "Build succeeded.")
        );
    }
}
