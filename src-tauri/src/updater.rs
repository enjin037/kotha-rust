use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/enjin037/kotha-rust/releases/latest";
const GITHUB_RELEASES_PAGE_URL: &str = "https://github.com/enjin037/kotha-rust/releases";
pub const EVENT_UPDATE_DOWNLOAD_PROGRESS: &str = "update-download-progress";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub release_notes: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub asset_size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadProgress {
    pub filename: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
}

pub fn parse_semver(version: &str) -> Option<(u64, u64, u64)> {
    let trimmed = version.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = without_v.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

fn asset_priority(name: &str) -> u8 {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with("-setup.exe") {
        3
    } else if lower.ends_with(".exe") {
        2
    } else if lower.ends_with(".msi") {
        1
    } else {
        0
    }
}

#[cfg(test)]
pub fn parse_latest_release(
    current_version: &str,
    json_value: &Value,
) -> Result<UpdateCheckResult, String> {
    parse_latest_release_with_auth(current_version, json_value, false)
}

pub fn parse_latest_release_with_auth(
    current_version: &str,
    json_value: &Value,
    authenticated: bool,
) -> Result<UpdateCheckResult, String> {
    let tag_name = json_value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "github release payload missing tag_name.".to_string())?;

    let latest_version = tag_name
        .strip_prefix('v')
        .or_else(|| tag_name.strip_prefix('V'))
        .unwrap_or(tag_name)
        .to_string();

    let current_clean = current_version
        .trim()
        .strip_prefix('v')
        .or_else(|| current_version.trim().strip_prefix('V'))
        .unwrap_or(current_version.trim())
        .to_string();

    let release_url = json_value
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(GITHUB_RELEASES_PAGE_URL)
        .to_string();

    let release_notes = json_value
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let mut best_asset: Option<(u8, String, String, Option<u64>)> = None;
    if let Some(assets) = json_value.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let api_url = asset
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let browser_url = asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let Some(url) = (if authenticated {
                api_url.or(browser_url)
            } else {
                browser_url.or(api_url)
            }) else {
                continue;
            };
            let prio = asset_priority(name);
            if prio == 0 {
                continue;
            }
            let size = asset.get("size").and_then(|v| v.as_u64());
            let should_replace = best_asset.as_ref().is_none_or(|(best_p, _, _, _)| prio > *best_p);
            if should_replace {
                best_asset = Some((prio, name.to_string(), url.to_string(), size));
            }
        }
    }

    let (asset_name, download_url, asset_size_bytes) = match best_asset {
        Some((_, name, url, size)) => (Some(name), Some(url), size),
        None => (None, None, None),
    };

    Ok(UpdateCheckResult {
        current_version: current_clean,
        latest_version,
        update_available: is_newer_version(current_version, tag_name),
        release_url,
        release_notes,
        asset_name,
        download_url,
        asset_size_bytes,
    })
}

const ALLOWED_DOWNLOAD_PREFIXES: &[&str] = &[
    "https://github.com/enjin037/kotha-rust/",
    "https://api.github.com/repos/enjin037/kotha-rust/",
    "https://objects.githubusercontent.com/",
    "https://release-assets.githubusercontent.com/",
];

fn format_404_release_error(authenticated: bool) -> String {
    if authenticated {
        "no published github releases found yet.".to_string()
    } else {
        "could not access github releases (repo may be private — sign in with gh cli or make releases public).".to_string()
    }
}

