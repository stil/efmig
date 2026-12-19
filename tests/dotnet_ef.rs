//! Runs the actions against real EF Core projects, one per supported EF Core version. Needs NuGet
//! access and the newest .NET SDK that the versions below target:
//! `DOTNET_ROLL_FORWARD=Major cargo test --test dotnet_ef -- --ignored`
//!
//! Rolling forward runs the old versions on a newer runtime, so theirs need not be installed.

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use efmig::{
    actions::{
        Action, Event, Level, Outcome, Script, ScriptMode, execute, list_contexts, test_connection,
    },
    process::CancelToken,
    profile::Profile,
};

#[derive(Clone, Copy)]
struct Version {
    major: u32,
    ef_core: &'static str,
    framework: &'static str,
}

impl Version {
    const fn new(major: u32, ef_core: &'static str, framework: &'static str) -> Self {
        Self {
            major,
            ef_core,
            framework,
        }
    }

    fn csproj(self) -> String {
        // The SQLite library that EF Core 5 depends on has no build for Apple silicon.
        let sqlite = if self.major == 5 {
            r#"<PackageReference Include="SQLitePCLRaw.bundle_e_sqlite3" Version="2.1.11" />"#
        } else {
            ""
        };
        format!(
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>{}</TargetFramework><LangVersion>latest</LangVersion></PropertyGroup>
  <ItemGroup><PackageReference Include="Microsoft.EntityFrameworkCore.Sqlite" Version="{}" />{sqlite}</ItemGroup>
</Project>"#,
            self.framework, self.ef_core
        )
    }
}

const V3: Version = Version::new(3, "3.1.32", "netcoreapp3.1");
const V5: Version = Version::new(5, "5.0.17", "net5.0");
const V6: Version = Version::new(6, "6.0.36", "net6.0");
const V7: Version = Version::new(7, "7.0.20", "net7.0");
const V8: Version = Version::new(8, "8.0.34", "net8.0");
const V9: Version = Version::new(9, "9.0.23", "net9.0");
const V10: Version = Version::new(10, "10.0.16", "net10.0");
const V11: Version = Version::new(11, "11.0.1", "net11.0");

/// Runs a test function once per version, each as a test of its own.
macro_rules! for_versions {
    ($test:ident: $($name:ident = $version:ident),+ $(,)?) => {
        mod $test {
            $(
                #[test]
                #[ignore = "needs the .NET SDK"]
                fn $name() {
                    super::$test(super::$version);
                }
            )+
        }
    };
}

for_versions!(the_whole_migration_lifecycle:
    ef_core_3 = V3, ef_core_5 = V5, ef_core_6 = V6, ef_core_7 = V7,
    ef_core_8 = V8, ef_core_9 = V9, ef_core_10 = V10, ef_core_11 = V11);

for_versions!(lists_contexts_to_pick_from:
    ef_core_3 = V3, ef_core_5 = V5, ef_core_6 = V6, ef_core_7 = V7,
    ef_core_8 = V8, ef_core_9 = V9, ef_core_10 = V10, ef_core_11 = V11);

for_versions!(tests_the_connection:
    ef_core_3 = V3, ef_core_5 = V5, ef_core_6 = V6, ef_core_7 = V7,
    ef_core_8 = V8, ef_core_9 = V9, ef_core_10 = V10, ef_core_11 = V11);

// Compiled models are new in EF Core 6.
for_versions!(generates_an_optimized_model:
    ef_core_6 = V6, ef_core_7 = V7, ef_core_8 = V8,
    ef_core_9 = V9, ef_core_10 = V10, ef_core_11 = V11);

const CONTEXT: &str = r#"using Microsoft.EntityFrameworkCore;
namespace Shop;
public class Product { public int Id { get; set; } public string Name { get; set; } /*MEMBERS*/ }
public class ShopContext(DbContextOptions<ShopContext> options) : DbContext(options)
{
    public DbSet<Product> Products => Set<Product>();
    protected override void OnModelCreating(ModelBuilder b) =>
        b.Entity<Product>().Property(p => p.Name).HasDefaultValue("Zażółć gęślą");
}"#;

struct Shop {
    dir: tempfile::TempDir,
    profile: Profile,
}

