//! The SpaceMaster window: overview, category pages, duplicates, review, cleaning and results.
use crate::engine::{self, CleanResult, Keep, ScanOutput};
use crate::media::Media;
use crate::rules::{Act, Cat, Item, Outcome, Safety};
use crate::scan::Progress;
use crate::theme::*;
use crate::update;
use crate::win::{self, size_str};
use eframe::egui::{self, Align2, Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Page {
    Overview,
    Cat(Cat),
    Settings,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SortKey {
    Size,
    Date,
    Name,
    Folder,
    Type,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum GroupBy {
    None,
    Safety,
    Folder,
    Type,
    Age,
    Extracted,
    /// Shows grouped by series, songs by album, photos by folder, movies together.
    Smart,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    All,
    Archives,
    Installers,
    Media,
    Folders,
    Other,
}
const TABS: [(Tab, &str); 6] = [(Tab::All, "All"), (Tab::Archives, "Archives"), (Tab::Installers, "Installers"), (Tab::Media, "Videos, music & pictures"), (Tab::Folders, "Folders"), (Tab::Other, "Other")];
const MEDIA_TABS: [(Option<Media>, &str); 6] = [
    (None, "All"),
    (Some(Media::Screenshot), "Screenshots"),
    (Some(Media::Recording), "Screen recordings"),
    (Some(Media::Video), "Videos & movies"),
    (Some(Media::Music), "Music"),
    (Some(Media::Photo), "Photos"),
];

/// Is this item listed on that page? Big pictures/videos show both under Large files and Photos & media.
fn on_page(it: &Item, c: Cat) -> bool {
    match c {
        Cat::Large => it.cat == Cat::Large || (it.cat == Cat::Media && it.size >= crate::scan::LARGE_MIN),
        Cat::Media => it.cat == Cat::Media || (it.cat == Cat::Large && it.media.is_some()),
        _ => it.cat == c,
    }
}

/// Exactly what a page shows right now: its items, narrowed by the open tab, the Show filter and the search box.
fn page_items(items: &[Item], c: Cat, view: &View) -> Vec<usize> {
    (0..items.len())
        .filter(|&i| {
            let it = &items[i];
            on_page(it, c)
                && (c != Cat::Downloads || view.tab == Tab::All || tab_of(it) == view.tab)
                && (c != Cat::Media || view.mtab.map_or(true, |m| it.media == Some(m)))
                && view.filter.map_or(true, |s| it.safety == s)
                && search_hit(it, &view.search)
        })
        .collect()
}

fn tab_of(it: &Item) -> Tab {
    match it.kind.as_str() {
        "Archive" | "Disk image" => Tab::Archives,
        "Installer" => Tab::Installers,
        "Video" | "Audio" | "Image" => Tab::Media,
        "Folder" => Tab::Folders,
        _ => Tab::Other,
    }
}

#[derive(Clone)]
struct View {
    sort: SortKey,
    desc: bool,
    group: GroupBy,
    filter: Option<Safety>,
    search: String,
    tab: Tab,
    /// Photos & media: the open tab (None = All).
    mtab: Option<Media>,
}
fn default_view(c: Cat) -> View {
    let group = match c {
        Cat::Large | Cat::Dupes => GroupBy::None,
        Cat::Downloads | Cat::Media => GroupBy::Type,
        _ => GroupBy::Safety,
    };
    View { sort: SortKey::Size, desc: true, group, filter: None, search: String::new(), tab: Tab::All, mtab: None }
}

/// The way each media tab opens: screenshots and recordings oldest first (you're probably done with those),
/// shows by series, songs by album, photos by folder.
fn media_tab_view(v: &mut View, m: Option<Media>) {
    v.mtab = m;
    let (sort, desc, group) = match m {
        Some(Media::Screenshot) | Some(Media::Recording) => (SortKey::Date, false, GroupBy::Age),
        Some(Media::Video) | Some(Media::Music) => (SortKey::Name, false, GroupBy::Smart),
        Some(Media::Photo) => (SortKey::Date, true, GroupBy::Smart),
        None => (SortKey::Size, true, GroupBy::Type),
    };
    v.sort = sort;
    v.desc = desc;
    v.group = group;
}

fn extract_group(it: &Item) -> (&'static str, u8, Color32) {
    use crate::zip::ZipState;
    match it.zip.as_ref().map(|z| z.state) {
        Some(ZipState::Full) => ("Already extracted: the files are on disk too, the archive is a spare copy", 0, SAFE),
        Some(ZipState::Partial) => ("Partly extracted: some of the files are on disk", 1, OPT),
        Some(ZipState::None) => ("Not extracted: this archive is the only copy of its files", 2, REVIEW),
        Some(ZipState::Unreadable) => ("Can't look inside (.7z, .rar, or a damaged zip)", 3, LOCK),
        None => ("Not an archive", 4, DIM),
    }
}

fn cat_info(c: Cat) -> (&'static str, &'static str, &'static str) {
    match c {
        Cat::System => ("Windows junk", "\u{E770}", "Temporary files, finished update downloads, crash dumps and logs. Items marked SAFE are leftovers Windows no longer needs."),
        Cat::Apps => ("Browsers & apps", "\u{E774}", "Caches that browsers and desktop apps rebuild by themselves. Passwords, cookies, history, settings and chats are never included."),
        Cat::Games => ("Games", "\u{E7FC}", "Driver installers that are already installed, shader caches and launcher caches. Game installs and saves are never included."),
        Cat::Ai => ("AI & dev tools", "\u{E99A}", "Download caches from pip, npm and friends, ComfyUI previews, stale build folders, and lossless compaction of AI conversations. Models, outputs and chats are kept."),
        Cat::Downloads => ("Downloads", "\u{E896}", "Everything in your Downloads folder. Installers for things you already have installed are pre-selected; everything else is your call."),
        Cat::Media => (
            "Photos & media",
            "\u{E8B9}",
            "Screenshots, screen recordings, videos, music and photos from your Pictures, Videos, Music and Desktop folders. Screenshots and recordings are listed oldest first. Your photos, videos and music are never ticked for you.",
        ),
        Cat::Large => ("Large files", "\u{E7C3}", "The biggest files on your drives outside Windows and installed programs. Nothing here is pre-selected. Group them by folder, type or age to see where space went."),
        Cat::Dupes => ("Duplicates", "\u{E8C8}", "Files that exist more than once with identical content. One copy in every set is always kept; choose which one, then pick the extra copies to remove."),
        Cat::Leftovers => ("Leftovers", "\u{E74D}", "Folders that uninstalled games and apps left behind. They can hold old saves or settings, so they are never pre-selected and go to the Recycle Bin."),
    }
}
const NAV: [Cat; 9] = [Cat::System, Cat::Apps, Cat::Games, Cat::Ai, Cat::Downloads, Cat::Media, Cat::Large, Cat::Dupes, Cat::Leftovers];

pub struct ShotCfg {
    pub file: String,
    pub page: Page,
    pub review: bool,
    pub extras: bool,
    pub group: Option<String>,
    pub untick: bool,
    pub scan_shot: bool,
    pub tick_personal: bool,
    pub frames: u32,
    pub sent: bool,
}

struct Scanning {
    prog: Arc<Progress>,
    rx: mpsc::Receiver<ScanOutput>,
    t0: Instant,
}
struct ReviewState {
    permanent: bool,
    include_keepers: bool,
    /// Items unticked on the review screen: left out of this clean.
    off: HashSet<usize>,
    /// Only these items (the page you were on); None = everything selected.
    scope: Option<HashSet<usize>>,
    /// Empty the Recycle Bin when the clean-up is done.
    empty_bin: bool,
    /// The user confirmed that the ticked personal photos / videos / music really may go.
    personal_ok: bool,
}
fn is_personal(it: &Item) -> bool {
    it.media.map_or(false, |m| m.personal())
}
impl ReviewState {
    fn new(scope: Option<HashSet<usize>>) -> ReviewState {
        ReviewState { permanent: false, include_keepers: false, off: HashSet::new(), scope, empty_bin: update::setting("empty_bin").map_or(true, |v| v != "0"), personal_ok: false }
    }
    /// Shown on the final check (ticked in the lists, on the chosen page, not a kept duplicate unless allowed).
    fn listed(&self, items: &[Item], d: &Dups, i: usize) -> bool {
        items[i].selected && self.scope.as_ref().map_or(true, |s| s.contains(&i)) && (self.include_keepers || !d.is_keeper(i))
    }
    /// Will really be cleaned.
    fn cleans(&self, items: &[Item], d: &Dups, i: usize) -> bool {
        self.listed(items, d, i) && !self.off.contains(&i) && (self.personal_ok || !is_personal(&items[i]))
    }
}
struct Cleaning {
    rx: mpsc::Receiver<CleanResult>,
    step: Arc<Mutex<(usize, String)>>,
    total: usize,
    free_before: i64,
    cleaned: Vec<usize>,
}
struct DoneState {
    res: CleanResult,
    gained: i64,
}
struct Drive {
    root: String,
    label: String,
    total: u64,
    free: u64,
}

pub struct App {
    page: Page,
    items: Vec<Item>,
    scanning: Option<Scanning>,
    scanned: bool,
    files_seen: i64,
    bytes_seen: i64,
    scan_secs: f64,
    views: HashMap<Cat, View>,
    folded: HashSet<String>,
    keep_all: Keep,
    keep_set: HashMap<u32, Keep>,
    review: Option<ReviewState>,
    cleaning: Option<Cleaning>,
    done: Option<DoneState>,
    admin: bool,
    drives: Vec<Drive>,
    shot: Option<ShotCfg>,
    frames: u32,
    flash: Option<(String, f64)>,
    demo: bool,
    skip: HashSet<String>,
    up: Arc<Mutex<update::Status>>,
    auto_update: bool,
    /// Running inside MasterSuite: the suite does updates and admin restarts.
    embedded: bool,
    ask: Option<SuiteAsk>,
}

enum A {
    Toggle(usize),
    Set(Vec<usize>, bool),
    Nav(Page),
    Scan,
    CancelScan,
    /// Open the final check: Some(items) = only those (the page you're on), None = everything selected.
    Review(Option<Vec<usize>>),
    Back,
    Clean,
    CloseDone,
    KeepSet(u32, Keep),
    KeepAll(Keep),
    Fold(String),
    Reveal(String),
    Admin,
    Extras(Option<u32>),
    ToggleDrive(String),
    ReviewToggle(usize),
    ReviewSet(Vec<usize>, bool),
    CheckUpdate,
    RestartUpdate,
    SetAuto(bool),
    OpenUrl(String),
}

/// Duplicate sets and which copy each keeps, worked out fresh every frame from the current rules.
struct Dups {
    sets: Vec<(u32, Vec<usize>)>,
    keeper: HashMap<u32, usize>,
    set_of: HashMap<usize, u32>,
}
impl Dups {
    fn is_keeper(&self, i: usize) -> bool {
        self.set_of.get(&i).and_then(|s| self.keeper.get(s)).map_or(false, |&k| k == i)
    }
    fn extras_of(&self, items: &[Item], set: u32) -> Vec<usize> {
        let k = self.keeper.get(&set).copied();
        self.sets.iter().find(|(id, _)| *id == set).map_or(Vec::new(), |(_, v)| v.iter().copied().filter(|&i| Some(i) != k && items[i].selectable()).collect())
    }
    /// The extra copies a bulk button may tick: never one an app loads from its own folder.
    fn bulk_extras_of(&self, items: &[Item], set: u32) -> Vec<usize> {
        self.extras_of(items, set).into_iter().filter(|&i| !items[i].bulk_skip).collect()
    }
    fn reclaim(&self, items: &[Item], set: u32) -> i64 {
        self.extras_of(items, set).iter().map(|&i| items[i].size).sum()
    }
}

fn bgr(c: Color32) -> u32 {
    (c.b() as u32) << 16 | (c.g() as u32) << 8 | c.r() as u32
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<ShotCfg>, demo: bool, updated: bool) -> App {
        Self::build(&cc.egui_ctx, shot, demo, updated, false)
    }
    /// SpaceMaster inside MasterSuite's tab: no self-update (the suite updates itself), admin restarts go through the suite.
    pub fn new_embedded(ctx: &egui::Context) -> App {
        Self::build(ctx, None, false, false, true)
    }
    fn build(ctx: &egui::Context, shot: Option<ShotCfg>, demo: bool, updated: bool, embedded: bool) -> App {
        install_fonts(ctx);
        apply_style(ctx);
        crate::guard::init();
        let mut a = App {
            page: Page::Overview,
            items: Vec::new(),
            scanning: None,
            scanned: false,
            files_seen: 0,
            bytes_seen: 0,
            scan_secs: 0.0,
            views: HashMap::new(),
            folded: HashSet::new(),
            keep_all: Keep::Newest,
            keep_set: HashMap::new(),
            review: None,
            cleaning: None,
            done: None,
            admin: win::is_admin(),
            drives: Vec::new(),
            shot,
            frames: 0,
            flash: None,
            demo,
            skip: if demo { ["D:\\".to_string()].into_iter().collect() } else { update::skipped_drives() },
            up: Arc::new(Mutex::new(update::Status::Idle)),
            auto_update: update::auto_update(),
            embedded,
            ask: None,
        };
        if demo {
            // Made-up sample data for screenshots: nothing from this PC is shown.
            a.items = crate::demo::items();
            a.scanned = true;
            a.files_seen = 1_284_512;
            a.bytes_seen = 612 * 1024 * 1024 * 1024;
            a.scan_secs = 3.4;
            a.admin = true;
            a.drives = vec![
                Drive { root: "C:\\".into(), label: "Windows".into(), total: 1_000_000_000_000, free: 92_000_000_000 },
                Drive { root: "D:\\".into(), label: "Games".into(), total: 2_000_000_000_000, free: 610_000_000_000 },
            ];
            let d = a.dups();
            for (id, _) in &d.sets {
                if let Some(&k) = d.keeper.get(id) {
                    a.items[k].selected = false;
                }
            }
        } else {
            a.load_drives();
            if a.shot.is_some() {
                a.start_scan();
            } else if a.auto_update && !a.embedded {
                a.check_update();
            }
        }
        if updated {
            a.flash = Some((format!("Updated to SpaceMaster {}", update::VERSION), 0.0));
        }
        a
    }

    fn check_update(&self) {
        let up = self.up.clone();
        if matches!(*up.lock().unwrap_or_else(|e| e.into_inner()), update::Status::Checking | update::Status::Downloading(_)) {
            return;
        }
        std::thread::spawn(move || {
            update::check_and_download(&|s| *up.lock().unwrap_or_else(|e| e.into_inner()) = s);
        });
    }

    fn up_status(&self) -> update::Status {
        self.up.lock().map(|s| s.clone()).unwrap_or(update::Status::Idle)
    }

    fn load_drives(&mut self) {
        self.drives = win::fixed_drives()
            .into_iter()
            .filter_map(|root| {
                let (total, free) = win::disk_space(&root)?;
                let (label, _) = win::volume_info(&root);
                Some(Drive { label: if label.is_empty() { "Local Disk".into() } else { label }, root, total, free })
            })
            .collect();
    }

    fn start_scan(&mut self) {
        if self.scanning.is_some() || self.cleaning.is_some() {
            return;
        }
        if !self.drives.is_empty() && self.drives.iter().all(|d| self.skip.contains(&d.root.to_uppercase())) {
            self.flash = Some(("Every drive is set to Skip: tick at least one drive to scan.".into(), 0.0));
            return;
        }
        let skip = self.skip.clone();
        let prog = Arc::new(Progress::default());
        let (tx, rx) = mpsc::channel();
        let p = prog.clone();
        std::thread::spawn(move || {
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::scan(p, &skip)))
                .unwrap_or(ScanOutput { items: Vec::new(), files_seen: 0, bytes_seen: 0, seconds: 0.0, timing: "the scan hit a problem and stopped".into() });
            let _ = tx.send(out);
        });
        self.scanning = Some(Scanning { prog, rx, t0: Instant::now() });
        self.page = Page::Overview;
        self.review = None;
        self.done = None;
    }

    fn dups(&self) -> Dups {
        let sets = engine::dup_sets(&self.items);
        let mut keeper = HashMap::new();
        let mut set_of = HashMap::new();
        for (id, s) in &sets {
            let rule = self.keep_set.get(id).copied().unwrap_or(self.keep_all);
            keeper.insert(*id, engine::keeper(&self.items, s, rule));
            for &i in s {
                set_of.insert(i, *id);
            }
        }
        Dups { sets, keeper, set_of }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(s) = &self.scanning {
            if let Ok(out) = s.rx.try_recv() {
                self.items = out.items;
                self.files_seen = out.files_seen;
                self.bytes_seen = out.bytes_seen;
                self.scan_secs = out.seconds;
                self.scanned = true;
                self.scanning = None;
                self.keep_set.clear();
                self.load_drives();
                // A copy that is being kept never starts selected.
                let d = self.dups();
                for (id, _) in &d.sets {
                    if let Some(&k) = d.keeper.get(id) {
                        self.items[k].selected = false;
                    }
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
        if let Some(c) = &self.cleaning {
            if let Ok(res) = c.rx.try_recv() {
                let gained = (engine::total_free() - c.free_before).max(0);
                let gone: HashSet<usize> = c.cleaned.iter().copied().collect();
                let mut i = 0;
                self.items.retain(|_| {
                    let keep = !gone.contains(&i);
                    i += 1;
                    keep
                });
                self.keep_set.retain(|_, k| !matches!(k, Keep::Pick(_)));
                self.cleaning = None;
                self.review = None;
                self.done = Some(DoneState { res, gained });
                self.load_drives();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
            }
        }
    }

    fn apply(&mut self, acts: Vec<A>, d: &Dups) {
        for a in acts {
            match a {
                A::Toggle(i) => {
                    if self.items[i].selectable() {
                        self.items[i].selected = !self.items[i].selected;
                    }
                }
                A::Set(v, on) => {
                    for i in v {
                        if self.items[i].selectable() {
                            self.items[i].selected = on;
                        }
                    }
                }
                A::Nav(p) => {
                    self.page = p;
                    self.review = None;
                    self.done = None;
                }
                A::Scan => self.start_scan(),
                A::CancelScan => {
                    if let Some(s) = &self.scanning {
                        s.prog.cancel.store(true, Ordering::Relaxed);
                    }
                }
                A::Review(scope) => {
                    let scope: Option<HashSet<usize>> = scope.map(|v| v.into_iter().collect());
                    if self.items.iter().enumerate().any(|(i, it)| it.selected && scope.as_ref().map_or(true, |s| s.contains(&i))) {
                        self.review = Some(ReviewState::new(scope));
                    }
                }
                A::Back => {
                    // What was unticked on the review screen stays unticked in the lists.
                    if let Some(rv) = self.review.take() {
                        for i in rv.off {
                            self.items[i].selected = false;
                        }
                    }
                }
                A::ReviewToggle(i) => {
                    if let Some(rv) = &mut self.review {
                        if !rv.off.remove(&i) {
                            rv.off.insert(i);
                        }
                    }
                }
                A::ReviewSet(v, on) => {
                    if let Some(rv) = &mut self.review {
                        for i in v {
                            if on {
                                rv.off.remove(&i);
                            } else {
                                rv.off.insert(i);
                            }
                        }
                    }
                }
                A::Clean => self.start_clean(d),
                A::CloseDone => self.done = None,
                A::KeepSet(set, k) => {
                    self.keep_set.insert(set, k);
                    self.deselect_keepers();
                }
                A::KeepAll(k) => {
                    self.keep_all = k;
                    self.keep_set.clear();
                    self.deselect_keepers();
                }
                A::Fold(key) => {
                    if !self.folded.remove(&key) {
                        self.folded.insert(key);
                    }
                }
                A::Reveal(p) => win::reveal(&p),
                A::Admin => {
                    if self.embedded {
                        self.ask = Some(SuiteAsk::RestartAsAdmin);
                    } else if let Ok(exe) = std::env::current_exe() {
                        if win::shell_open("runas", &exe.to_string_lossy(), "") {
                            std::process::exit(0);
                        }
                    }
                }
                A::ToggleDrive(root) => {
                    if !self.skip.remove(&root) {
                        self.skip.insert(root);
                    }
                    if !self.demo {
                        update::set_skipped_drives(&self.skip);
                    }
                }
                A::CheckUpdate => self.check_update(),
                A::RestartUpdate => {
                    if self.cleaning.is_none() {
                        let args: Vec<String> = std::env::args().collect();
                        if update::apply_and_restart(&args) {
                            std::process::exit(0);
                        }
                        self.flash = Some(("Could not swap in the update here; it will be tried again next start.".into(), 0.0));
                    }
                }
                A::SetAuto(on) => {
                    self.auto_update = on;
                    update::set_auto_update(on);
                }
                A::OpenUrl(u) => {
                    win::shell_open("open", &u, "");
                }
                A::Extras(set) => {
                    let d = self.dups();
                    let sets: Vec<u32> = match set {
                        Some(s) => vec![s],
                        None => d.sets.iter().map(|(id, _)| *id).collect(),
                    };
                    for s in sets {
                        for i in d.bulk_extras_of(&self.items, s) {
                            self.items[i].selected = true;
                        }
                    }
                }
            }
        }
    }

    fn deselect_keepers(&mut self) {
        let d = self.dups();
        for (id, _) in &d.sets {
            if let Some(&k) = d.keeper.get(id) {
                self.items[k].selected = false;
            }
        }
    }

    fn start_clean(&mut self, d: &Dups) {
        let Some(rv) = &self.review else { return };
        let permanent = rv.permanent;
        let empty_bin = rv.empty_bin;
        let mut idx: Vec<usize> = (0..self.items.len()).filter(|&i| rv.cleans(&self.items, d, i)).collect();
        let unticked: Vec<usize> = (0..self.items.len()).filter(|&i| rv.listed(&self.items, d, i) && !rv.cleans(&self.items, d, i)).collect();
        update::set_setting("empty_bin", if empty_bin { "1" } else { "0" });
        for i in unticked {
            self.items[i].selected = false; // left out on the review screen: not cleaned, and no longer selected
        }
        idx.sort_by(|&a, &b| self.items[b].size.cmp(&self.items[a].size));
        if idx.is_empty() {
            return;
        }
        let sel: Vec<Item> = idx.iter().map(|&i| self.items[i].clone()).collect();
        let step = Arc::new(Mutex::new((0usize, String::new())));
        let (tx, rx) = mpsc::channel();
        let st = step.clone();
        let total = sel.len();
        let free_before = engine::total_free();
        std::thread::spawn(move || {
            let cancel = AtomicBool::new(false);
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine::clean(&sel, permanent, empty_bin, &|i, what| *st.lock().unwrap_or_else(|e| e.into_inner()) = (i, what.to_string()), &cancel)
            }))
            .unwrap_or_else(|_| CleanResult { log: vec!["Stopped early because of an unexpected problem. Nothing outside the selection was touched.".into()], ..Default::default() });
            let _ = tx.send(res);
        });
        self.cleaning = Some(Cleaning { rx, step, total, free_before, cleaned: idx });
    }
}

