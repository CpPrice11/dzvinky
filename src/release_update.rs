//! GitHub release transport and replacement of the executable after shutdown.

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const REPOSITORY: &str = "CpPrice11/dzvinky";
const ASSET: &str = "dzvinky-windows-x64.exe";
const MAX_ASSET_BYTES: u64 = 40_000_000;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const AVAILABLE: bool = cfg!(all(windows, target_arch = "x86_64", not(debug_assertions)));

#[derive(Deserialize, Serialize)]
pub struct Status {
    pub state: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub message: String,
}

impl Status {
    fn new(state: &str, version: &str) -> Self {
        Self {
            state: state.into(),
            version: version.into(),
            message: String::new(),
        }
    }
    pub fn error(error: impl std::fmt::Display) -> Self {
        Self {
            state: "error".into(),
            version: String::new(),
            message: error.to_string(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Ready {
    repository: String,
    version: String,
    digest: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

pub fn read_status(directory: &Path) -> Option<Status> {
    serde_json::from_reader(File::open(directory.join("status.json")).ok()?).ok()
}

fn write_json(directory: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    fs::create_dir_all(directory)?;
    let mut temporary = NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut temporary, value)?;
    temporary.as_file().sync_all()?;
    temporary.persist(directory.join(name))?;
    Ok(())
}

pub fn check(directory: &Path) -> Status {
    let status = download(directory).unwrap_or_else(Status::error);
    let _ = write_json(directory, "status.json", &status);
    status
}

fn download(directory: &Path) -> Result<Status> {
    let configuration = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .https_only(true)
        .build();
    let client = ureq::Agent::new_with_config(configuration);
    let response = client
        .get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .header("User-Agent", "Dzvinky-Updater")
        .header("Accept", "application/vnd.github+json")
        .call()?;
    let mut metadata = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(2_000_001)
        .read_to_end(&mut metadata)?;
    if metadata.len() > 2_000_000 {
        return Err("GitHub release metadata is too large".into());
    }
    let release: Release = serde_json::from_slice(&metadata)?;
    let Some((ready, asset)) = select_update(&release, VERSION)? else {
        return Ok(Status::new("current", VERSION));
    };

    fs::create_dir_all(directory)?;
    let path = payload_path(directory, &ready);
    if file_digest(&path).ok().as_deref() != Some(ready.digest.as_str()) {
        let mut temporary = NamedTempFile::new_in(directory)?;
        let response = client.get(&asset.browser_download_url).call()?;
        let count = io::copy(
            &mut response.into_body().into_reader().take(asset.size + 1),
            &mut temporary,
        )?;
        temporary.as_file().sync_all()?;
        if count != asset.size || file_digest(temporary.path())? != ready.digest {
            return Err("Downloaded executable did not match the release SHA-256 digest".into());
        }
        temporary.persist(&path)?;
    }
    write_json(directory, "ready.json", &ready)?;
    Ok(Status::new("ready", &ready.version))
}

fn select_update<'a>(release: &'a Release, installed: &str) -> Result<Option<(Ready, &'a Asset)>> {
    if release.draft || release.prerelease {
        return Err("Expected a stable GitHub release".into());
    }
    let version = release
        .tag_name
        .strip_prefix('v')
        .ok_or("Invalid release tag")?;
    if !stable_version(version) {
        return Err("Invalid release version".into());
    }
    if Version::parse(version)? <= Version::parse(installed)? {
        return Ok(None);
    }
    let mut matching = release.assets.iter().filter(|asset| asset.name == ASSET);
    let asset = matching.next().ok_or("Missing Windows x64 executable")?;
    if matching.next().is_some() || !(1..=MAX_ASSET_BYTES).contains(&asset.size) {
        return Err("Invalid Windows x64 release asset".into());
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|value| valid_digest(value))
        .ok_or("Missing or invalid release SHA-256 digest")?;
    let expected_url = format!(
        "https://github.com/{REPOSITORY}/releases/download/{}/{ASSET}",
        release.tag_name
    );
    if !asset
        .browser_download_url
        .eq_ignore_ascii_case(&expected_url)
    {
        return Err("Unexpected GitHub release download URL".into());
    }
    Ok(Some((
        Ready {
            repository: REPOSITORY.into(),
            version: version.into(),
            digest: digest.to_ascii_lowercase(),
        },
        asset,
    )))
}

fn stable_version(value: &str) -> bool {
    value.len() <= 24
        && Version::parse(value)
            .is_ok_and(|version| version.pre.is_empty() && version.build.is_empty())
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn file_digest(path: &Path) -> io::Result<String> {
    let mut sha = Sha256::new();
    io::copy(&mut File::open(path)?, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()))
}

fn payload_path(directory: &Path, ready: &Ready) -> PathBuf {
    directory.join(format!("{}-{}.exe", ready.version, ready.digest))
}

pub fn start_installer(directory: &Path) -> io::Result<()> {
    if !AVAILABLE || !directory.join("ready.json").is_file() {
        return Ok(());
    }
    let target = std::env::current_exe()?;
    let helper = directory.join(format!("installer-{VERSION}.exe"));
    copy_atomic(&target, &helper)?;
    std::process::Command::new(helper)
        .arg("--apply-update")
        .arg(directory)
        .arg(target)
        .arg(std::process::id().to_string())
        .spawn()?;
    Ok(())
}

pub fn finish(directory: &Path, target: &Path, parent: u32) -> bool {
    let result = wait_for_exit(parent)
        .map_err(Into::into)
        .and_then(|()| install(directory, target, VERSION));
    let status = result.unwrap_or_else(Status::error);
    let _ = write_json(directory, "status.json", &status);
    status.state != "error"
}

fn wait_for_exit(parent: u32) -> io::Result<()> {
    #[cfg(windows)]
    if parent != 0 {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, parent);
            if handle.is_null() {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                    return Ok(());
                }
                return Err(error);
            }
            let wait = WaitForSingleObject(handle, 120_000);
            let error = io::Error::last_os_error();
            CloseHandle(handle);
            return match wait {
                WAIT_OBJECT_0 => Ok(()),
                WAIT_TIMEOUT => Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Dzvinky is still running",
                )),
                _ => Err(error),
            };
        }
    }
    let _ = parent;
    Ok(())
}