#[derive(Debug, Default)]
struct Run {
    log: Vec<(Level, String)>,
    scripts: Vec<Script>,
    outcome: Option<Outcome>,
}

impl Run {
    fn text(&self) -> String {
        self.log
            .iter()
            .map(|(_, line)| format!("{line}\n"))
            .collect()
    }

    fn succeeded(&self) -> bool {
        self.outcome == Some(Outcome::Succeeded)
    }
}

impl Shop {
    /// The folder name has a space and an ampersand, which must survive MSBuild and `dotnet ef`.
    fn new(version: Version) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("R&D shop");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("Shop.csproj"), version.csproj()).unwrap();
        fs::write(project.join("Shop.cs"), CONTEXT).unwrap();
        let database = dir.path().join("shop.db");
        let profile = Profile {
            name: Some("Shop".into()),
            dotnet_ef_version: Some(version.ef_core.into()),
            ef_core_design_version: Some(version.ef_core.into()),
            runtime_version: Some(version.framework.into()),
            db_context_csproj_path: Some(project.join("Shop.csproj").to_str().unwrap().into()),
            db_context_full_name: Some("Shop.ShopContext".into()),
            db_context_config_code: Some(format!(
                "optionsBuilder.UseSqlite(@\"Data Source={}\");",
                database.display()
            )),
            ..Profile::template()
        };
        Self { dir, profile }
    }

    fn run(&self, action: Action) -> Run {
        self.run_cancellable(action, &CancelToken::default(), |_| {})
    }

    fn run_cancellable(&self, action: Action, cancel: &CancelToken, on_line: impl Fn(&str)) -> Run {
        let run = RefCell::new(Run::default());
        execute(&action, &self.profile, cancel, &|event| match event {
            Event::Log(level, line) => {
                on_line(&line);
                run.borrow_mut().log.push((level, line));
            }
            Event::Script(script) => run.borrow_mut().scripts.push(script),
            Event::Finished(outcome) => run.borrow_mut().outcome = Some(outcome),
        });
        run.into_inner()
    }

    fn migrations(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.dir.path().join("R&D shop/Migrations"))
            .map(|dir| {
                dir.map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.retain(|name: &String| !name.contains(".Designer.") && !name.contains("Snapshot"));
        names.sort();
        names
    }

    fn add_member(&self, member: &str) {
        let file = self.dir.path().join("R&D shop/Shop.cs");
        let code = fs::read_to_string(&file).unwrap();
        fs::write(
            file,
            code.replace("/*MEMBERS*/", &format!("{member} /*MEMBERS*/")),
        )
        .unwrap();
    }
}

#[track_caller]
fn only_script(run: &Run) -> &Script {
    assert!(run.succeeded(), "{}", run.text());
    assert_eq!(run.scripts.len(), 1);
    &run.scripts[0]
}

fn create(name: &str) -> Action {
    Action::Create { name: name.into() }
}

