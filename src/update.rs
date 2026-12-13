//! Self-update from GitHub Releases: check at start (or from Settings), download the new
//! SpaceMaster.exe in the background, verify its SHA-256 against the release's spacemaster-update.json,
//! and swap it in on restart. Works for the standalone exe and the installed copy alike.
//! Downloads go through Windows' own WinHTTP, inside this process: no helper programs are started.
use crate::win;

pub const REPO: &str = "OrionVW42/SpaceMaster";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_EXE: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Downloading(String),
    Ready(String),
    Failed(String),
}

pub fn data_dir() -> String {
    format!("{}\\SpaceMaster", std::env::var("LOCALAPPDATA").unwrap_or_default())
}
fn update_dir() -> String {
    format!("{}\\update", data_dir())
}

// ---------- settings (a small key=value file in %LocalAppData%\SpaceMaster) ----------
fn settings_file() -> String {
    format!("{}\\settings.txt", data_dir())
}
pub fn setting(key: &str) -> Option<String> {
    let txt = std::fs::read_to_string(settings_file()).ok()?;
    txt.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string()))
}
pub fn set_setting(key: &str, value: &str) {
    let txt = std::fs::read_to_string(settings_file()).unwrap_or_default();
    let mut lines: Vec<String> = txt.lines().filter(|l| l.split_once('=').map_or(true, |(k, _)| k.trim() != key)).map(|l| l.to_string()).collect();
    lines.push(format!("{key}={value}"));
    let _ = std::fs::create_dir_all(data_dir());
    let _ = std::fs::write(settings_file(), lines.join("\n") + "\n");
}
pub fn auto_update() -> bool {
    setting("auto_update").map_or(true, |v| v != "0")
}
pub fn set_auto_update(on: bool) {
    set_setting("auto_update", if on { "1" } else { "0" });
}
/// Drives the user unticked on the overview ("D:\", "E:\").
pub fn skipped_drives() -> std::collections::HashSet<String> {
    setting("skip_drives").map(|v| v.split(';').filter(|s| !s.is_empty()).map(|s| s.to_uppercase()).collect()).unwrap_or_default()
}
pub fn set_skipped_drives(s: &std::collections::HashSet<String>) {
    let mut v: Vec<&String> = s.iter().collect();
    v.sort();
    set_setting("skip_drives", &v.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(";"));
}

/// Tests point this at a local folder (file:///...) instead of api.github.com.
fn api_base() -> String {
    std::env::var("SPACEMASTER_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".into())
}
fn host_ok(url: &str) -> bool {
    if std::env::var("SPACEMASTER_UPDATE_API").is_ok() {
        return true;
    }
    let u = url.to_lowercase();
    ["https://github.com/", "https://api.github.com/", "https://objects.githubusercontent.com/", "https://release-assets.githubusercontent.com/", "https://github-releases.githubusercontent.com/"]
        .iter()
        .any(|h| u.starts_with(h))
}

fn fetch(url: &str, out: Option<&str>) -> Result<Vec<u8>, String> {
    if !host_ok(url) {
        return Err(format!("refused to download from {url}"));
    }
    // Tests serve a fake release from a local folder.
    if let Some(local) = url.strip_prefix("file:///") {
        let path = local.replace("%20", " ").replace('/', "\\");
        let data = std::fs::read(&path).map_err(|e| e.to_string())?;
        if let Some(o) = out {
            std::fs::write(o, &data).map_err(|e| e.to_string())?;
            return Ok(Vec::new());
        }
        return Ok(data);
    }
    win::https_get(url, out, MAX_EXE, &host_ok)
}

fn newer(a: &str, b: &str) -> bool {
    let p = |s: &str| crate::rules::parse_ver(s).unwrap_or_default();
    let (x, y) = (p(a), p(b));
    for i in 0..x.len().max(y.len()) {
        let (m, n) = (*x.get(i).unwrap_or(&0), *y.get(i).unwrap_or(&0));
        if m != n {
            return m > n;
        }
    }
    false
}

pub struct Release {
    pub version: String,
    exe_url: String,
    manifest_url: String,
}

