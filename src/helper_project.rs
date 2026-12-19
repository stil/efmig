//! The throwaway startup project that gives `dotnet ef` a design-time factory for the DbContext.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use tempfile::TempDir;

use crate::profile::Profile;

/// What the helper project does when it is run, rather than used by `dotnet ef`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Main {
    /// Nothing. `dotnet ef` may run it too, so this is the one to use with that.
    Idle,
    /// Connects to the database, or writes why it cannot to stderr and fails.
    Connect,
}

const CONNECT: &str = r#"
            try
            {
                using (var context = new DesignTimeFactory().CreateDbContext(args))
                {
                    if (context.Database.ProviderName != "Microsoft.EntityFrameworkCore.Sqlite")
                        context.Database.OpenConnection();
                    // Opening the connection would create a missing file.
                    else if (!context.Database.CanConnect())
                        throw new Exception("Cannot open the database file. Check that it exists.");
                }
                return 0;
            }
            catch (Exception exception)
            {
                // Not Console.Error, which uses the console's code page.
                using (var error = new System.IO.StreamWriter(Console.OpenStandardError()))
                    for (var e = exception; e != null; e = e.InnerException)
                        error.WriteLine(e.Message);
                return 1;
            }"#;

/// Deleted from disk when dropped. It contains the connection string, so it must not linger.
pub struct HelperProject {
    dir: TempDir,
}

impl HelperProject {
    pub fn create(profile: &Profile, main: Main) -> io::Result<Self> {
        let dir = tempfile::Builder::new().prefix("efmig-").tempdir()?;
        fs::write(dir.path().join("HelperProject.csproj"), csproj(profile))?;
        fs::write(dir.path().join("Program.cs"), program(profile, main))?;
        fs::create_dir(dir.path().join(".config"))?;
        fs::write(
            dir.path().join(".config").join("dotnet-tools.json"),
            tool_manifest(profile),
        )?;
        Ok(Self { dir })
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Like dropping, but reports failure.
    pub fn delete(self) -> io::Result<()> {
        self.dir.close()
    }
}

fn csproj(profile: &Profile) -> String {
    let field = |value: &Option<String>| xml_escape(value.as_deref().unwrap_or_default().trim());
    let framework = field(&profile.runtime_version);
    let project = field(&profile.db_context_csproj_path);
    let design = field(&profile.ef_core_design_version);
    format!(
        r#"<Project Sdk="Microsoft.NET.Sdk">
    <PropertyGroup>
        <OutputType>exe</OutputType>
        <TargetFramework>{framework}</TargetFramework>
    </PropertyGroup>

    <ItemGroup>
        <ProjectReference Include="{project}"/>
        <PackageReference Include="Microsoft.EntityFrameworkCore.Design" Version="{design}">
            <PrivateAssets>all</PrivateAssets>
            <IncludeAssets>runtime; build; native; contentfiles; analyzers; buildtransitive</IncludeAssets>
        </PackageReference>
    </ItemGroup>
</Project>
"#
    )
}

/// Without a DbContext name there is no factory, which is enough to list the DbContexts.
fn program(profile: &Profile, main: Main) -> String {
    let context = profile
        .db_context_full_name
        .as_deref()
        .unwrap_or_default()
        .trim()
        // `dotnet ef` writes nested classes like this, but C# does not.
        .replace('+', ".");
    if context.is_empty() {
        return "class Program { static void Main() { } }\n".into();
    }
    let configuration = profile
        .db_context_config_code
        .as_deref()
        .unwrap_or_default();
    let main = match main {
        Main::Idle => " return 0;",
        Main::Connect => CONNECT,
    };
    format!(
        r#"using System;
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Design;

namespace Efmig
{{
    class Program
    {{
        static int Main(string[] args)
        {{{main}
        }}
    }}

    public class DesignTimeFactory : IDesignTimeDbContextFactory<{context}>
    {{
        public {context} CreateDbContext(string[] args)
        {{
            var optionsBuilder = new DbContextOptionsBuilder<{context}>();
            {configuration}
            return new {context}(optionsBuilder.Options);
        }}
    }}
}}
"#
    )
}

fn tool_manifest(profile: &Profile) -> String {
    let version = profile
        .dotnet_ef_version
        .as_deref()
        .unwrap_or_default()
        .trim();
    let manifest = serde_json::json!({
        "version": 1,
        "isRoot": true,
        "tools": { "dotnet-ef": { "version": version, "commands": ["dotnet-ef"] } },
    });
    format!("{manifest:#}")
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_name_is_written_as_csharp() {
        let mut profile = Profile {
            db_context_full_name: Some("App.Outer+Db".into()),
            ..Profile::default()
        };
        assert!(
            program(&profile, Main::Idle)
                .contains("return new App.Outer.Db(optionsBuilder.Options);")
        );
        profile.db_context_full_name = None;
        assert!(!program(&profile, Main::Idle).contains("DesignTimeFactory"));
    }

    #[test]
    fn writes_the_project_and_cleans_up() {
        let profile = Profile {
            db_context_csproj_path: Some("/src/R&D/App.csproj".into()),
            db_context_full_name: Some("App.Db".into()),
            db_context_config_code: Some("optionsBuilder.UseX();".into()),
            runtime_version: Some("net10.0".into()),
            dotnet_ef_version: Some("10.0.1".into()),
            ..Profile::default()
        };
        let helper = HelperProject::create(&profile, Main::Idle).unwrap();
        let path = helper.path().to_owned();
        let read = |name: &str| fs::read_to_string(helper.file(name)).unwrap();

        assert!(read("HelperProject.csproj").contains(r#"Include="/src/R&amp;D/App.csproj""#));
        assert!(read("Program.cs").contains("return new App.Db(optionsBuilder.Options);"));
        assert!(read(".config/dotnet-tools.json").contains(r#""version": "10.0.1""#));

        helper.delete().unwrap();
        assert!(!path.exists());
    }
}