// ---------- widgets ----------
#[derive(Clone, Copy, PartialEq)]
enum B {
    Primary,
    Ghost,
    Chip(bool),
    Danger,
}

fn button(ui: &mut Ui, label: &str, icon: Option<&str>, kind: B, enabled: bool) -> egui::Response {
    let font = if matches!(kind, B::Chip(_)) { fsb(12.5) } else { fsb(14.0) };
    let h = if matches!(kind, B::Chip(_)) { 30.0 } else { 40.0 };
    let iw = if icon.is_some() { 22.0 } else { 0.0 };
    let pad = if matches!(kind, B::Chip(_)) { 26.0 } else { 36.0 };
    let w = text_w(ui, label, font.clone()) + iw + pad;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), if enabled { Sense::click() } else { Sense::hover() });
    let hov = enabled && resp.hovered();
    let p = ui.painter();
    let rr = Rounding::same(h / 2.0);
    let (bg, fg, stroke) = match kind {
        B::Primary => {
            if enabled {
                p.rect_filled(r.expand(if hov { 5.0 } else { 3.0 }), Rounding::same(h / 2.0 + 4.0), alpha(ACCENT, if hov { 0.22 } else { 0.12 }));
            }
            (if enabled { if hov { mix(ACCENT, Color32::WHITE, 0.15) } else { ACCENT } } else { alpha(ACCENT, 0.25) }, if enabled { ON_ACCENT } else { alpha(ON_ACCENT, 0.7) }, Stroke::NONE)
        }
        B::Danger => (if hov { mix(DANGER, Color32::WHITE, 0.12) } else { DANGER }, Color32::from_rgb(40, 6, 6), Stroke::NONE),
        B::Ghost => (if hov { CARD_HI } else { CARD }, if enabled { TEXT } else { DIM }, Stroke::new(1.0, if hov { alpha(ACCENT, 0.6) } else { LINE })),
        B::Chip(on) => {
            if on {
                (alpha(ACCENT, 0.16), ACCENT, Stroke::new(1.0, alpha(ACCENT, 0.55)))
            } else {
                (if hov { CARD_HI } else { Color32::TRANSPARENT }, if hov { TEXT } else { SUB }, Stroke::new(1.0, if hov { LINE } else { alpha(LINE, 0.7) }))
            }
        }
    };
    p.rect_filled(r, rr, bg);
    if stroke.width > 0.0 {
        p.rect_stroke(r, rr, stroke);
    }
    let mut x = r.left() + pad / 2.0;
    if let Some(ic) = icon {
        p.text(Pos2::new(x + 8.0, r.center().y + 1.0), Align2::CENTER_CENTER, ic, ficon(if matches!(kind, B::Chip(_)) { 12.0 } else { 14.0 }), fg);
        x += iw;
    }
    p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, label, font, fg);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// An icon (in the icon font) followed by text that wraps: icons inside normal text show as empty boxes.
fn icon_label(ui: &mut Ui, icon: &str, col: Color32, text: egui::RichText) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(egui::RichText::new(icon).font(ficon(13.0)).color(col));
        ui.label(text);
    });
}

fn icon_button(ui: &mut Ui, rect: Rect, id: egui::Id, icon: &str, tip: &str) -> bool {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, Rounding::same(8.0), alpha(ACCENT, 0.14));
    }
    p.text(rect.center(), Align2::CENTER_CENTER, icon, ficon(14.0), if resp.hovered() { ACCENT } else { MUTED });
    resp.clicked()
}

fn card(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui)) -> egui::Response {
    egui::Frame::none()
        .fill(fill)
        .rounding(Rounding::same(16.0))
        .stroke(Stroke::new(1.0, LINE))
        .inner_margin(egui::Margin::same(20.0))
        .show(ui, add)
        .response
}

fn age_bucket(ft: i64) -> &'static str {
    if ft <= 0 {
        return "Unknown date";
    }
    match win::days_old(ft) {
        0..=7 => "Changed in the last 7 days",
        8..=30 => "Changed in the last 30 days",
        31..=182 => "Changed in the last 6 months",
        183..=365 => "Changed in the last year",
        _ => "Not changed for over a year",
    }
}
fn age_rank(k: &str) -> u8 {
    match k {
        "Not changed for over a year" => 0,
        "Changed in the last year" => 1,
        "Changed in the last 6 months" => 2,
        "Changed in the last 30 days" => 3,
        "Changed in the last 7 days" => 4,
        _ => 5,
    }
}
fn safety_group(s: Safety) -> (&'static str, u8) {
    match s {
        Safety::Safe => ("Safe to remove: rebuilds by itself or no longer needed", 0),
        Safety::Optional => ("Optional: safe, but costs a rebuild or re-download", 1),
        Safety::Review => ("Your call: your own files, they go to the Recycle Bin", 2),
        Safety::Locked => ("Shown for information: SpaceMaster won't touch these", 3),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

// ---------- the frame ----------
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames == 2 || self.frames == 30 {
            win::style_own_window(bgr(PANEL), bgr(TEXT));
        }
        self.poll(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.cleaning.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose); // never abandon a clean-up half way
            self.flash = Some(("Please wait: SpaceMaster is finishing the clean-up.".into(), ctx.input(|i| i.time)));
        }
        if !self.embedded && ctx.input(|i| i.viewport().close_requested()) {
            if let Some(s) = &self.scanning {
                s.prog.cancel.store(true, Ordering::Relaxed);
            }
        }
        let d = self.dups();
        let mut acts: Vec<A> = Vec::new();

        egui::SidePanel::left("nav").exact_width(258.0).resizable(false).frame(egui::Frame::none().fill(PANEL)).show(ctx, |ui| {
            nav_panel(ui, self, &d, &mut acts);
        });
        let show_bar = self.scanned && self.review.is_none() && self.cleaning.is_none() && self.done.is_none() && self.scanning.is_none();
        if show_bar {
            egui::TopBottomPanel::bottom("bar").exact_height(86.0).frame(egui::Frame::none().fill(PANEL)).show(ctx, |ui| {
                action_bar(ui, self, &d, &mut acts);
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG)).show(ctx, |ui| {
            let full = ui.max_rect();
            dot_grid(ui.painter(), full);
            grad_rect(ui.painter(), Rect::from_min_size(full.min, Vec2::new(full.width(), 2.0)), alpha(ACCENT, 0.7), alpha(ACCENT2, 0.7), true);
            if let Some(c) = &self.cleaning {
                cleaning_page(ui, c);
            } else if let Some(dn) = &self.done {
                done_page(ui, dn, &mut acts);
            } else if self.review.is_some() {
                review_page(ui, self, &d, &mut acts);
            } else {
                if let update::Status::Ready(v) = self.up_status() {
                    update_banner(ui, &v, &mut acts);
                }
                match self.page {
                    Page::Overview => overview(ui, self, &d, &mut acts),
                    Page::Settings => settings_page(ui, self, &mut acts),
                    Page::Cat(Cat::Dupes) => {
                        let mut v = self.views.remove(&Cat::Dupes).unwrap_or_else(|| default_view(Cat::Dupes));
                        dupes_page(ui, &self.items, &d, self.keep_all, &self.keep_set, &mut v, &self.folded, self.scanned, &mut acts);
                        self.views.insert(Cat::Dupes, v);
                    }
                    Page::Cat(c) => {
                        let mut v = self.views.remove(&c).unwrap_or_else(|| default_view(c));
                        cat_page(ui, c, &self.items, &d, &mut v, &self.folded, self.scanned, &mut acts);
                        self.views.insert(c, v);
                    }
                }
            }
            if let Some((msg, t)) = &mut self.flash {
                let now = ui.input(|i| i.time);
                if *t == 0.0 {
                    *t = now.max(0.001);
                }
                if now - *t < 3.5 {
                    let r = Rect::from_center_size(Pos2::new(full.center().x, full.bottom() - 40.0), Vec2::new(text_w(ui, msg, fsb(14.0)) + 40.0, 40.0));
                    ui.painter().rect_filled(r, Rounding::same(20.0), CARD_HI);
                    ui.painter().rect_stroke(r, Rounding::same(20.0), Stroke::new(1.0, alpha(OPT, 0.6)));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, msg, fsb(14.0), OPT);
                    ui.ctx().request_repaint();
                }
            }
        });
        self.apply(acts, &d);
        self.shot_step(ctx);
    }
}

