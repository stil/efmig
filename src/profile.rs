//! Profiles and their storage in `~/efmig.json`, the same file the .NET version uses.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::codegen::Provider;

/// One DbContext configuration. Field names and nullability match the .NET version's JSON.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Profile {
    pub name: Option<String>,
    pub dotnet_ef_version: Option<String>,
    pub ef_core_design_version: Option<String>,
    pub runtime_version: Option<String>,
    pub db_context_csproj_path: Option<String>,
    pub db_context_full_name: Option<String>,
    pub db_context_config_code: Option<String>,
    pub migrations_dir: Option<String>,

    pub use_visual_builder: bool,
    pub database_provider: Option<String>,
    pub use_connection_string_directly: bool,
    pub connection_string: Option<String>,
    pub server: Option<String>,
    pub port: Option<i32>,
    pub database: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,

    /// Keys this version does not know about, kept so that saving never drops them.
    #[serde(flatten)]
    pub unknown: serde_json::Map<String, serde_json::Value>,
}

impl Profile {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or("(unnamed)")
    }

    /// Defaults for the "new profile" form.
    pub fn template() -> Self {
        Self {
            dotnet_ef_version: Some("10.0.1".into()),
            ef_core_design_version: Some("10.0.1".into()),
            runtime_version: Some("net10.0".into()),
            db_context_config_code: Some("optionsBuilder.UseNpgsql(\"\");".into()),
            use_visual_builder: true,
            database_provider: Some(Provider::PostgreSql.id().into()),
            ..Self::default()
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Root {
    profiles: Vec<Profile>,
    #[serde(flatten)]
    unknown: serde_json::Map<String, serde_json::Value>,
}

pub struct ProfileStore {
    path: PathBuf,
    root: Root,
    /// Set when the file exists but could not be read. Saving then keeps a copy of the original.
    load_error: Option<String>,
}

impl ProfileStore {
    /// `EFMIG_CONFIG` overrides the default location of `~/efmig.json`.
    pub fn default_path() -> PathBuf {
        std::env::var_os("EFMIG_CONFIG").map_or_else(
            || std::env::home_dir().unwrap_or_default().join("efmig.json"),
            PathBuf::from,
        )
    }

    pub fn load(path: PathBuf) -> Self {
        let (root, load_error) = match read(&path) {
            Ok(root) => (root, None),
            Err(err) if err.kind() == io::ErrorKind::NotFound => (Root::default(), None),
            Err(err) => (Root::default(), Some(err.to_string())),
        };
        Self {
            path,
            root,
            load_error,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.root.profiles
    }

    /// Adds `profile`, or replaces the one at `index`, and returns its new position.
    pub fn upsert(&mut self, index: Option<usize>, profile: Profile) -> io::Result<usize> {
        let mut profiles = self.root.profiles.clone();
        if let Some(index) = index {
            profiles.remove(index);
        }
        let key = |p: &Profile| p.display_name().to_lowercase();
        let position = profiles.partition_point(|p| key(p) <= key(&profile));
        profiles.insert(position, profile);
        self.commit(profiles)?;
        Ok(position)
    }

    pub fn remove(&mut self, index: usize) -> io::Result<()> {
        let mut profiles = self.root.profiles.clone();
        profiles.remove(index);
        self.commit(profiles)
    }

    /// Writes to disk first, so a failed save leaves the in-memory list as it was.
    fn commit(&mut self, profiles: Vec<Profile>) -> io::Result<()> {
        if self.load_error.is_some() {
            fs::copy(&self.path, self.path.with_extension("json.bak"))?;
        }
        let previous = std::mem::replace(&mut self.root.profiles, profiles);
        if let Err(err) = write_json(&self.path, &self.root) {
            self.root.profiles = previous;
            return Err(err);
        }
        self.load_error = None;
        Ok(())
    }
}

fn read(path: &Path) -> io::Result<Root> {
    let json = fs::read_to_string(path)?;
    Ok(serde_json::from_str(json.trim_start_matches('\u{feff}'))?)
}

/// Writes through a temporary file, so a crash cannot leave a half-written configuration behind.
/// On Unix, only the user can read a file that did not exist before.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    // Follow symlinks: people keep dotfiles in a repository.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    if let Ok(metadata) = fs::metadata(&target) {
        file.as_file().set_permissions(metadata.permissions())?;
    }
    file.as_file().sync_all()?;
    file.persist(&target).map_err(|err| err.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Profile {
        Profile {
            name: Some(name.into()),
            ..Profile::default()
        }
    }

    fn names(store: &ProfileStore) -> Vec<&str> {
        store.profiles().iter().map(Profile::display_name).collect()
    }

    /// As written by System.Text.Json: escaped quotes, nulls, and a key from some future version.
    const DOTNET_JSON: &str = r#"{
  "Profiles": [
    {
      "Name": "Game",
      "DotnetEfVersion": "10.0.1",
      "DbContextConfigCode": "optionsBuilder.UseNpgsql(\u0022Host=localhost\u0022);",
      "MigrationsDir": "",
      "UseVisualBuilder": true,
      "Port": 5433,
      "Password": null,
      "FutureKey": 42
    }
  ]
}"#;

    #[test]
    fn reads_dotnet_json_and_keeps_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("efmig.json");
        fs::write(&path, DOTNET_JSON).unwrap();

        let mut store = ProfileStore::load(path.clone());
        assert_eq!(store.load_error(), None);
        let game = store.profiles()[0].clone();
        assert_eq!(
            game.db_context_config_code.as_deref(),
            Some(r#"optionsBuilder.UseNpgsql("Host=localhost");"#)
        );
        assert_eq!(game.port, Some(5433));

        store.upsert(None, named("Another")).unwrap();
        let store = ProfileStore::load(path.clone());
        assert_eq!(names(&store), ["Another", "Game"]);
        assert_eq!(store.profiles()[1], game);
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .contains("\"FutureKey\": 42")
        );
    }

    #[test]
    fn sorts_ignoring_case_and_renames_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::load(dir.path().join("efmig.json"));
        for name in ["beta", "Alpha", "Gamma"] {
            store.upsert(None, named(name)).unwrap();
        }
        assert_eq!(names(&store), ["Alpha", "beta", "Gamma"]);
        assert_eq!(store.upsert(Some(0), named("zeta")).unwrap(), 2);
        assert_eq!(names(&store), ["beta", "Gamma", "zeta"]);
        store.remove(1).unwrap();
        assert_eq!(names(&store), ["beta", "zeta"]);
    }

    #[test]
    fn unreadable_file_is_backed_up_before_saving() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("efmig.json");
        fs::write(&path, "{ not json").unwrap();

        let mut store = ProfileStore::load(path.clone());
        assert!(store.load_error().is_some());
        store.upsert(None, named("New")).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("efmig.json.bak")).unwrap(),
            "{ not json"
        );
        assert_eq!(names(&ProfileStore::load(path)), ["New"]);
    }
}
