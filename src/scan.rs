//! One parallel, read-only walk of every fixed drive. Never follows links, never opens a file for writing.
use crate::guard;
use crate::win::{self, eq_ic, join, leaf, parent};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub const LARGE_MIN: i64 = 100 * 1024 * 1024;
pub const DUP_MIN: i64 = 20 * 1024 * 1024;

/// Running total for one folder tree (an AppData app folder, a Downloads subfolder, a browser cache).
pub struct Acc {
    pub path: String,
    pub size: AtomicI64,
    pub files: AtomicI64,
    pub newest: AtomicI64,
    pub parent: Option<Arc<Acc>>,
}
impl Acc {
    fn new(path: &str, parent: Option<Arc<Acc>>) -> Arc<Acc> {
        Arc::new(Acc { path: path.to_string(), size: AtomicI64::new(0), files: AtomicI64::new(0), newest: AtomicI64::new(0), parent })
    }
    fn add(&self, size: i64, write: i64) {
        self.size.fetch_add(size, Ordering::Relaxed);
        self.files.fetch_add(1, Ordering::Relaxed);
        self.newest.fetch_max(write, Ordering::Relaxed);
    }
    pub fn size(&self) -> i64 {
        self.size.load(Ordering::Relaxed)
    }
    pub fn newest(&self) -> i64 {
        self.newest.load(Ordering::Relaxed)
    }
    pub fn files(&self) -> i64 {
        self.files.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
pub struct FileHit {
    pub path: String,
    pub size: i64,
    pub write: i64,
    pub create: i64,
    pub attr: u32,
    pub dup: u32,           // set id, 0 = no identical copy found
    pub dup_full: bool,     // true = every byte compared, false = compared at 16 points
    pub where_: Where,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Where {
    Large,
    Downloads,
    Other,
    /// A picture, video or song in a library folder (Pictures, Videos, Music, Desktop, OneDrive).
    Media,
}

pub struct DevCache {
    pub path: String,
    pub project: String,
    pub what: &'static str,
    pub restore: &'static str,
    pub project_write: i64,
}

#[derive(Default)]
pub struct ScanResult {
    pub large: Vec<FileHit>,
    pub downloads: Vec<FileHit>,
    pub mids: Vec<FileHit>,
    pub media: Vec<FileHit>,
    pub download_folders: Vec<Arc<Acc>>,
    pub app_folders: Vec<Arc<Acc>>,
    pub chromium: Vec<Arc<Acc>>,
    pub comfy_roots: Vec<String>,
    pub dev_caches: Vec<DevCache>,
    pub files_seen: i64,
    pub seconds: f64,
    pub dup_sets: u32,
    pub walk_seconds: f64,
    /// The drives the user chose to scan (e.g. "D:\").
    pub roots: Vec<String>,
}

/// Live progress, read by the window while the scan runs.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicI64,
    pub bytes: AtomicI64,
    pub current: Mutex<String>,
    pub phase: Mutex<String>,
    pub cancel: AtomicBool,
    /// The drives being walked: (root, bytes in use on that drive).
    pub drives: Mutex<Vec<(String, i64)>>,
    /// Per drive letter (A=0 … Z=25): bytes looked at, folders still queued, finished.
    pub drive_seen: [AtomicI64; 26],
    pub drive_pending: [AtomicUsize; 26],
    pub drive_done: [AtomicBool; 26],
    /// Set once the drive walk is over and the rules / duplicate check are running.
    pub walk_done: AtomicBool,
}
pub fn drive_index(path: &str) -> usize {
    path.bytes().next().map(|c| (c.to_ascii_uppercase().wrapping_sub(b'A')) as usize).filter(|&i| i < 26).unwrap_or(25)
}
impl Progress {
    pub fn set_phase(&self, s: &str) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = s.to_string();
    }
    pub fn phase(&self) -> String {
        self.phase.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn current(&self) -> String {
        self.current.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

struct Job {
    dir: String,
    acc: Option<Arc<Acc>>,
    no_large: bool,
    in_app: bool,
    no_dev: bool,
    dot: bool,
    depth: u32,
    /// Inside a picture/video/music library folder, and not inside a code or game project.
    media: bool,
}

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "heif", "tif", "tiff", "raw", "cr2", "cr3", "nef", "arw", "dng", "jxl", "avif"];
const VIDEO_EXT: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "wmv", "flv", "m4v", "ts", "mpg", "mpeg", "m2ts", "3gp"];
const AUDIO_EXT: &[&str] = &["mp3", "flac", "wav", "aac", "ogg", "m4a", "wma", "opus", "aiff", "alac"];
/// Smallest file worth listing per kind (tiny thumbnails and icons are left out).
fn media_min(name: &str) -> Option<i64> {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if IMAGE_EXT.contains(&ext.as_str()) {
        Some(48 * 1024)
    } else if VIDEO_EXT.contains(&ext.as_str()) {
        Some(512 * 1024)
    } else if AUDIO_EXT.contains(&ext.as_str()) {
        Some(256 * 1024)
    } else {
        None
    }
}
/// Folders that mark a code or game project: its art and textures are project files, not your photos.
const PROJECT_FILES: &[&str] = &["package.json", "cargo.toml", "project.godot", "pyproject.toml", "requirements.txt", "go.mod", "pom.xml", "build.gradle", "cmakelists.txt", "makefile"];
const PROJECT_EXT: &[&str] = &[".sln", ".csproj", ".uproject", ".vcxproj", ".xcodeproj", ".blend1"];
/// A folder holding programs or scripts is an app, a game build or a tool: its pictures and sounds belong to it.
/// (Not applied to the library folders themselves: one installer on the Desktop must not hide the whole Desktop.)
const PROGRAM_EXT: &[&str] = &[".exe", ".dll", ".pck", ".py", ".js", ".mjs", ".cjs", ".jsx", ".tsx", ".html", ".bat", ".cmd", ".ps1", ".gd", ".cs", ".cpp", ".rs", ".lua", ".jar"];
const NOT_MEDIA_DIRS: &[&str] = &["node_modules", "dist", "build", "bin", "obj", "target", "library", "temp", "cache", "thumbnails", ".git", "__pycache__", "site-packages"];

const ROOT_SKIP: [&str; 13] = [
    "$Recycle.Bin", "System Volume Information", "Recovery", "$WinREAgent", "Windows.old", "$WINDOWS.~BT", "$Windows.~WS", "Config.Msi", "$SysReset", "$GetCurrent",
    "PerfLogs", "WindowsApps", "WpSystem",
];
const CHROM_NAMES: [&str; 7] = ["Code Cache", "GPUCache", "DawnCache", "DawnWebGPUCache", "DawnGraphiteCache", "GrShaderCache", "GraphiteDawnCache"];
const NO_DEV_PARTS: [&str; 7] = ["\\resources\\", "\\site-packages\\", "\\custom_nodes\\", "\\python_embeded\\", "\\venv\\", "\\lib\\", "\\extensions\\"];
const LOCKFILES: [&str; 4] = ["package-lock.json", "yarn.lock", "pnpm-lock.yaml", "bun.lockb"];

struct Shared {
    queue: Mutex<Vec<Job>>,
    cv: Condvar,
    pending: AtomicUsize,
    res: Mutex<ScanResult>,
    prog: Arc<Progress>,
    skip_full: Vec<String>,
    app_bases: Vec<String>,
    downloads: String,
    install_dirs: HashSet<String>,
    media_roots: Vec<String>,
}

pub fn run(prog: Arc<Progress>, install_dirs: HashSet<String>, roots: Vec<String>) -> ScanResult {
    let t0 = std::time::Instant::now();
    let b = guard::base();
    let sh = Arc::new(Shared {
        queue: Mutex::new(Vec::new()),
        cv: Condvar::new(),
        pending: AtomicUsize::new(0),
        res: Mutex::new(ScanResult::default()),
        prog: prog.clone(),
        skip_full: vec![b.win.clone(), b.pf.clone(), b.pf86.clone(), b.pd.clone()],
        app_bases: vec![b.roaming.clone(), b.local.clone(), b.local_low.clone()],
        downloads: b.downloads.clone(),
        install_dirs: install_dirs.into_iter().map(|s| s.to_lowercase()).collect(),
        media_roots: guard::media_roots(),
    });
    prog.set_phase("Scanning drives");
    *prog.drives.lock().unwrap_or_else(|e| e.into_inner()) =
        roots.iter().map(|r| (r.clone(), win::disk_space(r).map(|(t, f)| (t - f) as i64).unwrap_or(0))).collect();
    for d in roots.clone() {
        push(&sh, Job { dir: d, acc: None, no_large: false, in_app: false, no_dev: false, dot: false, depth: 0, media: false });
    }
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    let handles: Vec<_> = (0..n)
        .map(|_| {
            let sh = sh.clone();
            std::thread::spawn(move || worker(&sh))
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    let mut res = std::mem::take(&mut *sh.res.lock().unwrap_or_else(|e| e.into_inner()));
    for r in &roots {
        prog.drive_done[drive_index(r)].store(true, Ordering::Relaxed);
    }
    prog.walk_done.store(true, Ordering::Relaxed);
    for a in &res.chromium {
        if let Some(p) = &a.parent {
            p.size.fetch_add(a.size(), Ordering::Relaxed);
            p.newest.fetch_max(a.newest(), Ordering::Relaxed);
        }
    }
    res.walk_seconds = t0.elapsed().as_secs_f64();
    res.roots = roots;
    res.files_seen = prog.files.load(Ordering::Relaxed);
    res.seconds = res.walk_seconds;
    res
}

/// The files the duplicate finder looks at, copied out so it can run while the rules are built.
pub fn dup_candidates(r: &ScanResult) -> ScanResult {
    ScanResult { large: r.large.clone(), downloads: r.downloads.clone(), mids: r.mids.clone(), media: r.media.clone(), ..Default::default() }
}

fn push(sh: &Shared, j: Job) {
    sh.prog.drive_pending[drive_index(&j.dir)].fetch_add(1, Ordering::SeqCst);
    sh.pending.fetch_add(1, Ordering::SeqCst);
    sh.queue.lock().unwrap_or_else(|e| e.into_inner()).push(j);
    sh.cv.notify_one();
}

fn worker(sh: &Shared) {
    loop {
        let job = {
            let mut q = sh.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(j) = q.pop() {
                    break Some(j);
                }
                if sh.pending.load(Ordering::SeqCst) == 0 {
                    break None;
                }
                q = sh.cv.wait_timeout(q, std::time::Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
            }
        };
        let Some(j) = job else {
            sh.cv.notify_all();
            return;
        };
        let di = drive_index(&j.dir);
        if !sh.prog.cancel.load(Ordering::Relaxed) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| process(sh, j)));
        }
        // the last queued folder of a drive finished: that drive is done
        if sh.prog.drive_pending[di].fetch_sub(1, Ordering::SeqCst) == 1 {
            sh.prog.drive_done[di].store(true, Ordering::Relaxed);
        }
        if sh.pending.fetch_sub(1, Ordering::SeqCst) == 1 {
            sh.cv.notify_all();
        }
    }
}

fn has_file(l: &[win::Entry], name: &str) -> bool {
    l.iter().any(|e| !e.is_dir() && eq_ic(&e.name, name))
}

fn process(sh: &Shared, mut j: Job) {
    let mut list = Vec::with_capacity(64);
    if !win::list(&j.dir, &mut list) {
        return;
    }
    if list.len() > 0 {
        if let Ok(mut c) = sh.prog.current.try_lock() {
            c.clear();
            c.push_str(&j.dir);
        }
    }
    sh.prog.files.fetch_add(list.len() as i64, Ordering::Relaxed);
    let name = leaf(&j.dir).to_string();

    if j.in_app {
        let chrom = CHROM_NAMES.iter().any(|n| eq_ic(n, &name))
            || (eq_ic(&name, "Cache_Data") && eq_ic(leaf(parent(&j.dir)), "Cache"))
            || (eq_ic(&name, "Cache") && has_file(&list, "data_1"));
        if chrom {
            let a = Acc::new(&j.dir, j.acc.clone());
            sh.res.lock().unwrap_or_else(|e| e.into_inner()).chromium.push(a.clone());
            j.acc = Some(a);
        }
    }
    let is_downloads = eq_ic(&j.dir, &sh.downloads);
    let is_app_base = sh.app_bases.iter().any(|b| eq_ic(&j.dir, b));

    // What kind of folder is this? (recognises rebuildable build caches and ComfyUI)
    let (mut pkg, mut lockf, mut cargo, mut uproject, mut assets, mut projset, mut custom_nodes, mut models, mut comfy) =
        (false, false, false, false, false, false, false, false, false);
    let mut proj_write = 0i64;
    for e in &list {
        if e.is_dir() {
            match e.name.to_lowercase().as_str() {
                "assets" => assets = true,
                "projectsettings" => projset = true,
                "custom_nodes" => custom_nodes = true,
                "models" => models = true,
                "comfy" => comfy = true,
                _ => {}
            }
            continue;
        }
        proj_write = proj_write.max(e.write);
        let low = e.name.to_lowercase();
        if low == "package.json" {
            pkg = true;
        } else if LOCKFILES.contains(&low.as_str()) {
            lockf = true;
        } else if low == "cargo.toml" {
            cargo = true;
        } else if low.ends_with(".uproject") {
            uproject = true;
        } else if low == "main.py" {
            comfy = true;
        }
    }
    if custom_nodes && models && comfy {
        sh.res.lock().unwrap_or_else(|e| e.into_inner()).comfy_roots.push(j.dir.clone());
    }
    // A code or game project: its pictures and sounds are project files, not personal media.
    let is_project = (assets && projset)
        || list.iter().any(|e| {
            let low = e.name.to_lowercase();
            if e.is_dir() {
                low == ".git"
            } else {
                PROJECT_FILES.contains(&low.as_str()) || PROJECT_EXT.iter().any(|x| low.ends_with(x))
            }
        });
    let is_media_root = sh.media_roots.iter().any(|m| eq_ic(m, &j.dir));
    let is_program = !is_media_root && list.iter().any(|e| !e.is_dir() && { let low = e.name.to_lowercase(); PROGRAM_EXT.iter().any(|x| low.ends_with(x)) });
    let is_project = is_project || is_program;
    let here_media = j.media && !is_project;

    let mut dev_ok = !j.no_dev && !j.in_app && !j.no_large && !is_app_base && !j.dot && j.depth >= 1;
    if dev_ok {
        let low = format!("{}\\", j.dir.to_lowercase());
        if NO_DEV_PARTS.iter().any(|p| low.contains(p)) {
            dev_ok = false;
        }
    }

    let mut large = Vec::new();
    let mut mids = Vec::new();
    let mut dls = Vec::new();
    let mut media = Vec::new();
    for e in &list {
        if e.is_dir() {
            if e.is_reparse() {
                continue;
            }
            if j.depth == 0 && ROOT_SKIP.iter().any(|s| eq_ic(s, &e.name)) {
                continue;
            }
            let child = join(&j.dir, &e.name);
            if sh.skip_full.iter().any(|s| eq_ic(s, &child)) || eq_ic(&e.name, ".git") {
                continue;
            }
            if dev_ok {
                let low = e.name.to_lowercase();
                let found: Option<(&'static str, &'static str)> = if pkg && lockf && low == "node_modules" {
                    Some(("node_modules", "npm install brings it back"))
                } else if assets && projset && low == "library" {
                    Some(("Unity Library cache", "Unity rebuilds it when the project opens"))
                } else if uproject && low == "intermediate" {
                    Some(("Unreal Intermediate", "Unreal rebuilds it when the project opens"))
                } else if uproject && low == "deriveddatacache" {
                    Some(("Unreal DerivedDataCache", "Unreal rebuilds it when the project opens"))
                } else if cargo && low == "target" && win::file_exists(&join(&child, ".rustc_info.json")) {
                    Some(("Rust target folder", "cargo build recreates it"))
                } else {
                    None
                };
                if let Some((what, restore)) = found {
                    sh.res.lock().unwrap_or_else(|e| e.into_inner()).dev_caches.push(DevCache {
                        path: child,
                        project: j.dir.clone(),
                        what,
                        restore,
                        project_write: proj_write,
                    });
                    continue; // not walked here; sized later
                }
            }
            let mut c = Job {
                dir: child.clone(),
                acc: j.acc.clone(),
                no_large: j.no_large,
                in_app: j.in_app || is_app_base,
                no_dev: j.no_dev,
                dot: j.dot || e.name.starts_with('.'),
                depth: j.depth + 1,
                // a library folder always starts fresh; inside one, media continues unless this folder is a project
                media: sh.media_roots.iter().any(|m| eq_ic(m, &child))
                    || (here_media && !e.name.starts_with('.') && !NOT_MEDIA_DIRS.contains(&e.name.to_lowercase().as_str())),
            };
            if is_app_base {
                let a = Acc::new(&child, None);
                sh.res.lock().unwrap_or_else(|e| e.into_inner()).app_folders.push(a.clone());
                c.acc = Some(a);
            }
            if is_downloads {
                let a = Acc::new(&child, None);
                sh.res.lock().unwrap_or_else(|e| e.into_inner()).download_folders.push(a.clone());
                c.acc = Some(a);
                c.no_large = true;
                c.no_dev = true;
            }
            if !c.no_large
                && (sh.install_dirs.contains(&child.to_lowercase()) || (eq_ic(&e.name, "common") && eq_ic(&name, "steamapps")) || eq_ic(&e.name, "XboxGames"))
            {
                c.no_large = true;
            }
            push(sh, c);
            continue;
        }

        // Cloud-only placeholders (OneDrive etc.) take no local space: ignore them.
        if e.attr & (win::A_OFFLINE | win::A_RECALL_OPEN | win::A_RECALL_DATA) != 0 {
            continue;
        }
        sh.prog.bytes.fetch_add(e.size, Ordering::Relaxed);
        sh.prog.drive_seen[drive_index(&j.dir)].fetch_add(e.size, Ordering::Relaxed);
        if let Some(a) = &j.acc {
            a.add(e.size, e.write);
        }
        if e.attr & win::A_SYSTEM != 0 {
            continue;
        }
        let hit = |w| FileHit { path: join(&j.dir, &e.name), size: e.size, write: e.write, create: e.create, attr: e.attr, dup: 0, dup_full: false, where_: w };
        if is_downloads {
            dls.push(hit(Where::Downloads));
        } else if here_media && !j.dot && media_min(&e.name).map_or(false, |m| e.size >= m) {
            media.push(hit(Where::Media));
        } else if !j.no_large && e.size >= LARGE_MIN {
            large.push(hit(Where::Large));
        } else if !j.no_large && !j.in_app && !j.dot && e.size >= DUP_MIN {
            mids.push(hit(Where::Other));
        }
    }
    if !large.is_empty() || !mids.is_empty() || !dls.is_empty() || !media.is_empty() {
        let mut r = sh.res.lock().unwrap_or_else(|e| e.into_inner());
        r.large.extend(large);
        r.mids.extend(mids);
        r.downloads.extend(dls);
        r.media.extend(media);
    }
}

// ---------- duplicate detection ----------
#[link(name = "bcrypt", kind = "raw-dylib")]
extern "system" {
    fn BCryptCreateHash(alg: isize, h: *mut isize, obj: *mut u8, objlen: u32, secret: *const u8, slen: u32, flags: u32) -> i32;
    fn BCryptHashData(h: isize, data: *const u8, len: u32, flags: u32) -> i32;
    fn BCryptFinishHash(h: isize, out: *mut u8, len: u32, flags: u32) -> i32;
    fn BCryptDestroyHash(h: isize) -> i32;
}
const SHA256_PSEUDO: isize = 0x41;

pub struct Sha(isize);
impl Sha {
    pub fn new() -> Option<Sha> {
        let mut h = 0isize;
        let r = unsafe { BCryptCreateHash(SHA256_PSEUDO, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) };
        if r == 0 && h != 0 {
            Some(Sha(h))
        } else {
            None
        }
    }
    pub fn update(&mut self, d: &[u8]) {
        unsafe { BCryptHashData(self.0, d.as_ptr(), d.len() as u32, 0) };
    }
    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        unsafe { BCryptFinishHash(self.0, out.as_mut_ptr(), 32, 0) };
        out
    }
}
impl Drop for Sha {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.0) };
    }
}