impl App {
    fn shot_step(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shot else { return };
        if !self.scanned {
            // `--page scanning`: a picture of the scan screen itself, taken while the drives are being walked
            if s.scan_shot && self.scanning.is_some() {
                s.frames += 1;
                if s.frames == 40 && !s.sent {
                    s.sent = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                }
                let file = s.file.clone();
                let mut done = false;
                ctx.input(|i| {
                    for e in &i.raw.events {
                        if let egui::Event::Screenshot { image, .. } = e {
                            let _ = save_png(&file, image.size[0] as u32, image.size[1] as u32, image.as_raw());
                            done = true;
                        }
                    }
                });
                if done {
                    if let Some(sc) = &self.scanning {
                        sc.prog.cancel.store(true, Ordering::Relaxed);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            return;
        }
        if s.frames == 0 {
            self.page = s.page;
            if let Page::Cat(c) = s.page {
                if let Some(g) = &s.group {
                    let v = self.views.entry(c).or_insert_with(|| default_view(c));
                    if g == "archives" {
                        v.tab = Tab::Archives;
                    }
                    let m = match g.as_str() {
                        "screenshots" => Some(Some(Media::Screenshot)),
                        "recordings" => Some(Some(Media::Recording)),
                        "videos" => Some(Some(Media::Video)),
                        "music" => Some(Some(Media::Music)),
                        "photos" => Some(Some(Media::Photo)),
                        _ => None,
                    };
                    if let Some(m) = m {
                        media_tab_view(v, m);
                    } else {
                        v.group = match g.as_str() {
                            "archives" => GroupBy::Extracted,
                            "folder" => GroupBy::Folder,
                            "type" => GroupBy::Type,
                            "age" => GroupBy::Age,
                            "safety" => GroupBy::Safety,
                            "smart" => GroupBy::Smart,
                            _ => GroupBy::None,
                        };
                    }
                }
            }
            let extras = s.extras;
            let review = s.review;
            let untick = s.untick;
            if s.tick_personal {
                // screenshot of the personal-files confirmation: tick two personal files by hand
                let pers: Vec<usize> = (0..self.items.len()).filter(|&i| is_personal(&self.items[i])).take(2).collect();
                for i in pers {
                    self.items[i].selected = true;
                }
            }
            if extras {
                let d = self.dups();
                self.apply(vec![A::Extras(None)], &d);
            }
            if review {
                let mut off = HashSet::new();
                if untick {
                    let sel: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].selected).collect();
                    off.extend(sel.iter().copied().filter(|&i| self.items[i].act == Act::Personal).take(1));
                    off.extend(sel.iter().copied().filter(|&i| self.items[i].act != Act::Personal).take(2));
                }
                self.review = Some({ let mut r = ReviewState::new(None); r.off = off; r });
            }
        }
        let s = self.shot.as_mut().expect("shot");
        s.frames += 1;
        if s.frames == 12 && !s.sent {
            s.sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        let file = s.file.clone();
        let mut done = false;
        ctx.input(|i| {
            for e in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = e {
                    let _ = save_png(&file, image.size[0] as u32, image.size[1] as u32, image.as_raw());
                    done = true;
                }
            }
        });
        if done {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) -> Option<()> {
    let f = std::fs::File::create(path).ok()?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().ok()?;
    wr.write_image_data(rgba).ok()?;
    Some(())
}

// ---------- navigation ----------
fn nav_panel(ui: &mut Ui, app: &App, d: &Dups, acts: &mut Vec<A>) {
    let full = ui.max_rect();
    let p = ui.painter().clone();
    p.line_segment([full.right_top(), full.right_bottom()], Stroke::new(1.0, LINE));
    // logo
    let lc = Pos2::new(full.left() + 40.0, full.top() + 44.0);
    glow(&p, lc, 34.0, ACCENT, 1.0);
    ring(&p, lc, 15.0, 3.5, 0.72, ACCENT, alpha(ACCENT2, 0.35));
    p.circle_filled(lc, 5.0, ACCENT2);
    p.text(Pos2::new(full.left() + 66.0, full.top() + 34.0), Align2::LEFT_CENTER, "SpaceMaster", fb(20.0), TEXT);
    p.text(Pos2::new(full.left() + 67.0, full.top() + 56.0), Align2::LEFT_CENTER, format!("SAFE DISK CLEANER  ·  {}", update::VERSION), fsb(9.5), alpha(ACCENT, 0.85));

    let mut y = full.top() + 96.0;
    let entries: Vec<(Page, &str, &str, String, String)> = std::iter::once((
        Page::Overview,
        "Overview",
        "\u{E80F}",
        if app.scanning.is_some() { "Scanning…".to_string() } else if app.scanned { "Summary".into() } else { "Start here".into() },
        String::new(),
    ))
    .chain(NAV.iter().map(|&c| {
        let (title, icon, _) = cat_info(c);
        let (n, size) = nav_stats(app, c, d);
        let sub = if !app.scanned {
            "Not scanned yet".to_string()
        } else if n == 0 {
            "Nothing found".into()
        } else if c == Cat::Dupes {
            plural(d.sets.len(), "set", "sets")
        } else {
            plural(n, "item", "items")
        };
        (Page::Cat(c), title, icon, sub, if size > 0 { size_str(size) } else { String::new() })
    }))
    .chain(std::iter::once((
        Page::Settings,
        "Settings",
        "\u{E713}",
        match app.up_status() {
            update::Status::Ready(v) => format!("Update {v} ready"),
            update::Status::Downloading(v) => format!("Downloading {v}…"),
            _ => format!("Version {}", update::VERSION),
        },
        String::new(),
    )))
    .collect();
    for (pg, title, icon, sub, size) in entries {
        let r = Rect::from_min_size(Pos2::new(full.left() + 12.0, y), Vec2::new(full.width() - 24.0, 52.0));
        let resp = ui.interact(r, ui.id().with(("nav", title)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = app.page == pg && app.review.is_none() && app.done.is_none();
        if on {
            p.rect_filled(r, Rounding::same(12.0), alpha(ACCENT, 0.10));
            p.rect_filled(Rect::from_min_size(Pos2::new(r.left(), r.top() + 14.0), Vec2::new(3.0, 24.0)), Rounding::same(2.0), ACCENT);
        } else if resp.hovered() {
            p.rect_filled(r, Rounding::same(12.0), CARD);
        }
        let col = if on { ACCENT } else { MUTED };
        p.text(Pos2::new(r.left() + 24.0, r.center().y + 1.0), Align2::CENTER_CENTER, icon, ficon(16.0), col);
        p.text(Pos2::new(r.left() + 46.0, r.top() + 17.0), Align2::LEFT_CENTER, title, fsb(14.0), if on { TEXT } else { SUB });
        p.text(Pos2::new(r.left() + 46.0, r.top() + 36.0), Align2::LEFT_CENTER, &sub, f(11.5), if on { MUTED } else { DIM });
        if !size.is_empty() {
            p.text(Pos2::new(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, &size, fsb(12.5), if on { ACCENT } else { MUTED });
        }
        if resp.clicked() {
            acts.push(A::Nav(pg));
        }
        y += 54.0;
        if pg == Page::Settings && matches!(app.up_status(), update::Status::Ready(_)) {
            p.circle_filled(Pos2::new(r.right() - 14.0, r.center().y), 4.5, ACCENT);
        }
        if pg == Page::Overview || pg == Page::Cat(Cat::Leftovers) {
            p.line_segment([Pos2::new(r.left() + 10.0, y + 3.0), Pos2::new(r.right() - 10.0, y + 3.0)], Stroke::new(1.0, alpha(LINE, 0.8)));
            y += 8.0;
        }
    }
    // mode
    let b = Rect::from_min_size(Pos2::new(full.left() + 12.0, full.bottom() - 70.0), Vec2::new(full.width() - 24.0, 56.0));
    p.rect_filled(b, Rounding::same(12.0), CARD);
    let (dot, txt, sub) = if app.admin { (SAFE, "Administrator mode", "Windows items unlocked") } else { (OPT, "Standard mode", "Some Windows items need admin") };
    p.circle_filled(Pos2::new(b.left() + 18.0, b.top() + 19.0), 4.0, dot);
    p.text(Pos2::new(b.left() + 30.0, b.top() + 19.0), Align2::LEFT_CENTER, txt, fsb(12.5), TEXT);
    p.text(Pos2::new(b.left() + 30.0, b.top() + 38.0), Align2::LEFT_CENTER, sub, f(11.0), DIM);
    if !app.admin {
        let br = Rect::from_min_size(Pos2::new(b.right() - 40.0, b.top() + 12.0), Vec2::new(32.0, 32.0));
        if icon_button(ui, br, ui.id().with("admin"), "\u{EA18}", "Restart as administrator to unlock the Windows items") {
            acts.push(A::Admin);
        }
    }
}

/// (item count, removable size) for a navigation entry.
fn nav_stats(app: &App, c: Cat, d: &Dups) -> (usize, i64) {
    if c == Cat::Dupes {
        let n: usize = d.sets.iter().map(|(_, s)| s.len()).sum();
        let size: i64 = d.sets.iter().map(|(id, _)| d.reclaim(&app.items, *id)).sum();
        return (n, size);
    }
    let l: Vec<&Item> = app.items.iter().filter(|i| on_page(i, c)).collect();
    (l.len(), l.iter().filter(|i| i.selectable() && !i.needs_admin_only).map(|i| i.size).sum())
}

// ---------- bottom action bar ----------
/// (count, size, size per outcome) of the items `pick` accepts.
fn sel_totals(items: &[Item], permanent: bool, pick: &dyn Fn(usize) -> bool) -> (usize, i64, Vec<(Outcome, i64, usize)>) {
    let mut by: HashMap<Outcome, (i64, usize)> = HashMap::new();
    let (mut n, mut size) = (0, 0);
    for (i, it) in items.iter().enumerate() {
        if !pick(i) {
            continue;
        }
        n += 1;
        size += it.size;
        let e = by.entry(it.outcome(permanent)).or_default();
        e.0 += it.size;
        e.1 += 1;
    }
    let mut v: Vec<(Outcome, i64, usize)> = by.into_iter().map(|(o, (s, c))| (o, s, c)).collect();
    v.sort_by_key(|x| x.0);
    (n, size, v)
}

fn action_bar(ui: &mut Ui, app: &App, d: &Dups, acts: &mut Vec<A>) {
    let full = ui.max_rect();
    let p = ui.painter().clone();
    p.line_segment([full.left_top(), full.right_top()], Stroke::new(1.0, LINE));
    let (n, size, by) = sel_totals(&app.items, false, &|i| app.items[i].selected && !d.is_keeper(i));
    let x0 = full.left() + 28.0;
    if n == 0 {
        p.text(Pos2::new(x0, full.top() + 32.0), Align2::LEFT_CENTER, "Nothing selected", fsb(18.0), TEXT);
        p.text(Pos2::new(x0, full.top() + 56.0), Align2::LEFT_CENTER, "Tick items in any section to clean them. Nothing happens until you confirm.", f(12.5), MUTED);
    } else {
        p.text(Pos2::new(x0, full.top() + 28.0), Align2::LEFT_CENTER, format!("{}  ·  {}", plural(n, "item selected", "items selected"), size_str(size)), fsb(18.0), TEXT);
        // proportional bar by outcome
        let bar = Rect::from_min_size(Pos2::new(x0, full.top() + 48.0), Vec2::new(300.0, 6.0));
        p.rect_filled(bar, Rounding::same(3.0), CARD_HI);
        let mut x = bar.left();
        for (o, s, _) in &by {
            let w = bar.width() * (*s as f32 / size.max(1) as f32);
            if w > 0.5 {
                p.rect_filled(Rect::from_min_size(Pos2::new(x, bar.top()), Vec2::new(w, 6.0)), Rounding::same(3.0), outcome_color(*o));
            }
            x += w;
        }
        let legend: Vec<String> = by.iter().map(|(o, s, _)| format!("{} {}", outcome_legend(*o), size_str(*s))).collect();
        text_line(ui, &p, Pos2::new(x0, full.top() + 68.0), Align2::LEFT_CENTER, &format!("{}   ·   nothing happens until you confirm", legend.join("   ·   ")), f(12.0), MUTED, (full.width() - 620.0).max(220.0));
    }
    let r = Rect::from_min_max(Pos2::new(full.right() - 760.0, full.top()), Pos2::new(full.right() - 24.0, full.bottom()));
    ui.allocate_ui_at_rect(r, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            match app.page {
                Page::Cat(c) => {
                    // what is ticked on this page / tab, exactly as it is shown
                    let shown: Vec<usize> = if c == Cat::Dupes {
                        d.set_of.keys().copied().collect()
                    } else {
                        let v = app.views.get(&c).cloned().unwrap_or_else(|| default_view(c));
                        page_items(&app.items, c, &v)
                    };
                    let here: Vec<usize> = shown.iter().copied().filter(|&i| app.items[i].selected && !d.is_keeper(i)).collect();
                    let here_size: i64 = here.iter().map(|&i| app.items[i].size).sum();
                    let where_ = if matches!(c, Cat::Media | Cat::Downloads) { "this tab" } else { "this page" };
                    if button(ui, &format!("Clean {where_}  ·  {}", size_str(here_size)), Some("\u{E72A}"), B::Primary, !here.is_empty())
                        .on_hover_text(format!("Opens the final check with only the {} ticked {} you're looking at", plural(here.len(), "item", "items"), where_))
                        .clicked()
                    {
                        acts.push(A::Review(Some(here.clone())));
                    }
                    if button(ui, &format!("Review everything  ·  {}", n), None, B::Ghost, n > 0).on_hover_text("Opens the final check with everything you ticked, on every page").clicked() {
                        acts.push(A::Review(None));
                    }
                    if c != Cat::Dupes {
                        let safe: Vec<usize> = shown.iter().copied().filter(|&i| app.items[i].safety == Safety::Safe).collect();
                        if !safe.is_empty() && button(ui, "Select safe only", None, B::Ghost, true).on_hover_text("Ticks only the items marked SAFE here and unticks the rest").clicked() {
                            acts.push(A::Set(shown.clone(), false));
                            acts.push(A::Set(safe, true));
                        }
                    }
                }
                _ => {
                    if button(ui, "Review & clean", Some("\u{E72A}"), B::Primary, n > 0).clicked() {
                        acts.push(A::Review(None));
                    }
                }
            }
        });
    });
}

fn outcome_legend(o: Outcome) -> &'static str {
    match o {
        Outcome::Rebuilds => "Deleted (rebuilds)",
        Outcome::Windows => "Windows cleanup",
        Outcome::Compress => "Compressed",
        Outcome::Recycle => "Recycle Bin",
        Outcome::Permanent => "Deleted for good",
        Outcome::Nothing => "Untouched",
    }
}

// ---------- overview ----------
fn overview(ui: &mut Ui, app: &App, d: &Dups, acts: &mut Vec<A>) {
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        ui.add_space(30.0);
        egui::Frame::none().inner_margin(egui::Margin::symmetric(36.0, 0.0)).show(ui, |ui| {
            if let Some(s) = &app.scanning {
                scan_progress(ui, s, acts);
            } else {
                hero(ui, app, d, acts);
            }
            ui.add_space(22.0);
            if !app.scanned && app.scanning.is_none() {
                how_it_works(ui);
                ui.add_space(22.0);
            }
            if app.scanned && app.scanning.is_none() {
                tiles(ui, app, d, acts);
                ui.add_space(22.0);
            }
            drives(ui, app, acts);
            ui.add_space(22.0);
            never_box(ui);
            ui.add_space(30.0);
        });
    });
}

fn hero(ui: &mut Ui, app: &App, d: &Dups, acts: &mut Vec<A>) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 250.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(r, Rounding::same(22.0), CARD);
    p.rect_stroke(r, Rounding::same(22.0), Stroke::new(1.0, LINE));
    let rc = Pos2::new(r.right() - 150.0, r.center().y);
    let pc = p.with_clip_rect(r.shrink(1.0));
    glow(&pc, rc, 190.0, ACCENT2, 1.0);
    glow(&pc, Pos2::new(r.left() + 40.0, r.top()), 260.0, ACCENT, 0.45);
    let (safe, more, admin_items) = overview_numbers(app);
    let (title, sub) = if !app.scanned {
        (
            "Free up space, safely.".to_string(),
            "SpaceMaster scans every drive, finds caches, finished installers, duplicates and leftovers, and explains each one. Only pure junk is pre-selected; your files are always your call.".to_string(),
        )
    } else if safe > 0 {
        (
            format!("{} can go right now", size_str(safe)),
            format!(
                "Checked {} files ({}) in {:.1} s. The safe items are already ticked; open any section to see exactly what they are.{}",
                fmt_n(app.files_seen),
                size_str(app.bytes_seen),
                app.scan_secs,
                if admin_items > 0 { format!(" {} more Windows items unlock as administrator.", admin_items) } else { String::new() }
            ),
        )
    } else {
        ("Scan complete".to_string(), format!("Checked {} files ({}) in {:.1} s. No pure junk right now; see the sections for things you can decide on.", fmt_n(app.files_seen), size_str(app.bytes_seen), app.scan_secs))
    };
    p.text(Pos2::new(r.left() + 36.0, r.top() + 48.0), Align2::LEFT_CENTER, if app.scanned { "SCAN RESULT" } else { "READY" }, fsb(11.0), ACCENT);
    p.text(Pos2::new(r.left() + 36.0, r.top() + 86.0), Align2::LEFT_CENTER, &title, fb(34.0), TEXT);
    let mut job = egui::text::LayoutJob::single_section(sub, egui::TextFormat { font_id: f(14.5), color: SUB, ..Default::default() });
    job.wrap.max_width = (r.width() - 380.0).max(300.0);
    let g = ui.fonts(|f| f.layout_job(job));
    p.galley(Pos2::new(r.left() + 36.0, r.top() + 112.0), g, SUB);
    // ring: selected share of what can be removed
    let (_, sel_size, _) = sel_totals(&app.items, false, &|i| app.items[i].selected && !d.is_keeper(i));
    let total = safe + more;
    let frac = if total > 0 { sel_size as f32 / total as f32 } else { 0.0 };
    ring(&p, rc, 78.0, 10.0, if app.scanned { frac.max(0.02) } else { 0.0 }, ACCENT, alpha(LINE, 0.9));
    ring(&p, rc, 60.0, 3.0, if app.scanned { 1.0 } else { 0.0 }, alpha(ACCENT2, 0.5), Color32::TRANSPARENT);
    if app.scanned {
        p.text(rc + Vec2::new(0.0, -8.0), Align2::CENTER_CENTER, size_str(sel_size), fb(22.0), TEXT);
        p.text(rc + Vec2::new(0.0, 16.0), Align2::CENTER_CENTER, "selected", f(12.0), MUTED);
    } else {
        p.text(rc, Align2::CENTER_CENTER, "\u{E721}", ficon(40.0), alpha(ACCENT, 0.9));
    }
    let br = Rect::from_min_size(Pos2::new(r.left() + 36.0, r.bottom() - 70.0), Vec2::new(r.width() - 360.0, 44.0));
    ui.allocate_ui_at_rect(br, |ui| {
        ui.horizontal(|ui| {
            if app.scanned {
                if button(ui, "Review & clean", Some("\u{E72A}"), B::Primary, app.items.iter().any(|i| i.selected)).clicked() {
                    acts.push(A::Review(None));
                }
                if button(ui, "Scan again", Some("\u{E72C}"), B::Ghost, true).clicked() {
                    acts.push(A::Scan);
                }
            } else if button(ui, "Scan my PC", Some("\u{E721}"), B::Primary, true).clicked() {
                acts.push(A::Scan);
            }
            if !app.admin && button(ui, "Restart as administrator", Some("\u{EA18}"), B::Ghost, true).on_hover_text("Unlocks Windows Update leftovers, system crash dumps and the component store cleanup").clicked() {
                acts.push(A::Admin);
            }
        });
    });
}

