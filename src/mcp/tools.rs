//! The tools that agents see.

use std::{collections::HashSet, fmt::Write as _, sync::Arc, time::Duration};

use rmcp::{
    ServerHandler,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router,
};
use serde::Deserialize;
use tokio::{sync::oneshot, time::timeout};

use super::{Command, Window};
use crate::{
    actions::{Action, Level, Outcome, ScriptMode},
    profile::Profile,
    run::Run,
};

/// How long a call waits for a run to finish. Some clients give up after a minute.
const WAIT: Duration = Duration::from_secs(45);
/// The window does not answer while a system dialog is open.
const WINDOW_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_MESSAGES: usize = 60;
const MAX_LOG_LINES: usize = 1000;

const INSTRUCTIONS: &str = "Controls the open window of efmig, which creates Entity Framework Core \
migrations and generates SQL scripts with `dotnet ef`. Call list_profiles first: every action needs \
the name of a profile. Only one action runs at a time, and the user sees it and can cancel it. An \
action builds the project, so it can take minutes; if it is still running when a call returns, call \
get_run with the run ID. Nothing here applies migrations to a database.";

pub struct Tools {
    window: Window,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "schemars")]
struct ProfileParams {
    /// Name of the profile, from list_profiles.
    profile: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "schemars")]
struct NameParams {
    /// Name of the profile, from list_profiles.
    profile: String,
    /// Name of the new migration, such as AddCustomerEmail. Letters, digits and underscores.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "schemars")]
struct ScriptParams {
    /// Name of the profile, from list_profiles.
    profile: String,
    kind: ScriptKind,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "schemars")]
#[serde(rename_all = "snake_case")]
enum ScriptKind {
    /// All migrations.
    Full,
    /// Migrations that are not applied yet. Needs access to the database.
    Unapplied,
    /// Applies the last migration.
    ApplyLast,
    /// Reverts the last migration.
    RollbackLast,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "schemars")]
struct RunParams {
    /// ID of the run. Leave it out for the latest run, which may be one that the user started.
    run_id: Option<u64>,
    /// Whether to include the whole log, with the build output.
    #[serde(default)]
    include_log: bool,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "schemars")]
struct CancelParams {
    /// ID of the run.
    run_id: u64,
}

#[tool_router]
impl Tools {
    pub fn new(window: Window) -> Self {
        Self { window }
    }

