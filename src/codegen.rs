//! Generates the C# that configures `optionsBuilder` for the visual builder.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    PostgreSql,
    MySql,
    SqlServer,
    Sqlite,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::PostgreSql, Self::MySql, Self::SqlServer, Self::Sqlite];

    /// The name stored in profiles.
    pub fn id(self) -> &'static str {
        match self {
            Self::PostgreSql => "PostgreSQL",
            Self::MySql => "MySQL",
            Self::SqlServer => "SqlServer",
            Self::Sqlite => "SQLite",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    fn default_port(self) -> &'static str {
        match self {
            Self::PostgreSql => "5432",
            Self::MySql => "3306",
            Self::SqlServer => "1433",
            Self::Sqlite => "",
        }
    }
}

pub struct Connection<'a> {
    pub provider: Provider,
    /// Used instead of the individual fields when set.
    pub connection_string: Option<&'a str>,
    pub server: &'a str,
    pub port: &'a str,
    pub database: &'a str,
    pub username: &'a str,
    pub password: &'a str,
}

impl Connection<'_> {
    pub fn code(&self) -> String {
        let connection_string = match self.connection_string {
            Some(direct) => direct.to_owned(),
            None => self.build_connection_string().unwrap_or_default(),
        };
        if connection_string.trim().is_empty() {
            return "// Configure connection string first".to_owned();
        }
        let literal = csharp_string(&connection_string);
        match self.provider {
            Provider::PostgreSql => format!("optionsBuilder.UseNpgsql({literal});"),
            Provider::MySql => format!(
                "var connectionString = {literal};\n\
                 var serverVersion = ServerVersion.AutoDetect(connectionString);\n\
                 optionsBuilder.UseMySql(connectionString, serverVersion);"
            ),
            Provider::SqlServer => format!("optionsBuilder.UseSqlServer({literal});"),
            Provider::Sqlite => format!("optionsBuilder.UseSqlite({literal});"),
        }
    }

    /// `None` until the required fields are filled in.
    fn build_connection_string(&self) -> Option<String> {
        let Self {
            server,
            database,
            username,
            password,
            ..
        } = self;
        if database.trim().is_empty() {
            return None;
        }
        if self.provider == Provider::Sqlite {
            return Some(format!("Data Source={database}"));
        }
        if server.trim().is_empty() {
            return None;
        }
        let port = match self.port.trim() {
            "" => self.provider.default_port(),
            port => port,
        };
        Some(match self.provider {
            Provider::PostgreSql => format!(
                "Host={server};Port={port};Database={database};Username={username};Password={password}"
            ),
            Provider::MySql => format!(
                "server={server};Port={port};user={username};password={password};database={database}"
            ),
            Provider::SqlServer => format!(
                "Server={server},{port};Database={database};User Id={username};Password={password}"
            ),
            Provider::Sqlite => unreachable!("handled above"),
        })
    }
}

/// Quotes `text` as a C# string literal.
fn csharp_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(provider: Provider) -> Connection<'static> {
        Connection {
            provider,
            connection_string: None,
            server: "localhost",
            port: "",
            database: "db",
            username: "me",
            password: "pw",
        }
    }

    #[test]
    fn matches_the_dotnet_version() {
        assert_eq!(
            connection(Provider::PostgreSql).code(),
            r#"optionsBuilder.UseNpgsql("Host=localhost;Port=5432;Database=db;Username=me;Password=pw");"#
        );
        assert_eq!(
            connection(Provider::SqlServer).code(),
            r#"optionsBuilder.UseSqlServer("Server=localhost,1433;Database=db;User Id=me;Password=pw");"#
        );
        assert_eq!(
            connection(Provider::MySql).code(),
            "var connectionString = \"server=localhost;Port=3306;user=me;password=pw;database=db\";\n\
             var serverVersion = ServerVersion.AutoDetect(connectionString);\n\
             optionsBuilder.UseMySql(connectionString, serverVersion);"
        );
    }

    #[test]
    fn escapes_backslashes_and_quotes() {
        let code = Connection {
            connection_string: Some(r#"Server=.\SQLEXPRESS;Password=a"b"#),
            ..connection(Provider::SqlServer)
        }
        .code();
        assert_eq!(
            code,
            r#"optionsBuilder.UseSqlServer("Server=.\\SQLEXPRESS;Password=a\"b");"#
        );
    }

    #[test]
    fn requires_only_the_fields_the_provider_uses() {
        let placeholder = "// Configure connection string first";
        let no_server = |provider| {
            Connection {
                server: "",
                ..connection(provider)
            }
            .code()
        };
        assert_eq!(no_server(Provider::PostgreSql), placeholder);
        assert_eq!(
            no_server(Provider::Sqlite),
            r#"optionsBuilder.UseSqlite("Data Source=db");"#
        );
    }
}
