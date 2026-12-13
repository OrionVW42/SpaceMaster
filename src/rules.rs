//! Turns scan results + known cache locations into reviewable items.
//! Safe     = pure cache / already-installed downloads, pre-selected.
//! Optional = safe to remove but costs a rebuild or re-download, never pre-selected.
//! Review   = personal files, the user's call, they go to the Recycle Bin.
//! Locked   = shown for information only; cannot be selected.
use crate::guard::{self, Filter};
use crate::scan::{FileHit, ScanResult, Where};
use crate::win::{self, eq_ic, join, leaf, parent, size_str, under};
use crate::media::{self, Media};
use crate::zip::{self, ZipCheck, ZipState};
use regex_lite::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use winreg::enums::*;
use winreg::RegKey;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Safety {
    Safe,
    Optional,
    Review,
    Locked,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Contents,
    Tree,
    Personal,
    EmptyBin,
    Dism,
    DeliveryOpt,
    Compress,
    WinUpdate,
    SysFile,
    Info,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cat {
    System,
    Apps,
    Games,
    Ai,
    Downloads,
    Media,
    Large,
    Dupes,
    Leftovers,
}
pub const CATS: [Cat; 9] = [Cat::System, Cat::Apps, Cat::Games, Cat::Ai, Cat::Downloads, Cat::Media, Cat::Large, Cat::Dupes, Cat::Leftovers];

#[derive(Clone)]
pub struct Item {
    pub cat: Cat,
    pub title: String,
    pub detail: String,
    pub note: String,
    pub kind: String,
    pub size: i64,
    pub size_unknown: bool,
    pub admin: bool,
    pub needs_admin_only: bool,
    pub probe_in_use: bool,
    pub recurse: bool,
    pub safety: Safety,
    pub lock_label: &'static str,
    pub act: Act,
    pub min_age_hours: u32,
    pub filter: Option<Filter>,
    pub paths: Vec<String>,
    pub open_path: String,
    pub write: i64,
    pub dup: u32,
    pub dup_full: bool,
    pub selected: bool,
    /// Never ticked by bulk actions (e.g. a model an app loads from this exact place); the user can still tick it by hand.
    pub bulk_skip: bool,
    /// For archives: is a copy of the contents already extracted on disk?
    pub zip: Option<ZipCheck>,
    /// Pictures, videos and sounds: what kind (screenshot, recording, movie, song, photo).
    pub media: Option<Media>,
    /// The heading this file is grouped under in the Smart grouping (a show, an album folder, "Movies"...).
    pub group_hint: String,
}

impl Item {
    pub fn new(cat: Cat, title: impl Into<String>, detail: impl Into<String>, safety: Safety, act: Act) -> Item {
        Item {
            cat,
            title: title.into(),
            detail: detail.into(),
            note: String::new(),
            kind: String::new(),
            size: 0,
            size_unknown: false,
            admin: false,
            needs_admin_only: false,
            probe_in_use: false,
            recurse: true,
            safety,
            lock_label: "KEPT",
            act,
            min_age_hours: 0,
            filter: None,
            paths: Vec::new(),
            open_path: String::new(),
            write: 0,
            dup: 0,
            dup_full: false,
            selected: false,
            bulk_skip: false,
            zip: None,
            media: None,
            group_hint: String::new(),
        }
    }
    pub fn selectable(&self) -> bool {
        self.safety != Safety::Locked
    }
    pub fn badge(&self) -> &'static str {
        match self.safety {
            Safety::Safe => "SAFE",
            Safety::Optional => "OPTIONAL",
            Safety::Review => "YOUR CALL",
            Safety::Locked => self.lock_label,
        }
    }
    pub fn size_text(&self) -> String {
        if self.size_unknown && self.size == 0 {
            "—".into()
        } else if self.act == Act::Compress {
            format!("≈ {}", size_str(self.size))
        } else {
            size_str(self.size)
        }
    }
    /// What will physically happen to this item, in plain words.
    pub fn outcome(&self, permanent_personal: bool) -> Outcome {
        match self.act {
            Act::Personal if permanent_personal => Outcome::Permanent,
            Act::Personal => Outcome::Recycle,
            Act::Compress => Outcome::Compress,
            Act::EmptyBin | Act::Dism | Act::DeliveryOpt | Act::WinUpdate => Outcome::Windows,
            Act::Info => Outcome::Nothing,
            _ => Outcome::Rebuilds,
        }
    }
    pub fn folder(&self) -> &str {
        self.paths.first().map(|p| parent(p)).unwrap_or("")
    }
    pub fn main_path(&self) -> &str {
        if !self.open_path.is_empty() {
            &self.open_path
        } else {
            self.paths.first().map(|s| s.as_str()).unwrap_or("")
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Outcome {
    Rebuilds,
    Windows,
    Compress,
    Recycle,
    Permanent,
    Nothing,
}

pub struct Prog {
    pub name: String,
    pub norm: String,
    pub publisher: String,
    pub location: String,
    pub ver: Option<Vec<u32>>,
}

const MB: i64 = 1024 * 1024;

// ---------- installed programs ----------
pub fn load_programs() -> Vec<Prog> {
    let mut out = Vec::new();
    let roots = [
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, KEY_READ),
    ];
    for (hive, flags) in roots {
        let Ok(k) = RegKey::predef(hive).open_subkey_with_flags("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall", flags) else { continue };
        for sub in k.enum_keys().flatten() {
            let Ok(s) = k.open_subkey_with_flags(&sub, flags) else { continue };
            let name: String = s.get_value("DisplayName").unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let ver: String = s.get_value("DisplayVersion").unwrap_or_default();
            out.push(Prog {
                norm: norm(&name),
                publisher: s.get_value("Publisher").unwrap_or_default(),
                location: s.get_value("InstallLocation").unwrap_or_default(),
                ver: parse_ver(&ver),
                name,
            });
        }
    }
    out
}

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("regex"))
}
static VER_RX: OnceLock<Regex> = OnceLock::new();
static NORM_RX: OnceLock<Regex> = OnceLock::new();
static KB_RX: OnceLock<Regex> = OnceLock::new();
static REPEAT_RX: OnceLock<Regex> = OnceLock::new();
static SETUP_RX: OnceLock<Regex> = OnceLock::new();

pub fn parse_ver(s: &str) -> Option<Vec<u32>> {
    let s = s.replace(',', ".").replace(' ', "");
    let m = rx(&VER_RX, r"\d+(\.\d+){1,3}").find(&s)?;
    m.as_str().split('.').map(|p| p.parse().ok()).collect()
}
fn ver_ge(a: &[u32], b: &[u32]) -> bool {
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (*a.get(i).unwrap_or(&0), *b.get(i).unwrap_or(&0));
        if x != y {
            return x > y;
        }
    }
    true
}
fn ver_str(v: &[u32]) -> String {
    v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(".")
}