    /// Lists the profiles. Each one is a DbContext with its project and versions.
    #[tool(annotations(
        title = "List profiles",
        read_only_hint = true,
        open_world_hint = false
    ))]
    async fn list_profiles(&self) -> CallToolResult {
        match self.ask(Command::Profiles).await {
            Ok(profiles) if profiles.is_empty() => {
                text("There are no profiles yet. The user can create one in efmig.")
            }
            Ok(profiles) => text(profiles.iter().map(describe).collect::<Vec<_>>().join("\n")),
            Err(err) => error(err),
        }
    }

    /// Lists the migrations in the project, and which are not applied yet if the database can be
    /// reached.
    #[tool(annotations(title = "List migrations", read_only_hint = true))]
    async fn list_migrations(
        &self,
        Parameters(params): Parameters<ProfileParams>,
    ) -> CallToolResult {
        self.run(params.profile, Action::List).await
    }

    /// Generates a SQL script from the migrations and returns it. Does not run it.
    #[tool(annotations(title = "Generate script", read_only_hint = true))]
    async fn generate_script(
        &self,
        Parameters(params): Parameters<ScriptParams>,
    ) -> CallToolResult {
        let mode = match params.kind {
            ScriptKind::Full => ScriptMode::Full,
            ScriptKind::Unapplied => ScriptMode::Unapplied,
            ScriptKind::ApplyLast => ScriptMode::ApplyLast,
            ScriptKind::RollbackLast => ScriptMode::RollbackLast,
        };
        self.run(params.profile, Action::Script(mode)).await
    }

    /// Adds a migration to the project for the changes made to the model, and returns the SQL that
    /// applies it.
    #[tool(annotations(title = "Create migration", destructive_hint = false))]
    async fn create_migration(&self, Parameters(params): Parameters<NameParams>) -> CallToolResult {
        match migration_name(&params.name) {
            Ok(name) => self.run(params.profile, Action::Create { name }).await,
            Err(err) => error(err),
        }
    }

    /// Deletes the last migration from the code of the project, not from the database. Fails if it
    /// is already applied.
    #[tool(annotations(title = "Remove last migration", destructive_hint = true))]
    async fn remove_last_migration(
        &self,
        Parameters(params): Parameters<ProfileParams>,
    ) -> CallToolResult {
        self.run(params.profile, Action::RemoveLast).await
    }

    /// Deletes the last migration from the code of the project, adds it again under the given name
    /// for the current model, and returns the SQL that applies it. Manual changes to the migration
    /// are lost. Fails if it is already applied.
    #[tool(annotations(title = "Recreate last migration", destructive_hint = true))]
    async fn recreate_last_migration(
        &self,
        Parameters(params): Parameters<NameParams>,
    ) -> CallToolResult {
        match migration_name(&params.name) {
            Ok(name) => {
                let action = Action::RecreateLast { name };
                self.run(params.profile, action).await
            }
            Err(err) => error(err),
        }
    }

    /// Generates a compiled model in the project with `dotnet ef dbcontext optimize`. Needs EF Core
    /// 6 or newer.
    #[tool(annotations(title = "Generate optimized model", destructive_hint = false))]
    async fn generate_optimized_model(
        &self,
        Parameters(params): Parameters<ProfileParams>,
    ) -> CallToolResult {
        self.run(params.profile, Action::Optimize).await
    }

    /// Returns the result of a run. Waits for up to 45 seconds if it is still running.
    #[tool(annotations(title = "Get run", read_only_hint = true, open_world_hint = false))]
    async fn get_run(&self, Parameters(params): Parameters<RunParams>) -> CallToolResult {
        match self.window.runs.get(params.run_id) {
            Some(run) => report(&run, params.include_log).await,
            None => error(match params.run_id {
                Some(id) => format!("There is no run {id}, or it is too long ago."),
                None => "Nothing has run yet.".into(),
            }),
        }
    }

    /// Cancels a run that was started with one of these tools. What it already did to the project
    /// stays.
    #[tool(annotations(
        title = "Cancel run",
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn cancel_run(&self, Parameters(params): Parameters<CancelParams>) -> CallToolResult {
        let Some(run) = self.window.runs.get(Some(params.run_id)) else {
            return error(format!("There is no run {}.", params.run_id));
        };
        if !run.by_agent {
            return error("The user started this run, so only they can cancel it.");
        }
        run.cancel.cancel();
        self.window.ctx.request_repaint();
        report(&run, false).await
    }

    async fn run(&self, profile: String, action: Action) -> CallToolResult {
        let started = self
            .ask(|reply| Command::Start {
                profile,
                action,
                reply,
            })
            .await;
        match started.and_then(|result| result) {
            Ok(run) => report(&run, false).await,
            Err(err) => error(err),
        }
    }

    /// Has the window carry out a command.
    async fn ask<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, String> {
        let (reply, answer) = oneshot::channel();
        if self.window.commands.send(command(reply)).is_err() {
            return Err("efmig is closing.".into());
        }
        self.window.ctx.request_repaint();
        match timeout(WINDOW_TIMEOUT, answer).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => Err("efmig is closing.".into()),
            Err(_) => Err(
                "The efmig window does not respond, so nothing was started. The user may \
                           have to close an open file dialog."
                    .into(),
            ),
        }
    }
}

#[tool_handler]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("efmig", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

fn text(text: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn error(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text)])
}

/// Leaves out everything about the connection, which can contain passwords.
fn describe(profile: &Profile) -> String {
    let mut out = format!("- {}", profile.display_name());
    for (what, value) in [
        ("DbContext", &profile.db_context_full_name),
        ("project", &profile.db_context_csproj_path),
        ("framework", &profile.runtime_version),
        ("dotnet-ef", &profile.dotnet_ef_version),
        ("migrations directory", &profile.migrations_dir),
    ] {
        if let Some(value) = value.as_deref().map(str::trim)
            && !value.is_empty()
        {
            let _ = write!(out, "\n  {what}: {value}");
        }
    }
    out
}

/// Stricter than `dotnet ef`, which would take a name like `--force` for an option.
fn migration_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let valid = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if valid {
        Ok(name.to_owned())
    } else {
        Err(format!(
            "'{name}' is not a valid migration name. Use letters, digits and underscores, and do \
             not start with a digit."
        ))
    }
}

