use crate::notifier::DesktopNotifier;
use log::{info, warn};
use omen_types::{is_channel_update_available, is_newer_semver};
use serde::{Deserialize, Serialize};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const COMPILED_GIT_SHA: &str = env!("OMEN_GIT_SHA");
pub const COMPILED_GIT_SHORT_SHA: &str = env!("OMEN_GIT_SHORT_SHA");
pub const REPO_OWNER_NAME: &str = "omenspace/omen-space";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub installed_commit: String,
    pub latest_commit: String,
    pub commits_behind: u32,
    pub update_available: bool,
    pub release_notes: String,
    pub release_url: String,
    pub download_url: String,
    pub status_message: String,
    #[serde(default)]
    pub error: Option<String>,
}

pub struct AutoUpdateService;

// ── Security tab step 7: where updates are built from ───────────────────────

/// Root-owned copy updates are built from when the configured checkout isn't
/// root-only (e.g. a user's clone in /home).
pub const CACHE_REPO: &str = "/var/cache/omen-space/repo";
pub const OFFICIAL_REPO_URL: &str = "https://github.com/yunusemreyl/omen-space.git";

/// The update runs `setup.sh` as root. These must not be changeable by
/// anyone but root, or any program running as that user could get root at
/// the next update.
fn sensitive_paths(repo: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<std::path::PathBuf> = repo.ancestors().map(|p| p.to_path_buf()).collect();
    v.reverse();
    for rel in ["setup.sh", ".git", ".git/config", ".git/hooks"] {
        v.push(repo.join(rel));
    }
    v
}

/// First (path, uid, mode) that someone other than root could change.
/// Missing entries (e.g. no .git/hooks) are fine.
pub(crate) fn trust_issue(entries: &[(std::path::PathBuf, Option<(u32, u32)>)]) -> Option<String> {
    for (p, meta) in entries {
        let Some((uid, mode)) = meta else { continue };
        if *uid != 0 {
            return Some(format!("{} is owned by uid {uid}", p.display()));
        }
        // Group/other writable (sticky dirs like /tmp don't protect a subtree
        // from its owner, so they don't count as safe either).
        if mode & 0o022 != 0 {
            return Some(format!("{} is writable by other users", p.display()));
        }
    }
    None
}

#[cfg(unix)]
fn stat_entries(repo: &std::path::Path) -> Vec<(std::path::PathBuf, Option<(u32, u32)>)> {
    use std::os::unix::fs::MetadataExt;
    sensitive_paths(repo)
        .into_iter()
        .map(|p| {
            let m = std::fs::symlink_metadata(&p)
                .ok()
                .map(|m| (m.uid(), m.mode()));
            (p, m)
        })
        .collect()
}

/// Where the next update would be built from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateSource {
    /// Configured checkout (`/etc/omen-space/repo_path`), if any.
    pub configured: Option<String>,
    /// Why the configured checkout isn't used, if it isn't.
    pub untrusted_reason: Option<String>,
    /// The directory whose setup.sh will run.
    pub path: String,
}

pub fn update_source() -> UpdateSource {
    let configured = std::fs::read_to_string("/etc/omen-space/repo_path")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && std::path::Path::new(s).join("setup.sh").exists());
    let reason = match &configured {
        Some(c) => trust_issue(&stat_entries(std::path::Path::new(c))),
        None => Some("no checkout configured".to_string()),
    };
    let path = match (&configured, &reason) {
        (Some(c), None) => c.clone(),
        _ => CACHE_REPO.to_string(),
    };
    UpdateSource {
        configured,
        untrusted_reason: reason,
        path,
    }
}

/// Shell run (as root, in the transient updater unit) to update from the
/// root-owned copy. A fixed string compiled into the daemon: nothing in it
/// comes from a user-writable file. `OMEN_EXPECTED_COMMIT` is checked by
/// setup.sh after fetching.
pub(crate) fn cache_update_script() -> String {
    format!(
        r#"set -eu
umask 022
C={cache}
mkdir -p "$(dirname "$C")"
chmod 755 "$(dirname "$C")"
if [ ! -d "$C/.git" ]; then
    rm -rf "$C"
    git -c core.hooksPath=/dev/null clone --depth 1 {url} "$C"
fi
owner=$(stat -c %u "$C")
[ "$owner" = 0 ] || {{ echo "ERROR: $C is not owned by root; refusing to update from it." >&2; exit 1; }}
exec bash "$C/setup.sh" update --non-interactive
"#,
        cache = CACHE_REPO,
        url = OFFICIAL_REPO_URL
    )
}

