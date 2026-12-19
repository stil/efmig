//! Talks to the MCP server of the real window contents, the way an agent would.

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use efmig::{
    mcp::{Settings, SettingsFile},
    profile::{Profile, ProfileStore},
    ui::EfmigApp,
};
use eframe::egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use serde_json::{Value, json};

struct App {
    window: Harness<'static, EfmigApp>,
    agent: Agent,
}

/// What an agent is set up with.
#[derive(Clone)]
struct Agent {
    url: String,
    token: String,
}

impl Agent {
    fn load(config: &Path) -> Self {
        let Settings { port, token, .. } = SettingsFile::next_to(config).load().unwrap();
        Self {
            url: format!("http://127.0.0.1:{}/mcp", port.unwrap()),
            token,
        }
    }

    fn post(&self, headers: &[(&str, &str)], body: &Value) -> Result<(u16, String), ureq::Error> {
        let mut request = ureq::post(&self.url)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut response = request.send(body.to_string())?;
        Ok((
            response.status().as_u16(),
            response.body_mut().read_to_string()?,
        ))
    }

    fn request(&self, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let token = format!("Bearer {}", self.token);
        let (status, text) = self.post(&[("Authorization", &token)], &body).unwrap();
        assert_eq!(status, 200, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["result"].clone()
    }

    /// Whether the tool succeeded, and the texts it returned.
    fn call(&self, tool: &str, arguments: Value) -> (bool, Vec<String>) {
        let result = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        let texts = result["content"]
            .as_array()
            .unwrap_or_else(|| panic!("{result}"))
            .iter()
            .map(|content| content["text"].as_str().unwrap().to_owned())
            .collect();
        (result["isError"] != json!(true), texts)
    }
}

impl App {
    fn new(config: &Path, profiles: &[Profile]) -> Self {
        let mut store = ProfileStore::load(config.to_owned());
        for profile in profiles {
            store.upsert(None, profile.clone()).unwrap();
        }
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = Settings {
            enabled: true,
            port: Some(free.local_addr().unwrap().port()),
            token: "secret".into(),
        };
        drop(free);
        SettingsFile::next_to(config).save(&settings).unwrap();
        let mut window = window(config);
        window.run();
        Self {
            window,
            agent: Agent::load(config),
        }
    }

    /// Keeps the window going while the agent does something.
    fn with_agent<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(Agent) -> T + Send + 'static,
    ) -> T {
        let agent = self.agent.clone();
        let thread = thread::spawn(move || work(agent));
        while !thread.is_finished() {
            self.window.step();
            thread::sleep(Duration::from_millis(5));
        }
        self.window.step();
        thread.join().unwrap()
    }

    fn call(&mut self, tool: &'static str, arguments: Value) -> (bool, Vec<String>) {
        self.with_agent(move |agent| agent.call(tool, arguments))
    }
}

fn window(config: &Path) -> Harness<'static, EfmigApp> {
    let store = ProfileStore::load(config.to_owned());
    Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_eframe(move |cc| EfmigApp::new(&cc.egui_ctx, store))
}

/// Cannot run, because it has no DbContext.
fn broken_profile() -> Profile {
    Profile {
        name: Some("Broken".into()),
        password: Some("hunter2".into()),
        ..Profile::template()
    }
}

#[test]
fn is_off_until_the_user_turns_it_on() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    let mut app = window(&config);
    app.run();
    app.get_by_label("MCP: off").click();
    app.run();
    assert!(!SettingsFile::next_to(&config).path().exists());

    app.get_by_label("Let agents use efmig").click();
    app.run();
    app.get_by_label("MCP: on");
    let agent = Agent::load(&config);
    assert_eq!(agent.token.len(), 64);
    agent.request("tools/list", json!({}));

    app.get_by_label("Replace token").click();
    app.run();
    let renewed = Agent::load(&config);
    assert_eq!(renewed.url, agent.url);
    let old = format!("Bearer {}", agent.token);
    let (status, _) = agent.post(&[("Authorization", &old)], &json!({})).unwrap();
    assert_eq!(status, 401);
    renewed.request("tools/list", json!({}));

    app.get_by_label("Let agents use efmig").click();
    app.run();
    app.get_by_label("MCP: off");
    assert!(renewed.post(&[], &json!({})).is_err(), "nobody listens");
    assert!(!SettingsFile::next_to(&config).load().unwrap().enabled);
}

#[test]
fn refuses_strangers_and_web_pages() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(&dir.path().join("efmig.json"), &[]);
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    let status = |headers: &[(&str, &str)]| app.agent.post(headers, &list).unwrap().0;
    let token = ("Authorization", "Bearer secret");
    assert_eq!(status(&[token]), 200);
    assert_eq!(status(&[]), 401);
    assert_eq!(status(&[("Authorization", "Bearer wrong")]), 401);
    assert_eq!(status(&[token, ("Origin", "https://example.com")]), 403);
    assert_eq!(status(&[token, ("Host", "example.com")]), 403);
}

#[test]
fn introduces_itself_and_its_tools() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(&dir.path().join("efmig.json"), &[]);
    let info = app.agent.request(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        }),
    );
    assert_eq!(info["serverInfo"]["name"], "efmig");
    assert!(
        info["instructions"]
            .as_str()
            .unwrap()
            .contains("list_profiles")
    );

    let list = app.agent.request("tools/list", json!({}));
    let tools = list["tools"].as_array().unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "cancel_run",
            "create_migration",
            "generate_optimized_model",
            "generate_script",
            "get_run",
            "list_migrations",
            "list_profiles",
            "recreate_last_migration",
            "remove_last_migration",
        ]
    );
    let destructive: Vec<_> = tools
        .iter()
        .filter(|t| t["annotations"]["destructiveHint"] == json!(true))
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(destructive.len(), 2, "{destructive:?}");
}

