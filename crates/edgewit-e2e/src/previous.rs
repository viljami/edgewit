//! Which image the upgrade test starts from.

use crate::docker;

const REPOSITORY: &str = "ghcr.io/viljami/edgewit";

/// The releases, newest first, as release-plz lists them.
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

type Version = (u32, u32, u32);

/// The image of the release before this code: `EDGEWIT_PREVIOUS_IMAGE`, or the newest published release. That one can
/// be newer than this code when the CI of an older release runs again, and a node refuses the data of a newer one. Then
/// it is the newest release before this code's whose image can be pulled.
#[must_use]
pub fn previous_image() -> String {
    std::env::var("EDGEWIT_PREVIOUS_IMAGE").unwrap_or_else(|_| {
        let latest = format!("{REPOSITORY}:latest");
        crate::pull(&latest);
        let shown = docker(&["run", "--rm", &latest, "--version"]);
        let shown = shown.as_deref().and_then(|text| text.split(' ').nth(1));
        let current = env!("CARGO_PKG_VERSION");
        if !shown.is_some_and(|shown| is_newer(shown, current)) {
            return latest;
        }
        releases_before(CHANGELOG, current)
            .map(|version| format!("{REPOSITORY}:{version}"))
            .find(|image| docker(&["pull", "--quiet", image]).is_some())
            .unwrap_or(latest)
    })
}

fn is_newer(version: &str, than: &str) -> bool {
    parse(version).zip(parse(than)).is_some_and(|(a, b)| a > b)
}

/// The releases older than `current` in `changelog`, newest first.
fn releases_before<'a>(changelog: &'a str, current: &'a str) -> impl Iterator<Item = &'a str> {
    changelog
        .lines()
        .filter_map(|line| line.strip_prefix("## [")?.split(']').next())
        .filter(move |version| is_newer(current, version))
}

fn parse(version: &str) -> Option<Version> {
    let mut parts = version.trim().split('.').map(|part| part.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests;