impl AutoUpdateService {
    pub fn resolve_update_channel() -> String {
        if let Ok(text) = std::fs::read_to_string("/etc/omen-space/build_info.json") {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if v["update_channel"].as_str() == Some("canary") {
                    return "canary".to_string();
                }
            }
        }
        "stable".to_string()
    }

    pub fn resolve_installed_commit() -> (String, String) {
        if let Ok(text) = std::fs::read_to_string("/etc/omen-space/build_info.json") {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                let sha = v["commit_sha"].as_str().unwrap_or("").trim().to_string();
                let short = v["commit_short"].as_str().unwrap_or("").trim().to_string();
                if !sha.is_empty() && sha != "unknown" {
                    let s = if !short.is_empty() && short != "unknown" {
                        short
                    } else {
                        sha.chars().take(7).collect()
                    };
                    return (sha, s);
                }
            }
        }
        if COMPILED_GIT_SHA != "unknown" && !COMPILED_GIT_SHA.is_empty() {
            return (
                COMPILED_GIT_SHA.to_string(),
                COMPILED_GIT_SHORT_SHA.to_string(),
            );
        }
        ("unknown".to_string(), "unknown".to_string())
    }

    pub async fn check_for_updates() -> AppUpdateInfo {
        let (installed_sha, installed_short) = Self::resolve_installed_commit();
        let update_channel = Self::resolve_update_channel();
        info!(
            "Omen Space: Checking GitHub for application updates (Current: v{}, commit: {})...",
            CURRENT_VERSION, installed_short
        );

        let (
            latest_version,
            latest_sha,
            latest_short,
            commits_behind,
            notes,
            release_url,
            download_url,
            metadata_error,
        ) = fetch_github_update_metadata(&installed_sha, &update_channel).await;

        let semver_newer = is_newer_semver(CURRENT_VERSION, &latest_version);
        let error = if metadata_error.is_some() && !semver_newer {
            metadata_error
        } else if update_channel == "canary" && latest_sha == "unknown" {
            Some("Could not verify the upstream commit. Retry the update check.".to_string())
        } else if update_channel == "canary" && installed_sha == "unknown" && !semver_newer {
            Some(
                "Installed commit is unknown; only version information could be compared."
                    .to_string(),
            )
        } else {
            None
        };
        let update_available = error.is_none()
            && is_channel_update_available(
                &update_channel,
                semver_newer,
                &installed_sha,
                &latest_sha,
                commits_behind,
            );

        let status_message = if let Some(error) = &error {
            error.clone()
        } else if update_available {
            if semver_newer {
                format!(
                    "New Omen Space version v{} ({}) available! (Current: v{} • {})",
                    latest_version.trim_start_matches('v'),
                    latest_short,
                    CURRENT_VERSION,
                    installed_short
                )
            } else {
                format!(
                    "New Omen Space build ({}, {} commit(s) ahead) available on main! (Current: v{} • {})",
                    latest_short, commits_behind, CURRENT_VERSION, installed_short
                )
            }
        } else {
            format!(
                "Omen Space is up to date (v{} • {})",
                CURRENT_VERSION, installed_short
            )
        };

        info!("Omen Space Update Check: {}", status_message);

        if update_available {
            DesktopNotifier::send_notification_tagged(
                Some("omenspace-app-update"),
                "Omen Space Update Available",
                &status_message,
                1,
            )
            .await;
        }

        AppUpdateInfo {
            current_version: CURRENT_VERSION.to_string(),
            latest_version,
            installed_commit: installed_short,
            latest_commit: latest_short,
            commits_behind,
            update_available,
            release_notes: notes,
            release_url,
            download_url,
            status_message,
            error,
        }
    }

    pub async fn apply_update() -> String {
        info!("Starting Omen Space application update...");
        let info = Self::check_for_updates().await;
        let update_channel = Self::resolve_update_channel();

        DesktopNotifier::send_notification_tagged(
            Some("omenspace-app-update"),
            "Omen Space Updating",
            &format!(
                "Updating Omen Space to {} ({})...",
                info.latest_version, info.latest_commit
            ),
            1,
        )
        .await;

        // Security tab step 7: only run a setup.sh nobody but root can change.
        // A user-owned checkout (the usual `git clone` in /home) is not used;
        // the update is built from a root-owned copy of upstream instead.
        let source = update_source();
        let script = if source.untrusted_reason.is_none() {
            format!(
                "exec bash '{}/setup.sh' update --non-interactive",
                source.path.replace('\'', "'\\''")
            )
        } else {
            if let (Some(c), Some(r)) = (&source.configured, &source.untrusted_reason) {
                info!("Updater: not using {c} ({r}); building from {CACHE_REPO}");
            }
            cache_update_script()
        };
        // Canary: the build must contain the commit GitHub reported.
        let expected = if update_channel == "canary" && info.latest_commit != "unknown" {
            fetch_latest_full_sha().await.unwrap_or_default()
        } else {
            String::new()
        };
        crate::history::record(
            "ApplyAppUpdate",
            "update OMEN Space",
            "sensitive",
            &format!(
                "source={:?} expected_commit={:?}",
                source.path,
                if expected.is_empty() { "-" } else { &expected }
            ),
            &crate::authz::Caller {
                uid: Some(0),
                process: "omen-space-daemon".into(),
                ..Default::default()
            },
            "started",
        );

        // Launch inside a transient systemd unit so `systemctl stop omen-space-daemon.service`
        // during `do_install` does NOT terminate the update process itself!
        let has_systemd_run = tokio::process::Command::new("systemd-run")
            .arg("--version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);

        if has_systemd_run {
            let _ = tokio::process::Command::new("systemctl")
                .args(["reset-failed", "omen-space-updater.service"])
                .output()
                .await;

            let channel_arg = format!("--setenv=OMEN_UPDATE_CHANNEL={update_channel}");
            let expected_arg = format!("--setenv=OMEN_EXPECTED_COMMIT={expected}");
            let spawn_res = tokio::process::Command::new("systemd-run")
                .args([
                    "--unit=omen-space-updater",
                    "--description=OmenSpace Self-Updater",
                    "--collect",
                    "--setenv=OMEN_NONINTERACTIVE=1",
                    &channel_arg,
                    &expected_arg,
                    "/usr/bin/env",
                    "bash",
                    "-c",
                    &script,
                ])
                .output()
                .await;

            if let Ok(out) = spawn_res {
                if out.status.success() {
                    return serde_json::json!({
                        "success": true,
                        "version": info.latest_version,
                        "commit": info.latest_commit,
                        "message": "Update started in background unit 'omen-space-updater.service'. Follow progress with: journalctl -u omen-space-updater -f"
                    })
                    .to_string();
                }
            }
        }

        warn!("systemd-run unavailable or failed; spawning detached updater process...");
        let log_file = "/var/log/omen-space-update.log";
        let detached_cmd = format!(
            "nohup env OMEN_NONINTERACTIVE=1 OMEN_UPDATE_CHANNEL={} OMEN_EXPECTED_COMMIT={} bash -c \"$OMEN_UPDATE_SCRIPT\" > '{}' 2>&1 &",
            update_channel, expected, log_file
        );
        let res = tokio::process::Command::new("bash")
            .args(["-c", &detached_cmd])
            .env("OMEN_UPDATE_SCRIPT", &script)
            .status()
            .await;

        match res {
            Ok(s) if s.success() => serde_json::json!({
                "success": true,
                "version": info.latest_version,
                "commit": info.latest_commit,
                "message": format!("Update started in background. Follow progress in {}", log_file)
            })
            .to_string(),
            _ => serde_json::json!({
                "success": false,
                "message": "Failed to launch background updater process."
            })
            .to_string(),
        }
    }
}