fn fmt_n(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// (safe-to-remove size, other removable size, items that need admin)
fn overview_numbers(app: &App) -> (i64, i64, usize) {
    let (mut safe, mut more, mut admin) = (0, 0, 0);
    for it in &app.items {
        if it.needs_admin_only {
            admin += 1;
            continue;
        }
        if !it.selectable() {
            continue;
        }
        if it.safety == Safety::Safe {
            safe += it.size;
        } else {
            more += it.size;
        }
    }
    (safe, more, admin)
}

fn scan_progress(ui: &mut Ui, s: &Scanning, acts: &mut Vec<A>) {
    let drives = s.prog.drives.lock().map(|d| d.clone()).unwrap_or_default();
    let w = ui.available_width();
    let bars_h = 64.0 * drives.len().max(1) as f32 + 80.0;
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 250.0 + bars_h + 64.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(r, Rounding::same(22.0), CARD);
    p.rect_stroke(r, Rounding::same(22.0), Stroke::new(1.0, LINE));
    let t = ui.input(|i| i.time);
    let c = Pos2::new(r.left() + 140.0, r.top() + 125.0);
    glow(&p.with_clip_rect(r.shrink(1.0)), c, 180.0, ACCENT, 0.9);
    ring(&p, c, 82.0, 3.0, 1.0, alpha(LINE, 0.9), Color32::TRANSPARENT);
    spinner_arc(&p, c, 82.0, 6.0, t, ACCENT);
    spinner_arc(&p, c, 66.0, 3.0, -t * 0.7 + 2.0, ACCENT2);
    let files = s.prog.files.load(Ordering::Relaxed);
    let bytes = s.prog.bytes.load(Ordering::Relaxed);
    p.text(c + Vec2::new(0.0, -10.0), Align2::CENTER_CENTER, fmt_n(files), fb(24.0), TEXT);
    p.text(c + Vec2::new(0.0, 16.0), Align2::CENTER_CENTER, "files checked", f(12.0), MUTED);
    let x = r.left() + 270.0;
    p.text(Pos2::new(x, r.top() + 50.0), Align2::LEFT_CENTER, "SCANNING  ·  READ-ONLY, NOTHING IS CHANGED", fsb(11.0), ACCENT);
    p.text(Pos2::new(x, r.top() + 84.0), Align2::LEFT_CENTER, s.prog.phase(), fb(26.0), TEXT);
    p.text(Pos2::new(x, r.top() + 120.0), Align2::LEFT_CENTER, format!("{} looked at  ·  {:.0} s", size_str(bytes), s.t0.elapsed().as_secs_f64()), f(14.0), SUB);
    let cur = s.prog.current();
    let sp = short_path(ui, &cur, f(12.0), r.right() - x - 40.0);
    text_line(ui, &p, Pos2::new(x, r.top() + 148.0), Align2::LEFT_CENTER, &sp, f(12.0), DIM, r.right() - x - 40.0);
    p.text(Pos2::new(x, r.top() + 184.0), Align2::LEFT_CENTER, "Windows, Program Files and system folders are skipped. Nothing is deleted until you say so.", f(12.5), MUTED);
    // one real bar per drive: fills as that drive's files are looked at, turns green when its last folder is done
    let bx = r.left() + 36.0;
    let bw = r.width() - 72.0;
    let mut y = r.top() + 248.0;
    for (root, used) in &drives {
        let di = crate::scan::drive_index(root);
        let seen = s.prog.drive_seen[di].load(Ordering::Relaxed);
        let done = s.prog.drive_done[di].load(Ordering::Relaxed);
        let frac = if done { 1.0 } else { (seen as f32 / (*used).max(1) as f32).clamp(0.02, 0.97) };
        let (label, _) = win::volume_info(root);
        let name = format!("{} ({})", if label.is_empty() { "Local Disk" } else { &label }, root.trim_end_matches('\\'));
        p.text(Pos2::new(bx, y), Align2::LEFT_CENTER, &name, fsb(14.0), TEXT);
        let right = if done { format!("Done  ·  {} looked at", size_str(seen)) } else { format!("{} of {} in use", size_str(seen), size_str(*used)) };
        p.text(Pos2::new(bx + bw, y), Align2::RIGHT_CENTER, right, f(12.5), if done { SAFE } else { MUTED });
        let bar = Rect::from_min_size(Pos2::new(bx, y + 16.0), Vec2::new(bw, 12.0));
        p.rect_filled(bar, Rounding::same(6.0), Color32::from_rgb(10, 13, 20));
        p.rect_stroke(bar, Rounding::same(6.0), Stroke::new(1.0, LINE));
        let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, bar.height()));
        let col = if done { SAFE } else { ACCENT };
        p.rect_filled(fill.expand(2.0), Rounding::same(8.0), alpha(col, 0.12));
        p.rect_filled(fill, Rounding::same(6.0), col);
        if !done {
            // a light sweep running along the filled part, so you can see it working
            let pc = p.with_clip_rect(fill);
            let sweep = ((t * 0.9) % 1.4) as f32 / 1.4;
            let sx = fill.left() + (fill.width() + 120.0) * sweep - 120.0;
            grad_rect(&pc, Rect::from_min_size(Pos2::new(sx, fill.top()), Vec2::new(60.0, fill.height())), alpha(Color32::WHITE, 0.0), alpha(Color32::WHITE, 0.35), true);
            grad_rect(&pc, Rect::from_min_size(Pos2::new(sx + 60.0, fill.top()), Vec2::new(60.0, fill.height())), alpha(Color32::WHITE, 0.35), alpha(Color32::WHITE, 0.0), true);
        } else {
            p.text(Pos2::new(fill.right() - 12.0, bar.center().y), Align2::CENTER_CENTER, "\u{E73E}", ficon(9.0), ON_ACCENT);
        }
        y += 64.0;
    }
    // after the drives: measuring caches and checking duplicates (no fixed length, so a moving bar)
    let walk_done = s.prog.walk_done.load(Ordering::Relaxed);
    p.text(Pos2::new(bx, y), Align2::LEFT_CENTER, "Measuring caches and checking for identical copies", fsb(14.0), if walk_done { TEXT } else { MUTED });
    p.text(Pos2::new(bx + bw, y), Align2::RIGHT_CENTER, if walk_done { "working…" } else { "starts when the drives are done" }, f(12.5), MUTED);
    let bar = Rect::from_min_size(Pos2::new(bx, y + 16.0), Vec2::new(bw, 12.0));
    p.rect_filled(bar, Rounding::same(6.0), Color32::from_rgb(10, 13, 20));
    p.rect_stroke(bar, Rounding::same(6.0), Stroke::new(1.0, LINE));
    if walk_done {
        let pc = p.with_clip_rect(bar);
        let k = ((t * 0.8).sin() * 0.5 + 0.5) as f32;
        let seg_w = bar.width() * 0.28;
        let sx = bar.left() + (bar.width() - seg_w) * k;
        let seg = Rect::from_min_size(Pos2::new(sx, bar.top()), Vec2::new(seg_w, bar.height()));
        pc.rect_filled(seg, Rounding::same(6.0), ACCENT2);
        pc.rect_filled(seg.expand(3.0), Rounding::same(8.0), alpha(ACCENT2, 0.15));
    }
    // last, so the page carries on below the card (placing a widget moves the layout cursor)
    let br = Rect::from_min_size(Pos2::new(bx, r.bottom() - 58.0), Vec2::new(300.0, 44.0));
    ui.allocate_ui_at_rect(br, |ui| {
        if button(ui, "Stop scan", Some("\u{E711}"), B::Ghost, true).clicked() {
            acts.push(A::CancelScan);
        }
    });
    ui.ctx().request_repaint();
}

fn tiles(ui: &mut Ui, app: &App, d: &Dups, acts: &mut Vec<A>) {
    ui.label(egui::RichText::new("WHAT WAS FOUND").font(fsb(11.0)).color(MUTED));
    ui.add_space(4.0);
    let w = ui.available_width();
    let cols = 3.0;
    let gap = 14.0;
    let tw = (w - gap * (cols - 1.0)) / cols;
    let th = 118.0;
    let rows = (NAV.len() as f32 / cols).ceil();
    let (area, _) = ui.allocate_exact_size(Vec2::new(w, th * rows + gap * (rows - 1.0)), Sense::hover());
    let p = ui.painter().clone();
    for (k, &c) in NAV.iter().enumerate() {
        let col = (k % 3) as f32;
        let row = (k / 3) as f32;
        let r = Rect::from_min_size(Pos2::new(area.left() + col * (tw + gap), area.top() + row * (th + gap)), Vec2::new(tw, th));
        let resp = ui.interact(r, ui.id().with(("tile", k)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let (title, icon, _) = cat_info(c);
        let (n, size) = nav_stats(app, c, d);
        let sel: i64 = if c == Cat::Dupes {
            app.items.iter().enumerate().filter(|(i, it)| it.selected && d.set_of.contains_key(i) && !d.is_keeper(*i)).map(|(_, it)| it.size).sum()
        } else {
            app.items.iter().filter(|i| on_page(i, c) && i.selected).map(|i| i.size).sum()
        };
        let hov = resp.hovered();
        p.rect_filled(r, Rounding::same(16.0), if hov { CARD_HI } else { CARD });
        p.rect_stroke(r, Rounding::same(16.0), Stroke::new(1.0, if hov { alpha(ACCENT, 0.5) } else { LINE }));
        let ic = Rect::from_min_size(r.min + Vec2::new(16.0, 16.0), Vec2::splat(34.0));
        p.rect_filled(ic, Rounding::same(10.0), alpha(ACCENT, 0.10));
        p.text(ic.center(), Align2::CENTER_CENTER, icon, ficon(16.0), ACCENT);
        p.text(Pos2::new(ic.right() + 12.0, ic.center().y), Align2::LEFT_CENTER, title, fsb(14.0), TEXT);
        p.text(Pos2::new(r.left() + 18.0, r.top() + 78.0), Align2::LEFT_CENTER, if size > 0 { size_str(size) } else { "—".into() }, fb(22.0), if size > 0 { TEXT } else { DIM });
        let sub = if n == 0 {
            "Nothing found".to_string()
        } else if sel > 0 {
            format!("{} selected", size_str(sel))
        } else if c == Cat::Dupes {
            format!("{} · nothing selected", plural(d.sets.len(), "set", "sets"))
        } else {
            format!("{} · nothing selected", plural(n, "item", "items"))
        };
        p.text(Pos2::new(r.left() + 18.0, r.top() + 102.0), Align2::LEFT_CENTER, sub, f(12.0), if sel > 0 { SAFE } else { MUTED });
        if resp.clicked() {
            acts.push(A::Nav(Page::Cat(c)));
        }
    }
}

/// Three plain steps, shown before the first scan.
fn how_it_works(ui: &mut Ui) {
    ui.label(egui::RichText::new("HOW IT WORKS").font(fsb(11.0)).color(MUTED));
    ui.add_space(4.0);
    let w = ui.available_width();
    let gap = 14.0;
    let tw = (w - gap * 2.0) / 3.0;
    let (area, _) = ui.allocate_exact_size(Vec2::new(w, 96.0), Sense::hover());
    let p = ui.painter().clone();
    let steps = [
        ("1", "Scan", "SpaceMaster looks through your drives. It only reads; nothing is changed."),
        ("2", "Look and tick", "Each section explains what it found. Pure junk is ticked for you; your own files never are."),
        ("3", "Check and clean", "A final list shows every item and what happens to it. Nothing is deleted until you press Clean."),
    ];
    for (k, (n, title, text)) in steps.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(area.left() + k as f32 * (tw + gap), area.top()), Vec2::new(tw, 96.0));
        p.rect_filled(r, Rounding::same(16.0), CARD);
        p.rect_stroke(r, Rounding::same(16.0), Stroke::new(1.0, LINE));
        let c = Pos2::new(r.left() + 30.0, r.top() + 30.0);
        p.circle_filled(c, 15.0, alpha(ACCENT, 0.15));
        p.text(c, Align2::CENTER_CENTER, *n, fb(15.0), ACCENT);
        p.text(Pos2::new(r.left() + 56.0, r.top() + 30.0), Align2::LEFT_CENTER, *title, fsb(15.0), TEXT);
        let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat { font_id: f(12.5), color: SUB, ..Default::default() });
        job.wrap.max_width = r.width() - 36.0;
        let g = ui.fonts(|f| f.layout_job(job));
        p.galley(Pos2::new(r.left() + 18.0, r.top() + 54.0), g, SUB);
    }
}

fn drives(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    let skipped = app.drives.iter().filter(|d| app.skip.contains(&d.root.to_uppercase())).count();
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("YOUR DRIVES").font(fsb(11.0)).color(MUTED));
        ui.label(
            egui::RichText::new(if app.drives.len() > 1 {
                "·  click a drive to include it in the scan or skip it"
            } else {
                "·  click the drive to include it in the scan or skip it"
            })
            .font(f(11.5))
            .color(DIM),
        );
    });
    if skipped > 0 {
        ui.label(
            egui::RichText::new(format!(
                "{} skipped: SpaceMaster won't look for large files, duplicates, downloads or leftovers there. Known caches (browsers, Windows, pip…) are always checked.",
                plural(skipped, "drive", "drives")
            ))
            .font(f(12.0))
            .color(OPT),
        );
    }
    ui.add_space(4.0);
    let w = ui.available_width();
    let n = app.drives.len().max(1) as f32;
    let per_row = n.min(3.0);
    let gap = 14.0;
    let dw = (w - gap * (per_row - 1.0)) / per_row;
    let rows = (n / per_row).ceil();
    let (area, _) = ui.allocate_exact_size(Vec2::new(w, rows * 104.0 + (rows - 1.0) * gap), Sense::hover());
    let p = ui.painter().clone();
    for (k, dr) in app.drives.iter().enumerate() {
        let col = (k as f32) % per_row;
        let row = ((k as f32) / per_row).floor();
        let r = Rect::from_min_size(Pos2::new(area.left() + col * (dw + gap), area.top() + row * (104.0 + gap)), Vec2::new(dw, 104.0));
        let on = !app.skip.contains(&dr.root.to_uppercase());
        let can_toggle = app.scanning.is_none() && app.cleaning.is_none();
        let resp = ui.interact(r, ui.id().with(("drive", k)), if can_toggle { Sense::click() } else { Sense::hover() });
        let resp = if can_toggle {
            resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(if on { "Click to skip this drive in the next scan" } else { "Click to scan this drive again" })
        } else {
            resp
        };
        let hov = resp.hovered() && can_toggle;
        p.rect_filled(r, Rounding::same(16.0), if hov { CARD_HI } else { CARD });
        p.rect_stroke(r, Rounding::same(16.0), Stroke::new(1.0, if !on { alpha(LINE, 0.6) } else if hov { alpha(ACCENT, 0.6) } else { LINE }));
        let used = 1.0 - dr.free as f32 / dr.total.max(1) as f32;
        let col_c = if !on { DIM } else if used > 0.9 { DANGER } else if used > 0.75 { OPT } else { ACCENT };
        let c = Pos2::new(r.left() + 52.0, r.center().y);
        ring(&p, c, 30.0, 6.0, used, col_c, alpha(LINE, 0.9));
        p.text(c, Align2::CENTER_CENTER, format!("{:.0}%", used * 100.0), fsb(13.0), if on { TEXT } else { MUTED });
        let tc = if on { TEXT } else { MUTED };
        p.text(Pos2::new(r.left() + 100.0, r.top() + 36.0), Align2::LEFT_CENTER, format!("{} ({})", dr.label, dr.root.trim_end_matches('\\')), fsb(14.5), tc);
        p.text(Pos2::new(r.left() + 100.0, r.top() + 60.0), Align2::LEFT_CENTER, format!("{} free of {}", size_str(dr.free as i64), size_str(dr.total as i64)), f(13.0), if on { SUB } else { DIM });
        if !on {
            p.text(Pos2::new(r.left() + 100.0, r.top() + 80.0), Align2::LEFT_CENTER, "Skipped in the next scan", f(11.5), OPT);
        } else if used > 0.9 {
            p.text(Pos2::new(r.left() + 100.0, r.top() + 80.0), Align2::LEFT_CENTER, "Almost full: Windows slows down below 10% free", f(11.5), DANGER);
        }
        // the toggle in the corner
        let tick = Pos2::new(r.right() - 26.0, r.top() + 26.0);
        check_box(&p, tick, on, true, hov);
        p.text(Pos2::new(tick.x - 18.0, tick.y), Align2::RIGHT_CENTER, if on { "Scan" } else { "Skip" }, fsb(11.5), if on { ACCENT } else { OPT });
        if resp.clicked() {
            acts.push(A::ToggleDrive(dr.root.to_uppercase()));
        }
    }
}

fn never_box(ui: &mut Ui) {
    card(ui, CARD, |ui| {
        ui.set_width(ui.available_width());
        icon_label(ui, "\u{E83D}", ACCENT, egui::RichText::new("What SpaceMaster will never do").font(fsb(15.0)).color(TEXT));
        ui.add_space(6.0);
        let lines = [
            "Touch Windows system files, System32, WinSxS, drivers or the Windows Installer cache",
            "Delete programs, games, saves, AI models, ComfyUI outputs or your AI conversations",
            "Follow shortcuts or links into other folders, or force-delete a file that is in use",
            "Delete anything without showing you the full list first and waiting for your OK",
            "Delete your own files outright: they go to the Recycle Bin unless you choose otherwise",
        ];
        for l in lines {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("\u{E73E}").font(ficon(12.0)).color(SAFE));
                ui.label(egui::RichText::new(l).font(f(13.5)).color(SUB));
            });
        }
    });
}

// ---------- list pages ----------
const ROW_H: f32 = 74.0;

