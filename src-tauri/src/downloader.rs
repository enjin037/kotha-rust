use futures_util::StreamExt;
use flate2::write::GzDecoder;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const DEFAULT_USER_AGENT: &str = "kotha/0.6";
const MAX_REDIRECTS: usize = 5;
const HEADER_SNIFF_LEN: usize = 16;
const INFLATED_HEADER_SNIFF_LEN: usize = 32;
const GZIP_MAGIC: [u8; 3] = [0x1f, 0x8b, 0x08];
const UNKNOWN_TOTAL_PROGRESS_STEP_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
}

pub type HeaderValidator = Arc<dyn Fn(&[u8]) -> Result<(), String> + Send + Sync>;
pub type UrlValidator = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

#[derive(Clone, Default)]
pub struct DownloadOptions {
    pub header_validator: Option<HeaderValidator>,
    pub url_allowlist: Option<UrlValidator>,
    pub github_release_auth: bool,
    pub gzip_inflate: bool,
    pub context_label: Option<String>,
}

impl DownloadOptions {
    pub fn with_header_validator<F>(mut self, validator: F) -> Self
    where
        F: Fn(&[u8]) -> Result<(), String> + Send + Sync + 'static,
    {
        self.header_validator = Some(Arc::new(validator));
        self
    }

    pub fn with_url_allowlist<F>(mut self, validator: F) -> Self
    where
        F: Fn(&str) -> Result<(), String> + Send + Sync + 'static,
    {
        self.url_allowlist = Some(Arc::new(validator));
        self
    }

    pub fn with_github_release_auth(mut self, enabled: bool) -> Self {
        self.github_release_auth = enabled;
        self
    }

    pub fn with_gzip_inflate(mut self, enabled: bool) -> Self {
        self.gzip_inflate = enabled;
        self
    }

    pub fn with_context_label(mut self, label: impl Into<String>) -> Self {
        self.context_label = Some(label.into());
        self
    }
}

struct ValidatingFileWriter {
    file: File,
    header_validator: Option<HeaderValidator>,
    header_buf: Vec<u8>,
    header_validated: bool,
    sniff_len: usize,
    validation_error: Option<String>,
    bytes_written: u64,
}

impl ValidatingFileWriter {
    fn new(file: File, header_validator: Option<HeaderValidator>, sniff_len: usize) -> Self {
        let header_validated = header_validator.is_none();
        Self {
            file,
            header_validator,
            header_buf: Vec::with_capacity(sniff_len),
            header_validated,
            sniff_len,
            validation_error: None,
            bytes_written: 0,
        }
    }

    fn validate_remaining(&mut self) -> Result<(), String> {
        if !self.header_validated {
            if let Some(ref validator) = self.header_validator {
                if let Err(err) = validator(&self.header_buf) {
                    self.validation_error = Some(err.clone());
                    return Err(err);
                }
            }
            self.header_validated = true;
        }
        Ok(())
    }
}

impl Write for ValidatingFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.header_validated {
            let need = self.sniff_len.saturating_sub(self.header_buf.len());
            self.header_buf.extend_from_slice(&buf[..buf.len().min(need)]);
            if self.header_buf.len() >= self.sniff_len {
                if let Some(ref validator) = self.header_validator {
                    if let Err(err) = validator(&self.header_buf) {
                        self.validation_error = Some(err.clone());
                        return Err(io::Error::new(io::ErrorKind::InvalidData, err));
                    }
                }
                self.header_validated = true;
            }
        }
        let written = self.file.write(buf)?;
        self.bytes_written = self.bytes_written.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// RAII guard that guarantees the staged `.part` file is deleted on every error or early return.
struct PartFileGuard {
    path: PathBuf,
    armed: bool,
}

impl PartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn format_reqwest_error(err: &reqwest::Error) -> String {
    use std::error::Error;
    let mut msg = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        let cause_str = cause.to_string();
        if !msg.contains(&cause_str) {
            msg.push_str(": ");
            msg.push_str(&cause_str);
        }
        source = cause.source();
    }
    msg
}