/// Full SHA of upstream main, as GitHub reports it.
async fn fetch_latest_full_sha() -> Option<String> {
    let url = format!(
        "https://api.github.com/repos/{}/commits?sha=main&per_page=1",
        REPO_OWNER_NAME
    );
    let json = curl_get(&url).await?;
    omen_types::parse_commit_metadata(&json)
        .ok()
        .map(|(sha, _)| sha)
        .filter(|s| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()))
}

async fn curl_get(url: &str) -> Option<String> {
    let out = tokio::process::Command::new("curl")
        .args([
            "--proto",
            "=https",
            "--tlsv1.2",
            "--compressed",
            "-fsSL",
            "--connect-timeout",
            "8",
            "--max-time",
            "20",
            "-H",
            "User-Agent: OmenSpace-Updater",
            url,
        ])
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

async fn fetch_github_update_metadata(
    installed_sha: &str,
    update_channel: &str,
) -> (
    String,
    String,
    String,
    u32,
    String,
    String,
    String,
    Option<String>,
) {
    let release_api = format!(
        "https://api.github.com/repos/{}/releases/latest",
        REPO_OWNER_NAME
    );
    let commit_api = format!(
        "https://api.github.com/repos/{}/commits?sha=main&per_page=30",
        REPO_OWNER_NAME
    );
    let raw_cargo_url = format!(
        "https://raw.githubusercontent.com/{}/main/src/omen-gui/Cargo.toml",
        REPO_OWNER_NAME
    );

    let (release_res, commit_res, cargo_res) = tokio::join!(
        curl_get(&release_api),
        curl_get(&commit_api),
        curl_get(&raw_cargo_url),
    );

    let mut latest_version = format!("v{}", CURRENT_VERSION);
    let mut release_notes = String::new();
    let mut html_url = format!("https://github.com/{}/releases", REPO_OWNER_NAME);
    let mut release_valid = false;

    if let Some(rel_json) = release_res {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&rel_json) {
            if let Some(tag) = v["tag_name"].as_str().filter(|t| !t.trim().is_empty()) {
                release_valid = true;
                if is_newer_semver(&latest_version, tag) {
                    latest_version = if tag.starts_with('v') {
                        tag.to_string()
                    } else {
                        format!("v{}", tag)
                    };
                }
            }
            if let Some(body) = v["body"].as_str() {
                release_notes = body.to_string();
            }
            if let Some(url) = v["html_url"].as_str() {
                html_url = url.to_string();
            }
        }
    }

    if update_channel == "canary" {
        if let Some(cargo_toml) = cargo_res {
            for line in cargo_toml.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("version") && trimmed.contains('=') {
                    if let Some(ver) = trimmed.split('"').nth(1) {
                        if is_newer_semver(&latest_version, ver) {
                            latest_version = format!("v{}", ver.trim_start_matches('v'));
                        }
                    }
                    break;
                }
            }
        }
    }

    let mut latest_sha = "unknown".to_string();
    let mut latest_short = "unknown".to_string();
    let mut latest_commit_msg = String::new();

    if let Some(ref c_json) = commit_res {
        if let Ok((sha, msg_raw)) = omen_types::parse_commit_metadata(c_json) {
            latest_short = sha.chars().take(7).collect();
            latest_sha = sha;
            latest_commit_msg = msg_raw.lines().next().unwrap_or("").to_string();
        }
    }

    let mut commits_behind = 0u32;
    let mut comparison_error = if update_channel != "canary" && !release_valid {
        Some("Could not verify the latest GitHub release. Retry the update check.".to_string())
    } else {
        None
    };
    let mut commit_changelog = String::new();
    if update_channel == "canary"
        && installed_sha != "unknown"
        && latest_sha != "unknown"
        && installed_sha != latest_sha
    {
        if let Some(Ok(Some((ahead, items)))) = commit_res
            .as_deref()
            .map(|c_json| omen_types::parse_commits_list_ahead(c_json, installed_sha))
        {
            commits_behind = ahead;
            let mut lines = Vec::new();
            for (c_sha, c_msg) in items.into_iter().take(15) {
                if !c_msg.is_empty() {
                    lines.push(format!("• [{}] {}", c_sha, c_msg));
                }
            }
            if !lines.is_empty() {
                commit_changelog = lines.join("\n");
            }
        } else {
            let compare_url = format!(
                "https://api.github.com/repos/{}/compare/{}...{}?per_page=1",
                REPO_OWNER_NAME, installed_sha, latest_sha
            );
            if let Some(cmp_json) = curl_get(&compare_url).await {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&cmp_json) {
                    match omen_types::parse_comparison_ahead(&cmp_json) {
                        Ok(count) => commits_behind = count,
                        Err(error) => comparison_error = Some(error),
                    }
                    if let Some(commits) = v["commits"].as_array() {
                        let mut lines = Vec::new();
                        for c in commits.iter().rev().take(15) {
                            let c_sha: String =
                                c["sha"].as_str().unwrap_or("").chars().take(7).collect();
                            let c_msg = c["commit"]["message"]
                                .as_str()
                                .unwrap_or("")
                                .lines()
                                .next()
                                .unwrap_or("");
                            if !c_msg.is_empty() {
                                lines.push(format!("• [{}] {}", c_sha, c_msg));
                            }
                        }
                        if !lines.is_empty() {
                            commit_changelog = lines.join("\n");
                        }
                    }
                } else {
                    comparison_error = Some("Invalid comparison response".to_string());
                }
            } else {
                comparison_error =
                    Some("Could not compare the installed and upstream commits".to_string());
            }
        }
    }

    let combined_notes = if !commit_changelog.is_empty() {
        commit_changelog
    } else if !latest_commit_msg.is_empty() && release_notes.is_empty() {
        format!("• [{}] {}", latest_short, latest_commit_msg)
    } else if !release_notes.is_empty() {
        release_notes
    } else {
        "No release notes available.".to_string()
    };

    let download_url = if update_channel == "canary" {
        format!(
            "https://github.com/{}/archive/refs/heads/main.tar.gz",
            REPO_OWNER_NAME
        )
    } else {
        format!(
            "https://github.com/{}/archive/refs/tags/{}.tar.gz",
            REPO_OWNER_NAME, latest_version
        )
    };

    (
        latest_version,
        latest_sha,
        latest_short,
        commits_behind,
        combined_notes,
        html_url,
        download_url,
        comparison_error,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_rules() {
        use std::path::PathBuf;
        let e = |p: &str, m: Option<(u32, u32)>| (PathBuf::from(p), m);
        let root_ok = [
            e("/", Some((0, 0o40755))),
            e("/var/cache/omen-space/repo", Some((0, 0o40755))),
            e("/var/cache/omen-space/repo/setup.sh", Some((0, 0o100755))),
            e("/var/cache/omen-space/repo/.git/hooks", None),
        ];
        assert_eq!(trust_issue(&root_ok), None);
        let home = [
            e("/", Some((0, 0o40755))),
            e("/home/u", Some((1000, 0o40700))),
            e("/home/u/omen-space/setup.sh", Some((1000, 0o100755))),
        ];
        assert!(trust_issue(&home).unwrap().contains("uid 1000"));
        let tmp = [e("/tmp", Some((0, 0o41777)))];
        assert!(trust_issue(&tmp).unwrap().contains("writable"));
    }

    #[test]
    fn sensitive_paths_cover_ancestors_and_git() {
        let v = sensitive_paths(std::path::Path::new("/home/u/omen-space"));
        let s: Vec<String> = v.iter().map(|p| p.display().to_string()).collect();
        assert_eq!(s[0], "/");
        assert!(s.contains(&"/home/u".to_string()));
        assert!(s.contains(&"/home/u/omen-space/setup.sh".to_string()));
        assert!(s.contains(&"/home/u/omen-space/.git/config".to_string()));
    }

    #[test]
    fn cache_script_is_fixed() {
        let s = cache_update_script();
        assert!(s.contains(CACHE_REPO));
        assert!(s.contains(OFFICIAL_REPO_URL));
        assert!(s.contains("core.hooksPath=/dev/null"));
        assert!(!s.contains("repo_path"));
    }

    #[test]
    fn test_is_newer_semver() {
        assert!(is_newer_semver("2.1.7", "v2.1.8"));
        assert!(is_newer_semver("v2.1.7", "2.1.8"));
        assert!(!is_newer_semver("2.1.8", "v2.1.7"));
        assert!(!is_newer_semver("2.1.8", "v2.1.8"));
    }
}