enum Row {
    Header { key: String, title: String, sub: String, size: i64, members: Vec<usize>, open: bool, color: Color32 },
    Item(usize, bool),
}

fn search_hit(it: &Item, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let q = q.to_lowercase();
    it.title.to_lowercase().contains(&q) || it.kind.to_lowercase().contains(&q) || it.note.to_lowercase().contains(&q) || it.paths.iter().any(|p| p.to_lowercase().contains(&q))
}

fn sort_items(items: &[Item], v: &mut Vec<usize>, view: &View) {
    v.sort_by(|&a, &b| {
        let (x, y) = (&items[a], &items[b]);
        let o = match view.sort {
            SortKey::Size => x.size.cmp(&y.size),
            SortKey::Date => x.write.cmp(&y.write),
            SortKey::Name => x.title.to_lowercase().cmp(&y.title.to_lowercase()),
            SortKey::Folder => x.folder().to_lowercase().cmp(&y.folder().to_lowercase()).then(y.size.cmp(&x.size)),
            SortKey::Type => x.kind.cmp(&y.kind).then(y.size.cmp(&x.size)),
        };
        let o = if view.desc { o.reverse() } else { o };
        o.then(x.selectable().cmp(&y.selectable()).reverse())
    });
}

fn page_header(ui: &mut Ui, c: Cat) {
    let (title, icon, sub) = cat_info(c);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icon).font(ficon(22.0)).color(ACCENT));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(title).font(fb(26.0)).color(TEXT));
    });
    ui.add_space(2.0);
    ui.label(egui::RichText::new(sub).font(f(13.5)).color(SUB));
    ui.add_space(10.0);
}

fn toolbar(ui: &mut Ui, c: Cat, view: &mut View, items: &[Item]) {
    ui.horizontal(|ui| {
        // search
        let (r, _) = ui.allocate_exact_size(Vec2::new(250.0, 34.0), Sense::hover());
        ui.painter().rect_filled(r, Rounding::same(17.0), Color32::from_rgb(10, 13, 20));
        ui.painter().rect_stroke(r, Rounding::same(17.0), Stroke::new(1.0, LINE));
        ui.painter().text(Pos2::new(r.left() + 16.0, r.center().y + 1.0), Align2::CENTER_CENTER, "\u{E721}", ficon(12.0), MUTED);
        let te = egui::TextEdit::singleline(&mut view.search).hint_text("Search names, folders, types").frame(false).font(f(13.5)).text_color(TEXT);
        ui.put(Rect::from_min_max(Pos2::new(r.left() + 30.0, r.top() + 7.0), Pos2::new(r.right() - 12.0, r.bottom() - 5.0)), te);
        ui.add_space(10.0);
        ui.label(egui::RichText::new("Sort").font(fsb(12.0)).color(DIM));
        for (k, label) in [(SortKey::Size, "Size"), (SortKey::Date, "Date modified"), (SortKey::Name, "Name"), (SortKey::Folder, "Folder"), (SortKey::Type, "Type")] {
            if button(ui, label, None, B::Chip(view.sort == k), true).clicked() {
                if view.sort == k {
                    view.desc = !view.desc;
                } else {
                    view.sort = k;
                    view.desc = matches!(k, SortKey::Size | SortKey::Date);
                }
            }
        }
        let arrow = if view.desc { "\u{E74B}" } else { "\u{E74A}" };
        let tip = match (view.sort, view.desc) {
            (SortKey::Size, true) => "Biggest first",
            (SortKey::Size, false) => "Smallest first",
            (SortKey::Date, true) => "Newest first",
            (SortKey::Date, false) => "Oldest first",
            (_, true) => "Z to A",
            (_, false) => "A to Z",
        };
        if button(ui, tip, Some(arrow), B::Chip(false), true).on_hover_text("Click to reverse the order").clicked() {
            view.desc = !view.desc;
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Group").font(fsb(12.0)).color(DIM));
        let mut groups = vec![(GroupBy::None, "No groups"), (GroupBy::Safety, "Safety")];
        if matches!(c, Cat::Media | Cat::Large) {
            groups.push((GroupBy::Smart, "Smart"));
        }
        if matches!(c, Cat::Large | Cat::Downloads | Cat::Leftovers | Cat::Media) {
            groups.push((GroupBy::Folder, "Folder"));
            groups.push((GroupBy::Type, "Type"));
            groups.push((GroupBy::Age, "Age"));
        }
        if matches!(c, Cat::Large | Cat::Downloads) {
            groups.push((GroupBy::Extracted, "Extracted?"));
        }
        for (g, label) in groups {
            if button(ui, label, None, B::Chip(view.group == g), true).clicked() {
                view.group = g;
            }
        }
        ui.add_space(14.0);
        ui.label(egui::RichText::new("Show").font(fsb(12.0)).color(DIM));
        let present: HashSet<Safety> = items.iter().filter(|i| on_page(i, c)).map(|i| i.safety).collect();
        let mut opts = vec![(None, "All")];
        for (s, l) in [(Safety::Safe, "Safe"), (Safety::Optional, "Optional"), (Safety::Review, "Your call"), (Safety::Locked, "Info only")] {
            if present.contains(&s) {
                opts.push((Some(s), l));
            }
        }
        for (s, label) in opts {
            if button(ui, label, None, B::Chip(view.filter == s), true).clicked() {
                view.filter = s;
            }
        }
    });
    ui.add_space(10.0);
}

#[allow(clippy::too_many_arguments)]
fn cat_page(ui: &mut Ui, c: Cat, items: &[Item], d: &Dups, view: &mut View, folded: &HashSet<String>, scanned: bool, acts: &mut Vec<A>) {
    egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 0.0 }).show(ui, |ui| {
        page_header(ui, c);
        if c == Cat::Downloads {
            downloads_tabs(ui, items, view, acts);
        }
        if c == Cat::Media {
            media_tabs(ui, items, view);
        }
        toolbar(ui, c, view, items);
        let mut idx = page_items(items, c, view);
        sort_items(items, &mut idx, view);
        bulk_row(ui, c, items, &idx, view, acts);
        let rows = build_rows(items, &idx, c, view, folded);
        if rows.is_empty() {
            empty_state(ui, if !scanned { "Run a scan from the Overview first." } else if !view.search.is_empty() || view.filter.is_some() { "Nothing matches the search or filter." } else { "Nothing found here. That's a good thing." });
            return;
        }
        let max = idx.iter().map(|&i| items[i].size).max().unwrap_or(1).max(1);
        ui.push_id(("list", c as u8), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show_rows(ui, ROW_H, rows.len(), |ui, range| {
                for r in &rows[range] {
                    match r {
                        Row::Header { key, title, sub, size, members, open, color } => group_header(ui, key, title, sub, *size, members, *open, *color, items, acts),
                        Row::Item(i, indent) => item_row(ui, items, *i, *indent, max, d, acts),
                    }
                }
            });
        });
    });
}

/// A row of tabs with a size beside each name. Returns the one that was clicked.
fn tab_strip(ui: &mut Ui, id: &str, tabs: &[(String, i64, bool)]) -> Option<usize> {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
    let p = ui.painter().clone();
    p.line_segment([Pos2::new(r.left(), r.bottom() - 1.0), Pos2::new(r.right(), r.bottom() - 1.0)], Stroke::new(1.0, LINE));
    let mut x = r.left();
    let mut clicked = None;
    for (k, (label, size, on)) in tabs.iter().enumerate() {
        let text = format!("{label}  {}", size_str(*size));
        let w = text_w(ui, &text, fsb(13.5)) + 28.0;
        let tr = Rect::from_min_size(Pos2::new(x, r.top()), Vec2::new(w, 42.0));
        let resp = ui.interact(tr, ui.id().with((id, k)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        if *on {
            p.rect_filled(Rect::from_min_size(Pos2::new(tr.left() + 8.0, tr.bottom() - 3.0), Vec2::new(w - 16.0, 3.0)), Rounding::same(2.0), ACCENT);
        } else if resp.hovered() {
            p.rect_filled(tr.shrink(3.0), Rounding::same(8.0), CARD);
        }
        p.text(Pos2::new(tr.left() + 14.0, tr.center().y - 1.0), Align2::LEFT_CENTER, label, fsb(13.5), if *on { TEXT } else { MUTED });
        p.text(Pos2::new(tr.right() - 14.0, tr.center().y - 1.0), Align2::RIGHT_CENTER, size_str(*size), f(12.0), if *on { ACCENT } else { DIM });
        if resp.clicked() && !on {
            clicked = Some(k);
        }
        x += w + 4.0;
    }
    ui.add_space(8.0);
    clicked
}

/// Photos & media tabs: screenshots, recordings, videos, music, photos.
fn media_tabs(ui: &mut Ui, items: &[Item], view: &mut View) {
    let all: Vec<usize> = (0..items.len()).filter(|&i| on_page(&items[i], Cat::Media)).collect();
    let tabs: Vec<(Option<Media>, String, i64, bool)> = MEDIA_TABS
        .iter()
        .filter_map(|(m, label)| {
            let members: Vec<usize> = all.iter().copied().filter(|&i| m.map_or(true, |m| items[i].media == Some(m))).collect();
            if members.is_empty() && m.is_some() {
                return None;
            }
            Some((*m, label.to_string(), members.iter().map(|&i| items[i].size).sum(), view.mtab == *m))
        })
        .collect();
    let strip: Vec<(String, i64, bool)> = tabs.iter().map(|t| (t.1.clone(), t.2, t.3)).collect();
    if let Some(k) = tab_strip(ui, "mtab", &strip) {
        media_tab_view(view, tabs[k].0);
    }
    let hint = match view.mtab {
        Some(Media::Screenshot) => "Oldest first: screenshots you took long ago are usually safe to clear. Use \"Tick all shown\" once you're sure.",
        Some(Media::Recording) => "Oldest first: recordings get big fast. Clear the ones you've finished with.",
        Some(Media::Video) => "Your videos and movies, grouped by show or folder. SpaceMaster never ticks these for you: tick each one you want gone.",
        Some(Media::Music) => "Your music, grouped by album folder. SpaceMaster never ticks these for you: tick each one you want gone.",
        Some(Media::Photo) => "Your photos, grouped by folder. SpaceMaster never ticks these for you: tick each one you want gone.",
        None => "Pick a tab to see one kind at a time. Your own photos, videos and music are never ticked for you.",
    };
    ui.label(egui::RichText::new(hint).font(f(12.5)).color(if view.mtab.map_or(false, |m| m.personal()) { OPT } else { MUTED }));
    ui.add_space(6.0);
}

/// "Tick all shown" / "Untick all shown" for exactly what the page is showing right now.
fn bulk_row(ui: &mut Ui, c: Cat, items: &[Item], idx: &[usize], view: &View, acts: &mut Vec<A>) {
    if c == Cat::Dupes || idx.is_empty() {
        return;
    }
    let tickable: Vec<usize> = idx.iter().copied().filter(|&i| items[i].selectable() && !items[i].bulk_skip).collect();
    let personal = idx.iter().filter(|&&i| items[i].selectable() && items[i].bulk_skip).count();
    let ticked: Vec<usize> = idx.iter().copied().filter(|&i| items[i].selected).collect();
    let tick_size: i64 = tickable.iter().map(|&i| items[i].size).sum();
    ui.horizontal(|ui| {
        let what = if c == Cat::Media { view.mtab.map_or("on this tab", |_| "on this tab") } else { "on this page" };
        if !tickable.is_empty() {
            let all_on = tickable.iter().all(|&i| items[i].selected);
            if button(ui, &format!("Tick all shown  ·  {} · {}", tickable.len(), size_str(tick_size)), Some("\u{E73A}"), B::Ghost, !all_on)
                .on_hover_text(format!("Ticks every item listed {what} right now (search and filters apply). Your own photos, videos and music are left for you to tick one by one."))
                .clicked()
            {
                acts.push(A::Set(tickable.clone(), true));
            }
        }
        if button(ui, &format!("Untick all shown  ·  {}", ticked.len()), Some("\u{E739}"), B::Ghost, !ticked.is_empty()).clicked() {
            acts.push(A::Set(ticked.clone(), false));
        }
        if personal > 0 {
            icon_label(ui, "\u{E72E}", MUTED, egui::RichText::new(format!("{} personal {} here: tick them yourself if you want them gone", personal, if personal == 1 { "file" } else { "files" })).font(f(12.5)).color(MUTED));
        }
    });
    ui.add_space(6.0);
}

/// Tabs that split Downloads into archives, installers, media, folders and the rest.
fn downloads_tabs(ui: &mut Ui, items: &[Item], view: &mut View, acts: &mut Vec<A>) {
    let dl: Vec<usize> = (0..items.len()).filter(|&i| items[i].cat == Cat::Downloads).collect();
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
    let p = ui.painter().clone();
    p.line_segment([Pos2::new(r.left(), r.bottom() - 1.0), Pos2::new(r.right(), r.bottom() - 1.0)], Stroke::new(1.0, LINE));
    let mut x = r.left();
    for (t, label) in TABS {
        let members: Vec<usize> = dl.iter().copied().filter(|&i| t == Tab::All || tab_of(&items[i]) == t).collect();
        if members.is_empty() && t != Tab::All {
            continue;
        }
        let size: i64 = members.iter().map(|&i| items[i].size).sum();
        let text = format!("{label}  {}", size_str(size));
        let w = text_w(ui, &text, fsb(13.5)) + 28.0;
        let tr = Rect::from_min_size(Pos2::new(x, r.top()), Vec2::new(w, 42.0));
        let resp = ui.interact(tr, ui.id().with(("dltab", label)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = view.tab == t;
        if on {
            p.rect_filled(Rect::from_min_size(Pos2::new(tr.left() + 8.0, tr.bottom() - 3.0), Vec2::new(w - 16.0, 3.0)), Rounding::same(2.0), ACCENT);
        } else if resp.hovered() {
            p.rect_filled(tr.shrink(3.0), Rounding::same(8.0), CARD);
        }
        p.text(Pos2::new(tr.left() + 14.0, tr.center().y - 1.0), Align2::LEFT_CENTER, label, fsb(13.5), if on { TEXT } else { MUTED });
        p.text(Pos2::new(tr.right() - 14.0, tr.center().y - 1.0), Align2::RIGHT_CENTER, size_str(size), f(12.0), if on { ACCENT } else { DIM });
        if resp.clicked() && !on {
            view.tab = t;
            view.group = match t {
                Tab::Archives => GroupBy::Extracted,
                Tab::All => GroupBy::Type,
                _ => GroupBy::None,
            };
        }
        x += w + 4.0;
    }
    ui.add_space(8.0);
    if view.tab == Tab::Archives {
        use crate::zip::ZipState;
        let full: Vec<usize> = dl.iter().copied().filter(|&i| items[i].selectable() && items[i].zip.as_ref().map_or(false, |z| z.state == ZipState::Full)).collect();
        let size: i64 = full.iter().map(|&i| items[i].size).sum();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("SpaceMaster reads each zip's file list (it never unpacks anything) and checks whether those files are already on disk next to it with the same sizes.")
                    .font(f(12.5))
                    .color(MUTED),
            );
        });
        if !full.is_empty() {
            ui.add_space(4.0);
            let all = full.iter().all(|&i| items[i].selected);
            let label = if all { format!("Clear the {} fully extracted archives", full.len()) } else { format!("Select the {} fully extracted archives  ·  {}", full.len(), size_str(size)) };
            if button(ui, &label, Some("\u{E7B8}"), B::Ghost, true).on_hover_text("Their files are already on your disk, so the archive is only a spare copy. They go to the Recycle Bin.").clicked() {
                acts.push(A::Set(full, !all));
            }
        }
        ui.add_space(6.0);
    }
}

fn build_rows(items: &[Item], idx: &[usize], c: Cat, view: &View, folded: &HashSet<String>) -> Vec<Row> {
    if view.group == GroupBy::None {
        return idx.iter().map(|&i| Row::Item(i, false)).collect();
    }
    let mut groups: Vec<(String, u8, Color32, Vec<usize>)> = Vec::new();
    for &i in idx {
        let it = &items[i];
        let (key, rank, col) = match view.group {
            GroupBy::Safety => {
                let (k, r) = safety_group(it.safety);
                (k.to_string(), r, safety_color(it.safety))
            }
            GroupBy::Folder => (it.folder().to_string(), 9, ACCENT2),
            GroupBy::Type => (if it.kind.is_empty() { "Other".into() } else { it.kind.clone() }, 9, ACCENT2),
            GroupBy::Age => {
                let k = age_bucket(it.write);
                (k.to_string(), age_rank(k), ACCENT2)
            }
            GroupBy::Extracted => {
                let (k, r, c) = extract_group(it);
                (k.to_string(), r, c)
            }
            GroupBy::Smart => (if it.group_hint.is_empty() { if it.kind.is_empty() { "Other".to_string() } else { it.kind.clone() } } else { it.group_hint.clone() }, 9, ACCENT2),
            GroupBy::None => unreachable!(),
        };
        match groups.iter_mut().find(|g| g.0.eq_ignore_ascii_case(&key)) {
            Some(g) => g.3.push(i),
            None => groups.push((key, rank, col, vec![i])),
        }
    }
    let removable = |m: &Vec<usize>| -> i64 { m.iter().filter(|&&i| items[i].selectable()).map(|&i| items[i].size).sum() };
    groups.sort_by(|a, b| a.1.cmp(&b.1).then(removable(&b.3).cmp(&removable(&a.3))));
    let mut rows = Vec::new();
    for (key, _, col, members) in groups {
        let fkey = format!("{:?}|{:?}|{}", c, view.group, key);
        let default_open = view.group != GroupBy::Folder;
        let open = default_open != folded.contains(&fkey);
        let size = removable(&members);
        let locked = members.iter().filter(|&&i| !items[i].selectable()).count();
        let biggest = members.iter().max_by_key(|&&i| items[i].size).map(|&i| items[i].title.clone()).unwrap_or_default();
        let mut sub = plural(members.len(), "item", "items");
        if locked == members.len() {
            sub += "  ·  all shown for information only";
        } else if locked > 0 {
            sub += &format!("  ·  {} protected", locked);
        }
        if !matches!(view.group, GroupBy::Safety | GroupBy::Extracted) {
            sub += &format!("  ·  biggest: {biggest}");
        }
        let title = if view.group == GroupBy::Folder { key.clone() } else { key.clone() };
        rows.push(Row::Header { key: fkey, title, sub, size, members: members.clone(), open, color: col });
        if open {
            rows.extend(members.into_iter().map(|i| Row::Item(i, true)));
        }
    }
    rows
}

fn empty_state(ui: &mut Ui, msg: &str) {
    ui.add_space(70.0);
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new("\u{E73E}").font(ficon(40.0)).color(alpha(ACCENT, 0.6)));
        ui.add_space(10.0);
        ui.label(egui::RichText::new(msg).font(fsb(16.0)).color(SUB));
    });
}