/// The newest release, if it is newer than this build.
pub fn latest() -> Result<Option<Release>, String> {
    let body = fetch(&format!("{}/repos/{REPO}/releases/latest", api_base()), None)?;
    let text = String::from_utf8_lossy(&body);
    let tag = regex_lite::Regex::new(r#""tag_name"\s*:\s*"([^"]+)""#).expect("re").captures(&text).map(|c| c[1].to_string()).ok_or("GitHub sent an unexpected answer")?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !newer(&version, VERSION) {
        return Ok(None);
    }
    let urls: Vec<String> = regex_lite::Regex::new(r#""browser_download_url"\s*:\s*"([^"]+)""#).expect("re").captures_iter(&text).map(|c| c[1].to_string()).collect();
    let find = |name: &str| urls.iter().find(|u| u.rsplit('/').next().map_or(false, |n| n.eq_ignore_ascii_case(name))).cloned();
    match (find("SpaceMaster.exe"), find("spacemaster-update.json")) {
        (Some(exe_url), Some(manifest_url)) => Ok(Some(Release { version, exe_url, manifest_url })),
        _ => Err(format!("version {version} is on GitHub but its files are incomplete")),
    }
}

pub fn sha256_file(path: &str) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = crate::scan::Sha::new()?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finish().iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads and verifies the new version into %LocalAppData%\SpaceMaster\update. Nothing is replaced yet.
pub fn download(rel: &Release) -> Result<(), String> {
    let m = fetch(&rel.manifest_url, None)?;
    let mt = String::from_utf8_lossy(&m);
    let get = |k: &str| regex_lite::Regex::new(&format!(r#""{k}"\s*:\s*"?([0-9A-Za-z.]+)"?"#)).expect("re").captures(&mt).map(|c| c[1].to_string());
    let sha = get("sha256").ok_or("update manifest has no checksum")?.to_lowercase();
    let size: u64 = get("size").and_then(|s| s.parse().ok()).unwrap_or(0);
    if size > MAX_EXE {
        return Err("update file is unexpectedly large".into());
    }
    let dir = update_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = format!("{dir}\\SpaceMaster.exe");
    fetch(&rel.exe_url, Some(&file))?;
    let got = sha256_file(&file).unwrap_or_default();
    if got != sha || (size > 0 && win::file_size(&file) as u64 != size) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err("the download did not match its checksum, so it was thrown away".into());
    }
    std::fs::write(format!("{dir}\\ready.txt"), format!("{}\n{}\n", rel.version, sha)).map_err(|e| e.to_string())?;
    Ok(())
}

/// A downloaded, verified update waiting to be swapped in: (version, file).
pub fn pending() -> Option<(String, String)> {
    let dir = update_dir();
    let txt = std::fs::read_to_string(format!("{dir}\\ready.txt")).ok()?;
    let mut l = txt.lines();
    let (ver, sha) = (l.next()?.trim().to_string(), l.next()?.trim().to_string());
    let file = format!("{dir}\\SpaceMaster.exe");
    if !newer(&ver, VERSION) || sha256_file(&file)? != sha {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    Some((ver, file))
}

/// Swaps the verified update in for the running exe and starts it. Returns false (and changes nothing) if it can't.
/// A running exe can be renamed but not overwritten, so: rename self to .old, copy the new one in, start it.
pub fn apply_and_restart(args: &[String]) -> bool {
    let Some((ver, file)) = pending() else { return false };
    let Ok(me) = std::env::current_exe() else { return false };
    let me = me.to_string_lossy().to_string();
    let old = format!("{me}.old");
    let _ = std::fs::remove_file(&old);
    if std::fs::rename(&me, &old).is_err() {
        return false; // folder not writable: keep running the current version
    }
    if std::fs::copy(&file, &me).is_err() || sha256_file(&me) != sha256_file(&file) {
        let _ = std::fs::remove_file(&me);
        let _ = std::fs::rename(&old, &me);
        return false;
    }
    let _ = std::fs::remove_dir_all(update_dir());
    // Keep Windows' "Installed apps" entry in step when this is the installed copy.
    use winreg::enums::HKEY_CURRENT_USER;
    if let Ok(k) = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\SpaceMaster", winreg::enums::KEY_ALL_ACCESS) {
        let loc: String = k.get_value("InstallLocation").unwrap_or_default();
        if win::eq_ic(loc.trim_end_matches('\\'), win::parent(&me)) {
            let _ = k.set_value("DisplayVersion", &ver);
        }
    }
    let rest: Vec<&String> = args.iter().skip(1).filter(|a| a.as_str() != "--updated").collect();
    std::process::Command::new(&me).args(rest).arg("--updated").spawn().is_ok()
}

/// Removes the previous version left behind by an update (it could not delete itself while running).
pub fn cleanup_old() {
    if let Ok(me) = std::env::current_exe() {
        let old = format!("{}.old", me.to_string_lossy());
        for _ in 0..10 {
            if !win::exists(&old) || std::fs::remove_file(&old).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
}

/// Check, and download when there is something newer. Runs on a background thread.
pub fn check_and_download(set: &dyn Fn(Status)) {
    set(Status::Checking);
    if let Some((v, _)) = pending() {
        set(Status::Ready(v));
        return;
    }
    match latest() {
        Ok(None) => set(Status::UpToDate),
        Ok(Some(rel)) => {
            set(Status::Downloading(rel.version.clone()));
            match download(&rel) {
                Ok(()) => set(Status::Ready(rel.version)),
                Err(e) => set(Status::Failed(e)),
            }
        }
        Err(e) => set(Status::Failed(e)),
    }
}