pub fn part_path_for(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Resolve a GitHub token from environment (`GITHUB_TOKEN`, `GH_TOKEN`) or `gh auth token`.
pub fn resolve_github_token() -> Option<String> {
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

/// Parse a `github.com/enjin037/kotha-rust/releases/download/<tag>/<asset>` URL
/// into `(tag, asset_name)` so private-repo assets can be resolved via GitHub REST API.
pub fn parse_kotha_github_release_download(url: &str) -> Option<(String, String)> {
    const PREFIX: &str = "https://github.com/enjin037/kotha-rust/releases/download/";
    let rest = url.strip_prefix(PREFIX)?;
    let (tag, asset) = rest.split_once('/')?;
    let asset_clean = asset.split(['?', '#']).next().unwrap_or(asset);
    if tag.is_empty() || asset_clean.is_empty() || asset_clean.contains('/') {
        return None;
    }
    Some((tag.to_string(), asset_clean.to_string()))
}

async fn resolve_authenticated_github_asset_request(
    client: &reqwest::Client,
    url: &str,
) -> (String, Option<String>, bool) {
    let is_kotha_gh_download = parse_kotha_github_release_download(url);
    let is_kotha_gh_api_asset =
        url.starts_with("https://api.github.com/repos/enjin037/kotha-rust/releases/assets/");

    if !is_kotha_gh_api_asset && is_kotha_gh_download.is_none() {
        return (url.to_string(), None, false);
    }

    let token = resolve_github_token();

    if is_kotha_gh_api_asset {
        return (url.to_string(), token, true);
    }

    let Some(token) = token else {
        return (url.to_string(), None, false);
    };

    if let Some((tag, asset_name)) = is_kotha_gh_download {
        let release_api = format!(
            "https://api.github.com/repos/enjin037/kotha-rust/releases/tags/{tag}"
        );
        if let Ok(resp) = client
            .get(&release_api)
            .header("Accept", "application/vnd.github+json")
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
                        for asset in assets {
                            let name_matches = asset
                                .get("name")
                                .and_then(|v| v.as_str())
                                .is_some_and(|n| n == asset_name);
                            if name_matches {
                                if let Some(api_url) = asset.get("url").and_then(|v| v.as_str()) {
                                    return (api_url.to_string(), Some(token), true);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    (url.to_string(), None, false)
}

#[derive(Clone)]
pub struct ArtifactDownloader {
    default_client: reqwest::Client,
}

impl ArtifactDownloader {
    pub fn new() -> Result<Self, String> {
        let default_client = reqwest::Client::builder()
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .map_err(|err| format!("failed to build artifact download client: {err}"))?;
        Ok(Self { default_client })
    }

    pub fn shared() -> &'static Self {
        static SHARED: OnceLock<ArtifactDownloader> = OnceLock::new();
        SHARED.get_or_init(|| {
            ArtifactDownloader::new().expect("failed to initialize shared ArtifactDownloader")
        })
    }

    fn build_client(&self, options: &DownloadOptions) -> Result<reqwest::Client, String> {
        let Some(allowlist) = options.url_allowlist.clone() else {
            return Ok(self.default_client.clone());
        };

        let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                attempt.error("too many redirects while downloading artifact")
            } else if let Err(msg) = allowlist(attempt.url().as_str()) {
                attempt.error(msg)
            } else {
                attempt.follow()
            }
        });

        reqwest::Client::builder()
            .user_agent(DEFAULT_USER_AGENT)
            .redirect(redirect_policy)
            .build()
            .map_err(|err| format!("failed to build download client: {err}"))
    }

    /// Stream `url` atomically into `dest` via `<dest>.part`, enforcing optional URL/redirect
    /// allowlists, fail-fast first-chunk header validation, guaranteed `.part` cleanup on error,
    /// and percent-throttled progress reporting.
    pub async fn download_to_file<F>(
        &self,
        url: &str,
        dest: &Path,
        options: DownloadOptions,
        on_progress: F,
    ) -> Result<PathBuf, String>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        let label = options
            .context_label
            .clone()
            .unwrap_or_else(|| {
                dest.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "artifact".to_string())
            });

        if let Some(ref allowlist) = options.url_allowlist {
            allowlist(url)?;
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                format!("failed creating download dir {}: {err}", parent.display())
            })?;
        }

        let client = self.build_client(&options)?;

        let (resolved_url, gh_token, is_api_asset) = if options.github_release_auth {
            resolve_authenticated_github_asset_request(&client, url).await
        } else {
            (url.to_string(), None, false)
        };

        if let Some(ref allowlist) = options.url_allowlist {
            allowlist(&resolved_url)?;
        }

        let mut req = client.get(&resolved_url);
        if is_api_asset {
            req = req.header("Accept", "application/octet-stream");
        }
        if let Some(ref tok) = gh_token {
            req = req.header("Authorization", format!("Bearer {tok}"));
        }

        let response = req
            .send()
            .await
            .map_err(|err| format!("{label} request failed: {}", format_reqwest_error(&err)))?;

        if let Some(ref allowlist) = options.url_allowlist {
            allowlist(response.url().as_str())?;
        }

        if !response.status().is_success() {
            return Err(format!("{label} failed with HTTP {}", response.status()));
        }

        let total_bytes = response.content_length();
        let part_path = part_path_for(dest);

        // Declare guard BEFORE `file` / `decoder` so on any error path the Windows file handle
        // drops first and `part_guard` then removes `<dest>.part`.
        let mut part_guard = PartFileGuard::new(part_path.clone());
        let file = File::create(&part_path)
            .map_err(|err| format!("failed creating {}: {err}", part_path.display()))?;

        let mut stream = response.bytes_stream();
        let mut downloaded: u64 = 0;
        let mut last_percent: Option<u8> = None;
        let mut last_unknown_total_reported: u64 = 0;

        if options.gzip_inflate {
            let mut gzip_prefix: Vec<u8> = Vec::with_capacity(GZIP_MAGIC.len());
            let mut gzip_magic_checked = false;
            let mut decoder = GzDecoder::new(ValidatingFileWriter::new(
                file,
                options.header_validator.clone(),
                INFLATED_HEADER_SNIFF_LEN,
            ));

            while let Some(chunk_res) = stream.next().await {
                let chunk = chunk_res.map_err(|err| format!("{label} stream error: {err}"))?;

                if !gzip_magic_checked {
                    let need = GZIP_MAGIC.len().saturating_sub(gzip_prefix.len());
                    gzip_prefix.extend_from_slice(&chunk[..chunk.len().min(need)]);
                    if gzip_prefix.len() >= GZIP_MAGIC.len() {
                        if gzip_prefix != GZIP_MAGIC {
                            return Err(format!(
                                "{label} is not a valid gzip stream (expected 1f 8b 08 magic bytes)."
                            ));
                        }
                        gzip_magic_checked = true;
                    }
                }

                if let Err(err) = decoder.write_all(&chunk) {
                    if let Some(val_err) = decoder.get_ref().validation_error.clone() {
                        return Err(val_err);
                    }
                    return Err(format!("{label} gzip inflate error: {err}"));
                }

                downloaded = downloaded.saturating_add(chunk.len() as u64);
                let percent = total_bytes
                    .filter(|&t| t > 0)
                    .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);

                let should_emit = match percent {
                    Some(_) => {
                        percent != last_percent || total_bytes.is_some_and(|t| downloaded == t)
                    }
                    None => {
                        last_unknown_total_reported == 0
                            || downloaded.saturating_sub(last_unknown_total_reported)
                                >= UNKNOWN_TOTAL_PROGRESS_STEP_BYTES
                    }
                };

                if should_emit {
                    last_percent = percent;
                    if percent.is_none() {
                        last_unknown_total_reported = downloaded;
                    }
                    on_progress(DownloadProgress {
                        downloaded_bytes: downloaded,
                        total_bytes,
                        percent,
                    });
                }
            }

            if total_bytes.is_none() && downloaded > 0 && downloaded != last_unknown_total_reported
            {
                on_progress(DownloadProgress {
                    downloaded_bytes: downloaded,
                    total_bytes: None,
                    percent: None,
                });
            }

            if downloaded == 0 {
                return Err(format!("downloaded {label} was empty."));
            }

            if !gzip_magic_checked {
                return Err(format!(
                    "{label} is not a valid gzip stream (expected 1f 8b 08 magic bytes)."
                ));
            }

            let mut writer = decoder.finish().map_err(|err| {
                format!("{label} gzip stream ended unexpectedly or was corrupt: {err}")
            })?;
            writer.validate_remaining()?;
            if writer.bytes_written == 0 {
                return Err(format!("downloaded {label} inflated to empty output."));
            }
            writer
                .file
                .flush()
                .map_err(|err| format!("failed flushing {label}: {err}"))?;
            drop(writer);
        } else {
            let mut file = file;
            let mut header_buf: Vec<u8> = Vec::with_capacity(HEADER_SNIFF_LEN);
            let mut header_validated = options.header_validator.is_none();

            while let Some(chunk_res) = stream.next().await {
                let chunk = chunk_res.map_err(|err| format!("{label} stream error: {err}"))?;

                if !header_validated {
                    let need = HEADER_SNIFF_LEN.saturating_sub(header_buf.len());
                    header_buf.extend_from_slice(&chunk[..chunk.len().min(need)]);
                    if header_buf.len() >= HEADER_SNIFF_LEN
                        || total_bytes.is_some_and(|t| t <= header_buf.len() as u64)
                    {
                        if let Some(ref validator) = options.header_validator {
                            validator(&header_buf)?;
                        }
                        header_validated = true;
                    }
                }

                file.write_all(&chunk)
                    .map_err(|err| format!("failed writing {label}: {err}"))?;
                downloaded = downloaded.saturating_add(chunk.len() as u64);

                let percent = total_bytes
                    .filter(|&t| t > 0)
                    .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);

                let should_emit = match percent {
                    Some(_) => {
                        percent != last_percent || total_bytes.is_some_and(|t| downloaded == t)
                    }
                    None => {
                        last_unknown_total_reported == 0
                            || downloaded.saturating_sub(last_unknown_total_reported)
                                >= UNKNOWN_TOTAL_PROGRESS_STEP_BYTES
                    }
                };

                if should_emit {
                    last_percent = percent;
                    if percent.is_none() {
                        last_unknown_total_reported = downloaded;
                    }
                    on_progress(DownloadProgress {
                        downloaded_bytes: downloaded,
                        total_bytes,
                        percent,
                    });
                }
            }

            if total_bytes.is_none() && downloaded > 0 && downloaded != last_unknown_total_reported
            {
                on_progress(DownloadProgress {
                    downloaded_bytes: downloaded,
                    total_bytes: None,
                    percent: None,
                });
            }

            file.flush()
                .map_err(|err| format!("failed flushing {label}: {err}"))?;
            drop(file);

            if downloaded == 0 {
                return Err(format!("downloaded {label} was empty."));
            }

            if !header_validated {
                if let Some(ref validator) = options.header_validator {
                    validator(&header_buf)?;
                }
            }
        }

        if dest.exists() {
            let _ = fs::remove_file(dest);
        }
        fs::rename(&part_path, dest)
            .map_err(|err| format!("failed finalizing {}: {err}", dest.display()))?;
        part_guard.disarm();

        Ok(dest.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kotha_downloader_test_{name}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn drain_http_request(stream: &mut std::net::TcpStream) {
        let mut buf = [0u8; 2048];
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        let _ = stream.read(&mut buf);
    }

    #[test]
    fn parses_kotha_github_release_download_urls() {
        assert_eq!(
            parse_kotha_github_release_download(
                "https://github.com/enjin037/kotha-rust/releases/download/v0.6.0/asset.bin"
            ),
            Some(("v0.6.0".to_string(), "asset.bin".to_string()))
        );
        assert_eq!(
            parse_kotha_github_release_download(
                "https://github.com/enjin037/kotha-rust/releases/download/v0.6.0/asset.bin?download=1"
            ),
            Some(("v0.6.0".to_string(), "asset.bin".to_string()))
        );
        assert_eq!(
            parse_kotha_github_release_download("https://huggingface.co/other/model.bin"),
            None
        );
    }

    #[tokio::test]
    async fn aborts_invalid_magic_header_under_1kb_and_cleans_part_file() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let bytes_sent = Arc::new(AtomicUsize::new(0));
        let bytes_sent_srv = bytes_sent.clone();

        let server = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let total_len = 2 * 1024 * 1024;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
                );
                if stream.write_all(header.as_bytes()).is_err() {
                    return;
                }
                let first_chunk = b"<!DOCTYPE html><html>404 Not Found</html>";
                if stream.write_all(first_chunk).is_err() {
                    return;
                }
                let _ = stream.flush();
                bytes_sent_srv.fetch_add(first_chunk.len(), Ordering::SeqCst);

                // Drip-feed subsequent chunks so the client aborts before reading more.
                let pad = vec![b'x'; 4096];
                for _ in 0..32 {
                    thread::sleep(std::time::Duration::from_millis(25));
                    if stream.write_all(&pad).is_err() {
                        break;
                    }
                    bytes_sent_srv.fetch_add(pad.len(), Ordering::SeqCst);
                }
            }
        });

        let dir = unique_temp_dir("fail_fast_magic");
        let dest = dir.join("model.bin");
        let part = part_path_for(&dest);

        let downloader = ArtifactDownloader::new().unwrap();
        let opts = DownloadOptions::default().with_header_validator(|hdr| {
            if hdr.len() >= 4 && (&hdr[..4] == b"ggml" || &hdr[..4] == b"lmgg" || &hdr[..4] == b"GGUF") {
                Ok(())
            } else {
                Err("invalid magic header".to_string())
            }
        });

        let progress_calls = Arc::new(AtomicUsize::new(0));
        let progress_calls_cb = progress_calls.clone();
        let res = downloader
            .download_to_file(&format!("http://{addr}/model.bin"), &dest, opts, move |_| {
                progress_calls_cb.fetch_add(1, Ordering::SeqCst);
            })
            .await;

        let err = res.expect_err("HTML payload must fail magic header validation");
        assert!(err.contains("invalid magic header"), "unexpected err: {err}");
        assert!(!dest.exists(), "destination file must not exist after abort");
        assert!(!part.exists(), ".part file must be cleaned up after abort");
        assert_eq!(
            progress_calls.load(Ordering::SeqCst),
            0,
            "abort should occur before writing/reporting the first chunk"
        );
        assert!(
            bytes_sent.load(Ordering::SeqCst) < 1024,
            "expected < 1 KB transferred before abort, got {} bytes",
            bytes_sent.load(Ordering::SeqCst)
        );

        let _ = server.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_disallowed_redirect_target_without_contacting_it() {
        let disallowed_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let disallowed_addr = disallowed_listener.local_addr().unwrap();
        disallowed_listener.set_nonblocking(true).unwrap();

        let redirect_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let redirect_addr = redirect_listener.local_addr().unwrap();

        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = redirect_listener.accept() {
                drain_http_request(&mut stream);
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{disallowed_addr}/evil.exe\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        let dir = unique_temp_dir("redirect_reject");
        let dest = dir.join("installer.exe");
        let allowed_prefix = format!("http://{redirect_addr}/");

        let downloader = ArtifactDownloader::new().unwrap();
        let opts = DownloadOptions::default().with_url_allowlist(move |u| {
            if u.starts_with(&allowed_prefix) {
                Ok(())
            } else {
                Err("redirect host not on allowlist".to_string())
            }
        });

        let res = downloader
            .download_to_file(&format!("http://{redirect_addr}/release.exe"), &dest, opts, |_| {})
            .await;

        let err = res.expect_err("disallowed redirect must be rejected");
        assert!(
            err.contains("redirect host not on allowlist"),
            "unexpected err: {err}"
        );
        // Check deterministically AFTER `download_to_file` finishes that the disallowed listener received zero connections.
        assert!(
            disallowed_listener.accept().is_err(),
            "disallowed target must never receive a request"
        );
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn emits_progress_when_content_length_is_unknown() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let payload = vec![b'B'; 4096];
        let server_payload = payload.clone();
        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let header = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(header.as_bytes());
                for chunk in server_payload.chunks(512) {
                    let _ = stream.write_all(chunk);
                    let _ = stream.flush();
                }
            }
        });

        let dir = unique_temp_dir("unknown_len");
        let dest = dir.join("streamed.bin");
        let events = Arc::new(Mutex::new(Vec::<DownloadProgress>::new()));
        let events_cb = events.clone();

        let downloader = ArtifactDownloader::new().unwrap();
        downloader
            .download_to_file(
                &format!("http://{addr}/streamed.bin"),
                &dest,
                DownloadOptions::default(),
                move |p| {
                    events_cb.lock().unwrap().push(p);
                },
            )
            .await
            .expect("unknown-length download should succeed");

        assert_eq!(fs::read(&dest).unwrap(), payload);
        let recorded = events.lock().unwrap().clone();
        assert!(
            !recorded.is_empty(),
            "expected progress updates even when Content-Length is absent"
        );
        assert_eq!(recorded.last().unwrap().downloaded_bytes, payload.len() as u64);
        assert_eq!(recorded.last().unwrap().total_bytes, None);

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cleans_up_part_file_when_stream_truncates_mid_download() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 10000\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(&vec![b'A'; 256]);
                let _ = stream.flush();
                // Abruptly drop stream before sending all 10000 bytes.
            }
        });

        let dir = unique_temp_dir("mid_stream_cleanup");
        let dest = dir.join("model.onnx");
        let part = part_path_for(&dest);

        let downloader = ArtifactDownloader::new().unwrap();
        let res = downloader
            .download_to_file(
                &format!("http://{addr}/model.onnx"),
                &dest,
                DownloadOptions::default(),
                |_| {},
            )
            .await;

        assert!(res.is_err(), "truncated stream must return an error");
        assert!(!dest.exists(), "destination file must not exist on failure");
        assert!(!part.exists(), ".part file must be deleted on mid-stream error");

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn throttles_progress_by_percent_and_commits_atomically() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let total_size = 4000usize;
        let payload: Vec<u8> = std::iter::repeat_n(b'Z', total_size).collect();
        let mut expected = payload.clone();
        expected[..4].copy_from_slice(b"lmgg");
        let server_payload = expected.clone();

        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_payload.len()
                );
                let _ = stream.write_all(header.as_bytes());
                // Send 400 tiny chunks of 10 bytes each -> 4x more chunks than percentage points.
                for chunk in server_payload.chunks(10) {
                    if stream.write_all(chunk).is_err() {
                        break;
                    }
                    let _ = stream.flush();
                }
            }
        });

        let dir = unique_temp_dir("throttled_progress");
        let dest = dir.join("ggml-test.bin");
        let part = part_path_for(&dest);

        let events = Arc::new(Mutex::new(Vec::<DownloadProgress>::new()));
        let events_cb = events.clone();

        let downloader = ArtifactDownloader::new().unwrap();
        let opts = DownloadOptions::default().with_header_validator(|hdr| {
            if hdr.starts_with(b"lmgg") {
                Ok(())
            } else {
                Err("bad header".to_string())
            }
        });

        let committed = downloader
            .download_to_file(&format!("http://{addr}/ggml-test.bin"), &dest, opts, move |p| {
                events_cb.lock().unwrap().push(p);
            })
            .await
            .expect("valid download should succeed");

        assert_eq!(committed, dest);
        assert!(dest.is_file());
        assert!(!part.exists(), ".part file must be renamed away on commit");
        assert_eq!(fs::read(&dest).unwrap(), expected);

        let recorded = events.lock().unwrap().clone();
        assert!(!recorded.is_empty(), "expected at least one progress event");
        assert!(
            recorded.len() <= 101,
            "progress should be percent-throttled (<= 101 events), got {}",
            recorded.len()
        );
        for pair in recorded.windows(2) {
            assert!(
                pair[1].percent >= pair[0].percent,
                "percent must be monotonically non-decreasing"
            );
        }
        let last = recorded.last().unwrap();
        assert_eq!(last.downloaded_bytes, total_size as u64);
        assert_eq!(last.total_bytes, Some(total_size as u64));
        assert_eq!(last.percent, Some(100));

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(raw).unwrap();
        encoder.finish().unwrap()
    }

    #[tokio::test]
    async fn gzip_inflate_aborts_html_404_under_1kb_and_cleans_part_file() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let bytes_sent = Arc::new(AtomicUsize::new(0));
        let bytes_sent_srv = bytes_sent.clone();

        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let header = "HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n";
                if stream.write_all(header.as_bytes()).is_err() {
                    return;
                }
                let html = b"<!DOCTYPE html><html>404 Not Found</html>";
                if stream.write_all(html).is_err() {
                    return;
                }
                let _ = stream.flush();
                bytes_sent_srv.fetch_add(html.len(), Ordering::SeqCst);

                let pad = vec![b'x'; 4096];
                for _ in 0..16 {
                    thread::sleep(std::time::Duration::from_millis(25));
                    if stream.write_all(&pad).is_err() {
                        break;
                    }
                    bytes_sent_srv.fetch_add(pad.len(), Ordering::SeqCst);
                }
            }
        });

        let dir = unique_temp_dir("gz_html_404");
        let dest = dir.join("tinyasr.tzf");
        let opts = DownloadOptions::default()
            .with_gzip_inflate(true)
            .with_header_validator(|hdr| {
                if hdr.starts_with(b"TZF7") {
                    Ok(())
                } else {
                    Err("invalid inner magic".to_string())
                }
            });

        let err = ArtifactDownloader::new()
            .unwrap()
            .download_to_file(&format!("http://{addr}/tinyasr.tzf.gz"), &dest, opts, |_| {})
            .await
            .expect_err("HTML payload must fail gzip magic check");

        assert!(err.to_ascii_lowercase().contains("gzip"), "unexpected err: {err}");
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());
        assert!(
            bytes_sent.load(Ordering::SeqCst) < 1024,
            "expected < 1 KB transferred before abort, got {} bytes",
            bytes_sent.load(Ordering::SeqCst)
        );

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gzip_inflate_aborts_invalid_inner_magic_under_1kb_and_cleans_part_file() {
        let mut bad_raw = Vec::with_capacity(200_000);
        bad_raw.extend_from_slice(b"NOPE_NOT_A_TZF_HEADER_AND_MORE_BYTES_");
        // Use pseudo-varying bytes so gzip emits multiple chunks cleanly.
        for i in 0..200_000usize {
            bad_raw.push((i.wrapping_mul(31) ^ (i >> 3)) as u8);
        }
        let gz_payload = gzip_bytes(&bad_raw);
        assert!(gz_payload.len() > 2048);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let bytes_sent = Arc::new(AtomicUsize::new(0));
        let bytes_sent_srv = bytes_sent.clone();
        let server_gz = gz_payload.clone();

        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_gz.len()
                );
                if stream.write_all(header.as_bytes()).is_err() {
                    return;
                }
                for chunk in server_gz.chunks(256) {
                    if stream.write_all(chunk).is_err() {
                        break;
                    }
                    let _ = stream.flush();
                    bytes_sent_srv.fetch_add(chunk.len(), Ordering::SeqCst);
                    thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        });

        let dir = unique_temp_dir("gz_bad_inner");
        let dest = dir.join("tinyasr.tzf");
        let opts = DownloadOptions::default()
            .with_gzip_inflate(true)
            .with_header_validator(|hdr| {
                if hdr.starts_with(b"TZF7") {
                    Ok(())
                } else {
                    Err("invalid inner tzf magic".to_string())
                }
            });

        let err = ArtifactDownloader::new()
            .unwrap()
            .download_to_file(&format!("http://{addr}/tinyasr.tzf.gz"), &dest, opts, |_| {})
            .await
            .expect_err("invalid inner magic inside gzip must abort");

        assert!(
            err.contains("invalid inner tzf magic"),
            "unexpected err: {err}"
        );
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());
        assert!(
            bytes_sent.load(Ordering::SeqCst) < 1024,
            "expected < 1 KB transferred before abort, got {} bytes",
            bytes_sent.load(Ordering::SeqCst)
        );

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gzip_inflate_cleans_part_file_on_truncated_stream() {
        let mut raw = Vec::with_capacity(64_000);
        raw.extend_from_slice(b"TZF7");
        for i in 0..64_000usize {
            raw.push((i.wrapping_mul(17) ^ (i >> 5)) as u8);
        }
        let gz = gzip_bytes(&raw);
        let truncated = gz[..gz.len() / 2].to_vec();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    truncated.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&truncated);
                let _ = stream.flush();
            }
        });

        let dir = unique_temp_dir("gz_truncated");
        let dest = dir.join("tinyasr.tzf");
        let opts = DownloadOptions::default()
            .with_gzip_inflate(true)
            .with_header_validator(|hdr| {
                if hdr.starts_with(b"TZF7") {
                    Ok(())
                } else {
                    Err("bad inner magic".to_string())
                }
            });

        let res = ArtifactDownloader::new()
            .unwrap()
            .download_to_file(&format!("http://{addr}/tinyasr.tzf.gz"), &dest, opts, |_| {})
            .await;

        assert!(res.is_err(), "truncated gzip stream must fail");
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gzip_inflate_commits_uncompressed_tzf7_atomically_with_throttled_progress() {
        let mut raw = Vec::with_capacity(8192);
        raw.extend_from_slice(b"TZF7");
        for i in 0..8188usize {
            raw.push((i.wrapping_mul(29) ^ (i >> 2)) as u8);
        }
        let gz = gzip_bytes(&raw);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server_gz = gz.clone();
        let srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                drain_http_request(&mut stream);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_gz.len()
                );
                let _ = stream.write_all(header.as_bytes());
                for chunk in server_gz.chunks(32) {
                    if stream.write_all(chunk).is_err() {
                        break;
                    }
                    let _ = stream.flush();
                }
            }
        });

        let dir = unique_temp_dir("gz_valid");
        let dest = dir.join("tinyasr.tzf");
        let events = Arc::new(Mutex::new(Vec::<DownloadProgress>::new()));
        let events_cb = events.clone();
        let opts = DownloadOptions::default()
            .with_gzip_inflate(true)
            .with_header_validator(|hdr| {
                if hdr.starts_with(b"TZF7") && hdr.len() >= 16 {
                    Ok(())
                } else {
                    Err("bad inner magic".to_string())
                }
            });

        let committed = ArtifactDownloader::new()
            .unwrap()
            .download_to_file(&format!("http://{addr}/tinyasr.tzf.gz"), &dest, opts, move |p| {
                events_cb.lock().unwrap().push(p);
            })
            .await
            .expect("valid gzipped TZF7 download must succeed");

        assert_eq!(committed, dest);
        assert_eq!(fs::read(&dest).unwrap(), raw);
        assert!(!part_path_for(&dest).exists());
        assert!(!dir.join("tinyasr.tzf.gz").exists(), "must not keep duplicate .gz");

        let recorded = events.lock().unwrap().clone();
        assert!(!recorded.is_empty());
        assert!(recorded.len() <= 101);
        for pair in recorded.windows(2) {
            assert!(pair[1].percent >= pair[0].percent);
        }
        let last = recorded.last().unwrap();
        assert_eq!(last.downloaded_bytes, gz.len() as u64);
        assert_eq!(last.total_bytes, Some(gz.len() as u64));
        assert_eq!(last.percent, Some(100));

        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
