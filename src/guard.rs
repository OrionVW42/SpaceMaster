//! The safety gate every deletion passes through, and the delete engine behind it.
//! Rules are deny-by-default inside Windows, Program Files and ProgramData.
//! Links are never followed, locked files are skipped, nothing is ever forced.
use crate::win::{self, eq_ic, join, leaf, under};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock, RwLockReadGuard};

#[derive(Clone, Default)]
pub struct Base {
    pub win: String,
    pub pf: String,
    pub pf86: String,
    pub pd: String,
    pub users_root: String,
    pub profile: String,
    pub roaming: String,
    pub local: String,
    pub local_low: String,
    pub downloads: String,
    pub documents: String,
    pub desktop: String,
}

#[derive(Default)]
pub struct Guard {
    pub base: Base,
    pub steam_libs: Vec<String>, // ...\steamapps folders
    protected: Vec<String>,      // these and their ancestors can never be removed
    personal: Vec<String>,       // Desktop, Documents, ...
    never_inside: Vec<String>,   // nothing in here is ever deleted
    win_allow: Vec<String>,
    pd_allow: Vec<String>,
    model_stores: Vec<String>,
    /// Picture, video and music libraries (and the Desktop) where personal media is looked for.
    media_roots: Vec<String>,
}

const BAD_PARTS: [&str; 18] = [
    "\\system32", "\\syswow64", "\\winsxs", "\\windows\\installer", "\\system volume information", "\\$recycle.bin", "\\package cache", "\\windowsapps",
    "\\windows\\boot", "\\windows\\fonts", "\\windows\\servicing", "\\windows\\assembly", "\\microsoft.net", "\\systemapps", "\\drivers", "\\driverstore",
    "\\efi\\", "\\recovery\\",
];
const PERSONAL_LEAF_OK: [&str; 6] = ["node_modules", "library", "intermediate", "deriveddatacache", "target", "temp"];

static GUARD: OnceLock<RwLock<Guard>> = OnceLock::new();
fn cell() -> &'static RwLock<Guard> {
    GUARD.get_or_init(|| RwLock::new(Guard::default()))
}
fn g() -> RwLockReadGuard<'static, Guard> {
    cell().read().unwrap_or_else(|e| e.into_inner())
}

fn trim(p: String) -> String {
    p.trim_end_matches('\\').to_string()
}
fn full_path(p: &str) -> Option<String> {
    let a = std::path::absolute(p).ok()?;
    Some(trim(a.to_string_lossy().replace('/', "\\")))
}
fn add_to(l: &mut Vec<String>, p: &str) {
    if p.is_empty() {
        return;
    }
    if let Some(p) = full_path(p) {
        if !l.iter().any(|x| eq_ic(x, &p)) {
            l.push(p);
        }
    }
}
fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