fn the_whole_migration_lifecycle(version: Version) {
    let shop = Shop::new(version);

    let run = shop.run(Action::Script(ScriptMode::ApplyLast));
    assert!(only_script(&run).sql.contains("No matching migrations"));

    let run = shop.run(create("Initial"));
    let script = only_script(&run);
    assert!(script.title.contains("Initial"), "{}", script.title);
    assert!(
        script.sql.contains("CREATE TABLE \"Products\""),
        "{}",
        script.sql
    );
    assert!(script.sql.contains("Zażółć gęślą"), "{}", script.sql);
    assert_eq!(shop.migrations().len(), 1);

    let run = shop.run(Action::Script(ScriptMode::RollbackLast));
    let sql = &only_script(&run).sql;
    assert!(sql.contains("DROP TABLE \"Products\""), "{sql}");

    shop.add_member("public decimal Price { get; set; }");
    let run = shop.run(create("AddPrice"));
    let sql = &only_script(&run).sql;
    assert!(
        sql.contains("ADD \"Price\"") && !sql.contains("CREATE TABLE \"Products\""),
        "{sql}"
    );

    let run = shop.run(Action::List);
    assert!(run.succeeded(), "{}", run.text());
    let data: Vec<_> = run
        .log
        .iter()
        .filter(|(level, _)| *level == Level::Data)
        .collect();
    assert_eq!(data.len(), 2, "{data:?}");

    if version.major >= 5 {
        let run = shop.run(Action::Script(ScriptMode::Unapplied));
        let sql = &only_script(&run).sql;
        assert!(
            sql.contains("CREATE TABLE \"Products\"") && sql.contains("\"Price\""),
            "{sql}"
        );

        let run = shop.run(Action::Script(ScriptMode::RollbackLast));
        let sql = &only_script(&run).sql;
        assert!(
            sql.contains("DELETE FROM \"__EFMigrationsHistory\""),
            "{sql}"
        );
    } else {
        // Older versions do not report which migrations are applied.
        let run = shop.run(Action::Script(ScriptMode::Unapplied));
        assert!(!run.succeeded());
        assert!(
            run.text().contains("EF Core is version 5 or newer"),
            "{}",
            run.text()
        );
    }

    let run = shop.run(Action::RecreateLast {
        name: "AddCost".into(),
    });
    assert!(only_script(&run).title.contains("AddCost"));
    let migrations = shop.migrations();
    assert_eq!(migrations.len(), 2, "{migrations:?}");
    assert!(migrations[1].ends_with("_AddCost.cs"), "{migrations:?}");

    let run = shop.run(Action::RemoveLast);
    assert!(run.succeeded(), "{}", run.text());
    assert_eq!(shop.migrations().len(), 1);
}

fn lists_contexts_to_pick_from(version: Version) {
    let mut shop = Shop::new(version);
    let code = r#"using Microsoft.EntityFrameworkCore;
namespace Shop;
public abstract class Base(DbContextOptions options) : DbContext(options) { }
public class Outer
{
    public class Nested(DbContextOptions<Nested> options) : Base(options) { }
}
// public class Commented : DbContext { }"#;
    fs::write(shop.dir.path().join("R&D shop/More.cs"), code).unwrap();
    // Not known yet when listing, or wrong.
    shop.profile.db_context_full_name = Some("Wrong".into());
    let contexts = list_contexts(&shop.profile, &CancelToken::default()).unwrap();
    assert_eq!(contexts, ["Shop.Outer+Nested", "Shop.ShopContext"]);

    // The listed name works as it is, even for a nested class.
    shop.profile.db_context_full_name = Some(contexts[0].clone());
    let run = shop.run(create("First"));
    assert!(run.succeeded(), "{}", run.text());
}

#[test]
#[ignore = "needs the .NET SDK"]
fn listing_contexts_reports_build_errors_once() {
    let shop = Shop::new(V10);
    shop.add_member("this does not compile");
    let error = list_contexts(&shop.profile, &CancelToken::default()).unwrap_err();
    assert!(error.contains("error CS"), "{error}");
    assert!(
        error.contains("'dotnet build --no-restore' failed"),
        "{error}"
    );
    let mut lines: Vec<_> = error.lines().collect();
    let count = lines.len();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), count, "{error}");
}

fn tests_the_connection(version: Version) {
    let shop = Shop::new(version);
    let database = shop.dir.path().join("shop.db");
    let test = || test_connection(&shop.profile, &CancelToken::default());
    assert_eq!(
        test().unwrap_err(),
        "Cannot open the database file. Check that it exists."
    );
    assert!(!database.exists(), "testing must not create it");
    fs::write(&database, "").unwrap();
    assert_eq!(test(), Ok(()));
}

#[test]
#[ignore = "needs the .NET SDK"]
fn testing_the_connection_says_what_is_wrong() {
    let mut shop = Shop::new(V10);
    let csproj = shop.dir.path().join("R&D shop/Shop.csproj");
    let project = fs::read_to_string(&csproj).unwrap().replace(
        "</ItemGroup>",
        r#"<PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="10.0.0" /></ItemGroup>"#,
    );
    fs::write(&csproj, project).unwrap();
    let mut test = |code: &str| {
        shop.profile.db_context_config_code = Some(code.into());
        test_connection(&shop.profile, &CancelToken::default()).unwrap_err()
    };
    let error = test("optionsBuilder.UseNpgsql(\"Host=127.0.0.1;Port=1;Password=hunter2\");");
    assert!(
        error.contains("Failed to connect to 127.0.0.1:1"),
        "{error}"
    );
    assert!(!error.contains("hunter2"), "{error}");
    let error = test("throw new Exception(\"Zażółć\", new Exception(\"inner\"));");
    assert_eq!(error, "Zażółć\ninner");
    let error = test("optionsBuilder.UseNothing();");
    assert!(error.contains("error CS1061"), "{error}");
}

