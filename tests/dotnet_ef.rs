//! Runs the actions against a real EF Core project. Needs the .NET 10 SDK and NuGet access:
//! `cargo test --test dotnet_ef -- --ignored`

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use efmig::{
    actions::{Action, Event, Level, Script, ScriptMode, execute},
    process::CancelToken,
    profile::Profile,
};

const CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Microsoft.EntityFrameworkCore.Sqlite" Version="10.0.1" /></ItemGroup>
</Project>"#;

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
}

impl Run {
    fn text(&self) -> String {
        self.log
            .iter()
            .map(|(_, line)| format!("{line}\n"))
            .collect()
    }

    fn succeeded(&self) -> bool {
        self.log
            .last()
            .is_some_and(|(_, line)| line == "Finished operation.")
    }
}

impl Shop {
    /// The folder name has a space and an ampersand, which must survive MSBuild and `dotnet ef`.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("R&D shop");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("Shop.csproj"), CSPROJ).unwrap();
        fs::write(project.join("Shop.cs"), CONTEXT).unwrap();
        let database = dir.path().join("shop.db");
        let profile = Profile {
            name: Some("Shop".into()),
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
            Event::Finished => {}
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

#[test]
#[ignore = "needs the .NET SDK"]
fn the_whole_migration_lifecycle() {
    let shop = Shop::new();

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

#[test]
#[ignore = "needs the .NET SDK"]
fn generates_an_optimized_model() {
    let shop = Shop::new();
    let run = shop.run(Action::Optimize);
    assert!(run.succeeded(), "{}", run.text());
    assert!(shop.dir.path().join("R&D shop/CompiledModels").is_dir());
}

#[test]
#[ignore = "needs the .NET SDK"]
fn recreating_stops_when_removing_fails() {
    let shop = Shop::new();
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
    let shop = Shop::new();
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