/// Files up to this size are compared byte for byte; bigger ones at 16 evenly spaced 1 MB points.
const FULL_HASH_MAX: i64 = 64 * 1024 * 1024;

fn open_read(path: &str) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ|WRITE|DELETE: never gets in another program's way.
    std::fs::OpenOptions::new().read(true).share_mode(7).open(path).ok()
}

/// Quick fingerprint: first and last 64 KB. Splits most same-size files apart without reading them.
fn quick_hash(path: &str, size: i64) -> Option<[u8; 32]> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = open_read(path)?;
    let mut sha = Sha::new()?;
    let mut buf = vec![0u8; 65536];
    for off in [0, (size - 65536).max(0)] {
        f.seek(SeekFrom::Start(off as u64)).ok()?;
        let n = f.read(&mut buf).ok()?;
        sha.update(&buf[..n]);
    }
    Some(sha.finish())
}

fn deep_hash(path: &str, size: i64, cancel: &AtomicBool) -> Option<([u8; 32], bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = open_read(path)?;
    let mut sha = Sha::new()?;
    let mut buf = vec![0u8; 1 << 20];
    if size <= FULL_HASH_MAX {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let n = f.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
        }
        return Some((sha.finish(), true));
    }
    let span = (size - buf.len() as i64).max(0);
    for i in 0..16i64 {
        let off = span * i / 15;
        f.seek(SeekFrom::Start(off as u64)).ok()?;
        let mut got = 0;
        while got < buf.len() {
            let n = f.read(&mut buf[got..]).ok()?;
            if n == 0 {
                break;
            }
            got += n;
        }
        sha.update(&buf[..got]);
    }
    Some((sha.finish(), false))
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetFileInformationByHandle(h: isize, info: *mut [u32; 13]) -> i32;
}
/// (volume serial, file index): two paths with the same id are one file (a hard link), not two copies.
fn file_id(path: &str) -> Option<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;
    let f = open_read(path)?;
    let mut info = [0u32; 13];
    if unsafe { GetFileInformationByHandle(f.as_raw_handle() as isize, &mut info) } == 0 {
        return None;
    }
    Some((info[7], ((info[11] as u64) << 32) | info[12] as u64))
}