pub(crate) fn resolve_github_token() -> Option<String> {
    for var in ["GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }

    let mut cmd = Command::new("gh");
    cmd.args(["auth", "token"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

pub fn validate_download_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err("update download url must use https.".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("update download url contains invalid characters.".to_string());
    }
    let allowed = ALLOWED_DOWNLOAD_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix));
    if !allowed {
        return Err(
            "update download url must use an official kotha github release host.".to_string(),
        );
    }
    Ok(())
}

fn sanitize_installer_filename(filename: &str) -> Result<String, String> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("invalid update installer filename.".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.ends_with(".exe") && !lower.ends_with(".msi") {
        return Err("update installer must be a .exe or .msi file.".to_string());
    }
    Ok(trimmed.to_string())
}

pub async fn check_for_updates(current_version: &str) -> Result<UpdateCheckResult, String> {
    let token = resolve_github_token();
    let authenticated = token.is_some();

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("kotha/{current_version}"))
        .build()
        .map_err(|err| format!("failed to build update check client: {err}"))?;

    let mut req = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json");
    if let Some(ref tok) = token {
        req = req.header("Authorization", format!("Bearer {tok}"));
    }

    let resp = req
        .send()
        .await
        .map_err(|err| format!("failed to reach github releases: {err}"))?;

    let status = resp.status();
    if !status.is_success() {
        if status.as_u16() == 404 {
            return Err(format_404_release_error(authenticated));
        }
        return Err(format!("github releases api returned http {status}."));
    }

    let payload: Value = resp
        .json()
        .await
        .map_err(|err| format!("failed to parse github release json: {err}"))?;

    parse_latest_release_with_auth(current_version, &payload, authenticated)
}

