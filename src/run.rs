//! What an action did, kept so that it can be read while the action runs and afterwards.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use tokio::sync::watch;

use crate::{
    actions::{Event, Level, Outcome, Script},
    process::CancelToken,
    profile::Profile,
};

/// How many runs are remembered. Their logs can be long.
const REMEMBERED: usize = 10;

pub struct Run {
    pub id: u64,
    pub title: String,
    pub profile: String,
    /// Started over MCP rather than by the user.
    pub by_agent: bool,
    pub cancel: CancelToken,
    pub started: Instant,
    secrets: Vec<String>,
    state: Mutex<RunState>,
    finished: watch::Sender<bool>,
}

#[derive(Default)]
pub struct RunState {
    pub log: Vec<(Level, String)>,
    pub scripts: Vec<Script>,
    /// `None` while running, then how it ended and how long it took.
    pub result: Option<(Outcome, Duration)>,
}

impl Run {
    pub fn new(id: u64, title: String, profile: &Profile, by_agent: bool) -> Self {
        Self {
            id,
            title,
            profile: profile.display_name().to_owned(),
            by_agent,
            cancel: CancelToken::default(),
            started: Instant::now(),
            secrets: secrets(profile),
            state: Mutex::default(),
            finished: watch::Sender::new(false),
        }
    }

    pub fn record(&self, event: Event) {
        let mut state = self.state();
        match event {
            Event::Log(level, text) => state.log.push((level, text)),
            Event::Script(script) => state.scripts.push(script),
            Event::Finished(outcome) => {
                state.result = Some((outcome, self.started.elapsed()));
                drop(state);
                self.finished.send_replace(true);
            }
        }
    }

    pub fn state(&self) -> MutexGuard<'_, RunState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn wait(&self) {
        // Fails only if the sender is gone, but it is in `self`.
        let _ = self.finished.subscribe().wait_for(|done| *done).await;
    }

    /// `text` without the passwords of the profile.
    pub fn redact(&self, text: &str) -> String {
        self.secrets
            .iter()
            .fold(text.to_owned(), |text, secret| text.replace(secret, "***"))
    }
}

/// The latest runs, shared between the window and the MCP server.
#[derive(Clone, Default)]
pub struct Runs(Arc<Mutex<VecDeque<Arc<Run>>>>);

impl Runs {
    pub fn add(&self, run: Arc<Run>) {
        let mut runs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        runs.push_back(run);
        while runs.len() > REMEMBERED {
            runs.pop_front();
        }
    }

    /// The run with that id, or the latest one.
    pub fn get(&self, id: Option<u64>) -> Option<Arc<Run>> {
        let runs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match id {
            Some(id) => runs.iter().find(|run| run.id == id).cloned(),
            None => runs.back().cloned(),
        }
    }
}

/// The longest first, because one can contain another.
fn secrets(profile: &Profile) -> Vec<String> {
    /// Hiding every "a" would make the log unreadable.
    const MIN_LENGTH: usize = 3;
    let mut secrets: Vec<String> = [&profile.password, &profile.connection_string]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    for text in [&profile.connection_string, &profile.db_context_config_code]
        .into_iter()
        .flatten()
    {
        secrets.extend(passwords(text));
    }
    secrets.retain(|secret| secret.trim().len() >= MIN_LENGTH);
    secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    secrets.dedup();
    secrets
}

/// The values of `Password=` and `Pwd=` in connection strings anywhere in `text`.
fn passwords(text: &str) -> Vec<String> {
    // Keeps byte positions, unlike `to_lowercase`.
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    for key in ["password", "pwd"] {
        for (start, _) in lower.match_indices(key) {
            let rest = text[start + key.len()..].trim_start();
            let Some(value) = rest.strip_prefix('=') else {
                continue;
            };
            let value = value.trim_start();
            let value = match value.strip_prefix('\'') {
                Some(quoted) => quoted.split('\'').next(),
                None => value.split([';', '"', '\n']).next(),
            };
            found.extend(value.map(|value| value.trim().to_owned()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_passwords() {
        let redact =
            |profile: Profile, text: &str| Run::new(1, String::new(), &profile, true).redact(text);
        let visual = Profile {
            password: Some("hunter2".into()),
            ..Profile::default()
        };
        assert_eq!(redact(visual, "login hunter2 failed"), "login *** failed");
        let code = Profile {
            db_context_config_code: Some(
                "optionsBuilder.UseNpgsql(\"Host=żółć;PASSWORD = s3cret;Port=1\"); // pwd='a;b c'"
                    .into(),
            ),
            ..Profile::default()
        };
        assert_eq!(redact(code, "s3cret a;b c Host=żółć"), "*** *** Host=żółć");
        let direct = Profile {
            connection_string: Some("Host=x;Pwd=s3cret".into()),
            ..Profile::default()
        };
        assert_eq!(redact(direct, "Host=x;Pwd=s3cret, s3cret"), "***, ***");
        let short = Profile {
            password: Some("a".into()),
            ..Profile::default()
        };
        assert_eq!(redact(short, "a migration"), "a migration");
    }

    #[test]
    fn remembers_the_latest_runs() {
        let runs = Runs::default();
        assert!(runs.get(None).is_none());
        for id in 1..=12 {
            let run = Run::new(id, String::new(), &Profile::default(), false);
            runs.add(Arc::new(run));
        }
        assert_eq!(runs.get(None).unwrap().id, 12);
        assert_eq!(runs.get(Some(3)).unwrap().id, 3);
        assert!(runs.get(Some(2)).is_none());
    }
}