pub fn find_duplicates_pub(res: &mut ScanResult, prog: &Progress) {
    find_duplicates(res, prog)
}

fn find_duplicates(res: &mut ScanResult, prog: &Progress) {
    // Every candidate: large files, Downloads files of 10 MB+, and other personal files of 20 MB+.
    let mut refs: Vec<(u8, usize)> = Vec::new();
    for (i, f) in res.large.iter().enumerate() {
        refs.push((0, i));
        let _ = f;
    }
    for (i, f) in res.downloads.iter().enumerate() {
        if f.size >= 10 * 1024 * 1024 {
            refs.push((1, i));
        }
    }
    for i in 0..res.mids.len() {
        refs.push((2, i));
    }
    // pictures, videos and songs of 1 MB+ (a copied photo is just as wasteful as a copied zip)
    for (i, f) in res.media.iter().enumerate() {
        if f.size >= 1024 * 1024 {
            refs.push((3, i));
        }
    }
    let get = |res: &ScanResult, r: (u8, usize)| -> (String, i64) {
        let f = match r.0 {
            0 => &res.large[r.1],
            1 => &res.downloads[r.1],
            2 => &res.mids[r.1],
            _ => &res.media[r.1],
        };
        (f.path.clone(), f.size)
    };
    let mut by_size: HashMap<i64, Vec<(u8, usize)>> = HashMap::new();
    for r in refs {
        let (_, s) = get(res, r);
        by_size.entry(s).or_default().push(r);
    }
    let groups: Vec<Vec<(u8, usize, String, i64)>> = by_size
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|g| g.into_iter().map(|r| {
            let (p, s) = get(res, r);
            (r.0, r.1, p, s)
        }).collect())
        .collect();

    // Hash the size groups in parallel (a few threads: the disk is the limit, not the CPU).
    let work = Mutex::new(groups.into_iter().collect::<Vec<_>>());
    let found: Mutex<Vec<(Vec<(u8, usize)>, bool)>> = Mutex::new(Vec::new());
    let cancel = &prog.cancel;
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let g = match work.lock().unwrap_or_else(|e| e.into_inner()).pop() {
                    Some(g) => g,
                    None => return,
                };
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                // 1. drop hard links of the same physical file (deleting one would free nothing)
                let mut seen_ids: HashSet<(u32, u64)> = HashSet::new();
                let mut g2 = Vec::new();
                for m in g {
                    match file_id(&m.2) {
                        Some(id) => {
                            if seen_ids.insert(id) {
                                g2.push(m)
                            }
                        }
                        None => {} // cannot open: leave it out of duplicates
                    }
                }
                // 2. quick fingerprint
                let mut by_quick: HashMap<[u8; 32], Vec<(u8, usize, String, i64)>> = HashMap::new();
                for m in g2 {
                    if let Ok(mut c) = prog.current.try_lock() {
                        c.clear();
                        c.push_str(&m.2);
                    }
                    if let Some(h) = quick_hash(&m.2, m.3) {
                        by_quick.entry(h).or_default().push(m);
                    }
                }
                // 3. full content (or 16-point) comparison
                for (_, cands) in by_quick.into_iter().filter(|(_, v)| v.len() > 1) {
                    let mut by_deep: HashMap<[u8; 32], (Vec<(u8, usize)>, bool)> = HashMap::new();
                    for m in cands {
                        if let Ok(mut c) = prog.current.try_lock() {
                            c.clear();
                            c.push_str(&m.2);
                        }
                        if let Some((h, full)) = deep_hash(&m.2, m.3, cancel) {
                            let e = by_deep.entry(h).or_insert((Vec::new(), full));
                            e.0.push((m.0, m.1));
                        }
                    }
                    let mut out = found.lock().unwrap_or_else(|e| e.into_inner());
                    for (_, v) in by_deep.into_iter().filter(|(_, v)| v.0.len() > 1) {
                        out.push(v);
                    }
                }
            });
        }
    });
    let mut next = 1u32;
    for (set, full) in found.into_inner().unwrap_or_default() {
        for (k, i) in set {
            let f = match k {
                0 => &mut res.large[i],
                1 => &mut res.downloads[i],
                2 => &mut res.mids[i],
                _ => &mut res.media[i],
            };
            f.dup = next;
            f.dup_full = full;
        }
        next += 1;
    }
    res.dup_sets = next - 1;
}
