//! Updates are pinned to one stable GitHub release from discovery to launch.
mod http;
use crate::engine::{Event, Notify};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const INSTALLER: &str = "Still-Setup-x64.exe";
const LIMIT: u64 = 256 * 1024 * 1024;
const TAG: &str = "https://github.com/LokiDollar/Still/releases/tag/v";

#[derive(Default)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Portable(String),
    Downloading(String),
    Ready(Installer),
    Installing,
    Failed(&'static str),
}

impl Phase {
    pub fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(_) | Self::Ready(_) | Self::Installing
        )
    }

    pub fn take_ready(
        &mut self,
        active: bool,
        starting: bool,
        selecting: bool,
    ) -> Option<Installer> {
        if active || starting || selecting || !matches!(self, Self::Ready(_)) {
            return None;
        }
        let Self::Ready(setup) = std::mem::replace(self, Self::Installing) else {
            unreachable!()
        };
        Some(setup)
    }

    pub fn message(&self) -> String {
        match self {
            Self::Idle => String::new(),
            Self::Checking => "Checking for updates…".into(),
            Self::Current => "You’re up to date.".into(),
            Self::Portable(tag) => {
                format!("{tag} is available. Use the installer to enable automatic updates.")
            }
            Self::Downloading(tag) => format!("Downloading {tag}… Still will restart when idle."),
            Self::Ready(installer) => format!(
                "{} is ready. Still will restart after capture stops.",
                installer.tag
            ),
            Self::Installing => "Finishing saves and restarting Still…".into(),
            Self::Failed(reason) => reason.to_string(),
        }
    }
}

pub struct Installer {
    tag: String,
    path: PathBuf,
    checksum: String,
}

impl Installer {
    // Called by the recording worker only after the last save has finished.
    pub fn start(self, tray: bool) -> Result<()> {
        // Deny modification and deletion from verification through CreateProcess.
        let mut file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&self.path)?;
        verify(&mut file, &self.checksum)?;
        Command::new(&self.path)
            .args([
                "/S",
                if tray {
                    "/UPDATE=tray"
                } else {
                    "/UPDATE=window"
                },
            ])
            .current_dir(self.path.parent().unwrap())
            .spawn()?;
        Ok(())
    }
}

fn newer(location: &str, current: &str) -> Result<Option<String>> {
    let version = location
        .strip_prefix(TAG)
        .context("Unexpected release link")?;
    let release = semver::Version::parse(version)?;
    ensure!(
        release.pre.is_empty() && release.build.is_empty(),
        "Expected a stable release"
    );
    Ok((release > semver::Version::parse(current)?).then(|| format!("v{release}")))
}

fn checksum(text: &str) -> Result<String> {
    let mut entries = text
        .lines()
        .filter_map(|line| line.split_once("  "))
        .filter(|(_, name)| *name == INSTALLER);
    let (sum, _) = entries.next().context("Missing setup checksum")?;
    ensure!(
        entries.next().is_none() && sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid setup checksum"
    );
    Ok(sum.to_ascii_lowercase())
}

fn verify(source: impl Read, expected: &str) -> Result<()> {
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut source.take(LIMIT + 1), &mut hash)?;
    ensure!(
        (1..=LIMIT).contains(&size) && format!("{:x}", hash.finalize()) == expected,
        "Setup verification failed"
    );
    Ok(())
}

fn download(tag: String, path: PathBuf) -> Result<Installer> {
    let mut sums = String::new();
    http::asset(&tag, "SHA256SUMS.txt")?
        .take(8193)
        .read_to_string(&mut sums)?;
    ensure!(sums.len() <= 8192, "Invalid checksum file");
    let checksum = checksum(&sums)?;
    let mut response = http::asset(&tag, INSTALLER)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = File::create_new(&path)?;
    let mut buffer = [0; 64 * 1024];
    let mut size = 0;
    let start = Instant::now();
    loop {
        let count = response.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        ensure!(
            size <= LIMIT && start.elapsed() < Duration::from_secs(600),
            "Update exceeds limits"
        );
        file.write_all(&buffer[..count])?;
    }
    file.sync_all()?;
    Ok(Installer {
        tag,
        path,
        checksum,
    })
}

fn installed(exe: &Path, local: &Path) -> bool {
    exe == local.join("Programs").join("Still").join("still.exe")
}