/// Waits a while for `run` to finish, then describes it.
async fn report(run: &Arc<Run>, include_log: bool) -> CallToolResult {
    // Either way the state below says whether it is done.
    let _ = timeout(WAIT, run.wait()).await;
    let state = run.state();
    let mut out = format!(
        "Run {}: {} (profile '{}')\n",
        run.id, run.title, run.profile
    );
    let outcome = state.result.map(|(outcome, _)| outcome);
    let _ = match state.result {
        Some((outcome, took)) => {
            let outcome = match outcome {
                Outcome::Succeeded => "Succeeded",
                Outcome::Failed => "Failed",
                Outcome::Cancelled => "Cancelled",
            };
            writeln!(out, "{outcome} after {} s.", took.as_secs())
        }
        None => writeln!(
            out,
            "Still running after {} s. Call get_run with run_id {} to wait for it.",
            run.started.elapsed().as_secs(),
            run.id
        ),
    };

    let data: Vec<_> = state
        .log
        .iter()
        .filter(|(level, _)| *level == Level::Data)
        .map(|(_, line)| line.as_str())
        .collect();
    if !data.is_empty() {
        let _ = write!(out, "\nOutput:\n{}\n", data.join("\n"));
    }
    if include_log {
        let skipped = state.log.len().saturating_sub(MAX_LOG_LINES);
        out.push_str("\nLog:\n");
        if skipped > 0 {
            let _ = writeln!(out, "({skipped} earlier lines left out)");
        }
        for (_, line) in &state.log[skipped..] {
            let _ = writeln!(out, "{line}");
        }
    } else {
        messages(&mut out, &state.log);
    }
    if !state.scripts.is_empty() {
        out.push_str("\nThe generated SQL follows. The user can open it in efmig too.");
    }

    let mut content = vec![ContentBlock::text(run.redact(&out))];
    for script in &state.scripts {
        // As it is: hiding parts of it would change what it does.
        content.push(ContentBlock::text(format!(
            "-- {}\n{}",
            script.title, script.sql
        )));
    }
    match outcome {
        Some(Outcome::Failed | Outcome::Cancelled) => CallToolResult::error(content),
        Some(Outcome::Succeeded) | None => CallToolResult::success(content),
    }
}

/// Errors, and then warnings, without the repetitions in the summary of MSBuild.
fn messages(out: &mut String, log: &[(Level, String)]) {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for wanted in [Level::Error, Level::Important] {
        for (level, line) in log {
            let line = line.trim();
            if *level == wanted && !line.is_empty() && seen.insert(line) {
                lines.push(line);
            }
        }
    }
    if lines.is_empty() {
        return;
    }
    out.push_str("\nMessages:\n");
    for line in lines.iter().take(MAX_MESSAGES) {
        let _ = writeln!(out, "{line}");
    }
    if lines.len() > MAX_MESSAGES {
        let _ = writeln!(
            out,
            "({} more; set include_log to see them)",
            lines.len() - MAX_MESSAGES
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_names_cannot_be_options() {
        assert_eq!(migration_name(" Add_Zażółć2 ").unwrap(), "Add_Zażółć2");
        for name in ["", "--force", "-o", "2Fast", "a b", "a/b", "a;b"] {
            assert!(migration_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn profiles_are_described_without_the_connection() {
        let profile = Profile {
            name: Some("Shop".into()),
            db_context_full_name: Some("Shop.Db".into()),
            password: Some("hunter2".into()),
            connection_string: Some("Password=hunter2".into()),
            db_context_config_code: Some("UseX(\"Password=hunter2\")".into()),
            username: Some("admin".into()),
            ..Profile::default()
        };
        assert_eq!(describe(&profile), "- Shop\n  DbContext: Shop.Db");
    }

    #[test]
    fn errors_come_first_and_once() {
        let log = [
            (Level::Important, "warning"),
            (Level::Error, "error"),
            (Level::Info, "building"),
            (Level::Error, "  error"),
        ]
        .map(|(level, line)| (level, line.to_owned()));
        let mut out = String::new();
        messages(&mut out, &log);
        assert_eq!(out, "\nMessages:\nerror\nwarning\n");
    }
}
