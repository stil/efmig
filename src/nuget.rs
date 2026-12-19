//! Looks up package versions on nuget.org.

use std::time::Duration;

use serde::Deserialize;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

#[derive(Deserialize)]
struct Index {
    versions: Vec<String>,
}

/// All published versions of `package`, newest first. Blocks until nuget.org answers.
pub fn versions(package: &str) -> Result<Vec<String>, String> {
    let package = package.to_lowercase();
    let url = format!("https://api.nuget.org/v3-flatcontainer/{package}/index.json");
    let json = get(&url).map_err(|err| format!("Cannot reach nuget.org: {err}"))?;
    parse(&json).map_err(|err| format!("Unexpected answer from nuget.org: {err}"))
}

fn get(url: &str) -> Result<String, ureq::Error> {
    // See Cargo.toml for why these differ.
    let tls = if cfg!(any(windows, target_os = "macos")) {
        TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build()
    } else {
        TlsConfig::default()
    };
    let config = Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(15)))
        .build();
    let mut response = Agent::new_with_config(config).get(url).call()?;
    response.body_mut().read_to_string()
}

fn parse(json: &str) -> serde_json::Result<Vec<String>> {
    // nuget.org lists the oldest first.
    let Index { mut versions } = serde_json::from_str(json)?;
    versions.reverse();
    Ok(versions)
}

pub fn is_prerelease(version: &str) -> bool {
    version.contains('-')
}

/// The newest stable version of each major version, newest first. Expects the order of [`versions`].
pub fn latest_per_major(versions: &[String]) -> Vec<(&str, &str)> {
    let mut latest: Vec<(&str, &str)> = Vec::new();
    for version in versions.iter().filter(|v| !is_prerelease(v)) {
        let major = version.split('.').next().unwrap_or(version);
        if latest.last().is_none_or(|(last, _)| *last != major) {
            latest.push((major, version));
        }
    }
    latest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_index() {
        let versions = parse(r#"{"versions":["9.0.1","10.0.0-rc.1.2","10.0.0"]}"#).unwrap();
        assert_eq!(versions, ["10.0.0", "10.0.0-rc.1.2", "9.0.1"]);
        assert!(is_prerelease(&versions[1]) && !is_prerelease(&versions[0]));
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn finds_the_latest_of_each_major() {
        let versions = ["11.0.0-rc.1", "10.1.0", "10.0.9", "9.0.2", "9.0.1"].map(str::to_owned);
        assert_eq!(
            latest_per_major(&versions),
            [("10", "10.1.0"), ("9", "9.0.2")]
        );
    }

    #[test]
    #[ignore = "needs a network connection"]
    fn asks_nuget_org() {
        for package in ["dotnet-ef", "Microsoft.EntityFrameworkCore.Design"] {
            let versions = versions(package).unwrap();
            let position = |version| versions.iter().position(|v| v == version).unwrap();
            assert!(position("10.0.1") < position("10.0.0"));
            assert!(position("10.0.0") < position("9.0.1"));
        }
        assert!(versions("efmig-no-such-package").is_err());
    }
}