pub fn norm(s: &str) -> String {
    let low = s.to_lowercase();
    let re = rx(
        &NORM_RX,
        r"(?i)\(.*?\)|\b(x64|x86|amd64|arm64|64-bit|32-bit|64bit|32bit|win64|win32|setup|installer|install|version|updater|update|launcher|for windows|windows)\b|v?\d+(\.\d+)+\S*|\b\d+\b",
    );
    let dropped = re.replace_all(&low, " ");
    let cleaned: String = dropped.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn match_program<'a>(progs: &'a [Prog], product: &str) -> Option<&'a Prog> {
    let n = norm(product);
    if n.len() < 3 || n == "microsoft" || n == "application" {
        return None;
    }
    let mut best: Option<&Prog> = None;
    for p in progs {
        if p.norm.len() < 3 {
            continue;
        }
        let hit = p.norm == n || (n.len() >= 5 && p.norm.starts_with(&format!("{n} "))) || (p.norm.len() >= 5 && n.starts_with(&format!("{} ", p.norm)));
        if hit {
            let better = match (best, &p.ver) {
                (None, _) => true,
                (Some(b), Some(v)) => b.ver.as_ref().map_or(true, |bv| !ver_ge(bv, v)),
                _ => false,
            };
            if better {
                best = Some(p);
            }
        }
    }
    best
}

pub fn reboot_pending() -> bool {
    let hk = RegKey::predef(HKEY_LOCAL_MACHINE);
    for k in [
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired",
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending",
    ] {
        if hk.open_subkey_with_flags(k, KEY_READ | KEY_WOW64_64KEY).is_ok() {
            return true;
        }
    }
    win::process_running(&["TiWorker"])
}

/// True when another program has files in this cache open right now.
pub fn in_use(dir: &str) -> bool {
    let mut probe: Vec<String> = Vec::new();
    let mut l = Vec::new();
    if !win::list(dir, &mut l) {
        return false;
    }
    for e in &l {
        let p = join(dir, &e.name);
        if !e.is_dir() {
            if probe.len() < 8 {
                probe.push(p);
            }
            continue;
        }
        if e.is_reparse() {
            continue;
        }
        for n in ["index", "data_1", "index-dir\\the-real-index"] {
            let f = join(&p, n);
            if win::file_exists(&f) {
                probe.push(f);
            }
        }
    }
    // Chromium and Electron apps hold a "lockfile" in their profile folder for as long as they run.
    let b = guard::base();
    let mut up = dir.to_string();
    for _ in 0..6 {
        up = parent(&up).to_string();
        if up.len() < 4 || eq_ic(&up, &b.local) || eq_ic(&up, &b.roaming) || eq_ic(&up, &b.local_low) {
            break;
        }
        let lf = join(&up, "lockfile");
        if win::file_exists(&lf) {
            probe.push(lf);
        }
    }
    probe.iter().any(|p| win::locked_by_other(p))
}

// ---------- file kinds ----------
static KINDS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
pub fn kind_of(path: &str) -> &'static str {
    let k = KINDS.get_or_init(|| {
        let mut m = HashMap::new();
        let table: [(&str, &str); 13] = [
            ("Video", "mp4 mkv mov avi webm wmv flv m4v ts mpg mpeg m2ts"),
            ("Audio", "mp3 wav flac aac ogg m4a wma opus aiff"),
            ("Image", "png jpg jpeg gif bmp tif tiff psd exr webp heic raw cr2 nef kra xcf"),
            ("Archive", "zip rar 7z tar gz xz zst bz2 tgz cab"),
            ("Disk image", "iso img dmg"),
            ("Virtual disk", "vhdx vhd vmdk vdi qcow2 avhdx"),
            ("Installer", "exe msi msix msixbundle appx appxbundle msu"),
            ("AI model", "safetensors gguf ckpt pt pth onnx"),
            ("Game data", "pak ucas utoc wad vpk bsa ba2 assets bundle unity3d pck rpf"),
            ("Document", "pdf docx doc pptx xlsx epub"),
            ("3D / project", "blend fbx obj uasset umap aep prproj"),
            ("Database", "db sqlite sqlite3 mdf ldf"),
            ("Program file", "dll sys asar bin dat lib a pyd so pdb"),
        ];
        for (kind, exts) in table {
            for e in exts.split(' ') {
                m.insert(e, kind);
            }
        }
        m
    });
    let ext = win::ext_of(path);
    k.get(ext.trim_start_matches('.')).copied().unwrap_or("File")
}

// ---------- installed Windows updates ----------
static HOTFIXES: OnceLock<HashSet<String>> = OnceLock::new();
fn hotfix_installed(kb: &str) -> bool {
    let set = HOTFIXES.get_or_init(|| {
        let mut s = HashSet::new();
        // Windows' own servicing records: a package whose CurrentState is 112 (0x70) is installed.
        if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\Packages", KEY_READ | KEY_WOW64_64KEY)
        {
            let re = rx(&KB_RX, r"(?i)kb\d{6,8}");
            for name in k.enum_keys().flatten() {
                if let Some(m) = re.find(&name) {
                    let st: u32 = k.open_subkey(&name).and_then(|x| x.get_value("CurrentState")).unwrap_or(0);
                    if st == 112 {
                        s.insert(m.as_str().to_uppercase());
                    }
                }
            }
        }
        // Unknown KB = not pre-selected, which is the safe direction.
        s
    });
    set.contains(&kb.to_uppercase())
}

fn msi_installed(code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    let path = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{code}");
    [(HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY), (HKEY_CURRENT_USER, KEY_READ)]
        .iter()
        .any(|(h, f)| RegKey::predef(*h).open_subkey_with_flags(&path, *f).is_ok())
}

fn in_dot_folder(path: &str) -> bool {
    parent(path).split('\\').any(|s| s.len() > 1 && s.starts_with('.'))
}

// ---------- builder ----------
pub struct Builder<'a> {
    pub items: Vec<Item>,
    r: &'a ScanResult,
    progs: &'a [Prog],
    admin: bool,
    status: &'a (dyn Fn(&str) + Sync),
    b: guard::Base,
}