pub(crate) fn copy_atomic(source: &Path, destination: &Path) -> io::Result<()> {
    let parent = destination.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Missing destination directory")
    })?;
    let mut file = NamedTempFile::new_in(parent)?;
    io::copy(&mut File::open(source)?, &mut file)?;
    file.flush()?;
    file.as_file().sync_all()?;
    file.persist(destination).map_err(|err| err.error)?;
    Ok(())
}

fn install(directory: &Path, executable: &Path, installed: &str) -> Result<Status> {
    let ready_path = directory.join("ready.json");
    let ready: Ready = serde_json::from_reader(File::open(&ready_path)?)?;
    if !ready.repository.eq_ignore_ascii_case(REPOSITORY)
        || !stable_version(&ready.version)
        || !valid_digest(&ready.digest)
    {
        return Err("Invalid prepared update".into());
    }
    if Version::parse(&ready.version)? <= Version::parse(installed)? {
        return Ok(Status::new("current", installed));
    }

    let payload = payload_path(directory, &ready);
    if file_digest(&payload)? != ready.digest.to_ascii_lowercase() {
        return Err("Prepared executable did not match its SHA-256 digest".into());
    }
    let executable = executable.canonicalize()?;
    if !executable
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("dzvinky.exe"))
    {
        return Err("Invalid Dzvinky executable name".into());
    }
    let mut targets = vec![executable.clone()];
    let directory_of_exe = executable.parent().ok_or("Missing executable directory")?;
    let root = crate::app::project_root(directory_of_exe);
    if crate::app::is_project_root(root) {
        for file in [
            root.join("dzvinky.exe"),
            root.join("target/release/dzvinky.exe"),
        ] {
            if let Ok(file) = file.canonicalize() {
                if file.is_file() && !targets.contains(&file) {
                    targets.push(file);
                }
            }
        }
    }

    // Prepare every target on its own volume before replacing the first executable.
    let mut staged = Vec::new();
    for target in targets {
        let parent = target.parent().ok_or("Missing update target directory")?;
        let mut previous = NamedTempFile::new_in(parent)?;
        let mut replacement = NamedTempFile::new_in(parent)?;
        io::copy(&mut File::open(&target)?, &mut previous)?;
        io::copy(&mut File::open(&payload)?, &mut replacement)?;
        replacement.as_file().sync_all()?;
        if file_digest(replacement.path())? != ready.digest.to_ascii_lowercase() {
            return Err("Update staging failed verification".into());
        }
        staged.push((target, previous, replacement));
    }
    let mut applied: Vec<(PathBuf, NamedTempFile)> = Vec::new();
    for (target, previous, replacement) in staged {
        if let Err(error) = replacement.persist(&target) {
            let mut issues = Vec::new();
            for (target, previous) in applied.into_iter().rev() {
                if let Err(rollback) = previous.persist(&target) {
                    let reason = match rollback.file.keep() {
                        Ok((_, path)) => format!("Previous executable saved at {}", path.display()),
                        Err(failure) => failure.to_string(),
                    };
                    issues.push(reason);
                }
            }
            if !issues.is_empty() {
                return Err(format!("Update failed: {error}. {}", issues.join(". ")).into());
            }
            return Err(error.into());
        }
        applied.push((target, previous));
    }

    let _ = fs::remove_file(&ready_path);
    let _ = fs::remove_file(&payload);
    Ok(Status::new("installed", &ready.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_applies_a_release_without_touching_schedule() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let updates = root.join("updates");
        let executable = root.join("dzvinky.exe");
        let nested = root.join("target/release/dzvinky.exe");
        fs::create_dir_all(nested.parent().unwrap())?;
        fs::write(&executable, "old")?;
        fs::write(&nested, "old")?;
        fs::write(root.join("Cargo.toml"), "")?;
        fs::write(root.join("start.bat"), "")?;
        fs::write(root.join("schedule.json"), "saved data")?;
        let expected = format!("{:x}", Sha256::digest(b"new"));
        let mut release = Release {
            tag_name: "v0.3.1".into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: ASSET.into(),
                size: 3,
                digest: Some(format!("sha256:{expected}")),
                browser_download_url: format!(
                    "https://github.com/{REPOSITORY}/releases/download/v0.3.1/{ASSET}"
                ),
            }],
        };
        assert!(select_update(&release, "0.3.1")?.is_none());
        let (ready, _) = select_update(&release, "0.3.0")?.unwrap();
        release.assets[0].browser_download_url = "https://example.com/update.exe".into();
        assert!(select_update(&release, "0.3.0").is_err());
        write_json(&updates, "ready.json", &ready)?;
        fs::write(payload_path(&updates, &ready), "tampered")?;
        assert!(install(&updates, &nested, "0.3.0").is_err());
        assert_eq!(fs::read_to_string(&executable)?, "old");
        fs::write(payload_path(&updates, &ready), "new")?;
        assert_eq!(install(&updates, &nested, "0.3.0")?.state, "installed");
        assert_eq!(fs::read_to_string(&executable)?, "new");
        assert_eq!(fs::read_to_string(&nested)?, "new");
        assert_eq!(
            fs::read_to_string(root.join("schedule.json"))?,
            "saved data"
        );
        Ok(())
    }
}