pub fn init() {
    let mut n = Guard::default();
    let b = &mut n.base;
    b.win = trim(win::windows_dir());
    b.pf = trim(if env("ProgramW6432").is_empty() { win::shell_folder(0x26) } else { env("ProgramW6432") });
    b.pf86 = trim(if env("ProgramFiles(x86)").is_empty() { b.pf.clone() } else { env("ProgramFiles(x86)") });
    b.pd = trim(win::shell_folder(0x23));
    b.profile = trim(win::shell_folder(0x28));
    b.users_root = win::parent(&b.profile).to_string();
    b.roaming = trim(win::shell_folder(0x1a));
    b.local = trim(win::shell_folder(0x1c));
    b.local_low = format!("{}\\AppData\\LocalLow", b.profile);
    b.downloads = trim(win::downloads_folder(&b.profile));
    b.desktop = trim(win::shell_folder(0x10));
    b.documents = trim(win::shell_folder(0x05));
    let b = n.base.clone();

    for csidl in [0x10, 0x05, 0x27, 0x0d, 0x0e] {
        add_to(&mut n.personal, &win::shell_folder(csidl));
    }
    // Desktop, Pictures, Music, Videos (wherever Windows keeps them, OneDrive included)
    for csidl in [0x10, 0x27, 0x0d, 0x0e] {
        add_to(&mut n.media_roots, &win::shell_folder(csidl));
    }
    for v in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        let od = env(v);
        if !od.is_empty() {
            for sub in ["Pictures", "Desktop", "Videos", "Music"] {
                let p = join(&od, sub);
                if win::dir_exists(&p) {
                    add_to(&mut n.media_roots, &p);
                }
            }
        }
    }
    add_to(&mut n.personal, &b.downloads);
    for v in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        add_to(&mut n.personal, &env(v));
    }
    let appdata = format!("{}\\AppData", b.profile);
    for p in [&b.win, &b.pf, &b.pf86, &b.pd, &b.users_root, &b.profile, &b.roaming, &b.local, &b.local_low, &appdata] {
        add_to(&mut n.protected, p);
    }
    for p in n.personal.clone() {
        add_to(&mut n.protected, &p);
    }
    for d in [".claude", ".codex", ".ssh", ".gnupg", ".aws", ".kube", ".docker", ".ollama", ".lmstudio", ".config"] {
        let p = join(&b.profile, d);
        add_to(&mut n.never_inside, &p);
        add_to(&mut n.protected, &p);
    }
    add_to(&mut n.never_inside, &format!("{}\\.cache\\huggingface", b.profile));
    for s in [
        "Temp",
        "SoftwareDistribution\\Download",
        "Logs\\CBS",
        "Minidump",
        "LiveKernelReports",
        "ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Cache",
    ] {
        n.win_allow.push(join(&b.win, s));
    }
    for s in [
        "Microsoft\\Windows\\WER\\ReportArchive",
        "Microsoft\\Windows\\WER\\ReportQueue",
        "NVIDIA Corporation\\NV_Cache",
        "NVIDIA Corporation\\Downloader",
        "Blizzard Entertainment\\Battle.net\\Cache",
    ] {
        n.pd_allow.push(join(&b.pd, s));
    }
    *cell().write().unwrap_or_else(|e| e.into_inner()) = n;
}

pub fn base() -> Base {
    g().base.clone()
}
pub fn steam_libs() -> Vec<String> {
    g().steam_libs.clone()
}
pub fn add_steam_lib(steamapps: &str) {
    let mut w = cell().write().unwrap_or_else(|e| e.into_inner());
    add_to(&mut w.steam_libs, steamapps);
    add_to(&mut w.protected, steamapps);
    add_to(&mut w.protected, &join(steamapps, "common"));
}
pub fn add_protected(p: &str) {
    let mut w = cell().write().unwrap_or_else(|e| e.into_inner());
    add_to(&mut w.protected, p);
}
/// A folder an app loads models from (ComfyUI\models): its files are never ticked by bulk actions.
pub fn add_model_store(p: &str) {
    let mut w = cell().write().unwrap_or_else(|e| e.into_inner());
    add_to(&mut w.model_stores, p);
}
pub fn model_stores() -> Vec<String> {
    g().model_stores.clone()
}
pub fn media_roots() -> Vec<String> {
    g().media_roots.clone()
}

fn depth(full: &str) -> usize {
    full.split('\\').filter(|s| !s.is_empty()).count().saturating_sub(1)
}

impl Guard {
    fn common(&self, path: &str) -> Result<String, &'static str> {
        if path.is_empty() || path.contains("..") {
            return Err("invalid path");
        }
        let b = path.as_bytes();
        if b.len() < 4 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return Err("not a full local path");
        }
        let full = full_path(path).ok_or("invalid path")?;
        let fb = full.as_bytes();
        if fb.len() < 4 || fb[1] != b':' || fb[2] != b'\\' {
            return Err("not a local path");
        }
        let t = win::drive_type(&full[..3]);
        if t != 2 && t != 3 {
            return Err("not a local drive");
        }
        let low = format!("{}\\", full.to_lowercase());
        for bad in BAD_PARTS {
            let found = if bad.ends_with('\\') { low.contains(bad) } else { low.contains(&format!("{bad}\\")) };
            if found {
                return Err("protected system location");
            }
        }
        if self.never_inside.iter().any(|n| under(&full, n)) {
            return Err("protected personal/AI data");
        }
        if self.protected.iter().any(|p| under(p, &full)) {
            return Err("protected folder");
        }
        Ok(full)
    }

    fn steam_ok(&self, full: &str, subs: &[&str]) -> bool {
        for lib in &self.steam_libs {
            for s in subs {
                let root = join(lib, s);
                if under(full, &root) && !eq_ic(full, &root) {
                    return true;
                }
            }
        }
        false
    }
}