type Step<'a> = (&'static str, fn(&mut Builder<'a>));

/// Builds every item from the scan. Independent sections are measured in parallel; the order of the result is fixed.
pub fn build(r: &ScanResult, progs: &[Prog], status: &(dyn Fn(&str) + Sync)) -> Vec<Item> {
    let admin = win::is_admin();
    let b = guard::base();
    let mk = || Builder { items: Vec::new(), r, progs, admin, status, b: b.clone() };
    let steps: [Step; 5] = [
        ("Windows junk", Builder::system),
        ("browser and app caches", Builder::apps),
        ("game caches", Builder::games),
        ("AI and developer caches", Builder::ai),
        ("Downloads", Builder::downloads),
    ];
    let parts: Vec<Vec<Item>> = std::thread::scope(|s| {
        let hs: Vec<_> = steps
            .iter()
            .map(|(name, f)| {
                let mk = &mk;
                s.spawn(move || {
                    let mut bd = mk();
                    bd.step(name, *f);
                    bd.items
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut bd = mk();
    for p in parts {
        bd.items.extend(p);
    }
    bd.step("large files", Builder::large); // after the caches: files inside a listed cache are not repeated here
    bd.step("photos and media", Builder::media);
    bd.step("leftovers", Builder::leftovers);
    bd.items
}

/// Mid-size files (20-100 MB) only matter when they have an identical copy somewhere.
pub fn dupe_items(mids: &[FileHit]) -> Vec<Item> {
    let b = guard::base();
    mids.iter().filter(|f| f.dup != 0 && f.where_ == Where::Other).map(|f| file_item(&b, Cat::Dupes, f)).collect()
}

/// A duplicate set needs at least two copies still listed; safe items start ticked.
pub fn finalize(items: &mut [Item]) {
    let mut count: HashMap<u32, usize> = HashMap::new();
    for it in items.iter() {
        if it.dup != 0 {
            *count.entry(it.dup).or_default() += 1;
        }
    }
    for it in items.iter_mut() {
        if it.dup != 0 && count.get(&it.dup).copied().unwrap_or(0) < 2 {
            it.dup = 0;
        }
        it.selected = it.safety == Safety::Safe;
    }
}

fn file_item(b: &guard::Base, cat: Cat, f: &FileHit) -> Item {
    let kind = kind_of(&f.path);
    let low = f.path.to_lowercase();
    let mut it = Item::new(cat, leaf(&f.path), "", Safety::Review, Act::Personal);
    it.paths.push(f.path.clone());
    it.size = f.size;
    it.write = f.write;
    it.dup = f.dup;
    it.dup_full = f.dup_full;
    it.kind = kind.into();
    let why: Option<&str> = if low.contains("\\.cache\\huggingface\\") || low.contains("\\.ollama\\") || low.contains("\\.lmstudio\\") || low.contains("\\lm-studio\\") {
        it.kind = "AI model store".into();
        Some("Part of an AI model store: remove models with that tool so nothing breaks")
    } else if kind == "Virtual disk" {
        Some("Virtual disk (WSL, Docker or a VM): deleting it destroys that whole system. Shrink or remove it from its own app")
    } else if under(&f.path, &format!("{}\\AppData", b.profile)) {
        Some("App data: managed by the app that owns it")
    } else if kind == "Program file" {
        Some("Looks like part of a program")
    } else if low.contains("\\site-packages\\") || low.contains("\\node_modules\\") || low.contains("\\venv\\") || in_dot_folder(&f.path) {
        Some("Inside a tool or environment folder: removing single files would break it")
    } else if guard::check_personal(&f.path, false).is_some() {
        Some("Protected location")
    } else {
        None
    };
    match why {
        Some(w) => {
            it.safety = Safety::Locked;
            it.lock_label = "PROTECTED";
            it.note = w.into();
            it.detail = "Shown so you know where your space went. SpaceMaster will not delete it.".into();
        }
        None => it.detail = "Your file. Nothing is pre-selected here; if you pick it, it goes to the Recycle Bin.".into(),
    }
    // Models an AI app loads from this exact folder: never swept up by "select all" style buttons.
    if it.selectable() {
        if let Some(store) = guard::model_stores().into_iter().find(|s| under(&f.path, s)) {
            it.bulk_skip = true;
            it.note = format!("{} loads models from here: removing it breaks workflows that use it. Tick it yourself only if you're sure", store_owner(&store));
        } else if kind == "Archive" && it.note.is_empty() {
            let (zc, note) = archive_note(&f.path);
            it.zip = Some(zc);
            it.note = note;
        }
    }
    // Pictures, videos and sounds: say what they are, and protect your keepsakes from bulk buttons.
    if it.selectable() {
        if let Some(c) = media::classify(&f.path, f.size) {
            it.media = Some(c.media);
            it.kind = c.label.into();
            it.group_hint = c.group;
            match c.media {
                Media::Screenshot => {
                    it.detail = "A screenshot. Usually safe to clear once you're done with it; it goes to the Recycle Bin.".into();
                }
                Media::Recording => {
                    it.detail = "A screen or game recording. Recordings get big fast; clear the ones you've finished with.".into();
                }
                _ => {
                    it.bulk_skip = true;
                    it.detail = "Your own file. SpaceMaster never ticks it for you: tick it yourself if you really want it gone.".into();
                    if it.note.is_empty() {
                        it.note = match c.media {
                            Media::Photo => "Personal picture: kept unless you tick it yourself".into(),
                            Media::Music => "Music: kept unless you tick it yourself".into(),
                            _ => format!("{}: kept unless you tick it yourself", c.label),
                        };
                    }
                }
            }
        }
    }
    it
}

/// Pictures, videos and songs found in the library folders (Pictures, Videos, Music, Desktop, OneDrive).
pub fn media_item(b: &guard::Base, f: &FileHit) -> Item {
    file_item(b, Cat::Media, f)
}

/// Looks inside an archive (read-only) and says whether its files already sit extracted next to it.
pub fn archive_note(path: &str) -> (ZipCheck, String) {
    let ext = win::ext_of(path);
    if ext == ".zip" {
        let zc = zip::check(path);
        let note = match zc.state {
            ZipState::Full => format!("Already extracted: all {} files are in {} with the same sizes", zc.files, zc.folder),
            ZipState::Partial => format!("Partly extracted: about {} of {} files are in {}", zc.matched, zc.files, zc.folder),
            ZipState::None => format!("Not extracted next to it ({} files inside)", zc.files),
            ZipState::Unreadable => "Could not read this zip's file list (damaged or still downloading?)".into(),
        };
        return (zc, note);
    }
    let name = leaf(path);
    let stem = &name[..name.len() - ext.len()];
    let sib = join(parent(path), stem);
    let note = if win::dir_exists(&sib) {
        format!("A folder called {stem} is right next to it (contents not compared: SpaceMaster can look inside .zip only)")
    } else {
        String::new()
    };
    (ZipCheck { state: ZipState::Unreadable, files: 0, matched: 0, folder: if win::dir_exists(&sib) { sib } else { String::new() } }, note)
}

fn store_owner(store: &str) -> &'static str {
    if store.to_lowercase().contains("comfy") {
        "ComfyUI"
    } else {
        "An AI app"
    }
}

impl<'a> Builder<'a> {
    fn step(&mut self, what: &str, f: fn(&mut Builder<'a>)) {
        (self.status)(&format!("Measuring {what}…"));
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
    }

    fn add(&mut self, it: Item) -> usize {
        self.items.push(it);
        self.items.len() - 1
    }

    fn dirs(&mut self, cat: Cat, title: &str, detail: &str, s: Safety, need_admin: bool, age: u32, paths: &[String]) -> Option<usize> {
        self.dirs_f(cat, title, detail, s, need_admin, age, None, true, paths)
    }

    #[allow(clippy::too_many_arguments)]
    fn dirs_f(&mut self, cat: Cat, title: &str, detail: &str, s: Safety, need_admin: bool, age: u32, filter: Option<Filter>, recurse: bool, paths: &[String]) -> Option<usize> {
        let mut it = Item::new(cat, title, detail, s, Act::Contents);
        it.admin = need_admin;
        it.min_age_hours = age;
        it.filter = filter;
        it.recurse = recurse;
        for p in paths {
            let p = p.trim_end_matches('\\');
            if p.is_empty() || p.contains('~') || !win::dir_exists(p) || win::is_reparse(p) {
                continue;
            }
            if it.paths.iter().any(|x| eq_ic(x, p)) || guard::check_cache_root(p).is_some() {
                continue;
            }
            let (b, _) = guard::dir_size(p, age, filter, recurse);
            it.size += b;
            it.paths.push(p.to_string());
        }
        if it.paths.is_empty() {
            return None;
        }
        if need_admin && !self.admin {
            it.safety = Safety::Locked;
            it.lock_label = "NEEDS ADMIN";
            it.needs_admin_only = true;
            it.size_unknown = it.size == 0;
        } else if it.size < 512 * 1024 {
            return None;
        }
        Some(self.add(it))
    }

    fn info(&mut self, cat: Cat, title: &str, detail: &str, path: &str, label: &'static str) {
        if !win::dir_exists(path) {
            return;
        }
        let (b, _) = guard::dir_size(path, 0, None, true);
        if b < 20 * MB {
            return;
        }
        let mut it = Item::new(cat, title, detail, Safety::Locked, Act::Info);
        it.lock_label = label;
        it.size = b;
        it.open_path = path.to_string();
        self.add(it);
    }

    fn system(&mut self) {
        let b = self.b.clone();
        let (l, w, pd) = (&b.local, &b.win, &b.pd);
        let pending = reboot_pending();
        let user_temp = std::env::temp_dir().to_string_lossy().trim_end_matches('\\').to_string();
        if let Some(i) = self.dirs(
            Cat::System,
            "Temporary files",
            "Leftover working files from apps and installers. Only files untouched for 24+ hours; anything in use is skipped.",
            Safety::Safe,
            false,
            24,
            &[user_temp, join(l, "Temp")],
        ) {
            if pending {
                let it = &mut self.items[i];
                it.safety = Safety::Optional;
                it.note = "A Windows update is waiting for a restart, so this is not pre-selected.".into();
            }
        }
        self.dirs(Cat::System, "Windows temporary files", "Windows' own temp folder. Only files untouched for 24+ hours.", Safety::Safe, true, 24, &[join(w, "Temp")]);

        if let Some(i) = self.dirs(
            Cat::System,
            "Windows Update downloads (already installed)",
            "Installer payloads Windows keeps after updates finish. Windows re-downloads anything it still needs.",
            Safety::Safe,
            true,
            48,
            &[format!("{w}\\SoftwareDistribution\\Download")],
        ) {
            let it = &mut self.items[i];
            it.act = Act::WinUpdate;
            if pending && it.safety != Safety::Locked {
                it.safety = Safety::Locked;
                it.lock_label = "RESTART FIRST";
                it.note = "An update is waiting to finish installing. Restart Windows, then scan again.".into();
            }
        }

        let do_cache = format!("{w}\\ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Cache");
        if win::dir_exists(&do_cache) {
            let (sz, _) = guard::dir_size(&do_cache, 0, None, true);
            let mut it = Item::new(
                Cat::System,
                "Delivery Optimization cache",
                "Update files Windows keeps to share with other PCs. The Delivery Optimization service is paused while its cache is emptied, then started again.",
                Safety::Safe,
                Act::DeliveryOpt,
            );
            it.admin = true;
            it.size = sz;
            it.open_path = do_cache.clone();
            it.paths.push(do_cache.clone());
            if !self.admin {
                it.safety = Safety::Locked;
                it.lock_label = "NEEDS ADMIN";
                it.needs_admin_only = true;
                it.size_unknown = sz == 0;
                self.add(it);
            } else if sz > MB {
                self.add(it);
            }
        }

        self.dirs(
            Cat::System,
            "Error reports",
            "Queued and archived crash reports for Microsoft.",
            Safety::Safe,
            false,
            0,
            &[format!("{l}\\Microsoft\\Windows\\WER\\ReportArchive"), format!("{l}\\Microsoft\\Windows\\WER\\ReportQueue")],
        );
        self.dirs(
            Cat::System,
            "System error reports",
            "System-wide crash reports for Microsoft.",
            Safety::Safe,
            true,
            0,
            &[format!("{pd}\\Microsoft\\Windows\\WER\\ReportArchive"), format!("{pd}\\Microsoft\\Windows\\WER\\ReportQueue")],
        );
        self.dirs(Cat::System, "App crash dumps", "Memory snapshots saved when a program crashed. Only useful to developers.", Safety::Safe, false, 24, &[join(l, "CrashDumps")]);
        self.dirs(
            Cat::System,
            "System crash dumps",
            "Blue-screen and driver crash dumps. Only useful for diagnosing past crashes.",
            Safety::Safe,
            true,
            24,
            &[join(w, "Minidump"), join(w, "LiveKernelReports")],
        );
        let memdmp = join(w, "MEMORY.DMP");
        if win::file_exists(&memdmp) {
            let sz = win::file_size(&memdmp);
            let mut it = Item::new(Cat::System, "Full memory dump (MEMORY.DMP)", "A copy of RAM from the last blue screen.", Safety::Safe, Act::SysFile);
            it.admin = true;
            it.size = sz;
            it.paths.push(memdmp);
            if !self.admin {
                it.safety = Safety::Locked;
                it.lock_label = "NEEDS ADMIN";
                it.needs_admin_only = true;
                it.size_unknown = sz == 0;
            }
            self.add(it);
        }
        fn cbs(n: &str) -> bool {
            n.len() > 11 && n[..11].eq_ignore_ascii_case("CbsPersist_")
        }
        self.dirs_f(
            Cat::System,
            "Old Windows servicing logs",
            "Archived update logs (CbsPersist) that are known to pile up. The live log is kept.",
            Safety::Safe,
            true,
            0,
            Some(cbs),
            false,
            &[format!("{w}\\Logs\\CBS")],
        );
        self.dirs(
            Cat::System,
            "Windows web cache",
            "Cached web content used by Windows components and older apps. Only files untouched for 24+ hours.",
            Safety::Safe,
            false,
            24,
            &[format!("{l}\\Microsoft\\Windows\\INetCache")],
        );

        let (rb, rc) = win::query_recycle_bin();
        if rb > MB {
            let mut it = Item::new(Cat::System, "Recycle Bin", format!("{rc} deleted items still taking up space. Emptying is permanent."), Safety::Review, Act::EmptyBin);
            it.size = rb;
            self.add(it);
        }

        let mut dism = Item::new(
            Cat::System,
            "Windows component store cleanup",
            "Runs Microsoft's own DISM cleanup to remove superseded update files from WinSxS. Takes a few minutes; older updates can no longer be rolled back.",
            Safety::Optional,
            Act::Dism,
        );
        dism.admin = true;
        dism.size_unknown = true;
        if !self.admin {
            dism.safety = Safety::Locked;
            dism.lock_label = "NEEDS ADMIN";
            dism.needs_admin_only = true;
        }
        self.add(dism);

        for root in win::fixed_drives() {
            let mut l = Vec::new();
            win::list(&root, &mut l);
            for e in &l {
                if !e.is_dir() && eq_ic(&e.name, "hiberfil.sys") && e.size > 100 * MB {
                    let mut it = Item::new(
                        Cat::System,
                        format!("Hibernation file ({root}hiberfil.sys)"),
                        "Used by Hibernate and Fast Startup. To remove it, turn hibernation off yourself: powercfg /h off in an admin terminal.",
                        Safety::Locked,
                        Act::Info,
                    );
                    it.lock_label = "INFO";
                    it.size = e.size;
                    it.open_path = root.clone();
                    self.add(it);
                }
                if e.is_dir() && eq_ic(&e.name, "Windows.old") {
                    let mut it = Item::new(
                        Cat::System,
                        format!("Previous Windows installation ({root}Windows.old)"),
                        "Lets you roll back a Windows upgrade. Remove it with Settings > System > Storage > Cleanup recommendations.",
                        Safety::Locked,
                        Act::Info,
                    );
                    it.lock_label = "INFO";
                    it.size_unknown = true;
                    it.open_path = join(&root, "Windows.old");
                    self.add(it);
                }
            }
        }
    }

    fn apps(&mut self) {
        const CONTAINERS: [&str; 8] = ["Google", "Microsoft", "BraveSoftware", "Opera Software", "Yandex", "Packages", "Programs", "Mozilla"];
        let b = self.b.clone();
        let mut by_app: Vec<(String, Item)> = Vec::new();
        for a in &self.r.chromium {
            let Some(bas) = [&b.roaming, &b.local, &b.local_low].into_iter().filter(|x| under(&a.path, x)).last() else { continue };
            if guard::check_cache_root(&a.path).is_some() || under(&a.path, &join(&b.local, "Temp")) {
                continue; // temp is covered by the temp-files rule and its age limit
            }
            let seg: Vec<&str> = a.path[bas.len() + 1..].split('\\').collect();
            let mut key = seg[0].to_string();
            if CONTAINERS.iter().any(|c| eq_ic(c, seg[0])) && seg.len() > 2 {
                key = format!("{}\\{}", seg[0], seg[1]);
            }
            let idx = match by_app.iter().position(|(k, _)| eq_ic(k, &key)) {
                Some(i) => i,
                None => {
                    let mut nice = key.replace('\\', " ");
                    if eq_ic(seg[0], "Packages") && seg.len() > 1 {
                        nice = format!("{} (Store app)", seg[1].split('_').next().unwrap_or(seg[1]));
                    }
                    if eq_ic(seg[0], "Programs") && seg.len() > 1 {
                        nice = seg[1].to_string();
                    }
                    let mut it = Item::new(
                        Cat::Apps,
                        format!("{nice} cache"),
                        "Web cache, compiled scripts and GPU cache. Rebuilds by itself; logins, history, settings and chats are not touched.",
                        Safety::Safe,
                        Act::Contents,
                    );
                    it.probe_in_use = true;
                    it.open_path = join(bas, &key);
                    by_app.push((key, it));
                    by_app.len() - 1
                }
            };
            let it = &mut by_app[idx].1;
            it.paths.push(a.path.clone());
            it.size += a.size();
            it.write = it.write.max(a.newest());
        }
        for (_, mut it) in by_app {
            if it.size < 5 * MB {
                continue;
            }
            if it.paths.iter().any(|p| in_use(p)) {
                it.safety = Safety::Locked;
                it.lock_label = "IN USE";
                it.note = "This app is running. Close it completely (check the tray) and scan again to clean its cache.".into();
            }
            self.add(it);
        }

        let ff = format!("{}\\Mozilla\\Firefox\\Profiles", b.local);
        if win::dir_exists(&ff) {
            let mut l = Vec::new();
            win::list(&ff, &mut l);
            let caches: Vec<String> = l.iter().filter(|e| e.is_dir() && !e.is_reparse()).map(|e| format!("{ff}\\{}\\cache2", e.name)).collect();
            if let Some(i) = self.dirs(Cat::Apps, "Firefox cache", "Web cache. Rebuilds by itself; logins, history and settings are not touched.", Safety::Safe, false, 0, &caches) {
                if win::process_running(&["firefox"]) {
                    let it = &mut self.items[i];
                    it.safety = Safety::Locked;
                    it.lock_label = "IN USE";
                    it.note = "Firefox is running. Close it and scan again to clean its cache.".into();
                }
            }
        }

        for (ed, nice) in [("Code", "VS Code"), ("Code - Insiders", "VS Code - Insiders"), ("Cursor", "Cursor"), ("Windsurf", "Windsurf"), ("VSCodium", "VSCodium")] {
            let r = &b.roaming;
            self.dirs(
                Cat::Apps,
                &format!("{nice} editor caches"),
                "Compiled-script cache, downloaded extension installers and old logs. Extensions, settings and chat history are not touched.",
                Safety::Safe,
                false,
                24,
                &[format!("{r}\\{ed}\\CachedData"), format!("{r}\\{ed}\\CachedExtensionVSIXs"), format!("{r}\\{ed}\\logs")],
            );
        }
        self.dirs(
            Cat::Apps,
            "Spotify streaming cache",
            "Cached streamed music. Songs you saved for offline listening may need to download again.",
            Safety::Optional,
            false,
            0,
            &[format!("{}\\Spotify\\Data", b.local)],
        );
    }

    fn games(&mut self) {
        let b = self.b.clone();
        let (l, pd, ll) = (&b.local, &b.pd, &b.local_low);
        self.dirs(
            Cat::Games,
            "NVIDIA driver installers (already installed)",
            "Driver packages the NVIDIA app downloaded and has finished installing. Only files 7+ days old.",
            Safety::Safe,
            true,
            168,
            &[format!("{pd}\\NVIDIA Corporation\\Downloader")],
        );
        self.dirs(
            Cat::Games,
            "Extracted GPU driver installers",
            "Unpacked driver setup files left behind after installing. Not needed once the driver is in.",
            Safety::Optional,
            false,
            168,
            &["C:\\NVIDIA\\DisplayDriver".into(), "C:\\AMD\\Packages".into(), "C:\\AMD\\WU-CCC2".into()],
        );
        self.dirs(
            Cat::Games,
            "NVIDIA shader cache",
            "Compiled shaders. Safe to clear; games rebuild them on next launch (first load may stutter briefly).",
            Safety::Optional,
            false,
            0,
            &[
                format!("{l}\\NVIDIA\\DXCache"),
                format!("{l}\\NVIDIA\\GLCache"),
                format!("{ll}\\NVIDIA\\PerDriverVersion\\DXCache"),
                format!("{ll}\\NVIDIA\\PerDriverVersion\\GLCache"),
                format!("{pd}\\NVIDIA Corporation\\NV_Cache"),
            ],
        );
        self.dirs(
            Cat::Games,
            "AMD shader cache",
            "Compiled shaders. Safe to clear; games rebuild them on next launch.",
            Safety::Optional,
            false,
            0,
            &[format!("{l}\\AMD\\DxCache"), format!("{l}\\AMD\\DxcCache"), format!("{l}\\AMD\\VkCache"), format!("{l}\\AMD\\GLCache")],
        );
        self.dirs(Cat::Games, "Intel shader cache", "Compiled shaders. Safe to clear; games rebuild them on next launch.", Safety::Optional, false, 0, &[format!("{l}\\Intel\\ShaderCache")]);
        self.dirs(Cat::Games, "DirectX shader cache", "Windows' shared shader cache. Safe to clear; it refills as you play.", Safety::Optional, false, 0, &[join(l, "D3DSCache")]);
        self.dirs(
            Cat::Games,
            "Battle.net cache",
            "Launcher cache that Blizzard's own support tells people to clear. Rebuilds on next start.",
            Safety::Optional,
            false,
            0,
            &[format!("{pd}\\Blizzard Entertainment\\Battle.net\\Cache")],
        );
        self.dirs(
            Cat::Games,
            "Unreal Engine shared shader/data cache",
            "Derived data shared by Unreal games and the editor. Rebuilds on demand.",
            Safety::Optional,
            false,
            0,
            &[format!("{l}\\UnrealEngine\\Common\\DerivedDataCache")],
        );
        self.steam();
    }

    fn steam(&mut self) {
        let libs = guard::steam_libs();
        if libs.is_empty() {
            return;
        }
        let mut dead = Item::new(Cat::Games, "Steam shader caches of uninstalled games", "Shader caches Steam left behind for games that are no longer installed.", Safety::Safe, Act::Tree);
        let mut live = Item::new(Cat::Games, "Steam shader caches (installed games)", "Safe to clear; Steam rebuilds them the next time each game starts.", Safety::Optional, Act::Contents);
        let appid = Regex::new(r#""appid"\s+"(\d+)""#).expect("re");
        let instdir = Regex::new(r#""installdir"\s+"([^"]+)""#).expect("re");
        for lib in libs {
            // A Steam library on a drive the user chose not to scan is left alone.
            if !self.r.roots.iter().any(|d| lib.to_uppercase().starts_with(&d.to_uppercase())) {
                continue;
            }
            let mut ids: HashSet<String> = HashSet::new();
            let mut dirs: HashSet<String> = HashSet::new();
            let mut parsed_all = true;
            let mut l = Vec::new();
            if !win::list(&lib, &mut l) {
                continue;
            }
            for e in &l {
                let low = e.name.to_lowercase();
                if e.is_dir() || !low.starts_with("appmanifest_") || !low.ends_with(".acf") {
                    continue;
                }
                match std::fs::read_to_string(join(&lib, &e.name)) {
                    Ok(txt) => {
                        if let Some(c) = appid.captures(&txt) {
                            ids.insert(c[1].to_string());
                        }
                        match instdir.captures(&txt) {
                            Some(c) => {
                                dirs.insert(c[1].replace("\\\\", "\\").to_lowercase());
                            }
                            None => parsed_all = false,
                        }
                    }
                    Err(_) => parsed_all = false,
                }
            }
            let sc = join(&lib, "shadercache");
            if win::dir_exists(&sc) {
                let mut l = Vec::new();
                win::list(&sc, &mut l);
                for e in &l {
                    if !e.is_dir() || e.is_reparse() {
                        continue;
                    }
                    let p = join(&sc, &e.name);
                    if guard::check_cache_root(&p).is_some() {
                        continue;
                    }
                    let (sz, _) = guard::dir_size(&p, 0, None, true);
                    if ids.contains(&e.name) {
                        live.paths.push(p);
                        live.size += sz;
                    } else if !ids.is_empty() && e.name.chars().all(|c| c.is_ascii_digit()) {
                        dead.paths.push(p);
                        dead.size += sz;
                    }
                }
            }
            // Folders in steamapps\common that no installed game claims. Skipped entirely if Steam's records look incomplete.
            let common = join(&lib, "common");
            if !parsed_all || ids.is_empty() || !win::dir_exists(&common) {
                continue;
            }
            let mut cl = Vec::new();
            win::list(&common, &mut cl);
            for e in &cl {
                if !e.is_dir() || e.is_reparse() || dirs.contains(&e.name.to_lowercase()) || eq_ic(&e.name, "Steamworks Shared") || eq_ic(&e.name, "Steam Controller Configs") {
                    continue;
                }
                let p = join(&common, &e.name);
                let (sz, _) = guard::dir_size(&p, 0, None, true);
                if sz < 20 * MB {
                    continue;
                }
                let mut it = Item::new(
                    Cat::Leftovers,
                    format!("{} (Steam leftover)", e.name),
                    "Steam no longer lists this game as installed, but its folder is still here. May include mods or local saves.",
                    Safety::Review,
                    Act::Personal,
                );
                it.size = sz;
                it.kind = "Game folder".into();
                it.write = e.write;
                it.paths.push(p);
                self.add(it);
            }
        }
        if !dead.paths.is_empty() && dead.size > MB {
            self.add(dead);
        }
        if !live.paths.is_empty() && live.size > MB {
            self.add(live);
        }
    }

    fn ai(&mut self) {
        let b = self.b.clone();
        let (l, r, p) = (&b.local, &b.roaming, &b.profile);
        let s = Safety::Safe;
        let o = Safety::Optional;
        self.dirs(Cat::Ai, "pip download cache", "Python packages pip already installed. pip re-downloads on demand; your environments are untouched.", s, false, 0, &[format!("{l}\\pip\\Cache")]);
        self.dirs(
            Cat::Ai,
            "npm download cache",
            "Packages npm already installed. npm re-downloads on demand; your projects are untouched.",
            s,
            false,
            0,
            &[format!("{l}\\npm-cache\\_cacache"), format!("{r}\\npm-cache\\_cacache")],
        );
        self.dirs(Cat::Ai, "Yarn download cache", "Packages Yarn already installed. Re-downloads on demand.", s, false, 0, &[format!("{l}\\Yarn\\Cache")]);
        self.dirs(Cat::Ai, "NuGet download cache", "HTTP cache for .NET packages. Re-downloads on demand.", s, false, 0, &[format!("{l}\\NuGet\\v3-cache"), format!("{l}\\NuGet\\plugins-cache")]);
        self.dirs(
            Cat::Ai,
            "Electron / node-gyp build caches",
            "Downloaded Electron binaries and Node headers. Re-downloaded when a build needs them.",
            s,
            false,
            0,
            &[format!("{l}\\electron\\Cache"), format!("{l}\\node-gyp\\Cache")],
        );
        self.dirs(Cat::Ai, "uv package cache", "Python packages cached by uv. Environments keep working; uv re-downloads on demand.", o, false, 0, &[format!("{l}\\uv\\cache")]);
        self.dirs(Cat::Ai, "NuGet global packages", "Every .NET package ever restored. Projects restore what they need on next build (needs internet).", o, false, 0, &[format!("{p}\\.nuget\\packages")]);
        self.dirs(Cat::Ai, "Gradle caches", "Downloaded dependencies and build cache. Gradle re-downloads on next build.", o, false, 0, &[format!("{p}\\.gradle\\caches")]);
        self.dirs(Cat::Ai, "Playwright browsers", "Test browsers downloaded by Playwright. Run 'npx playwright install' to get them back.", o, false, 0, &[join(l, "ms-playwright")]);
        self.dirs(Cat::Ai, "Cypress binary cache", "Downloaded Cypress versions. Re-downloaded on next install.", o, false, 0, &[format!("{l}\\Cypress\\Cache")]);
        self.dirs(Cat::Ai, "Unity package cache", "Unity's global package download cache. Re-downloads on demand.", o, false, 0, &[format!("{l}\\Unity\\cache")]);

        for c in self.r.comfy_roots.clone() {
            guard::add_protected(&c);
            guard::add_model_store(&join(&c, "models"));
            self.dirs(
                Cat::Ai,
                "ComfyUI temp previews",
                &format!("Preview images in {c}\\temp. ComfyUI wipes this folder itself on every start. Only files 24+ hours old."),
                s,
                false,
                24,
                &[join(&c, "temp")],
            );
            self.info(
                Cat::Ai,
                "ComfyUI models",
                &format!("Your checkpoints, LoRAs and other models in {c}. Never touched. Individual big models appear under Large files for you to decide."),
                &join(&c, "models"),
                "KEPT",
            );
            self.info(Cat::Ai, "ComfyUI outputs", &format!("Everything you generated in {c}\\output. Never touched."), &join(&c, "output"), "KEPT");
        }

        self.compact("Claude Code conversations", &format!("{p}\\.claude\\projects"));
        self.compact("Codex conversations", &format!("{p}\\.codex\\sessions"));
        self.compact("Codex archived conversations", &format!("{p}\\.codex\\archived_sessions"));

        self.info(Cat::Ai, "Hugging Face model cache", "Downloaded models and datasets. Kept: manage with 'hf cache' so nothing half-deleted is left behind.", &format!("{p}\\.cache\\huggingface"), "KEPT");
        self.info(Cat::Ai, "Ollama models", "Local LLMs. Kept: remove individual models with 'ollama rm <name>'.", &format!("{p}\\.ollama\\models"), "KEPT");
        self.info(Cat::Ai, "LM Studio models", "Local LLMs. Kept: remove models inside LM Studio.", &format!("{p}\\.lmstudio\\models"), "KEPT");
        self.info(Cat::Ai, "LM Studio models", "Local LLMs. Kept: remove models inside LM Studio.", &format!("{p}\\.cache\\lm-studio\\models"), "KEPT");
        self.info(Cat::Ai, "PyTorch hub cache", "Model weights downloaded by torch.hub. Kept.", &format!("{p}\\.cache\\torch"), "KEPT");

        for d in &self.r.dev_caches {
            let days = win::days_old(d.project_write);
            if days < 30 || guard::check_cache_root(&d.path).is_some() {
                continue;
            }
            let (sz, _) = guard::dir_size(&d.path, 0, None, true);
            if sz < 50 * MB {
                continue;
            }
            let mut it = Item::new(
                Cat::Ai,
                format!("{} — {}", d.what, leaf(&d.project)),
                format!("{}. Your source code is not touched.", d.restore),
                Safety::Optional,
                Act::Tree,
            );
            it.note = format!("Project untouched for {days} days");
            it.size = sz;
            it.write = d.project_write;
            it.kind = "Build folder".into();
            it.paths.push(d.path.clone());
            it.open_path = d.project.clone();
            self.items.push(it);
        }
    }

    fn compact(&mut self, what: &str, path: &str) {
        if !win::dir_exists(path) || win::is_reparse(path) {
            return;
        }
        if !eq_ic(&win::volume_info(&path[..3]).1, "NTFS") {
            return;
        }
        let (mut plain, mut stack) = (0i64, vec![path.to_string()]);
        while let Some(d) = stack.pop() {
            let mut l = Vec::new();
            if !win::list(&d, &mut l) {
                continue;
            }
            for e in &l {
                if e.is_reparse() {
                    continue;
                }
                if e.is_dir() {
                    stack.push(join(&d, &e.name));
                    continue;
                }
                if e.attr & win::A_COMPRESSED == 0 && e.size >= 8192 {
                    plain += e.size;
                }
            }
        }
        if plain < 20 * MB {
            return;
        }
        let mut it = Item::new(
            Cat::Ai,
            format!("Compact {what} (lossless)"),
            "Uses Windows' built-in NTFS compression: every message stays intact and opens normally, it just takes about 60% less disk.",
            Safety::Optional,
            Act::Compress,
        );
        it.note = format!("{} of chat transcripts, not yet compressed", size_str(plain));
        it.size = (plain as f64 * 0.6) as i64;
        it.open_path = path.to_string();
        it.paths.push(path.to_string());
        self.add(it);
    }

    fn downloads(&mut self) {
        let dl_names: HashSet<String> = self.r.downloads.iter().map(|f| leaf(&f.path).to_lowercase()).collect();
        let setup_rx = rx(&SETUP_RX, r"(?i)setup|install|update|\d");
        let repeat_rx = rx(&REPEAT_RX, r"^(.*) \(\d+\)(\.[^.]+)?$");
        let kb_rx = rx(&KB_RX, r"(?i)kb\d{6,8}");
        let mut out = Vec::new();
        for f in &self.r.downloads {
            if f.size < MB {
                continue;
            }
            let name = leaf(&f.path).to_string();
            let ext = win::ext_of(&name);
            let kind = kind_of(&name);
            let days = win::days_old(f.write.max(f.create));
            let unfinished = matches!(ext.as_str(), ".crdownload" | ".part" | ".tmp" | ".partial");
            if unfinished && days < 7 {
                continue; // may still be downloading
            }
            let mut it = Item::new(Cat::Downloads, name.clone(), "", Safety::Review, Act::Personal);
            it.size = f.size;
            it.kind = if unfinished { "Unfinished download".into() } else { kind.into() };
            it.write = f.write;
            it.dup = f.dup;
            it.dup_full = f.dup_full;
            it.paths.push(f.path.clone());
            let mut note = String::new();
            if unfinished {
                note = format!("A download that never finished, last touched {days} days ago");
            } else if ext == ".exe" {
                if let Some(vi) = win::version_info(&f.path) {
                    if let Some(p) = match_program(self.progs, &vi.product) {
                        let fv = parse_ver(&vi.product_version).or_else(|| parse_ver(&vi.file_version));
                        let looks_setup = setup_rx.is_match(&name);
                        match (&fv, &p.ver) {
                            (Some(fv), Some(pv)) if ver_ge(pv, fv) && looks_setup && days >= 14 => {
                                it.safety = Safety::Safe;
                                note = format!("Already installed: {} {} (this installer is {})", p.name, ver_str(pv), ver_str(fv));
                            }
                            (Some(fv), Some(pv)) if !ver_ge(pv, fv) => note = format!("Newer than your installed {} {}: keep until you update", p.name, ver_str(pv)),
                            _ => note = format!("Installer for {}, which is installed", p.name),
                        }
                    }
                }
            } else if ext == ".msi" {
                let code = win::msi_property(&f.path, "ProductCode").unwrap_or_default();
                let pname = win::msi_property(&f.path, "ProductName").unwrap_or_else(|| "this exact package".into());
                if msi_installed(&code) {
                    note = format!("Already installed: {pname}");
                    if days >= 14 {
                        it.safety = Safety::Safe;
                    }
                }
            } else if ext == ".msu" || ext == ".cab" {
                if let Some(m) = kb_rx.find(&name) {
                    if hotfix_installed(m.as_str()) {
                        it.safety = Safety::Safe;
                        note = format!("Windows update {} is already installed", m.as_str().to_uppercase());
                    }
                }
            } else if kind == "Archive" {
                let (zc, n) = archive_note(&f.path);
                it.zip = Some(zc);
                note = n;
            }
            if note.is_empty() {
                if let Some(c) = repeat_rx.captures(&name) {
                    let orig = format!("{}{}", &c[1], c.get(2).map_or("", |m| m.as_str()));
                    if dl_names.contains(&orig.to_lowercase()) && self.r.downloads.iter().any(|o| o.size == f.size && eq_ic(leaf(&o.path), &orig)) {
                        note = format!("Same size as {orig}: probably a repeat download");
                    }
                }
            }
            it.note = note;
            it.detail = "In your Downloads folder. Goes to the Recycle Bin, so you can still restore it.".into();
            out.push(it);
        }
        for a in &self.r.download_folders {
            if a.size() < MB {
                continue;
            }
            let mut it = Item::new(Cat::Downloads, format!("{}\\", leaf(&a.path)), "A folder in Downloads. Goes to the Recycle Bin, so you can still restore it.", Safety::Review, Act::Personal);
            it.size = a.size();
            it.kind = "Folder".into();
            it.write = a.newest();
            let lname = leaf(&a.path).to_lowercase();
            let from = [".zip", ".7z", ".rar"].iter().map(|e| format!("{lname}{e}")).find(|z| dl_names.contains(z));
            it.note = match from {
                Some(z) => format!("{} files, newest {}  ·  unpacked from {}, which is still in Downloads", a.files(), win::ago(a.newest()), z),
                None => format!("{} files, newest {}", a.files(), win::ago(a.newest())),
            };
            it.paths.push(a.path.clone());
            out.push(it);
        }
        self.items.extend(out);
    }

    fn large(&mut self) {
        let owned: Vec<String> = self.items.iter().filter(|i| matches!(i.act, Act::Contents | Act::Tree)).flat_map(|i| i.paths.clone()).collect();
        let mut files: Vec<&FileHit> = self.r.large.iter().collect();
        files.sort_by(|a, b| b.size.cmp(&a.size));
        let mut out = Vec::new();
        for f in files {
            if out.len() >= 2000 {
                break;
            }
            if owned.iter().any(|o| under(&f.path, o)) {
                continue;
            }
            out.push(file_item(&self.b, Cat::Large, f));
        }
        self.items.extend(out);
    }

    /// Every picture, video and sound in the library folders. Biggest first, capped so a huge photo library stays quick.
    fn media(&mut self) {
        let mut files: Vec<&FileHit> = self.r.media.iter().collect();
        files.sort_by(|a, b| b.size.cmp(&a.size));
        let out: Vec<Item> = files.into_iter().take(40_000).map(|f| media_item(&self.b, f)).collect();
        self.items.extend(out);
    }

    fn leftovers(&mut self) {
        const KEEP_APP: &[&str] = &[
            "Microsoft", "Packages", "Programs", "Temp", "NVIDIA", "NVIDIA Corporation", "Intel", "AMD", "Google", "Mozilla", "Windows", "ConnectedDevicesPlatform",
            "D3DSCache", "CrashDumps", "Publishers", "Comms", "PlaceholderTileLogoFolder", "VirtualStore", "SquirrelTemp", "pip", "npm-cache", "npm", "Yarn", "uv",
            "NuGet", "Claude", "claude-cli-nodejs", "AnthropicClaude", "Anthropic", "Codex", "Cursor", "Ollama", "Docker", "Docker Desktop", "GitHub", "GitHubDesktop",
            "Python", "pypa", "JetBrains", "Unity", "UnrealEngine", "Steam", "Android", "Arduino15", "go", "Blender Foundation", "Godot", "obs-studio",
            "IsolatedStorage", "Application Data", "History", "Temporary Internet Files", "ms-playwright", "cache", "fontconfig", "Comfy", "ComfyUI", "comfyui-electron",
            "huggingface", "LM Studio", "lm-studio", "Spotify", "discord", "Code", "Epic", "EpicGamesLauncher", "Battle.net", "Blizzard Entertainment", "Riot Games",
            "electron", "node-gyp", "Packages_cache", "Programs_cache", "Roblox",
        ];
        let tokens: Vec<String> = self.progs.iter().flat_map(|p| [p.norm.clone(), norm(&p.publisher)]).filter(|t| t.len() >= 3).collect();
        let b = self.b.clone();
        let mut out = Vec::new();
        for a in &self.r.app_folders {
            let name = leaf(&a.path);
            if a.size() < 100 * MB || KEEP_APP.iter().any(|k| eq_ic(k, name)) || a.newest() == 0 || win::days_old(a.newest()) < 180 {
                continue;
            }
            let n = norm(name);
            if n.len() < 3 {
                continue;
            }
            let known = tokens.iter().any(|t| t.contains(&n) || (n.len() >= 4 && n.contains(t.as_str())) || n.split(' ').any(|w| w.len() >= 5 && t.contains(w)));
            if known || guard::check_personal(&a.path, true).is_some() {
                continue;
            }
            let where_ = if under(&a.path, &b.roaming) {
                "AppData\\Roaming"
            } else if under(&a.path, &b.local_low) {
                "AppData\\LocalLow"
            } else {
                "AppData\\Local"
            };
            let mut it = Item::new(
                Cat::Leftovers,
                format!("{name} ({where_})"),
                "No installed program matches this folder. May hold old settings or save games, so it goes to the Recycle Bin.",
                Safety::Review,
                Act::Personal,
            );
            it.note = format!("Nothing in here has changed for {} months", win::days_old(a.newest()) / 30);
            it.size = a.size();
            it.write = a.newest();
            it.kind = "App folder".into();
            it.paths.push(a.path.clone());
            out.push(it);
        }
        self.items.extend(out);
    }
}