fn check(events: &Notify) -> Result<Phase> {
    let dirs = directories::BaseDirs::new().context("Missing Windows profile")?;
    let local = dirs.data_local_dir();
    let installed = installed(&std::env::current_exe()?, local);
    let path = local.join("Still").join("updates").join(INSTALLER);
    if installed {
        // Clear a previous setup or an interrupted download. Still runs once per user.
        let _ = fs::remove_file(&path);
    }
    let Some(tag) = newer(&http::latest()?, VERSION)? else {
        return Ok(Phase::Current);
    };
    if !installed {
        return Ok(Phase::Portable(tag));
    }
    let _ = events.try_send(Event::Update(Phase::Downloading(tag.clone())));
    match download(tag, path.clone()) {
        Ok(installer) => Ok(Phase::Ready(installer)),
        Err(_) => {
            let _ = fs::remove_file(path);
            Ok(Phase::Failed(
                "Download failed. Check your connection and free space.",
            ))
        }
    }
}

pub fn startup(events: Notify) -> Phase {
    // Do not retry a failed or mislabeled release in a relaunch loop.
    if std::env::args_os().any(|arg| arg == "--update-failed") {
        return Phase::Failed("Setup failed. Close other copies of Still and try again.");
    }
    if std::env::args_os().any(|arg| arg == "--updated") {
        return Phase::Current;
    }
    begin(events)
}

pub fn begin(events: Notify) -> Phase {
    match std::thread::Builder::new()
        .name("Still updates".into())
        .spawn(move || {
            let result =
                check(&events).unwrap_or(Phase::Failed("Couldn’t reach GitHub. Try again later."));
            let _ = events.try_send(Event::Update(result));
        }) {
        Ok(_) => Phase::Checking,
        Err(_) => Phase::Failed("Couldn’t start the update check."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_deferred_during_capture_and_can_start_only_once() {
        let mut phase = Phase::Ready(Installer {
            tag: "v1.0.0".into(),
            path: PathBuf::new(),
            checksum: String::new(),
        });
        assert!(phase.take_ready(true, false, false).is_none());
        assert!(phase.take_ready(false, true, false).is_none());
        assert!(phase.take_ready(false, false, true).is_none());
        assert!(phase.take_ready(false, false, false).is_some());
        assert!(phase.busy());
        assert!(phase.take_ready(false, false, false).is_none());
    }

    #[test]
    fn accepts_only_new_stable_tags_from_still() {
        assert_eq!(
            newer(&format!("{TAG}0.10.0"), "0.9.8").unwrap().as_deref(),
            Some("v0.10.0")
        );
        for value in ["0.9.8", "0.5.0"] {
            assert_eq!(newer(&format!("{TAG}{value}"), "0.9.8").unwrap(), None);
        }
        for value in ["1.0.0-beta.1", "1.0.0+build", "1.0.0/path", "invalid"] {
            assert!(newer(&format!("{TAG}{value}"), VERSION).is_err());
        }
        assert!(newer("https://github.com/other/repo/releases/tag/v1.0.0", VERSION).is_err());
    }

    #[test]
    fn setup_must_match_a_single_published_checksum() {
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let line = format!("{digest}  {INSTALLER}\r\n");
        let expected = checksum(&line).unwrap();
        assert!(verify(&b"abc"[..], &expected).is_ok());
        assert!(verify(&b"abd"[..], &expected).is_err());
        assert!(checksum(&line.repeat(2)).is_err());
        assert!(checksum(&line.replace(INSTALLER, "Something.exe")).is_err());
        assert!(checksum(&line.replace(digest, "123")).is_err());
    }

    #[test]
    fn portable_build_does_not_update_another_installation() {
        let local = Path::new(r"C:\Local");
        assert!(installed(
            Path::new(r"C:\Local\Programs\Still\still.exe"),
            local
        ));
        assert!(!installed(Path::new(r"C:\Downloads\still.exe"), local));
    }

    #[test]
    #[ignore = "downloads the published installer to a temporary file without running it"]
    fn github_release_integrity() -> Result<()> {
        let tag = newer(&http::latest()?, "0.0.0")?.context("Expected published version")?;
        let path = std::env::temp_dir().join(format!("still-test-{}.tmp", std::process::id()));
        let installer = download(tag, path.clone())?;
        let result = verify(File::open(&path)?, &installer.checksum);
        fs::remove_file(path)?;
        result
    }
}