/// The MySQL provider for EF Core 9 does not work with EF Core 10.
#[test]
#[ignore = "needs the .NET SDK"]
fn testing_the_connection_explains_a_version_mismatch() {
    let mut shop = Shop::new(Version::new(9, V9.ef_core, V10.framework));
    let csproj = shop.dir.path().join("R&D shop/Shop.csproj");
    let project = fs::read_to_string(&csproj).unwrap().replace(
        "</ItemGroup>",
        r#"<PackageReference Include="Pomelo.EntityFrameworkCore.MySql" Version="9.0.0" /></ItemGroup>"#,
    );
    fs::write(&csproj, project).unwrap();
    shop.profile.db_context_config_code = Some(
        "optionsBuilder.UseMySql(\"server=127.0.0.1;port=1\", new MySqlServerVersion(\"8.0.0\"));"
            .into(),
    );
    let test = |shop: &Shop| test_connection(&shop.profile, &CancelToken::default()).unwrap_err();
    let error = test(&shop);
    assert!(
        error.contains("Unable to connect to any of the specified"),
        "{error}"
    );
    assert!(!error.contains("do not fit together"), "{error}");

    shop.profile.ef_core_design_version = Some(V10.ef_core.into());
    let error = test(&shop);
    assert!(error.contains("Method not found"), "{error}");
    assert!(error.contains("do not fit together"), "{error}");
    assert!(
        error.contains("Pomelo.EntityFrameworkCore.MySql 9.0.0 requires"),
        "{error}"
    );
}

fn generates_an_optimized_model(version: Version) {
    let shop = Shop::new(version);
    let run = shop.run(Action::Optimize);
    assert!(run.succeeded(), "{}", run.text());
    assert!(shop.dir.path().join("R&D shop/CompiledModels").is_dir());
}

#[test]
#[ignore = "needs the .NET SDK"]
fn recreating_stops_when_removing_fails() {
    let shop = Shop::new(V10);
    shop.add_member("this does not compile");
    let run = shop.run(Action::RecreateLast { name: "New".into() });
    assert!(!run.succeeded());
    assert!(
        run.text().contains("'dotnet build --no-restore' failed"),
        "{}",
        run.text()
    );
    assert!(!run.text().contains("migrations add"), "{}", run.text());
    assert_eq!(shop.migrations(), [""; 0]);
    assert_helper_is_gone(&run);
}

#[test]
#[ignore = "needs the .NET SDK"]
fn cancelling_stops_quickly_and_cleans_up() {
    let shop = Shop::new(V10);
    let cancel = CancelToken::default();
    let cancelled_at = RefCell::new(None);
    let run = shop.run_cancellable(Action::List, &cancel, |line| {
        if line.contains("dotnet build") {
            cancel.cancel();
            *cancelled_at.borrow_mut() = Some(Instant::now());
        }
    });
    assert_eq!(
        run.log.last().unwrap().1,
        "Operation cancelled.",
        "{}",
        run.text()
    );
    assert!(cancelled_at.take().unwrap().elapsed() < Duration::from_secs(8));
    assert_helper_is_gone(&run);
}

/// Finds the helper project in the build output, and checks that it was deleted.
fn assert_helper_is_gone(run: &Run) {
    let text = run.text();
    let path: Option<PathBuf> = text
        .split(['\'', '"', ' ', '[', ']', '(', ')', '\n'])
        .find(|word| word.contains("efmig-") && Path::new(word).is_absolute())
        .map(PathBuf::from);
    let path = path.unwrap_or_else(|| panic!("no helper project in:\n{text}"));
    let dir = path
        .ancestors()
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("efmig-"))
        })
        .unwrap();
    assert!(!dir.exists(), "{} still exists", dir.display());
}
