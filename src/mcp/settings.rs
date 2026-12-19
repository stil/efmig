//! Whether the server runs, and how to reach it. Kept apart from the profiles, because the .NET
//! version of efmig shares that file.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::profile;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub enabled: bool,
    /// Chosen the first time the server starts, then kept, because agents are set up with it.
    pub port: Option<u16>,
    pub token: String,
}

pub struct SettingsFile {
    path: PathBuf,
}

impl SettingsFile {
    /// `efmig.mcp.json` for the profiles in `efmig.json`.
    pub fn next_to(profiles: &Path) -> Self {
        Self {
            path: profiles.with_extension("mcp.json"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> io::Result<Settings> {
        match fs::read_to_string(&self.path) {
            Ok(json) => Ok(serde_json::from_str(&json)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(err) => Err(err),
        }
    }

    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        profile::write_json(&self.path, settings)
    }
}

impl Settings {
    /// Replaces the token, which locks out everyone who has the old one.
    pub fn renew_token(&mut self) -> io::Result<()> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        self.token = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_private_when_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = SettingsFile::next_to(&dir.path().join("efmig.json"));
        assert_eq!(file.path(), dir.path().join("efmig.mcp.json"));
        let mut settings = file.load().unwrap();
        assert!(!settings.enabled);

        settings.renew_token().unwrap();
        assert_eq!(settings.token.len(), 64);
        let old = settings.token.clone();
        settings.renew_token().unwrap();
        assert_ne!(settings.token, old);

        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap(), settings);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(file.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(file.path(), "{ not json").unwrap();
        assert!(file.load().is_err());
    }
}