#[allow(clippy::too_many_arguments)]
fn group_header(ui: &mut Ui, key: &str, title: &str, sub: &str, size: i64, members: &[usize], open: bool, color: Color32, items: &[Item], acts: &mut Vec<A>) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter().clone();
    let box_r = r.shrink2(Vec2::new(0.0, 5.0));
    p.rect_filled(box_r, Rounding::same(14.0), if resp.hovered() { CARD_HI } else { alpha(CARD, 0.9) });
    p.rect_filled(Rect::from_min_size(Pos2::new(box_r.left(), box_r.top() + 16.0), Vec2::new(3.0, box_r.height() - 32.0)), Rounding::same(2.0), color);
    p.text(Pos2::new(box_r.left() + 26.0, box_r.center().y), Align2::CENTER_CENTER, if open { "\u{E70D}" } else { "\u{E76C}" }, ficon(12.0), MUTED);
    let right_w = 260.0;
    text_line(ui, &p, Pos2::new(box_r.left() + 48.0, box_r.top() + 22.0), Align2::LEFT_CENTER, title, fsb(15.0), TEXT, box_r.width() - right_w - 60.0);
    text_line(ui, &p, Pos2::new(box_r.left() + 48.0, box_r.top() + 44.0), Align2::LEFT_CENTER, sub, f(12.5), MUTED, box_r.width() - right_w - 60.0);
    p.text(Pos2::new(box_r.right() - 20.0, box_r.center().y), Align2::RIGHT_CENTER, if size > 0 { size_str(size) } else { "—".into() }, fsb(15.0), if size > 0 { TEXT } else { DIM });
    // bulk buttons never tick your own photos, videos and music
    let selectable: Vec<usize> = members.iter().copied().filter(|&i| items[i].selectable() && !items[i].bulk_skip).collect();
    if !selectable.is_empty() {
        let all = selectable.iter().all(|&i| items[i].selected);
        let label = if all { "Clear group" } else { "Select group" };
        let w = text_w(ui, label, fsb(12.5)) + 26.0;
        let br = Rect::from_min_size(Pos2::new(box_r.right() - 120.0 - w, box_r.center().y - 15.0), Vec2::new(w, 30.0));
        let b = ui.interact(br, ui.id().with(("gsel", key)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        p.rect_filled(br, Rounding::same(15.0), if b.hovered() { alpha(ACCENT, 0.2) } else { alpha(ACCENT, 0.08) });
        p.rect_stroke(br, Rounding::same(15.0), Stroke::new(1.0, alpha(ACCENT, 0.4)));
        p.text(br.center(), Align2::CENTER_CENTER, label, fsb(12.5), ACCENT);
        if b.clicked() {
            acts.push(A::Set(selectable, !all));
            return;
        }
    }
    if resp.clicked() {
        acts.push(A::Fold(key.to_string()));
    }
}

fn item_row(ui: &mut Ui, items: &[Item], i: usize, indent: bool, max: i64, d: &Dups, acts: &mut Vec<A>) {
    let it = &items[i];
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let resp = if it.selectable() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let p = ui.painter().clone();
    let r = if indent { Rect::from_min_max(Pos2::new(r.left() + 22.0, r.top()), r.max) } else { r };
    let hov = resp.hovered();
    let row = r.shrink2(Vec2::new(0.0, 3.0));
    if it.selected {
        p.rect_filled(row, Rounding::same(12.0), alpha(ACCENT, 0.07));
        p.rect_stroke(row, Rounding::same(12.0), Stroke::new(1.0, alpha(ACCENT, 0.30)));
    } else if hov {
        p.rect_filled(row, Rounding::same(12.0), CARD);
    }
    // size meter along the bottom edge
    let frac = (it.size as f32 / max as f32).clamp(0.0, 1.0);
    if frac > 0.003 {
        let mw = (row.width() - 24.0) * frac;
        let mr = Rect::from_min_size(Pos2::new(row.left() + 12.0, row.bottom() - 3.0), Vec2::new(mw, 2.0));
        grad_rect(&p, mr, alpha(safety_color(it.safety), 0.55), alpha(safety_color(it.safety), 0.05), true);
    }
    check_box(&p, Pos2::new(row.left() + 24.0, row.center().y), it.selected, it.selectable(), hov);
    let ic = Rect::from_center_size(Pos2::new(row.left() + 66.0, row.center().y), Vec2::splat(38.0));
    let tint = safety_color(it.safety);
    p.rect_filled(ic, Rounding::same(10.0), alpha(tint, 0.10));
    let glyph = if matches!(it.act, Act::Personal) || !it.kind.is_empty() { kind_icon(&it.kind) } else { cat_info(it.cat).1 };
    p.text(ic.center(), Align2::CENTER_CENTER, glyph, ficon(16.0), tint);

    let x = row.left() + 98.0;
    let right_w = 300.0;
    let tw = row.width() - (x - row.left()) - right_w;
    let title_r = text_line(ui, &p, Pos2::new(x, row.top() + 18.0), Align2::LEFT_CENTER, &it.title, fsb(14.5), if it.selectable() { TEXT } else { SUB }, tw);
    // duplicate tag next to the title
    if d.set_of.contains_key(&i) {
        let (t, c) = if d.is_keeper(i) { ("KEPT COPY", SAFE) } else { ("EXTRA COPY", OPT) };
        let n = d.set_of.get(&i).and_then(|s| d.sets.iter().find(|x| x.0 == *s)).map_or(0, |x| x.1.len());
        let pr = pill(ui, &p, Pos2::new(title_r.right() + 10.0, row.top() + 18.0), Align2::LEFT_CENTER, t, c, alpha(c, 0.12), 10.0);
        ui.interact(pr, ui.id().with(("duptip", i)), Sense::hover()).on_hover_text(format!(
            "{} identical copies exist. {}See the Duplicates page to choose which copy stays.",
            n,
            if d.is_keeper(i) { "This one is the copy that stays. " } else { "" }
        ));
    }
    let line2 = if it.act == Act::Personal {
        let path = it.paths.first().cloned().unwrap_or_default();
        let head = format!("{}  ·  {} ({})  ·  ", if it.kind.is_empty() { "File" } else { &it.kind }, win::date_str(it.write), win::ago(it.write));
        let room = tw - text_w(ui, &head, f(12.5));
        format!("{head}{}", short_path(ui, &path, f(12.5), room))
    } else {
        it.detail.clone()
    };
    text_line(ui, &p, Pos2::new(x, row.top() + 39.0), Align2::LEFT_CENTER, &line2, f(12.5), MUTED, tw);
    let (line3, c3) = if !it.note.is_empty() {
        (format!("› {}", it.note), if it.safety == Safety::Locked { LOCK } else if it.safety == Safety::Safe { SAFE } else { ACCENT })
    } else if it.act != Act::Personal && !it.paths.is_empty() {
        let first = short_path(ui, &it.paths[0], f(12.0), tw - 90.0);
        (if it.paths.len() > 1 { format!("{first}   + {} more folders", it.paths.len() - 1) } else { first }, DIM)
    } else if it.act != Act::Personal && !it.open_path.is_empty() {
        (short_path(ui, &it.open_path, f(12.0), tw), DIM)
    } else {
        (String::new(), DIM)
    };
    if !line3.is_empty() {
        text_line(ui, &p, Pos2::new(x, row.top() + 58.0), Align2::LEFT_CENTER, &line3, f(12.0), c3, tw);
    }
    // right side: size, what happens, badge
    let rx = row.right() - 16.0;
    p.text(Pos2::new(rx, row.top() + 24.0), Align2::RIGHT_CENTER, it.size_text(), fsb(15.5), if it.selectable() { TEXT } else { SUB });
    let o = it.outcome(false);
    p.text(Pos2::new(rx, row.top() + 48.0), Align2::RIGHT_CENTER, if it.selectable() { outcome_short(o) } else { "Not touched" }, f(11.5), if it.selectable() { alpha(outcome_color(o), 0.9) } else { DIM });
    let badge = it.badge();
    let bc = safety_color(it.safety);
    pill(ui, &p, Pos2::new(rx - 104.0, row.top() + 24.0), Align2::RIGHT_CENTER, badge, bc, alpha(bc, 0.12), 10.0);
    // reveal in Explorer
    let target = it.main_path().to_string();
    let mut clicked_reveal = false;
    if !target.is_empty() && hov {
        let br = Rect::from_center_size(Pos2::new(rx - 230.0 - 4.0, row.center().y), Vec2::splat(30.0));
        clicked_reveal = icon_button(ui, br, ui.id().with(("rev", i)), "\u{E838}", "Show in File Explorer");
        if clicked_reveal {
            acts.push(A::Reveal(target.clone()));
        }
    }
    let tip_paths: Vec<String> = it.paths.iter().take(8).cloned().collect();
    let tip = if tip_paths.is_empty() { it.detail.clone() } else { format!("{}\n\n{}", it.detail, tip_paths.join("\n")) };
    let resp = resp.on_hover_text_at_pointer(tip);
    if resp.clicked() && !clicked_reveal && it.selectable() {
        acts.push(A::Toggle(i));
    }
}

// ---------- duplicates ----------
enum DRow {
    Section(String, String, String),
    Set(u32),
    Copy(u32, usize),
}

#[allow(clippy::too_many_arguments)]
fn dupes_page(ui: &mut Ui, items: &[Item], d: &Dups, keep_all: Keep, keep_set: &HashMap<u32, Keep>, view: &mut View, folded: &HashSet<String>, scanned: bool, acts: &mut Vec<A>) {
    egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 0.0 }).show(ui, |ui| {
        page_header(ui, Cat::Dupes);
        let total_extra: i64 = d.sets.iter().map(|(id, _)| d.reclaim(items, *id)).sum();
        let files: usize = d.sets.iter().map(|(_, s)| s.len()).sum();
        let by_hand: usize = d.sets.iter().map(|(id, _)| d.extras_of(items, *id).len() - d.bulk_extras_of(items, *id).len()).sum();
        // keep rule for every set
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(250.0, 34.0), Sense::hover());
            ui.painter().rect_filled(r, Rounding::same(17.0), Color32::from_rgb(10, 13, 20));
            ui.painter().rect_stroke(r, Rounding::same(17.0), Stroke::new(1.0, LINE));
            ui.painter().text(Pos2::new(r.left() + 16.0, r.center().y + 1.0), Align2::CENTER_CENTER, "\u{E721}", ficon(12.0), MUTED);
            let te = egui::TextEdit::singleline(&mut view.search).hint_text("Search names or folders").frame(false).font(f(13.5)).text_color(TEXT);
            ui.put(Rect::from_min_max(Pos2::new(r.left() + 30.0, r.top() + 7.0), Pos2::new(r.right() - 12.0, r.bottom() - 5.0)), te);
            ui.add_space(10.0);
            ui.label(egui::RichText::new("In every set keep the").font(fsb(12.0)).color(DIM));
            for (k, label) in [(Keep::Newest, "Newest modified"), (Keep::Oldest, "Oldest"), (Keep::ShortestPath, "Shortest path")] {
                if button(ui, label, None, B::Chip(keep_all == k && keep_set.is_empty()), true).on_hover_text(keep_help(k)).clicked() {
                    acts.push(A::KeepAll(k));
                }
            }
            ui.add_space(10.0);
            ui.label(egui::RichText::new("Sort sets by").font(fsb(12.0)).color(DIM));
            for (k, label) in [(SortKey::Size, "Space freed"), (SortKey::Name, "Name"), (SortKey::Date, "Date")] {
                if button(ui, label, None, B::Chip(view.sort == k), true).clicked() {
                    view.sort = k;
                }
            }
        });
        ui.add_space(8.0);
        // summary strip
        let (sr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 58.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(sr, Rounding::same(14.0), alpha(ACCENT, 0.06));
        p.rect_stroke(sr, Rounding::same(14.0), Stroke::new(1.0, alpha(ACCENT, 0.25)));
        p.text(Pos2::new(sr.left() + 20.0, sr.top() + 20.0), Align2::LEFT_CENTER, format!("{} files in {} sets  ·  extra copies use {}", files, d.sets.len(), size_str(total_extra)), fsb(14.5), TEXT);
        let note = if by_hand > 0 {
            format!("Content confirmed by reading the files; hard links are not counted. {} copies sit where an app loads them (like ComfyUI models), so only you can tick those.", by_hand)
        } else {
            "Content confirmed by reading the files (byte for byte up to 64 MB, at 16 points above). Hard links are not counted as copies.".to_string()
        };
        text_line(ui, &p, Pos2::new(sr.left() + 20.0, sr.top() + 40.0), Align2::LEFT_CENTER, &note, f(12.0), MUTED, sr.width() - 410.0);
        let br = Rect::from_min_size(Pos2::new(sr.right() - 380.0, sr.top() + 9.0), Vec2::new(366.0, 40.0));
        ui.allocate_ui_at_rect(br, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let rule = match keep_all {
                    Keep::Oldest => "keeps the oldest",
                    Keep::ShortestPath => "keeps shortest path",
                    _ => "keeps the newest",
                };
                if button(ui, &format!("Select every extra copy · {rule}"), Some("\u{E8B3}"), B::Primary, total_extra > 0).clicked() {
                    acts.push(A::Extras(None));
                }
            });
        });
        ui.add_space(8.0);

        if d.sets.is_empty() {
            empty_state(ui, if !scanned { "Run a scan from the Overview first." } else { "No identical copies found. Nice and tidy." });
            return;
        }
        let q = view.search.to_lowercase();
        let mut sets: Vec<&(u32, Vec<usize>)> = d.sets.iter().filter(|(_, s)| q.is_empty() || s.iter().any(|&i| search_hit(&items[i], &q))).collect();
        match view.sort {
            SortKey::Name => sets.sort_by_key(|(_, s)| items[s[0]].title.to_lowercase()),
            SortKey::Date => sets.sort_by_key(|(_, s)| std::cmp::Reverse(s.iter().map(|&i| items[i].write).max().unwrap_or(0))),
            _ => sets.sort_by_key(|(id, _)| std::cmp::Reverse(d.reclaim(items, *id))),
        }
        let (free, locked): (Vec<_>, Vec<_>) = sets.into_iter().partition(|(id, _)| d.reclaim(items, *id) > 0);
        let mut rows: Vec<DRow> = Vec::new();
        for (id, s) in &free {
            rows.push(DRow::Set(*id));
            let open = !folded.contains(&format!("dupset|{id}"));
            if open {
                let mut members = s.clone();
                let k = d.keeper.get(id).copied();
                members.sort_by_key(|&i| (Some(i) != k, std::cmp::Reverse(items[i].write)));
                rows.extend(members.into_iter().map(|i| DRow::Copy(*id, i)));
            }
        }
        if !locked.is_empty() {
            let key = "dup-protected".to_string();
            let open = folded.contains(&key);
            rows.push(DRow::Section(
                key,
                format!("{} sets SpaceMaster won't touch", locked.len()),
                "Program files, app data and tool folders: copies here belong to something that needs them. Shown so you know where the space went.".into(),
            ));
            if open {
                for (id, s) in &locked {
                    rows.push(DRow::Set(*id));
                    rows.extend(s.iter().map(|&i| DRow::Copy(*id, i)));
                }
            }
        }
        ui.push_id("dupes", |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show_rows(ui, ROW_H, rows.len(), |ui, range| {
                for r in &rows[range] {
                    match r {
                        DRow::Section(key, title, sub) => {
                            group_header(ui, key, title, sub, 0, &[], folded.contains(key), LOCK, items, acts);
                        }
                        DRow::Set(id) => set_header(ui, items, d, *id, keep_set.get(id).copied().unwrap_or(keep_all), folded, acts),
                        DRow::Copy(id, i) => copy_row(ui, items, d, *id, *i, acts),
                    }
                }
            });
        });
    });
}

