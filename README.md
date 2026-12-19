# efmig

A small native app for macOS, Windows and Linux that makes working with Entity Framework Core migrations easier.
Written in Rust with [egui](https://github.com/emilk/egui).

For EF Core: 3-11.

![Main window](images/main.png)

Why you should use it:
* No need to remember the `dotnet ef` syntax for creating and removing migrations and generating scripts.
* Your project does not need a reference to `Microsoft.EntityFrameworkCore.Design`.
* Your project does not need `IDesignTimeDbContextFactory<TDbContext>` implementations.
* AI agents can use it too, over [MCP](#use-from-ai-agents), while you watch.

**Important**: this tool **does not** apply migrations to your database. Generate a script, review it, and run it in the database client of your choice.

## Requirements

The .NET SDK that your project uses. efmig looks for `dotnet` on `PATH`, in `DOTNET_ROOT`, and in the standard install locations.

## Configuration

Click **New** and fill in the profile:

<img src="images/profile-settings.png" width="49%" alt="Profile editor after a successful connection test"> <img src="images/version-picker.png" width="49%" alt="Choosing a dotnet-ef version">

| Field | Meaning |
| --- | --- |
| Profile name | Any label you like |
| dotnet-ef version | A [published version](https://www.nuget.org/packages/dotnet-ef/), at least as new as the EF Core version of your project. **…** lists them, fetched from nuget.org, with a button for the latest release of each recent major version |
| EntityFrameworkCore.Design version | A [published version](https://www.nuget.org/packages/Microsoft.EntityFrameworkCore.Design/) with the same major version as EF Core in your project. A newer one can break the database provider. **…** lists them too |
| Target framework version | For example `net10.0` |
| Migrations directory | Relative to the project that holds the DbContext. Defaults to `Migrations` |
| DbContext .csproj path | The project that holds the DbContext |
| DbContext fully qualified name | For example `MyApp.MyDbContext`. **…** builds the project and lists the DbContexts in it |
| Configuration mode | **Visual Builder** generates the code from connection details. **Custom Code** lets you write C# yourself, with `optionsBuilder` available |

**Test connection** builds the project and connects to the database with these settings, without changing anything in it. If that fails, it shows the error from the build or the database.

Custom code for MySQL, for example:

```csharp
var connectionString = "server=localhost;user=myuser;password=mypassword;database=mydb;";
var serverVersion = ServerVersion.AutoDetect(connectionString);
optionsBuilder.UseMySql(connectionString, serverVersion);
```

Profiles are stored, passwords included, as plain text in `~/efmig.json`. The .NET version of efmig uses the same file and format. Set `EFMIG_CONFIG` to use a different file.

## Actions

- **Create and generate script**: adds a migration with the given name and shows the SQL that applies it.
- **List migrations**
- **Generate full migration script**: the SQL of all migrations.
- **Generate unapplied migration script**: the SQL of migrations that are not applied yet. Needs access to the database.
- **Generate optimized model**: runs `dotnet ef dbcontext optimize`.
- **Remove from code**: removes the last migration from the code, not from the database. Fails if it is already applied; use the rollback script first.
- **Recreate and generate script**: removes the last migration, adds it again under the given name, and shows the SQL that applies it.
- **Generate apply script** and **Generate rollback script**: the SQL that applies or reverts the last migration.

Scripts open in a window of their own:

![Migration script](images/migration-script.png)

## Use from AI agents

efmig has an [MCP](https://modelcontextprotocol.io) server, which lets agents such as Claude Code run the actions above. It is off by default. To set it up:

1. Click **MCP: off** at the bottom left and tick **Let agents use efmig**.
2. For Claude Code, click **Copy Claude Code command** and run the command in a terminal. It adds efmig for all your projects. For other agents that support MCP over HTTP, click **Copy JSON** and add it to their configuration.
3. Start a new session of the agent, and keep efmig open while you use it.

<img src="images/mcp-settings.png" width="49%" alt="MCP server settings"> <img src="images/mcp-script.png" width="49%" alt="Main window after an agent generated a script">

Then ask for what you need, for example "create a migration for my changes with efmig and review the SQL".

- The agent works with the open window, which shows its log and lets you cancel. Scripts go to the agent; the window offers to open the last one.
- One action runs at a time, whether you or an agent started it. Agents cannot start one while you edit a profile.
- Agents see the name, project and versions of your profiles, but not the connection. Passwords from the profile are removed from the log that they get, unless shorter than 3 characters.
- Agents cannot edit profiles.
- Removing and recreating migrations is marked as destructive. Whether the agent asks you first depends on the agent.

The server accepts connections from this computer only, and only with its token. The token is stored as plain text in `~/efmig.mcp.json`, next to the profiles. An agent that can read your files can also read the passwords in `~/efmig.json`.

## Development

```sh
cargo run
cargo test                                  # no .NET needed
DOTNET_ROLL_FORWARD=Major cargo test --test dotnet_ef -- --ignored    # against real EF Core projects, needs the .NET 11 SDK
cargo build --release
scripts/bundle-macos.sh target/release/efmig
```

With `cargo run --features inspection` and `EGUI_INSPECTION=1`, the running app can be driven with [egui_mcp](https://crates.io/crates/egui_mcp).