#[test]
fn a_run_shows_in_the_window_and_its_error_reaches_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(&dir.path().join("efmig.json"), &[broken_profile()]);

    let (ok, texts) = app.call("list_profiles", json!({}));
    assert!(ok && texts[0].starts_with("- Broken"), "{texts:?}");
    assert!(!texts[0].contains("hunter2"), "{texts:?}");

    let (ok, texts) = app.call("list_migrations", json!({ "profile": "Broken" }));
    assert!(!ok);
    assert!(
        texts[0].contains("Failed after")
            && texts[0].contains("DbContext full name cannot be empty"),
        "{texts:?}"
    );
    let log = app.window.state().log_text();
    assert!(
        log.contains("Started by an agent, with profile 'Broken'."),
        "{log}"
    );
    let edit = app.window.get_by_label("Edit");
    assert!(edit.accesskit_node().is_disabled(), "still none selected");

    let (ok, again) = app.call("get_run", json!({ "run_id": 1, "include_log": true }));
    assert!(!ok && again[0].contains("Operation failed."), "{again:?}");

    let (ok, texts) = app.call("list_migrations", json!({ "profile": "Nope" }));
    assert!(!ok && texts[0].contains("no profile 'Nope'"), "{texts:?}");
    let (ok, texts) = app.call(
        "create_migration",
        json!({ "profile": "Broken", "name": "--force" }),
    );
    assert!(
        !ok && texts[0].contains("not a valid migration name"),
        "{texts:?}"
    );
}

#[test]
fn does_not_disturb_the_profile_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(&dir.path().join("efmig.json"), &[broken_profile()]);
    app.window.get_by_label("New").click();
    app.window.run();
    let (ok, texts) = app.call("list_migrations", json!({ "profile": "Broken" }));
    assert!(!ok && texts[0].contains("editing a profile"), "{texts:?}");
    app.window.get_by_label("Create new profile");
}

#[test]
fn a_port_that_is_taken_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let settings = Settings {
        enabled: true,
        port: Some(taken.local_addr().unwrap().port()),
        token: "secret".into(),
    };
    SettingsFile::next_to(&config).save(&settings).unwrap();
    let mut app = window(&config);
    app.run();
    app.get_by_label("MCP: error").click();
    app.run();
    drop(taken);
    app.get_by_label("Try again").click();
    app.run();
    app.get_by_label("MCP: on");
}

/// Creates, scripts and cancels against a real project.
#[test]
#[ignore = "needs the .NET SDK"]
fn works_on_a_real_project() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("Shop");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("Shop.csproj"),
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Microsoft.EntityFrameworkCore.Sqlite" Version="10.0.16" /></ItemGroup>
</Project>"#,
    )
    .unwrap();
    fs::write(
        project.join("Shop.cs"),
        r#"using Microsoft.EntityFrameworkCore;
namespace Shop;
public class Product { public int Id { get; set; } }
public class ShopContext(DbContextOptions<ShopContext> options) : DbContext(options)
{
    public DbSet<Product> Products => Set<Product>();
}"#,
    )
    .unwrap();
    let profile = Profile {
        name: Some("Shop".into()),
        dotnet_ef_version: Some("10.0.16".into()),
        ef_core_design_version: Some("10.0.16".into()),
        db_context_csproj_path: Some(project.join("Shop.csproj").to_str().unwrap().into()),
        db_context_full_name: Some("Shop.ShopContext".into()),
        db_context_config_code: Some(format!(
            "optionsBuilder.UseSqlite(@\"Data Source={}\");",
            dir.path().join("shop.db").display()
        )),
        ..Profile::template()
    };
    let mut app = App::new(&dir.path().join("efmig.json"), &[profile]);

    let (ok, texts) = finish(
        &mut app,
        "create_migration",
        json!({ "profile": "Shop", "name": "Initial" }),
    );
    assert!(ok, "{texts:?}");
    assert!(texts[1].contains("CREATE TABLE \"Products\""), "{texts:?}");
    app.window.get_by_label("Open script");

    let (ok, texts) = finish(&mut app, "list_migrations", json!({ "profile": "Shop" }));
    assert!(ok && texts[0].contains("_Initial"), "{texts:?}");
    assert!(app.window.query_by_label("Open script").is_none());

    // While one run goes on, another cannot start, and it can be cancelled.
    let started = Instant::now();
    let (first, second, cancelled) = app.with_agent(|agent| {
        let first = thread::spawn({
            let agent = agent.clone();
            move || agent.call("list_migrations", json!({ "profile": "Shop" }))
        });
        thread::sleep(Duration::from_millis(1000));
        let second = agent.call("list_migrations", json!({ "profile": "Shop" }));
        let cancelled = agent.call("cancel_run", json!({ "run_id": 3 }));
        (first.join().unwrap(), second, cancelled)
    });
    assert!(
        !second.0 && second.1[0].contains("busy with run 3"),
        "{second:?}"
    );
    assert!(cancelled.1[0].contains("Cancelled after"), "{cancelled:?}");
    assert!(first.1[0].contains("Cancelled after"), "{first:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// Calls a tool, and waits longer if the run is not done yet.
fn finish(app: &mut App, tool: &'static str, arguments: Value) -> (bool, Vec<String>) {
    let mut result = app.call(tool, arguments);
    while result.1[0].contains("Still running") {
        result = app.call("get_run", json!({}));
    }
    result
}