fn keep_help(k: Keep) -> &'static str {
    match k {
        Keep::Newest => "Keeps the copy that was changed most recently (usually the one you worked on last)",
        Keep::Oldest => "Keeps the original: the copy with the oldest modified date",
        Keep::ShortestPath => "Keeps the copy closest to the top of the drive (usually the 'real' location, not a backup folder)",
        Keep::Pick(_) => "You picked this copy yourself",
    }
}

fn set_header(ui: &mut Ui, items: &[Item], d: &Dups, id: u32, rule: Keep, folded: &HashSet<String>, acts: &mut Vec<A>) {
    let s = &d.sets.iter().find(|x| x.0 == id).expect("set").1;
    let first = &items[s[0]];
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter().clone();
    let box_r = r.shrink2(Vec2::new(0.0, 4.0));
    p.rect_filled(box_r, Rounding::same(14.0), if resp.hovered() { CARD_HI } else { CARD });
    p.rect_stroke(box_r, Rounding::same(14.0), Stroke::new(1.0, LINE));
    let open = !folded.contains(&format!("dupset|{id}"));
    p.text(Pos2::new(box_r.left() + 22.0, box_r.center().y), Align2::CENTER_CENTER, if open { "\u{E70D}" } else { "\u{E76C}" }, ficon(11.0), MUTED);
    let ic = Rect::from_center_size(Pos2::new(box_r.left() + 58.0, box_r.center().y), Vec2::splat(36.0));
    p.rect_filled(ic, Rounding::same(10.0), alpha(ACCENT2, 0.12));
    p.text(ic.center(), Align2::CENTER_CENTER, kind_icon(&first.kind), ficon(15.0), ACCENT2);
    let reclaim = d.reclaim(items, id);
    let x = box_r.left() + 88.0;
    let tw = box_r.width() - 88.0 - 470.0;
    text_line(ui, &p, Pos2::new(x, box_r.top() + 22.0), Align2::LEFT_CENTER, &format!("{} identical copies of {}", s.len(), first.title), fsb(14.5), TEXT, tw);
    let how = if first.dup_full { "byte-for-byte match" } else { "16-point match" };
    let keeper_locked = d.keeper.get(&id).map_or(false, |&k| !items[k].selectable());
    let hand_only = reclaim > 0 && d.bulk_extras_of(items, id).is_empty();
    let sub = if hand_only && keeper_locked {
        format!("{} each  ·  ComfyUI uses one copy, the other is in a model cache: free it with that tool (e.g. 'hf cache delete')", size_str(first.size))
    } else if reclaim > 0 {
        format!("frees {}  ·  {} each  ·  {}", size_str(reclaim), size_str(first.size), how)
    } else {
        format!("{} each  ·  {}  ·  protected, nothing to remove", size_str(first.size), how)
    };
    text_line(ui, &p, Pos2::new(x, box_r.top() + 44.0), Align2::LEFT_CENTER, &sub, f(12.5), MUTED, tw);
    // per-set keep rule
    let mut bx = box_r.right() - 16.0;
    let mut clicked_inner = false;
    if reclaim > 0 {
        let extras = d.extras_of(items, id);
        let bulk = d.bulk_extras_of(items, id);
        let any_sel = extras.iter().any(|&i| items[i].selected);
        let all = !bulk.is_empty() && bulk.iter().all(|&i| items[i].selected) || (bulk.is_empty() && any_sel);
        let label = if all || (bulk.is_empty() && any_sel) {
            "Clear extras"
        } else if bulk.is_empty() {
            "Pick by hand"
        } else {
            "Select extras"
        };
        let w = text_w(ui, label, fsb(12.0)) + 24.0;
        let br = Rect::from_min_size(Pos2::new(bx - w, box_r.center().y - 14.0), Vec2::new(w, 28.0));
        let b = ui.interact(br, ui.id().with(("sx", id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        p.rect_filled(br, Rounding::same(14.0), if b.hovered() { alpha(ACCENT, 0.22) } else { alpha(ACCENT, 0.1) });
        p.rect_stroke(br, Rounding::same(14.0), Stroke::new(1.0, alpha(ACCENT, 0.45)));
        p.text(br.center(), Align2::CENTER_CENTER, label, fsb(12.0), ACCENT);
        let b = if bulk.is_empty() && !any_sel { b.on_hover_text("These copies sit where an app loads them from, so they are never ticked automatically. Tick the copy you want gone yourself.") } else { b };
        if b.clicked() {
            clicked_inner = true;
            if all {
                acts.push(A::Set(extras, false));
            } else if !bulk.is_empty() {
                acts.push(A::Extras(Some(id)));
            } else if folded.contains(&format!("dupset|{id}")) {
                acts.push(A::Fold(format!("dupset|{id}"))); // unfold, so the copies can be ticked by hand
            }
        }
        bx -= w + 14.0;
        for (k, label) in [(Keep::ShortestPath, "Shortest path"), (Keep::Oldest, "Oldest"), (Keep::Newest, "Newest")] {
            let on = rule == k;
            let w = text_w(ui, label, fsb(11.5)) + 20.0;
            let cr = Rect::from_min_size(Pos2::new(bx - w, box_r.center().y - 13.0), Vec2::new(w, 26.0));
            let c = ui.interact(cr, ui.id().with(("kr", id, label)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(keep_help(k));
            p.rect_filled(cr, Rounding::same(13.0), if on { alpha(SAFE, 0.16) } else if c.hovered() { CARD_HI } else { Color32::TRANSPARENT });
            p.rect_stroke(cr, Rounding::same(13.0), Stroke::new(1.0, if on { alpha(SAFE, 0.6) } else { LINE }));
            p.text(cr.center(), Align2::CENTER_CENTER, label, fsb(11.5), if on { SAFE } else { SUB });
            if c.clicked() {
                clicked_inner = true;
                acts.push(A::KeepSet(id, k));
            }
            bx -= w + 6.0;
        }
        p.text(Pos2::new(bx - 4.0, box_r.center().y), Align2::RIGHT_CENTER, if matches!(rule, Keep::Pick(_)) { "Keep: your pick ·" } else { "Keep" }, fsb(11.5), DIM);
    }
    if resp.clicked() && !clicked_inner {
        acts.push(A::Fold(format!("dupset|{id}")));
    }
}

fn copy_row(ui: &mut Ui, items: &[Item], d: &Dups, id: u32, i: usize, acts: &mut Vec<A>) {
    let it = &items[i];
    let keeper = d.is_keeper(i);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let p = ui.painter().clone();
    let row = Rect::from_min_max(Pos2::new(r.left() + 30.0, r.top() + 3.0), Pos2::new(r.right(), r.bottom() - 3.0));
    let hov = resp.hovered();
    // tree line
    p.line_segment([Pos2::new(r.left() + 14.0, r.top()), Pos2::new(r.left() + 14.0, r.bottom())], Stroke::new(1.0, LINE));
    p.line_segment([Pos2::new(r.left() + 14.0, r.center().y), Pos2::new(row.left(), r.center().y)], Stroke::new(1.0, LINE));
    if keeper {
        p.rect_filled(row, Rounding::same(12.0), alpha(SAFE, 0.06));
        p.rect_stroke(row, Rounding::same(12.0), Stroke::new(1.0, alpha(SAFE, 0.35)));
    } else if it.selected {
        p.rect_filled(row, Rounding::same(12.0), alpha(ACCENT, 0.07));
        p.rect_stroke(row, Rounding::same(12.0), Stroke::new(1.0, alpha(ACCENT, 0.30)));
    } else if hov {
        p.rect_filled(row, Rounding::same(12.0), CARD);
    }
    let lx = row.left() + 16.0;
    if keeper {
        pill(ui, &p, Pos2::new(lx, row.center().y), Align2::LEFT_CENTER, "KEEP", SAFE, alpha(SAFE, 0.16), 10.5);
    } else {
        check_box(&p, Pos2::new(lx + 12.0, row.center().y), it.selected, it.selectable(), hov);
    }
    let x = row.left() + 82.0;
    let tw = row.width() - 82.0 - 260.0;
    let folder = it.folder().to_string();
    let name = it.title.clone();
    let title = text_line(ui, &p, Pos2::new(x, row.top() + 20.0), Align2::LEFT_CENTER, &name, fsb(14.0), if keeper { SAFE } else { TEXT }, tw * 0.6);
    let state = if keeper {
        "this copy stays"
    } else if !it.selectable() {
        "protected"
    } else if it.selected {
        "will be removed"
    } else if it.bulk_skip {
        "extra copy · tick it yourself"
    } else {
        "extra copy"
    };
    p.text(Pos2::new(title.right() + 10.0, row.top() + 20.0), Align2::LEFT_CENTER, state, f(12.0), if keeper { alpha(SAFE, 0.8) } else { DIM });
    text_line(ui, &p, Pos2::new(x, row.top() + 40.0), Align2::LEFT_CENTER, &short_path(ui, &folder, f(12.5), tw), f(12.5), SUB, tw);
    text_line(
        ui,
        &p,
        Pos2::new(x, row.top() + 58.0),
        Align2::LEFT_CENTER,
        &format!("Modified {} ({}){}", win::date_str(it.write), win::ago(it.write), if !it.note.is_empty() && !keeper { format!("  ·  {}", it.note) } else { String::new() }),
        f(12.0),
        MUTED,
        tw,
    );
    let rx = row.right() - 16.0;
    p.text(Pos2::new(rx, row.top() + 24.0), Align2::RIGHT_CENTER, size_str(it.size), fsb(14.5), if keeper { SAFE } else { TEXT });
    p.text(
        Pos2::new(rx, row.top() + 48.0),
        Align2::RIGHT_CENTER,
        if keeper || !it.selectable() { "Not touched" } else { "Recycle Bin · restorable" },
        f(11.5),
        if keeper || !it.selectable() { DIM } else { alpha(REVIEW, 0.9) },
    );
    let mut inner = false;
    if hov && !keeper && it.selectable() {
        let w = text_w(ui, "Keep this one", fsb(12.0)) + 24.0;
        let br = Rect::from_min_size(Pos2::new(rx - 150.0 - w, row.center().y - 14.0), Vec2::new(w, 28.0));
        let b = ui.interact(br, ui.id().with(("pick", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Make this the copy that stays; the others become the extras");
        p.rect_filled(br, Rounding::same(14.0), if b.hovered() { alpha(SAFE, 0.22) } else { alpha(SAFE, 0.1) });
        p.rect_stroke(br, Rounding::same(14.0), Stroke::new(1.0, alpha(SAFE, 0.5)));
        p.text(br.center(), Align2::CENTER_CENTER, "Keep this one", fsb(12.0), SAFE);
        if b.clicked() {
            inner = true;
            acts.push(A::KeepSet(id, Keep::Pick(i)));
        }
    }
    if hov {
        let br = Rect::from_center_size(Pos2::new(rx - 120.0, row.center().y), Vec2::splat(30.0));
        if icon_button(ui, br, ui.id().with(("crev", i)), "\u{E838}", "Show in File Explorer") {
            inner = true;
            acts.push(A::Reveal(it.paths[0].clone()));
        }
    }
    let resp = resp.on_hover_text_at_pointer(it.paths[0].clone());
    if resp.clicked() && !inner && !keeper && it.selectable() {
        acts.push(A::Toggle(i));
    }
}

// ---------- review ----------
fn review_page(ui: &mut Ui, app: &mut App, d: &Dups, acts: &mut Vec<A>) {
    let rv = app.review.as_mut().expect("review");
    let items = &app.items;
    let listed: Vec<usize> = (0..items.len()).filter(|&i| rv.listed(items, d, i)).collect();
    let keepers_sel: Vec<usize> = (0..items.len()).filter(|&i| items[i].selected && d.is_keeper(i) && rv.scope.as_ref().map_or(true, |s| s.contains(&i))).collect();
    let personal: Vec<usize> = listed.iter().copied().filter(|&i| is_personal(&items[i]) && !rv.off.contains(&i)).collect();
    // n/size = what will really be cleaned; `by` = every section on the list, ticked or not.
    let (n, size, _) = sel_totals(items, rv.permanent, &|i| rv.cleans(items, d, i));
    let (total_n, _, by) = sel_totals(items, rv.permanent, &|i| rv.listed(items, d, i));
    let needs_admin = listed.iter().filter(|&&i| items[i].admin && !app.admin).count();
    let has_personal_files = listed.iter().any(|&i| items[i].act == Act::Personal);
    let has_dism = listed.iter().any(|&i| items[i].act == Act::Dism);
    let (bin_bytes, bin_count) = win::query_recycle_bin();
    egui::Frame::none().inner_margin(egui::Margin { left: 36.0, right: 30.0, top: 24.0, bottom: 18.0 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("FINAL CHECK").font(fsb(11.0)).color(ACCENT));
            if rv.scope.is_some() {
                ui.label(egui::RichText::new("·  only the page you were on").font(fsb(11.0)).color(MUTED));
            }
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("{}  ·  {}", plural(n, "item", "items"), size_str(size))).font(fb(30.0)).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let all: Vec<usize> = listed.clone();
                if button(ui, "Untick all", Some("\u{E739}"), B::Ghost, rv.off.len() < all.len()).clicked() {
                    acts.push(A::ReviewSet(all.clone(), false));
                }
                if button(ui, "Tick all", Some("\u{E73A}"), B::Ghost, !rv.off.is_empty()).clicked() {
                    acts.push(A::ReviewSet(all, true));
                }
            });
        });
        ui.label(
            egui::RichText::new(if n < total_n {
                format!("{} of {} items will be cleaned. Click any row to tick or untick it; only ticked items are cleaned. Nothing has been touched yet.", n, total_n)
            } else {
                "This is everything that will happen, grouped by what happens to it. Click any row to untick it and keep it. Nothing has been touched yet.".to_string()
            })
            .font(f(13.5))
            .color(SUB),
        );
        ui.add_space(8.0);
        // what happens to your own files, and the Recycle Bin
        if has_personal_files || bin_count > 0 {
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                if has_personal_files {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Your own files:").font(fsb(13.5)).color(TEXT));
                        if button(ui, "Move to the Recycle Bin", Some("\u{E74D}"), B::Chip(!rv.permanent), true).clicked() {
                            rv.permanent = false;
                        }
                        if button(ui, "Delete for good", Some("\u{E7BA}"), B::Chip(rv.permanent), true).clicked() {
                            rv.permanent = true;
                        }
                    });
                }
                ui.horizontal(|ui| {
                    let label = if bin_count > 0 {
                        format!("Empty the Recycle Bin when done (it already holds {}, {})", plural(bin_count as usize, "item", "items"), size_str(bin_bytes))
                    } else {
                        "Empty the Recycle Bin when done".to_string()
                    };
                    ui.checkbox(&mut rv.empty_bin, egui::RichText::new(label).font(f(13.0)).color(TEXT));
                });
                if rv.empty_bin && (has_personal_files || bin_count > 0) {
                    ui.label(
                        egui::RichText::new("Emptying the bin frees the space now, but nothing in it (from this clean or from before) can be restored afterwards.")
                            .font(f(12.5))
                            .color(OPT),
                    );
                } else if rv.permanent {
                    ui.label(egui::RichText::new("Your files skip the Recycle Bin and cannot be restored.").font(f(12.5)).color(DANGER));
                }
            });
            ui.add_space(6.0);
        }
        if !personal.is_empty() {
            card(ui, alpha(DANGER, 0.06), |ui| {
                ui.set_width(ui.available_width());
                let size: i64 = personal.iter().map(|&i| items[i].size).sum();
                icon_label(
                    ui,
                    "\u{E7BA}",
                    DANGER,
                    egui::RichText::new(format!(
                        "You ticked {} of your own photos, videos or music ({}). They stay unless you confirm here.",
                        personal.len(),
                        size_str(size)
                    ))
                    .font(fsb(13.5))
                    .color(DANGER),
                );
                ui.checkbox(&mut rv.personal_ok, egui::RichText::new("Yes, I really want these personal files gone").font(f(13.0)).color(TEXT));
            });
            ui.add_space(6.0);
        }
        let mut warns: Vec<(Color32, String)> = Vec::new();
        if needs_admin > 0 {
            warns.push((OPT, format!("{} need administrator rights and will be skipped. Use \"Restart as administrator\" to include them.", plural(needs_admin, "item", "items"))));
        }
        if has_dism {
            warns.push((ACCENT, "The Windows component store cleanup takes several minutes. Keep SpaceMaster open until it finishes.".into()));
        }
        for (c, w) in &warns {
            card(ui, alpha(*c, 0.06), |ui| {
                ui.set_width(ui.available_width());
                icon_label(ui, "\u{E7BA}", *c, egui::RichText::new(w.as_str()).font(f(13.0)).color(*c));
            });
            ui.add_space(6.0);
        }
        if !keepers_sel.is_empty() {
            card(ui, alpha(OPT, 0.07), |ui| {
                ui.set_width(ui.available_width());
                icon_label(
                    ui,
                    "\u{E7BA}",
                    OPT,
                    egui::RichText::new(format!(
                        "You also ticked {} marked as the copy to KEEP. Unless you allow it, {} skipped so one copy of every duplicate stays.",
                        plural(keepers_sel.len(), "file", "files"),
                        if keepers_sel.len() == 1 { "it is" } else { "they are" }
                    ))
                    .font(f(13.0))
                    .color(OPT),
                );
                ui.checkbox(&mut rv.include_keepers, egui::RichText::new("Also delete the KEEP copies (no copy of those files will be left)").font(f(13.0)).color(TEXT));
            });
            ui.add_space(6.0);
        }
        let footer_h = 60.0;
        let list_h = (ui.available_height() - footer_h).max(120.0);
        ui.allocate_ui(Vec2::new(ui.available_width(), list_h), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).max_height(list_h).show(ui, |ui| {
                for (o, _, c) in &by {
                    let col = outcome_color(*o);
                    let mut list: Vec<usize> = listed.iter().copied().filter(|&i| items[i].outcome(rv.permanent) == *o).collect();
                    list.sort_by_key(|&i| std::cmp::Reverse(items[i].size));
                    let on: Vec<usize> = list.iter().copied().filter(|&i| rv.cleans(items, d, i)).collect();
                    let ticked: Vec<usize> = list.iter().copied().filter(|i| !rv.off.contains(i)).collect();
                    let on_size: i64 = on.iter().map(|&i| items[i].size).sum();
                    ui.add_space(6.0);
                    // section header: one tick for the whole section
                    let (hr, hresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                    let hresp = hresp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(if ticked.is_empty() { "Tick everything in this section" } else { "Untick everything in this section" });
                    let p = ui.painter().clone();
                    let all_on = ticked.len() == list.len();
                    let bc = Pos2::new(hr.left() + 12.0, hr.center().y);
                    if !ticked.is_empty() && !all_on {
                        check_box(&p, bc, false, true, hresp.hovered());
                        p.rect_filled(Rect::from_center_size(bc, Vec2::new(10.0, 2.5)), Rounding::same(1.0), ACCENT);
                    } else {
                        check_box(&p, bc, all_on, true, hresp.hovered());
                    }
                    p.rect_filled(Rect::from_min_size(Pos2::new(hr.left() + 32.0, hr.center().y - 10.0), Vec2::new(4.0, 20.0)), Rounding::same(2.0), col);
                    let title = if *o == Outcome::Recycle && rv.empty_bin { "Removed: sent to the Recycle Bin, which is emptied at the end" } else { outcome_title(*o) };
                    let t = p.text(Pos2::new(hr.left() + 44.0, hr.center().y), Align2::LEFT_CENTER, title, fsb(15.0), TEXT);
                    let count = if on.len() == *c { format!("{}  ·  {}", plural(*c, "item", "items"), size_str(on_size)) } else { format!("{} of {} will be cleaned  ·  {}", on.len(), c, size_str(on_size)) };
                    p.text(Pos2::new(t.right() + 12.0, hr.center().y), Align2::LEFT_CENTER, count, f(13.0), col);
                    if hresp.clicked() {
                        acts.push(A::ReviewSet(list.clone(), ticked.is_empty()));
                    }
                    ui.add_space(2.0);
                    for i in list {
                        let held = is_personal(&items[i]) && !rv.personal_ok && !rv.off.contains(&i);
                        review_row(ui, &items[i], i, !rv.off.contains(&i), held, col, acts);
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if button(ui, "Back to the list", Some("\u{E72B}"), B::Ghost, true).clicked() {
                acts.push(A::Back);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = format!("Clean {} now  ·  {}", plural(n, "item", "items"), size_str(size));
                if button(ui, &label, Some("\u{E74D}"), if rv.permanent || (rv.empty_bin && has_personal_files) { B::Danger } else { B::Primary }, n > 0).clicked() {
                    acts.push(A::Clean);
                }
            });
        });
    });
}

