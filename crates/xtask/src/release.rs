//! Validates release tags and notes, selects one changelog section, and sets the workspace version.

use anyhow::{ensure, Context, Result};

pub fn check_tag(tag: &str, version: &str) -> Result<()> {
    ensure!(
        tag == format!("v{version}"),
        "Release tag {tag:?} must match application version v{version}"
    );
    Ok(())
}

pub const METAINFO: &str = "crates/foveonic-gui/assets/linux/app.foveonic.Foveonic.metainfo.xml";

/// The release notes a version needs before it can be set: changelog entries,
/// and the newest AppStream release, which software centers show.
pub fn check_notes(changelog: &str, metainfo: &str, version: &str) -> Result<()> {
    notes(changelog, version)?;
    let newest = metainfo
        .split("<release version=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next());
    ensure!(
        newest == Some(version),
        "The newest release in {METAINFO} must be <release version=\"{version}\">"
    );
    Ok(())
}

pub fn check_version(version: &str) -> Result<()> {
    ensure!(
        version.split('.').count() == 3
            && version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())),
        "Version {version:?} must be MAJOR.MINOR.PATCH"
    );
    Ok(())
}

/// Replaces the `[workspace.package]` version, which every application artifact inherits.
pub fn set_workspace_version(manifest: &str, version: &str) -> Result<String> {
    let mut section = "";
    let mut replaced = false;
    let mut lines = Vec::new();
    for line in manifest.lines() {
        if line.starts_with('[') {
            section = line.trim();
        }
        if section == "[workspace.package]" && !replaced && line.starts_with("version = ") {
            ensure!(
                line != format!("version = \"{version}\""),
                "The version is already {version}"
            );
            lines.push(format!("version = \"{version}\""));
            replaced = true;
        } else {
            lines.push(line.to_owned());
        }
    }
    ensure!(replaced, "Cargo.toml has no [workspace.package] version");
    Ok(lines.join("\n") + "\n")
}

pub fn notes(changelog: &str, version: &str) -> Result<String> {
    let heading = format!("## {version}");
    let mut sections = changelog
        .lines()
        .enumerate()
        .filter(|(_, line)| *line == heading);
    let (start, _) = sections
        .next()
        .with_context(|| format!("CHANGELOG.md has no {heading} section"))?;
    ensure!(
        sections.next().is_none(),
        "Duplicate changelog section {heading}"
    );
    let body = changelog
        .lines()
        .skip(start + 1)
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| *line != "<!-- Add your release introduction here. -->")
        .collect::<Vec<_>>()
        .join("\n");
    ensure!(
        body.lines().any(|line| line.starts_with("- ")),
        "Changelog section {heading} has no change entries"
    );
    Ok(body.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_must_match_exact_application_version() {
        assert!(check_tag("v0.1.0", "0.1.0").is_ok());
        for tag in ["0.1.0", "v0.1.1", "v0.1.0-beta", "example-photographs"] {
            assert!(check_tag(tag, "0.1.0").is_err());
        }
    }

    #[test]
    fn notes_preserve_owner_prose_and_only_include_requested_version() {
        let changelog = "---\nsummary: History\n---\n# Changelog\n\n## 0.2.0\n\n- Future work\n\n## 0.1.0\n\nOwner introduction.\n\n### Changes\n\n- Initial features\n\n## 0.0.1\n\n- Older work\n";
        assert_eq!(
            notes(changelog, "0.1.0").unwrap(),
            "Owner introduction.\n\n### Changes\n\n- Initial features"
        );
        assert!(notes(changelog, "0.3.0").is_err());
        assert!(notes("## 0.1.0\n\n", "0.1.0").is_err());
        assert!(notes("## 0.1.0\n- One\n## 0.1.0\n- Two", "0.1.0").is_err());
    }

    #[test]
    fn notes_must_exist_for_the_version_and_be_the_newest_metainfo_release() {
        let changelog = "## 0.2.0\n\n- New\n\n## 0.1.0\n\n- Old\n";
        let metainfo = "<releases>\n<release version=\"0.2.0\" date=\"2026-01-02\"/>\n<release version=\"0.1.0\"/>\n";
        assert!(check_notes(changelog, metainfo, "0.2.0").is_ok());
        let missing_section = check_notes(changelog, metainfo, "0.3.0").unwrap_err();
        assert!(missing_section.to_string().contains("## 0.3.0"));
        let older = check_notes(changelog, metainfo, "0.1.0").unwrap_err();
        assert!(older.to_string().contains("<release version=\"0.1.0\">"));
        assert!(check_notes(changelog, "<releases/>", "0.2.0").is_err());
    }

    #[test]
    fn workspace_version_replaces_only_the_workspace_package_version() {
        let manifest = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.9.3\"\n\n[package]\nversion = \"0.0.1\"\n";
        assert_eq!(
            set_workspace_version(manifest, "0.10.0").unwrap(),
            manifest.replace("0.9.3", "0.10.0")
        );
        assert!(set_workspace_version(manifest, "0.9.3").is_err());
        assert!(check_version("0.10.0").is_ok());
        for version in ["0.10", "v0.10.0", "0.10.0-beta", "0..1"] {
            assert!(check_version(version).is_err());
        }
        assert!(set_workspace_version("[package]\nversion = \"0.1.0\"\n", "0.2.0").is_err());
    }

    #[test]
    fn introduction_placeholder_is_not_published() {
        let changelog = "## 0.1.0\n\n<!-- Add your release introduction here. -->\n\n### Changes\n\n- Features\n";
        assert_eq!(
            notes(changelog, "0.1.0").unwrap(),
            "### Changes\n\n- Features"
        );
    }
}