/// May this folder's contents be permanently removed as regenerable cache? None = yes.
pub fn check_cache_root(path: &str) -> Option<&'static str> {
    let g = g();
    let full = match g.common(path) {
        Ok(f) => f,
        Err(e) => return Some(e),
    };
    if depth(&full) < 2 {
        return Some("too close to the drive root");
    }
    if win::is_reparse(&full) {
        return Some("is a link to another location");
    }
    let b = &g.base;
    if under(&full, &b.win) {
        return if g.win_allow.iter().any(|a| under(&full, a)) { None } else { Some("inside Windows") };
    }
    if under(&full, &b.pf) || under(&full, &b.pf86) {
        return if g.steam_ok(&full, &["shadercache"]) { None } else { Some("inside Program Files") };
    }
    if under(&full, &b.pd) {
        return if g.pd_allow.iter().any(|a| under(&full, a)) { None } else { Some("inside ProgramData") };
    }
    let lf = leaf(&full).to_lowercase();
    for p in &g.personal {
        if under(&full, p) && !PERSONAL_LEAF_OK.contains(&lf.as_str()) {
            return Some("inside a personal folder");
        }
    }
    None
}

/// May this file/folder the user picked be removed? None = yes.
pub fn check_personal(path: &str, is_dir: bool) -> Option<&'static str> {
    let g = g();
    let full = match g.common(path) {
        Ok(f) => f,
        Err(e) => return Some(e),
    };
    if depth(&full) < if is_dir { 2 } else { 1 } {
        return Some("too close to the drive root");
    }
    let a = win::attrs(&full);
    if a == win::NO_ATTR {
        return Some("no longer exists");
    }
    if a & win::A_SYSTEM != 0 {
        return Some("system file");
    }
    if is_dir && a & win::A_REPARSE != 0 {
        return Some("is a link to another location");
    }
    let b = &g.base;
    if under(&full, &b.win) {
        return Some("inside Windows");
    }
    if under(&full, &b.pd) {
        return Some("inside ProgramData");
    }
    if under(&full, &b.pf) || under(&full, &b.pf86) {
        return if g.steam_ok(&full, &["common", "workshop\\content"]) { None } else { Some("inside Program Files") };
    }
    None
}

/// The only single file inside Windows that may be removed: the full crash memory dump.
pub fn check_system_file(path: &str) -> Option<&'static str> {
    if eq_ic(path, &join(&g().base.win, "MEMORY.DMP")) {
        None
    } else {
        Some("not an allowed system file")
    }
}

/// Compression never deletes anything, but stay out of system locations anyway.
pub fn check_compress(path: &str) -> Option<&'static str> {
    let full = match full_path(path) {
        Some(f) => f,
        None => return Some("invalid path"),
    };
    let profile = g().base.profile.clone();
    if !under(&full, &profile) || eq_ic(&full, &profile) {
        return Some("outside the user profile");
    }
    if win::is_reparse(&full) {
        return Some("is a link to another location");
    }
    None
}

#[derive(Default)]
pub struct DelStats {
    pub bytes: i64,
    pub files: i64,
    pub skipped: i64,
}

pub type Filter = fn(&str) -> bool;

fn cutoff(min_age_hours: u32) -> i64 {
    if min_age_hours > 0 {
        win::now_ft() - min_age_hours as i64 * 36_000_000_000
    } else {
        0
    }
}

pub fn delete_contents(root: &str, min_age_hours: u32, filter: Option<Filter>, recurse: bool, st: &mut DelStats, cancel: &AtomicBool) -> Option<&'static str> {
    if let Some(why) = check_cache_root(root) {
        return Some(why);
    }
    walk(root.trim_end_matches('\\'), cutoff(min_age_hours), filter, recurse, st, cancel, 0);
    None
}

pub fn delete_tree(root: &str, st: &mut DelStats, cancel: &AtomicBool) -> Option<&'static str> {
    if let Some(why) = delete_contents(root, 0, None, true, st, cancel) {
        return Some(why);
    }
    win::remove_dir(root);
    None
}

pub fn delete_personal(path: &str, st: &mut DelStats, cancel: &AtomicBool) -> Option<&'static str> {
    let is_dir = win::dir_exists(path);
    if let Some(why) = check_personal(path, is_dir) {
        return Some(why);
    }
    if is_dir {
        walk(path.trim_end_matches('\\'), 0, None, true, st, cancel, 0);
        win::remove_dir(path);
    } else {
        let size = win::file_size(path);
        if win::delete_file(path) {
            st.bytes += size;
            st.files += 1;
        } else {
            st.skipped += 1;
        }
    }
    None
}