/// `held`: ticked, but a personal file waiting for the confirmation box.
fn review_row(ui: &mut Ui, it: &Item, idx: usize, on: bool, held: bool, col: Color32, acts: &mut Vec<A>) {
    let lines = it.paths.len().clamp(1, 3) as f32 + if it.paths.len() > 3 { 1.0 } else { 0.0 };
    let h = 34.0 + lines * 17.0;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter().clone();
    let row = r.shrink2(Vec2::new(0.0, 2.0));
    let hov = resp.hovered();
    p.rect_filled(row, Rounding::same(10.0), if hov { CARD_HI } else if on { CARD } else { alpha(CARD, 0.45) });
    if on {
        p.rect_filled(Rect::from_min_size(row.min, Vec2::new(3.0, row.height())), Rounding::same(2.0), alpha(col, 0.8));
    }
    check_box(&p, Pos2::new(row.left() + 20.0, row.top() + 18.0), on, true, hov);
    let (tc, mc) = if on { (TEXT, MUTED) } else { (DIM, alpha(DIM, 0.8)) };
    let x = row.left() + 42.0;
    let tw = row.width() - 252.0;
    let tr = text_line(ui, &p, Pos2::new(x, row.top() + 18.0), Align2::LEFT_CENTER, &it.title, fsb(13.5), tc, tw);
    if !on {
        p.text(Pos2::new(tr.right() + 10.0, row.top() + 18.0), Align2::LEFT_CENTER, "kept · won't be cleaned", f(12.0), OPT);
    } else if held {
        p.text(Pos2::new(tr.right() + 10.0, row.top() + 18.0), Align2::LEFT_CENTER, "personal file · needs your confirmation above", f(12.0), DANGER);
    }
    let mut y = row.top() + 37.0;
    let paths: Vec<String> = if it.paths.is_empty() { vec![it.main_path().to_string()] } else { it.paths.iter().take(3).cloned().collect() };
    for path in &paths {
        let shown = if path.is_empty() { it.detail.clone() } else { path.clone() };
        text_line(ui, &p, Pos2::new(x, y), Align2::LEFT_CENTER, &shown, f(12.0), mc, tw);
        y += 17.0;
    }
    if it.paths.len() > 3 {
        p.text(Pos2::new(x, y), Align2::LEFT_CENTER, format!("+ {} more folders", it.paths.len() - 3), f(12.0), DIM);
    }
    p.text(Pos2::new(row.right() - 14.0, row.top() + 18.0), Align2::RIGHT_CENTER, it.size_text(), fsb(13.5), tc);
    if it.write > 0 {
        p.text(Pos2::new(row.right() - 14.0, row.top() + 37.0), Align2::RIGHT_CENTER, format!("modified {}", win::date_str(it.write)), f(11.5), DIM);
    }
    let mut inner = false;
    if hov {
        let br = Rect::from_center_size(Pos2::new(row.right() - 160.0, row.top() + 18.0), Vec2::splat(26.0));
        if icon_button(ui, br, ui.id().with(("rvr", idx)), "\u{E838}", "Show in File Explorer") {
            inner = true;
            acts.push(A::Reveal(it.main_path().to_string()));
        }
    }
    if resp.clicked() && !inner {
        acts.push(A::ReviewToggle(idx));
    }
}

// ---------- updates and settings ----------
fn update_banner(ui: &mut Ui, version: &str, acts: &mut Vec<A>) {
    egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 14.0, bottom: 0.0 }).show(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(r, Rounding::same(14.0), alpha(ACCENT, 0.08));
        p.rect_stroke(r, Rounding::same(14.0), Stroke::new(1.0, alpha(ACCENT, 0.45)));
        p.text(Pos2::new(r.left() + 22.0, r.center().y), Align2::CENTER_CENTER, "\u{E896}", ficon(15.0), ACCENT);
        p.text(
            Pos2::new(r.left() + 42.0, r.center().y),
            Align2::LEFT_CENTER,
            format!("SpaceMaster {version} is downloaded and checked. It installs itself the next time you open SpaceMaster, or now:"),
            fsb(13.5),
            TEXT,
        );
        let br = Rect::from_min_size(Pos2::new(r.right() - 200.0, r.top() + 6.0), Vec2::new(190.0, 40.0));
        ui.allocate_ui_at_rect(br, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, "Restart to update", Some("\u{E72C}"), B::Primary, true).clicked() {
                    acts.push(A::RestartUpdate);
                }
            });
        });
    });
}

fn settings_page(ui: &mut Ui, app: &App, acts: &mut Vec<A>) {
    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        egui::Frame::none().inner_margin(egui::Margin { left: 32.0, right: 26.0, top: 26.0, bottom: 20.0 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("\u{E713}").font(ficon(22.0)).color(ACCENT));
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Settings").font(fb(26.0)).color(TEXT));
            });
            ui.add_space(14.0);
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("Updates").font(fsb(16.0)).color(TEXT));
                ui.add_space(2.0);
                if app.embedded {
                    ui.label(egui::RichText::new(format!("SpaceMaster {} is part of MasterSuite, which keeps itself and all its tools up to date (MasterSuite > Settings).", update::VERSION)).font(f(13.5)).color(SUB));
                    return;
                }
                ui.label(
                    egui::RichText::new(format!(
                        "You have SpaceMaster {}. New versions come from github.com/{} . A new version is downloaded in the background, checked against its published fingerprint (SHA-256), and installs itself the next time you open SpaceMaster. Nothing is ever installed in the middle of a clean-up.",
                        update::VERSION,
                        update::REPO
                    ))
                    .font(f(13.5))
                    .color(SUB),
                );
                ui.add_space(10.0);
                let st = app.up_status();
                let (txt, col) = match &st {
                    update::Status::Idle => ("Not checked yet".to_string(), MUTED),
                    update::Status::Checking => ("Checking GitHub…".to_string(), ACCENT),
                    update::Status::UpToDate => ("You have the newest version".to_string(), SAFE),
                    update::Status::Downloading(v) => (format!("Downloading version {v}…"), ACCENT),
                    update::Status::Ready(v) => (format!("Version {v} is ready to install"), ACCENT),
                    update::Status::Failed(e) => (format!("Could not update: {e}"), OPT),
                };
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("●").font(f(12.0)).color(col));
                    ui.label(egui::RichText::new(txt).font(fsb(14.0)).color(col));
                });
                if matches!(st, update::Status::Checking | update::Status::Downloading(_)) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let busy = matches!(st, update::Status::Checking | update::Status::Downloading(_));
                    if let update::Status::Ready(_) = st {
                        if button(ui, "Restart to update", Some("\u{E72C}"), B::Primary, app.cleaning.is_none()).clicked() {
                            acts.push(A::RestartUpdate);
                        }
                    } else if button(ui, if busy { "Checking…" } else { "Check for updates" }, Some("\u{E895}"), B::Primary, !busy && !app.demo).clicked() {
                        acts.push(A::CheckUpdate);
                    }
                    if button(ui, "Open the GitHub page", Some("\u{E8A7}"), B::Ghost, true).clicked() {
                        acts.push(A::OpenUrl(format!("https://github.com/{}/releases", update::REPO)));
                    }
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Check for updates automatically when SpaceMaster starts").font(f(13.5)).color(TEXT));
                    if button(ui, "On", None, B::Chip(app.auto_update), true).clicked() {
                        acts.push(A::SetAuto(true));
                    }
                    if button(ui, "Off", None, B::Chip(!app.auto_update), true).clicked() {
                        acts.push(A::SetAuto(false));
                    }
                });
            });
            ui.add_space(14.0);
            card(ui, CARD, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("About").font(fsb(16.0)).color(TEXT));
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new("SpaceMaster is free and open source. It never sends anything about your files anywhere: the only thing it contacts is GitHub, to look for updates.")
                        .font(f(13.5))
                        .color(SUB),
                );
                ui.add_space(4.0);
                ui.label(egui::RichText::new(if app.admin { "Running as administrator: the Windows items are unlocked." } else { "Running in standard mode: some Windows items need \"Restart as administrator\"." }).font(f(13.0)).color(MUTED));
            });
        });
    });
}

// ---------- cleaning and results ----------
fn cleaning_page(ui: &mut Ui, c: &Cleaning) {
    let r = ui.max_rect();
    let p = ui.painter().clone();
    let (i, what) = c.step.lock().map(|g| g.clone()).unwrap_or_default();
    let frac = (i as f32 + 0.5) / (c.total as f32 + 1.0);
    let center = Pos2::new(r.center().x, r.center().y - 50.0);
    let t = ui.input(|x| x.time);
    glow(&p, center, 260.0, ACCENT, 0.9);
    ring(&p, center, 110.0, 10.0, frac, ACCENT, alpha(LINE, 0.9));
    spinner_arc(&p, center, 90.0, 3.0, t, ACCENT2);
    p.text(center + Vec2::new(0.0, -10.0), Align2::CENTER_CENTER, format!("{:.0}%", frac * 100.0), fb(34.0), TEXT);
    p.text(center + Vec2::new(0.0, 24.0), Align2::CENTER_CENTER, format!("{} of {}", (i + 1).min(c.total), c.total), f(13.0), MUTED);
    p.text(Pos2::new(r.center().x, center.y + 160.0), Align2::CENTER_CENTER, "Cleaning…", fb(24.0), TEXT);
    text_line(ui, &p, Pos2::new(r.center().x, center.y + 194.0), Align2::CENTER_CENTER, &what, f(14.0), SUB, r.width() - 120.0);
    p.text(Pos2::new(r.center().x, center.y + 224.0), Align2::CENTER_CENTER, "Please keep SpaceMaster open. Files that are in use are skipped, never forced.", f(12.5), MUTED);
    ui.ctx().request_repaint();
}

fn done_page(ui: &mut Ui, dn: &DoneState, acts: &mut Vec<A>) {
    egui::Frame::none().inner_margin(egui::Margin { left: 36.0, right: 30.0, top: 28.0, bottom: 20.0 }).show(ui, |ui| {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 200.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(r, Rounding::same(22.0), CARD);
        p.rect_stroke(r, Rounding::same(22.0), Stroke::new(1.0, LINE));
        let c = Pos2::new(r.left() + 110.0, r.center().y);
        glow(&p.with_clip_rect(r.shrink(1.0)), c, 170.0, SAFE, 1.0);
        ring(&p, c, 62.0, 8.0, 1.0, SAFE, alpha(LINE, 0.9));
        p.text(c, Align2::CENTER_CENTER, "\u{E73E}", ficon(34.0), SAFE);
        let x = r.left() + 210.0;
        p.text(Pos2::new(x, r.top() + 52.0), Align2::LEFT_CENTER, "DONE", fsb(11.0), SAFE);
        let title = if dn.gained > 0 { format!("{} more free space", size_str(dn.gained)) } else { "Finished".to_string() };
        p.text(Pos2::new(x, r.top() + 88.0), Align2::LEFT_CENTER, title, fb(32.0), TEXT);
        let mut parts = vec![format!("Removed {} of cache and leftovers.", size_str(dn.res.freed))];
        if dn.res.compressed > 0 {
            parts.push(format!("Compacted conversations by {}.", size_str(dn.res.compressed)));
        }
        if dn.res.emptied > 0 {
            parts.push(format!("Emptied the Recycle Bin: {} freed for good.", size_str(dn.res.emptied)));
        } else if dn.res.recycled > 0 {
            parts.push(format!("{} is in the Recycle Bin: empty it to get that space back.", size_str(dn.res.recycled)));
        }
        if dn.res.skipped > 0 {
            parts.push(format!("{} files were in use and left alone.", dn.res.skipped));
        }
        let mut job = egui::text::LayoutJob::single_section(parts.join(" "), egui::TextFormat { font_id: f(14.0), color: SUB, ..Default::default() });
        job.wrap.max_width = r.right() - x - 30.0;
        let g = ui.fonts(|f| f.layout_job(job));
        p.galley(Pos2::new(x, r.top() + 116.0), g, SUB);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if button(ui, "Back to results", Some("\u{E72B}"), B::Ghost, true).clicked() {
                acts.push(A::CloseDone);
            }
            if button(ui, "Scan again", Some("\u{E72C}"), B::Primary, true).clicked() {
                acts.push(A::Scan);
            }
        });
        ui.add_space(14.0);
        ui.label(egui::RichText::new("WHAT HAPPENED").font(fsb(11.0)).color(MUTED));
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            for l in &dn.res.log {
                let col = if l.starts_with("Refused") || l.starts_with("Skipped") || l.contains("could not") { OPT } else { SUB };
                ui.label(egui::RichText::new(format!("•  {l}")).font(f(13.0)).color(col));
            }
        });
    });
}

// ---------- inside MasterSuite ----------
/// What an app inside MasterSuite asks the suite to do (the suite checks nothing else is busy first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuiteAsk {
    RestartAsAdmin,
}

impl App {
    /// Make this app's colours the active ones (when its tab is shown).
    pub fn activate(&self, ctx: &egui::Context) {
        apply_style(ctx);
    }
    /// Keep background work moving while another tab is shown.
    pub fn background(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
    }
    /// What it's in the middle of, if anything (closing or restarting must wait).
    pub fn busy_reason(&self) -> Option<String> {
        if self.cleaning.is_some() {
            Some("cleaning up".into())
        } else if self.scanning.is_some() {
            Some("scanning".into())
        } else {
            None
        }
    }
    /// Why Windows needs a restart to finish this app's work (SpaceMaster never needs one).
    pub fn restart_needed(&self) -> Option<String> {
        None
    }
    pub fn take_ask(&mut self) -> Option<SuiteAsk> {
        self.ask.take()
    }
}