pub async fn download_and_launch_update<F>(
    current_version: &str,
    url: &str,
    filename: &str,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: Fn(UpdateDownloadProgress) + Send + Sync + 'static,
{
    validate_download_url(url)?;
    let safe_name = sanitize_installer_filename(filename)?;

    let updates_dir = std::env::temp_dir().join("kotha-updates");
    fs::create_dir_all(&updates_dir).map_err(|err| {
        format!(
            "failed to create updates temp dir {}: {err}",
            updates_dir.display()
        )
    })?;

    let final_path = updates_dir.join(&safe_name);
    let part_path = updates_dir.join(format!("{safe_name}.part"));

    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("too many redirects while downloading update")
        } else if let Err(msg) = validate_download_url(attempt.url().as_str()) {
            attempt.error(msg)
        } else {
            attempt.follow()
        }
    });

    let client = reqwest::Client::builder()
        .user_agent(format!("kotha/{current_version}"))
        .redirect(redirect_policy)
        .build()
        .map_err(|err| format!("failed to build update download client: {err}"))?;

    let mut req = client.get(url);
    if url.starts_with("https://api.github.com/") {
        req = req.header("Accept", "application/octet-stream");
        if let Some(tok) = resolve_github_token() {
            req = req.header("Authorization", format!("Bearer {tok}"));
        }
    }

    let resp = req
        .send()
        .await
        .map_err(|err| format!("failed downloading update installer: {err}"))?;

    validate_download_url(resp.url().as_str())?;

    if !resp.status().is_success() {
        return Err(format!(
            "update download failed with http {}.",
            resp.status()
        ));
    }

    let total_bytes = resp.content_length();
    let mut file = File::create(&part_path)
        .map_err(|err| format!("failed creating {}: {err}", part_path.display()))?;

    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_percent: Option<u8> = None;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|err| format!("update download stream error: {err}"))?;
        file.write_all(&chunk)
            .map_err(|err| format!("failed writing update installer: {err}"))?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);

        let percent = total_bytes
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);

        if percent != last_percent || downloaded == total_bytes.unwrap_or(0) {
            last_percent = percent;
            on_progress(UpdateDownloadProgress {
                filename: safe_name.clone(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
            });
        }
    }

    file.flush()
        .map_err(|err| format!("failed flushing update installer: {err}"))?;
    drop(file);

    if downloaded == 0 {
        let _ = fs::remove_file(&part_path);
        return Err("downloaded update installer was empty.".to_string());
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).map_err(|err| {
        format!(
            "failed finalizing update installer {}: {err}",
            final_path.display()
        )
    })?;

    #[cfg(windows)]
    {
        let is_msi = safe_name.to_ascii_lowercase().ends_with(".msi");
        let mut cmd = if is_msi {
            let mut msi = Command::new("msiexec");
            msi.arg("/i").arg(&final_path);
            msi
        } else {
            Command::new(&final_path)
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        cmd.spawn().map_err(|err| {
            format!(
                "failed launching update installer {}: {err}",
                final_path.display()
            )
        })?;
    }

    #[cfg(not(windows))]
    {
        Command::new(&final_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| {
                format!(
                    "failed launching update installer {}: {err}",
                    final_path.display()
                )
            })?;
    }

    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_semver_with_optional_v_prefix() {
        assert_eq!(parse_semver("0.4.2"), Some((0, 4, 2)));
        assert_eq!(parse_semver("v0.5.0"), Some((0, 5, 0)));
        assert_eq!(parse_semver("V1.12.3"), Some((1, 12, 3)));
        assert_eq!(parse_semver("v0.5.0-beta.1"), Some((0, 5, 0)));
        assert_eq!(parse_semver("0.5"), None);
        assert_eq!(parse_semver("invalid"), None);
    }

    #[test]
    fn compares_semver_versions_accurately() {
        assert!(is_newer_version("0.4.2", "v0.5.0"));
        assert!(is_newer_version("0.4.2", "0.4.10"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(!is_newer_version("0.4.2", "v0.4.2"));
        assert!(!is_newer_version("0.5.0", "v0.4.2"));
        assert!(!is_newer_version("0.4.2", "not-a-version"));
    }

    #[test]
    fn selects_setup_exe_over_plain_exe_and_msi_from_github_release_fixture() {
        let fixture = json!({
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/enjin037/kotha-rust/releases/tag/v0.5.0",
            "body": "UI brush-up and phonetic keyboard.",
            "assets": [
                {
                    "name": "kotha_0.5.0_x64_en-US.msi",
                    "size": 15_000_000,
                    "browser_download_url": "https://github.com/enjin037/kotha-rust/releases/download/v0.5.0/kotha_0.5.0_x64_en-US.msi"
                },
                {
                    "name": "kotha-portable.exe",
                    "size": 14_000_000,
                    "browser_download_url": "https://github.com/enjin037/kotha-rust/releases/download/v0.5.0/kotha-portable.exe"
                },
                {
                    "name": "kotha_0.5.0_x64-setup.exe",
                    "size": 13_500_000,
                    "browser_download_url": "https://github.com/enjin037/kotha-rust/releases/download/v0.5.0/kotha_0.5.0_x64-setup.exe"
                }
            ]
        });

        let result = parse_latest_release("0.4.2", &fixture).expect("fixture should parse");
        assert!(result.update_available);
        assert_eq!(result.current_version, "0.4.2");
        assert_eq!(result.latest_version, "0.5.0");
        assert_eq!(
            result.asset_name.as_deref(),
            Some("kotha_0.5.0_x64-setup.exe")
        );
        assert_eq!(
            result.download_url.as_deref(),
            Some("https://github.com/enjin037/kotha-rust/releases/download/v0.5.0/kotha_0.5.0_x64-setup.exe")
        );
        assert_eq!(result.asset_size_bytes, Some(13_500_000));
    }

    #[test]
    fn falls_back_from_plain_exe_to_msi_and_marks_up_to_date_when_equal() {
        let exe_only = json!({
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/enjin037/kotha-rust/releases/tag/v0.5.0",
            "body": "",
            "assets": [
                {
                    "name": "kotha_0.5.0_x64.msi",
                    "size": 15_000_000,
                    "browser_download_url": "https://example.com/kotha.msi"
                },
                {
                    "name": "kotha_0.5.0.exe",
                    "size": 14_000_000,
                    "browser_download_url": "https://example.com/kotha.exe"
                }
            ]
        });
        let r1 = parse_latest_release("0.4.2", &exe_only).unwrap();
        assert_eq!(r1.asset_name.as_deref(), Some("kotha_0.5.0.exe"));

        let msi_only = json!({
            "tag_name": "v0.4.2",
            "html_url": "https://github.com/enjin037/kotha-rust/releases/tag/v0.4.2",
            "body": "",
            "assets": [
                {
                    "name": "kotha-source.tar.gz",
                    "size": 1_000,
                    "browser_download_url": "https://example.com/src.tar.gz"
                },
                {
                    "name": "kotha_0.4.2_x64.msi",
                    "size": 15_000_000,
                    "browser_download_url": "https://example.com/kotha.msi"
                }
            ]
        });
        let r2 = parse_latest_release("0.4.2", &msi_only).unwrap();
        assert!(!r2.update_available);
        assert_eq!(r2.asset_name.as_deref(), Some("kotha_0.4.2_x64.msi"));
    }

    #[test]
    fn validates_allowed_github_release_download_urls() {
        assert!(validate_download_url(
            "https://github.com/enjin037/kotha-rust/releases/download/v0.5.0/kotha_0.5.0_x64-setup.exe"
        )
        .is_ok());
        assert!(validate_download_url(
            "https://api.github.com/repos/enjin037/kotha-rust/releases/assets/960091838"
        )
        .is_ok());
        assert!(validate_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset-123/kotha.exe"
        )
        .is_ok());
        assert!(validate_download_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset-123/kotha.msi"
        )
        .is_ok());

        // Reject HTTP, other repos/hosts, host prefix spoofing, and whitespace
        assert!(validate_download_url(
            "http://github.com/enjin037/kotha-rust/releases/download/v0.5.0/kotha.exe"
        )
        .is_err());
        assert!(validate_download_url("https://evil.example/kotha.exe").is_err());
        assert!(validate_download_url("https://github.com/other/kotha-rust/releases/a.exe").is_err());
        assert!(validate_download_url(
            "https://github.com/enjin037/kotha-rust-fork/releases/a.exe"
        )
        .is_err());
        assert!(validate_download_url(
            "https://api.github.com/repos/enjin037/other-repo/releases/assets/1"
        )
        .is_err());
        assert!(validate_download_url(
            "https://objects.githubusercontent.com.evil.com/kotha.exe"
        )
        .is_err());
        assert!(validate_download_url(
            "https://github.com/enjin037/kotha-rust/releases/a.exe\n--bad"
        )
        .is_err());
    }

    #[test]
    fn authenticated_release_parsing_prefers_api_asset_url_and_404_explains_private_repo() {
        let fixture = json!({
            "tag_name": "v0.5.1",
            "html_url": "https://github.com/enjin037/kotha-rust/releases/tag/v0.5.1",
            "assets": [
                {
                    "name": "Kotha_0.5.1_x64-setup.exe",
                    "size": 14_000_000,
                    "url": "https://api.github.com/repos/enjin037/kotha-rust/releases/assets/960091838",
                    "browser_download_url": "https://github.com/enjin037/kotha-rust/releases/download/v0.5.1/Kotha_0.5.1_x64-setup.exe"
                }
            ]
        });
        let authed = parse_latest_release_with_auth("0.5.0", &fixture, true).unwrap();
        assert_eq!(
            authed.download_url.as_deref(),
            Some("https://api.github.com/repos/enjin037/kotha-rust/releases/assets/960091838")
        );
        let unauthed = parse_latest_release_with_auth("0.5.0", &fixture, false).unwrap();
        assert_eq!(
            unauthed.download_url.as_deref(),
            Some("https://github.com/enjin037/kotha-rust/releases/download/v0.5.1/Kotha_0.5.1_x64-setup.exe")
        );
        assert!(format_404_release_error(false).contains("private"));
        assert!(format_404_release_error(true).contains("no published github releases"));
    }

    #[test]
    fn rejects_path_traversal_shell_metacharacters_and_non_installer_filenames() {
        assert_eq!(
            sanitize_installer_filename("kotha_0.5.0_x64-setup.exe").unwrap(),
            "kotha_0.5.0_x64-setup.exe"
        );
        assert_eq!(
            sanitize_installer_filename("kotha_0.5.0_x64_en-US.msi").unwrap(),
            "kotha_0.5.0_x64_en-US.msi"
        );
        for bad in [
            "../evil.exe",
            "sub\\evil.exe",
            "sub/evil.exe",
            "archive.zip",
            ".exe",
            "kotha&calc.exe",
            "kotha|calc.exe",
            "kotha^calc.exe",
            "kotha%TEMP%.exe",
            "kotha setup.exe",
            "kotha\"quote.exe",
            "kotha'quote.exe",
            "kotha..setup.exe",
        ] {
            assert!(
                sanitize_installer_filename(bad).is_err(),
                "expected filename '{bad}' to be rejected"
            );
        }
    }
}