pub fn delete_system_file(path: &str, st: &mut DelStats) -> Option<&'static str> {
    if let Some(why) = check_system_file(path) {
        return Some(why);
    }
    let size = win::file_size(path);
    if win::delete_file(path) {
        st.bytes += size;
        st.files += 1;
    } else {
        st.skipped += 1;
    }
    None
}

fn walk(dir: &str, cutoff: i64, filter: Option<Filter>, recurse: bool, st: &mut DelStats, cancel: &AtomicBool, depth: u32) {
    if depth > 80 || cancel.load(Ordering::Relaxed) {
        return;
    }
    let mut list = Vec::new();
    if !win::list(dir, &mut list) {
        return;
    }
    for e in &list {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let p = format!("{}\\{}", dir, e.name);
        if e.is_dir() {
            if e.is_reparse() || !recurse {
                continue; // never step through a link
            }
            walk(&p, cutoff, filter, true, st, cancel, depth + 1);
            win::remove_dir(&p); // only succeeds when it ended up empty
            continue;
        }
        if let Some(f) = filter {
            if !f(&e.name) {
                continue;
            }
        }
        if cutoff > 0 && (e.write > cutoff || e.create > cutoff) {
            continue;
        }
        if e.attr & win::A_READONLY != 0 {
            win::set_attrs(&p, 0x80);
        }
        if win::delete_file(&p) {
            st.bytes += e.size;
            st.files += 1;
        } else {
            st.skipped += 1; // in use or no permission: left alone
        }
    }
}

/// Lossless: switches on NTFS compression for a folder tree. `st.bytes` = bytes saved on disk.
pub fn compress(root: &str, st: &mut DelStats, cancel: &AtomicBool) -> Option<&'static str> {
    if let Some(why) = check_compress(root) {
        return Some(why);
    }
    compress_walk(root.trim_end_matches('\\'), st, cancel, 0);
    None
}

fn compress_walk(dir: &str, st: &mut DelStats, cancel: &AtomicBool, depth: u32) {
    if depth > 80 || cancel.load(Ordering::Relaxed) {
        return;
    }
    win::set_compressed(dir, true); // new files in here inherit it
    let mut list = Vec::new();
    if !win::list(dir, &mut list) {
        return;
    }
    for e in &list {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let p = format!("{}\\{}", dir, e.name);
        if e.is_reparse() {
            continue;
        }
        if e.is_dir() {
            compress_walk(&p, st, cancel, depth + 1);
            continue;
        }
        if e.attr & win::A_COMPRESSED != 0 || e.size < 8192 {
            continue;
        }
        let before = win::size_on_disk(&p);
        if !win::set_compressed(&p, false) {
            st.skipped += 1;
            continue;
        }
        let after = win::size_on_disk(&p);
        if before > 0 && after >= 0 && before > after {
            st.bytes += before - after;
        }
        st.files += 1;
    }
}

/// (bytes, files) that a clean of this folder would remove. Read-only.
pub fn dir_size(dir: &str, min_age_hours: u32, filter: Option<Filter>, recurse: bool) -> (i64, i64) {
    let (mut b, mut f) = (0, 0);
    size_walk(dir.trim_end_matches('\\'), cutoff(min_age_hours), filter, recurse, &mut b, &mut f, 0);
    (b, f)
}

fn size_walk(dir: &str, cutoff: i64, filter: Option<Filter>, recurse: bool, bytes: &mut i64, files: &mut i64, depth: u32) {
    if depth > 80 {
        return;
    }
    let mut list = Vec::new();
    if !win::list(dir, &mut list) {
        return;
    }
    for e in &list {
        if e.is_dir() {
            if !e.is_reparse() && recurse {
                size_walk(&format!("{}\\{}", dir, e.name), cutoff, filter, true, bytes, files, depth + 1);
            }
            continue;
        }
        if let Some(f) = filter {
            if !f(&e.name) {
                continue;
            }
        }
        if cutoff > 0 && (e.write > cutoff || e.create > cutoff) {
            continue;
        }
        *bytes += e.size;
        *files += 1;
    }
}
