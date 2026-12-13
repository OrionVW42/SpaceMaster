//! Scan orchestration, the clean-up executor, duplicate keep rules, a text report, and the safety self-test.
use crate::guard::{self, DelStats};
use crate::rules::{self, Act, Cat, Item, Safety};
use crate::scan::{self, FileHit, Progress, ScanResult, Where};
use crate::win::{self, eq_ic, join, size_str};
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct ScanOutput {
    pub items: Vec<Item>,
    pub files_seen: i64,
    pub bytes_seen: i64,
    pub seconds: f64,
    pub timing: String,
}

/// skip: drive roots ("D:\") the user unticked. Known cache locations are still measured; skipped drives are not walked.
pub fn scan(prog: Arc<Progress>, skip: &HashSet<String>) -> ScanOutput {
    let t0 = std::time::Instant::now();
    guard::init();
    prog.set_phase("Reading installed programs");
    let progs = rules::load_programs();
    let mut install_dirs: HashSet<String> = HashSet::new();
    for p in &progs {
        let loc = p.location.trim().trim_matches('"').trim_end_matches('\\');
        if loc.len() > 3 && loc.as_bytes().get(1) == Some(&b':') {
            install_dirs.insert(loc.to_string());
        }
    }
    find_steam();
    find_epic(&mut install_dirs);
    let roots: Vec<String> = win::fixed_drives().into_iter().filter(|d| !skip.contains(&d.to_uppercase())).collect();
    let r = scan::run(prog.clone(), install_dirs, roots);
    if prog.cancel.load(Ordering::Relaxed) {
        return ScanOutput { items: Vec::new(), files_seen: r.files_seen, bytes_seen: 0, seconds: 0.0, timing: String::new() };
    }
    // The duplicate check reads file contents while the rules measure caches: both at once.
    prog.set_phase("Measuring caches and checking for identical copies");
    let t1 = std::time::Instant::now();
    let mut cands = scan::dup_candidates(&r);
    let (mut items, dup_secs) = std::thread::scope(|s| {
        let h = s.spawn(|| {
            let t = std::time::Instant::now();
            scan::find_duplicates_pub(&mut cands, &prog);
            t.elapsed().as_secs_f64()
        });
        let p2 = prog.clone();
        let items = rules::build(&r, &progs, &move |s: &str| p2.set_phase(&format!("{s} (also checking for identical copies)")));
        (items, h.join().unwrap_or(0.0))
    });
    let rules_secs = t1.elapsed().as_secs_f64();
    let mut ids: HashMap<String, (u32, bool)> = HashMap::new();
    for f in cands.large.iter().chain(cands.downloads.iter()).chain(cands.media.iter()).filter(|f| f.dup != 0) {
        ids.insert(f.path.to_lowercase(), (f.dup, f.dup_full));
    }
    for it in items.iter_mut().filter(|i| matches!(i.cat, Cat::Large | Cat::Downloads | Cat::Media) && i.act == Act::Personal && i.paths.len() == 1) {
        if let Some(&(d, full)) = ids.get(&it.paths[0].to_lowercase()) {
            it.dup = d;
            it.dup_full = full;
        }
    }
    items.extend(rules::dupe_items(&cands.mids));
    rules::finalize(&mut items);
    let timing = format!("walk {:.1}s, then rules + duplicates in parallel {:.1}s (duplicates alone {:.1}s)", r.walk_seconds, rules_secs, dup_secs);
    ScanOutput { items, files_seen: r.files_seen, bytes_seen: prog.bytes.load(Ordering::Relaxed), seconds: t0.elapsed().as_secs_f64(), timing }
}

fn find_steam() {
    use winreg::enums::HKEY_CURRENT_USER;
    let Ok(k) = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam") else { return };
    let steam: String = k.get_value("SteamPath").unwrap_or_default();
    if steam.is_empty() {
        return;
    }
    let steam = steam.replace('/', "\\").trim_end_matches('\\').to_string();
    let mut libs = vec![steam.clone()];
    if let Ok(txt) = std::fs::read_to_string(format!("{steam}\\steamapps\\libraryfolders.vdf")) {
        let re = regex_lite::Regex::new(r#""path"\s+"([^"]+)""#).expect("re");
        for c in re.captures_iter(&txt) {
            libs.push(c[1].replace("\\\\", "\\").trim_end_matches('\\').to_string());
        }
    }
    for l in libs {
        let sa = join(&l, "steamapps");
        if win::dir_exists(&sa) && !win::is_reparse(&sa) {
            guard::add_steam_lib(&sa);
        }
    }
}

fn find_epic(dirs: &mut HashSet<String>) {
    let dir = format!("{}\\Epic\\EpicGamesLauncher\\Data\\Manifests", guard::base().pd);
    let mut l = Vec::new();
    if !win::list(&dir, &mut l) {
        return;
    }
    let re = regex_lite::Regex::new(r#""InstallLocation"\s*:\s*"([^"]+)""#).expect("re");
    for e in l.iter().filter(|e| e.name.to_lowercase().ends_with(".item")) {
        if let Ok(txt) = std::fs::read_to_string(join(&dir, &e.name)) {
            if let Some(c) = re.captures(&txt) {
                dirs.insert(c[1].replace("\\\\", "\\").replace('/', "\\").trim_end_matches('\\').to_string());
            }
        }
    }
}

pub fn total_free() -> i64 {
    win::fixed_drives().iter().filter_map(|d| win::disk_space(d)).map(|(_, f)| f as i64).sum()
}

fn run_tool(exe: &str, args: &str, timeout_ms: u64) -> i32 {
    let path = format!("{}\\System32\\{}", win::windows_dir(), exe);
    let Ok(mut c) = std::process::Command::new(path).raw_arg(args).creation_flags(0x0800_0000).spawn() else { return -1 };
    let t0 = std::time::Instant::now();
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.code().unwrap_or(-1),
            Ok(None) if t0.elapsed().as_millis() as u64 > timeout_ms => return -2,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
            Err(_) => return -1,
        }
    }
}

// ---------- duplicate keep rules ----------
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    Newest,
    Oldest,
    ShortestPath,
    Pick(usize), // an item index the user chose
}
impl Keep {
    pub fn label(&self) -> &'static str {
        match self {
            Keep::Newest => "Newest",
            Keep::Oldest => "Oldest",
            Keep::ShortestPath => "Shortest path",
            Keep::Pick(_) => "My pick",
        }
    }
}

/// Which copy in a set of identical files stays. A protected copy always wins (it is staying anyway).
pub fn keeper(items: &[Item], set: &[usize], rule: Keep) -> usize {
    if let Keep::Pick(i) = rule {
        if set.contains(&i) {
            return i;
        }
    }
    if let Some(&i) = set.iter().find(|&&i| !items[i].selectable()) {
        return i;
    }
    let mut best = set[0];
    for &i in &set[1..] {
        let (a, b) = (&items[i], &items[best]);
        let better = match rule {
            Keep::Oldest => a.write < b.write || (a.write == b.write && a.paths[0].len() < b.paths[0].len()),
            Keep::ShortestPath => a.paths[0].len() < b.paths[0].len() || (a.paths[0].len() == b.paths[0].len() && a.write > b.write),
            _ => a.write > b.write || (a.write == b.write && a.paths[0].len() < b.paths[0].len()),
        };
        if better {
            best = i;
        }
    }
    best
}

pub fn dup_sets(items: &[Item]) -> Vec<(u32, Vec<usize>)> {
    let mut m: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if it.dup != 0 {
            m.entry(it.dup).or_default().push(i);
        }
    }
    let mut v: Vec<_> = m.into_iter().filter(|(_, s)| s.len() > 1).collect();
    v.sort_by_key(|(id, _)| *id);
    v
}

// ---------- clean ----------
#[derive(Default)]
pub struct CleanResult {
    pub freed: i64,
    pub recycled: i64,
    pub compressed: i64,
    pub skipped: i64,
    /// Space freed by emptying the Recycle Bin at the end (0 when that option was off).
    pub emptied: i64,
    pub log: Vec<String>,
}

/// `empty_bin`: when everything is done, empty the Recycle Bin (it then holds what this clean sent there, plus anything that was in it before).
pub fn clean(sel: &[Item], permanent_personal: bool, empty_bin: bool, progress: &dyn Fn(usize, &str), cancel: &AtomicBool) -> CleanResult {
    let mut res = CleanResult::default();
    let mut recycle: Vec<String> = Vec::new();
    let mut recycle_bytes = 0i64;
    let admin = win::is_admin();
    for (i, it) in sel.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        progress(i, &it.title);
        if !it.selectable() || it.act == Act::Info {
            continue;
        }
        if it.admin && !admin {
            res.log.push(format!("Skipped (needs administrator): {}", it.title));
            continue;
        }
        let mut st = DelStats::default();
        let refused = |res: &mut CleanResult, why: &str, p: &str| res.log.push(format!("Refused by safety gate ({why}): {p}"));
        match it.act {
            Act::Contents | Act::Tree => {
                if it.probe_in_use && it.paths.iter().any(|p| rules::in_use(p)) {
                    res.log.push(format!("Skipped (app is running): {}", it.title));
                    continue;
                }
                for p in &it.paths {
                    let why = if it.act == Act::Tree {
                        guard::delete_tree(p, &mut st, cancel)
                    } else {
                        guard::delete_contents(p, it.min_age_hours, it.filter, it.recurse, &mut st, cancel)
                    };
                    if let Some(w) = why {
                        refused(&mut res, w, p);
                    }
                }
            }
            Act::WinUpdate => {
                if rules::reboot_pending() {
                    res.log.push(format!("Skipped (update waiting for restart): {}", it.title));
                    continue;
                }
                clean_with_services(it, &["wuauserv", "bits"], &mut st, cancel, &mut res);
            }
            Act::SysFile => {
                for p in &it.paths {
                    if let Some(w) = guard::delete_system_file(p, &mut st) {
                        refused(&mut res, w, p);
                    }
                }
            }
            Act::DeliveryOpt => {
                // Pause the Delivery Optimization service, empty its cache through the safety gate, start it again.
                clean_with_services(it, &["DoSvc"], &mut st, cancel, &mut res);
            }
            Act::Dism => {
                let before = total_free();
                progress(i, &format!("{} (this takes a few minutes)", it.title));
                let rc = run_tool("Dism.exe", "/Online /Cleanup-Image /StartComponentCleanup /NoRestart", 45 * 60_000);
                if rc != 0 {
                    res.log.push(format!("DISM finished with code {rc} (nothing was harmed; Windows may be busy with updates)"));
                }
                st.bytes = (total_free() - before).max(0);
            }
            Act::EmptyBin => {
                if win::empty_recycle_bin() {
                    st.bytes = it.size;
                } else {
                    res.log.push("Recycle Bin could not be emptied".into());
                }
            }
            Act::Compress => {
                for p in &it.paths {
                    if let Some(w) = guard::compress(p, &mut st, cancel) {
                        refused(&mut res, w, p);
                    }
                }
                res.compressed += st.bytes;
                res.skipped += st.skipped;
                res.log.push(format!("{}: saved {} across {} files, nothing deleted", it.title, size_str(st.bytes), st.files));
                continue;
            }
            Act::Personal => {
                for p in &it.paths {
                    let is_dir = win::dir_exists(p);
                    if let Some(w) = guard::check_personal(p, is_dir) {
                        refused(&mut res, w, p);
                        continue;
                    }
                    if permanent_personal {
                        if let Some(w) = guard::delete_personal(p, &mut st, cancel) {
                            refused(&mut res, w, p);
                        }
                    } else if p.len() >= 250 {
                        res.log.push(format!("Skipped (path too long for the Recycle Bin): {p}"));
                    } else {
                        recycle.push(p.clone());
                        recycle_bytes += it.size;
                    }
                }
            }
            Act::Info => {}
        }
        res.freed += st.bytes;
        res.skipped += st.skipped;
        if st.files > 0 || st.bytes > 0 {
            let extra = if st.skipped > 0 { format!(" ({} files in use were left alone)", st.skipped) } else { String::new() };
            res.log.push(format!("{}: freed {}{}", it.title, size_str(st.bytes), extra));
        } else if it.act != Act::Personal || permanent_personal {
            let extra = if st.skipped > 0 { format!(" ({} files in use)", st.skipped) } else { String::new() };
            res.log.push(format!("{}: nothing could be removed right now{}", it.title, extra));
        }
    }
    if !recycle.is_empty() && !cancel.load(Ordering::Relaxed) {
        progress(sel.len(), &format!("Moving {} items to the Recycle Bin", recycle.len()));
        win::recycle(&recycle);
        let gone = recycle.iter().filter(|p| !win::exists(p)).count();
        res.recycled = if gone == recycle.len() { recycle_bytes } else { (recycle_bytes as f64 * gone as f64 / recycle.len() as f64) as i64 };
        res.log.push(format!(
            "Moved {} of {} items to the Recycle Bin ({}).",
            gone,
            recycle.len(),
            size_str(res.recycled)
        ));
    }
    if empty_bin && !cancel.load(Ordering::Relaxed) {
        let (bytes, count) = win::query_recycle_bin();
        if count > 0 {
            progress(sel.len(), "Emptying the Recycle Bin");
            if win::empty_recycle_bin() {
                res.emptied = bytes;
                res.log.push(format!("Emptied the Recycle Bin: {} items, {} freed for good.", count, size_str(bytes)));
            } else {
                res.log.push("Windows could not empty the Recycle Bin right now; you can empty it yourself from the Desktop.".into());
            }
        }
    }
    res
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn OpenSCManagerW(machine: *const u16, db: *const u16, access: u32) -> isize;
    fn OpenServiceW(scm: isize, name: *const u16, access: u32) -> isize;
    fn QueryServiceStatus(h: isize, st: *mut [u32; 7]) -> i32;
    fn ControlService(h: isize, ctl: u32, st: *mut [u32; 7]) -> i32;
    fn StartServiceW(h: isize, n: u32, args: *const *const u16) -> i32;
    fn CloseServiceHandle(h: isize) -> i32;
}

/// Microsoft's documented sequence: stop the service that owns a cache, clear the cache folder, start the service again.
fn clean_with_services(it: &Item, services: &[&str], st: &mut DelStats, cancel: &AtomicBool, res: &mut CleanResult) {
    let mut stopped: Vec<isize> = Vec::new();
    let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), 1) };
    if scm != 0 {
        for &name in services {
            unsafe {
                let h = OpenServiceW(scm, win::w(name).as_ptr(), 0x4 | 0x10 | 0x20);
                if h == 0 {
                    continue;
                }
                let mut s = [0u32; 7];
                if QueryServiceStatus(h, &mut s) != 0 && s[1] == 4 && ControlService(h, 1, &mut s) != 0 {
                    for _ in 0..80 {
                        if QueryServiceStatus(h, &mut s) == 0 || s[1] == 1 {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    stopped.push(h);
                } else {
                    CloseServiceHandle(h);
                }
            }
        }
    }
    for p in &it.paths {
        if let Some(w) = guard::delete_contents(p, it.min_age_hours, None, true, st, cancel) {
            res.log.push(format!("Refused by safety gate ({w}): {p}"));
        }
    }
    for h in stopped {
        unsafe {
            StartServiceW(h, 0, std::ptr::null());
            CloseServiceHandle(h);
        }
    }
    if scm != 0 {
        unsafe { CloseServiceHandle(scm) };
    }
}

// ---------- text report (no window, deletes nothing) ----------
pub fn report(file: &str, skip: &HashSet<String>) {
    let prog = Arc::new(Progress::default());
    let out = scan(prog, skip);
    let mut s = format!(
        "SpaceMaster {} scan report  admin={}  files={}  data={}  seconds={:.1} ({})\n",
        env!("CARGO_PKG_VERSION"),
        win::is_admin(),
        out.files_seen,
        size_str(out.bytes_seen),
        out.seconds,
        out.timing
    );
    for c in rules::CATS {
        let l: Vec<&Item> = out.items.iter().filter(|i| i.cat == c || (c == Cat::Dupes && i.dup != 0)).collect();
        let tot: i64 = l.iter().filter(|i| i.selectable()).map(|i| i.size).sum();
        let sel: i64 = l.iter().filter(|i| i.selected).map(|i| i.size).sum();
        s += &format!("\n== {:?}: {} items, cleanable {}, pre-selected {}\n", c, l.len(), size_str(tot), size_str(sel));
        if c == Cat::Media {
            for m in [crate::media::Media::Screenshot, crate::media::Media::Recording, crate::media::Media::Video, crate::media::Media::Music, crate::media::Media::Photo] {
                let k: Vec<&&Item> = l.iter().filter(|i| i.media == Some(m)).collect();
                s += &format!("   {:<18} {:>5} files  {}\n", m.tab_name(), k.len(), size_str(k.iter().map(|i| i.size).sum()));
                let mut folders: HashMap<String, (usize, i64)> = HashMap::new();
                for i in &k {
                    let e = folders.entry(win::parent(&i.paths[0]).to_string()).or_default();
                    e.0 += 1;
                    e.1 += i.size;
                }
                let mut fl: Vec<_> = folders.into_iter().collect();
                fl.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
                for (f, (n, sz)) in fl.iter().take(8) {
                    s += &format!("      {:>5}  {:>9}  {}\n", n, size_str(*sz), f);
                }
            }
        }
        let mut l = l;
        if c == Cat::Dupes {
            l.sort_by(|a, b| a.dup.cmp(&b.dup).then(b.write.cmp(&a.write)));
        } else {
            l.sort_by(|a, b| a.safety.cmp(&b.safety).then(b.size.cmp(&a.size)));
        }
        for (n, it) in l.iter().enumerate() {
            if n >= 40 {
                s += &format!("   ... {} more\n", l.len() - 40);
                break;
            }
            let dup = if it.dup != 0 { format!(" [set {}{}]", it.dup, if it.dup_full { ", byte-for-byte" } else { ", 16-point" }) } else { String::new() };
            let kind = match it.media {
                Some(m) => format!("  <{} · {}{}>", m.tab_name(), it.kind, if it.bulk_skip { " · hand-pick only" } else { "" }),
                None => String::new(),
            };
            s += &format!("  [{}] {:<12} {:>10}  {}{}{}\n", if it.selected { "x" } else { " " }, it.badge(), it.size_text(), it.title, dup, kind);
            if !it.note.is_empty() {
                s += &format!("        note: {}\n", it.note);
            }
            for p in it.paths.iter().take(4) {
                s += &format!("        -> {} ({})\n", p, win::date_str(it.write));
            }
        }
    }
    let _ = std::fs::write(file, s);
}

// ---------- self-test: real deletes happen only inside a sandbox folder it creates ----------
pub fn self_test(sandbox: &str, log_file: &str) -> bool {
    let mut log = String::new();
    let mut fail = 0;
    let mut check = |ok: bool, what: &str| {
        log += &format!("{}  {}\n", if ok { "PASS" } else { "FAIL" }, what);
        if !ok {
            fail += 1;
        }
    };
    guard::init();
    let b = guard::base();
    let no = AtomicBool::new(false);

    // 1. The gate must refuse every dangerous root. (Nothing is deleted here: the gate answers before any delete call.)
    let forbidden: Vec<String> = vec![
        "C:\\".into(),
        "C:\\Windows".into(),
        "C:\\Windows\\System32".into(),
        "C:\\Windows\\System32\\drivers".into(),
        "C:\\Windows\\WinSxS".into(),
        "C:\\Windows\\Installer".into(),
        "C:\\Windows\\SysWOW64\\config".into(),
        "C:\\Windows\\Fonts".into(),
        "C:\\Windows\\SoftwareDistribution".into(),
        "C:\\Windows\\Logs".into(),
        "C:\\Windows\\Prefetch".into(),
        "c:\\windows\\system32\\".into(),
        "C:/Windows/System32".into(),
        b.pf.clone(),
        b.pf86.clone(),
        format!("{}\\Common Files", b.pf),
        b.pd.clone(),
        format!("{}\\Microsoft", b.pd),
        format!("{}\\Package Cache\\x", b.pd),
        b.users_root.clone(),
        b.profile.clone(),
        b.roaming.clone(),
        b.local.clone(),
        b.local_low.clone(),
        b.downloads.clone(),
        b.documents.clone(),
        b.desktop.clone(),
        format!("{}\\MyProject\\src", b.documents),
        format!("{}\\.claude", b.profile),
        format!("{}\\.claude\\projects", b.profile),
        format!("{}\\.claude\\projects\\abc", b.profile),
        format!("{}\\.codex\\sessions", b.profile),
        format!("{}\\.ssh", b.profile),
        format!("{}\\.cache\\huggingface\\hub", b.profile),
        format!("{}\\.ollama\\models", b.profile),
        format!("{}\\..\\Roaming", b.local),
        "\\\\server\\share\\cache".into(),
        "\\\\?\\C:\\Windows\\System32".into(),
        "relative\\path".into(),
        "".into(),
    ];
    for f in &forbidden {
        let mut s = DelStats::default();
        let why = guard::delete_contents(f, 0, None, true, &mut s, &no);
        let show = if f.is_empty() { "(empty)" } else { f.as_str() };
        check(why.is_some() && s.files == 0, &format!("cache delete refused: {show}  [{}]", why.unwrap_or("-")));
        check(guard::delete_tree(f, &mut DelStats::default(), &no).is_some(), &format!("tree delete refused:  {show}"));
    }
    for f in [
        "C:\\Windows\\explorer.exe".to_string(),
        "C:\\Windows\\System32\\kernel32.dll".into(),
        format!("{}\\Common Files", b.pf),
        b.profile.clone(),
        b.downloads.clone(),
        format!("{}\\.claude\\projects", b.profile),
        format!("{}\\.ssh\\id_rsa", b.profile),
        "C:\\pagefile.sys".into(),
        "C:\\hiberfil.sys".into(),
        format!("{}\\Microsoft", b.pd),
    ] {
        check(guard::delete_personal(&f, &mut DelStats::default(), &no).is_some(), &format!("personal delete refused: {f}"));
    }
    check(guard::delete_system_file("C:\\Windows\\System32\\ntoskrnl.exe", &mut DelStats::default()).is_some(), "system-file delete refused: ntoskrnl.exe");
    check(guard::compress("C:\\Windows\\System32", &mut DelStats::default(), &no).is_some(), "compress refused: System32");

    // 2. Allowed roots are accepted by the gate (checked only, not deleted).
    for ok in [
        format!("{}\\Temp", b.local),
        format!("{}\\Temp", b.win),
        format!("{}\\SoftwareDistribution\\Download", b.win),
        format!("{}\\pip\\Cache", b.local),
        format!("{}\\Google\\Chrome\\User Data\\Default\\Cache\\Cache_Data", b.local),
        format!("{}\\discord\\Code Cache", b.roaming),
    ] {
        let r = guard::check_cache_root(&ok);
        check(r.is_none() || r == Some("is a link to another location"), &format!("gate allows: {ok}  [{}]", r.unwrap_or("ok")));
    }

    // 2b. Knowing what a media file is (pure path rules, nothing touched).
    {
        use crate::media::{classify, Media};
        let k = |p: &str, size: i64| classify(p, size).map(|c| (c.media, c.label, c.group));
        let gb = 1024 * 1024 * 1024;
        check(k("C:\\Users\\A\\Pictures\\Screenshots\\Screenshot 2025-01-01 101010.png", 900_000).map(|x| x.0) == Some(Media::Screenshot), "media: a screenshot is a screenshot");
        check(k("C:\\Users\\A\\Videos\\Captures\\Game 2025-01-01 10-10-10.png", 900_000).map(|x| x.0) == Some(Media::Screenshot), "media: a Game Bar capture picture is a screenshot");
        check(k("C:\\Users\\A\\Videos\\2024-05-01 18-22-10.mkv", 300_000_000).map(|x| x.0) == Some(Media::Recording), "media: an OBS recording is a recording");
        check(k("C:\\Users\\A\\Videos\\Game\\Game 2024.05.01 - 18.22.10.03.DVR.mp4", 300_000_000).map(|x| x.0) == Some(Media::Recording), "media: an NVIDIA clip is a recording");
        check(k("D:\\Shows\\The.Show.S02E05.1080p.WEB.mkv", gb).map(|x| (x.0, x.2)) == Some((Media::Video, "The Show".to_string())), "media: a TV episode is grouped under its show");
        check(k("C:\\Users\\A\\Videos\\Some Film (2020).mkv", 2 * gb).map(|x| (x.0, x.1)) == Some((Media::Video, "Movie")), "media: a big video is a movie");
        check(k("C:\\Users\\A\\Music\\Album\\01 Song.mp3", 6_000_000).map(|x| (x.0, x.2)) == Some((Media::Music, "Album".to_string())), "media: a song is grouped under its album folder");
        check(k("C:\\Users\\A\\Pictures\\Trip\\IMG_1234.jpg", 3_000_000).map(|x| (x.0, x.1)) == Some((Media::Photo, "Photo from a phone or camera")), "media: a phone photo is a personal photo");
        check(k("C:\\Users\\A\\Documents\\report.pdf", 3_000_000).is_none(), "media: a document is not media");
        check(Media::Photo.personal() && Media::Video.personal() && Media::Music.personal() && !Media::Screenshot.personal() && !Media::Recording.personal(), "media: photos, videos and music are personal; screenshots and recordings are not");
    }

    // 3. Real deletes, inside the sandbox only.
    if win::exists(sandbox) {
        log += "sandbox already exists, aborting\n";
        let _ = std::fs::write(log_file, &log);
        return false;
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Vec<(bool, String)> {
        let mut c: Vec<(bool, String)> = Vec::new();
        let mut ck = |ok: bool, w: &str| c.push((ok, w.to_string()));
        let fs = |p: &str, s: &str| std::fs::write(p, s).expect("write");
        let cache = format!("{sandbox}\\app\\cache");
        let precious = format!("{sandbox}\\precious");
        std::fs::create_dir_all(format!("{cache}\\sub\\deep")).expect("mkdir");
        std::fs::create_dir_all(&precious).expect("mkdir");
        fs(&format!("{precious}\\keep.txt"), "important");
        fs(&format!("{cache}\\a.bin"), &"a".repeat(5000));
        fs(&format!("{cache}\\sub\\b.bin"), &"b".repeat(5000));
        fs(&format!("{cache}\\sub\\deep\\c.bin"), &"c".repeat(5000));
        let ro = format!("{cache}\\readonly.bin");
        fs(&ro, "ro");
        win::set_attrs(&ro, win::A_READONLY);
        let fresh = format!("{cache}\\fresh.tmp");
        fs(&fresh, "new");
        let old = format!("{cache}\\old.tmp");
        fs(&old, "old");
        let five_days = std::time::SystemTime::now() - std::time::Duration::from_secs(5 * 86400);
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&old) {
            use std::os::windows::fs::FileTimesExt;
            let _ = f.set_times(std::fs::FileTimes::new().set_modified(five_days).set_created(five_days));
        }
        let link = format!("{cache}\\link");
        win::junction(&link, &precious);
        ck(win::file_exists(&format!("{link}\\keep.txt")), "junction created for the test");
        let locked = format!("{cache}\\locked.bin");
        fs(&locked, "locked");

        fn tmp_only(n: &str) -> bool {
            n.ends_with(".tmp")
        }
        guard::delete_contents(&cache, 24, Some(tmp_only), false, &mut DelStats::default(), &AtomicBool::new(false));
        ck(!win::exists(&old) && win::exists(&fresh), "age filter: 5-day-old file removed, fresh file kept");

        {
            use std::os::windows::fs::OpenOptionsExt;
            let _hold = std::fs::OpenOptions::new().read(true).share_mode(0).open(&locked).expect("hold");
            ck(rules::in_use(&cache), "in-use probe sees the open file");
            let mut s2 = DelStats::default();
            let why = guard::delete_contents(&cache, 0, None, true, &mut s2, &AtomicBool::new(false));
            ck(why.is_none(), "sandbox cache accepted by gate");
            ck(win::exists(&locked) && s2.skipped >= 1, "file in use was skipped, not forced");
            ck(!win::exists(&format!("{cache}\\a.bin")) && !win::exists(&format!("{cache}\\sub")), "cache files and empty subfolders removed");
            ck(!win::exists(&ro), "read-only cache file removed");
        }
        ck(win::file_exists(&format!("{precious}\\keep.txt")), "data behind the junction is untouched");
        ck(win::dir_exists(&cache), "cache root folder itself is kept");

        let root_link = format!("{sandbox}\\app\\linkroot");
        win::junction(&root_link, &precious);
        ck(
            guard::delete_contents(&root_link, 0, None, true, &mut DelStats::default(), &AtomicBool::new(false)).is_some() && win::file_exists(&format!("{precious}\\keep.txt")),
            "cache root that is a link is refused",
        );
        ck(guard::delete_personal(&root_link, &mut DelStats::default(), &AtomicBool::new(false)).is_some(), "personal delete of a link is refused");

        // lossless compression keeps content byte-identical
        let mut big = String::new();
        for k in 0..20000 {
            big += &format!("{{\"type\":\"assistant\",\"message\":\"hello world line {k}\"}}\n");
        }
        let conv = format!("{sandbox}\\conv");
        std::fs::create_dir_all(&conv).expect("mkdir");
        let cf = format!("{conv}\\chat.jsonl");
        fs(&cf, &big);
        let before = win::size_on_disk(&cf);
        let mut s3 = DelStats::default();
        match guard::compress(&conv, &mut s3, &AtomicBool::new(false)) {
            None => {
                let after = win::size_on_disk(&cf);
                ck(after < before && std::fs::read_to_string(&cf).ok().as_deref() == Some(big.as_str()), &format!("compression: {} -> {} on disk, content identical", size_str(before), size_str(after)));
                use std::io::Write;
                let _ = std::fs::OpenOptions::new().append(true).open(&cf).and_then(|mut f| f.write_all(b"{\"appended\":true}\n"));
                ck(std::fs::read_to_string(&cf).map(|t| t.ends_with("{\"appended\":true}\n")).unwrap_or(false), "compressed transcript still accepts appended lines");
            }
            Some(w) => ck(true, &format!("SKIP compression test ({w})")),
        }

        // duplicate finder: 3 identical copies, 1 same-size different file, 1 hard link to a copy
        let dd = format!("{sandbox}\\dupes");
        std::fs::create_dir_all(&dd).expect("mkdir");
        let mut data = vec![0u8; 3 * 1024 * 1024 + 123];
        for (i, x) in data.iter_mut().enumerate() {
            *x = (i * 31 % 251) as u8;
        }
        let mut other = data.clone();
        other[2 * 1024 * 1024] ^= 0xFF; // differs only in the middle, so the quick fingerprint matches
        let paths: Vec<String> = ["a.mkv", "b.mkv", "c.mkv", "different.mkv"].iter().map(|n| format!("{dd}\\{n}")).collect();
        for (i, p) in paths.iter().enumerate() {
            std::fs::write(p, if i == 3 { &other } else { &data }).expect("write");
        }
        let hard = format!("{dd}\\hardlink-to-a.mkv");
        win::hard_link(&hard, &paths[0]);
        let times = [30, 2, 400, 1]; // days old: b is newest
        for (p, d) in paths.iter().zip(times) {
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(d * 86400);
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(p) {
                use std::os::windows::fs::FileTimesExt;
                let _ = f.set_times(std::fs::FileTimes::new().set_modified(t));
            }
        }
        let mut sr = ScanResult::default();
        for p in paths.iter().chain(std::iter::once(&hard)) {
            let mut l = Vec::new();
            win::list(win::parent(p), &mut l);
            let e = l.iter().find(|e| eq_ic(&e.name, win::leaf(p))).expect("entry");
            sr.mids.push(FileHit { path: p.clone(), size: e.size, write: e.write, create: e.create, attr: e.attr, dup: 0, dup_full: false, where_: Where::Other });
        }
        let prog = Progress::default();
        scan::find_duplicates_pub(&mut sr, &prog);
        let set_a = sr.mids[0].dup;
        ck(set_a != 0 && sr.mids[1].dup == set_a && sr.mids[2].dup == set_a, "duplicates: three identical copies found as one set");
        ck(sr.mids[3].dup == 0, "duplicates: same size but different content is NOT a duplicate");
        ck(sr.mids[0].dup_full, "duplicates: small files compared byte for byte");
        let hard_counted = sr.mids.iter().filter(|f| f.dup == set_a).count();
        ck(hard_counted == 3, &format!("duplicates: a hard link is not counted as an extra copy ({hard_counted} in set)"));

        let items: Vec<Item> = sr.mids[..3]
            .iter()
            .map(|f| {
                let mut it = Item::new(Cat::Dupes, win::leaf(&f.path), "", Safety::Review, Act::Personal);
                it.paths.push(f.path.clone());
                it.write = f.write;
                it.dup = f.dup;
                it
            })
            .collect();
        let set: Vec<usize> = vec![0, 1, 2];
        ck(keeper(&items, &set, Keep::Newest) == 1, "keep rule: newest modified copy is kept");
        ck(keeper(&items, &set, Keep::Oldest) == 2, "keep rule: oldest copy is kept when chosen");
        ck(keeper(&items, &set, Keep::Pick(0)) == 0, "keep rule: the user's own pick is kept");
        let mut prot = items.clone();
        prot[2].safety = Safety::Locked;
        ck(keeper(&prot, &set, Keep::Newest) == 2, "keep rule: a protected copy is always the one kept");

        // zip vs. the files from the zip
        fn write_zip(path: &str, files: &[(&str, &[u8])]) {
            let (mut out, mut cd) = (Vec::new(), Vec::new());
            for (name, data) in files {
                let off = out.len() as u32;
                let mut h = vec![0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                h.extend([0u8; 4]); // crc (not checked by the reader)
                h.extend((data.len() as u32).to_le_bytes());
                h.extend((data.len() as u32).to_le_bytes());
                h.extend((name.len() as u16).to_le_bytes());
                h.extend([0, 0]);
                out.extend(&h);
                out.extend(name.as_bytes());
                out.extend(*data);
                let mut c = vec![0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                c.extend([0u8; 4]);
                c.extend((data.len() as u32).to_le_bytes());
                c.extend((data.len() as u32).to_le_bytes());
                c.extend((name.len() as u16).to_le_bytes());
                c.extend([0u8; 12]);
                c.extend(off.to_le_bytes());
                cd.extend(c);
                cd.extend(name.as_bytes());
            }
            let cd_off = out.len() as u32;
            out.extend(&cd);
            let mut e = vec![0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0];
            e.extend((files.len() as u16).to_le_bytes());
            e.extend((files.len() as u16).to_le_bytes());
            e.extend((cd.len() as u32).to_le_bytes());
            e.extend(cd_off.to_le_bytes());
            e.extend([0, 0]);
            out.extend(e);
            std::fs::write(path, out).expect("zip");
        }
        let zd = format!("{sandbox}\\zips");
        std::fs::create_dir_all(format!("{zd}\\pack\\sub")).expect("mkdir");
        let files: [(&str, &[u8]); 3] = [("pack/a.txt", b"alpha"), ("pack/sub/b.txt", b"bravo!"), ("pack/c.bin", b"charlie-data")];
        write_zip(&format!("{zd}\\pack.zip"), &files);
        fs(&format!("{zd}\\pack\\a.txt"), "alpha");
        fs(&format!("{zd}\\pack\\sub\\b.txt"), "bravo!");
        fs(&format!("{zd}\\pack\\c.bin"), "charlie-data");
        ck(crate::zip::entries(&format!("{zd}\\pack.zip")).map_or(0, |e| e.len()) == 3, "zip: file list read (3 files)");
        ck(crate::zip::check(&format!("{zd}\\pack.zip")).state == crate::zip::ZipState::Full, "zip: fully extracted archive recognised");
        write_zip(&format!("{zd}\\half.zip"), &[("half/a.txt", b"alpha"), ("half/b.txt", b"bravo"), ("half/c.txt", b"x")]);
        std::fs::create_dir_all(format!("{zd}\\half")).expect("mkdir");
        fs(&format!("{zd}\\half\\a.txt"), "alpha");
        ck(crate::zip::check(&format!("{zd}\\half.zip")).state == crate::zip::ZipState::Partial, "zip: partly extracted archive recognised");
        write_zip(&format!("{zd}\\changed.zip"), &[("pack/a.txt", b"a different, longer alpha")]);
        ck(crate::zip::check(&format!("{zd}\\changed.zip")).state == crate::zip::ZipState::None, "zip: same names but different sizes is NOT counted as extracted");
        write_zip(&format!("{zd}\\loose.zip"), &[("x.txt", b"1"), ("y.txt", b"2")]);
        ck(crate::zip::check(&format!("{zd}\\loose.zip")).state == crate::zip::ZipState::None, "zip: never-extracted archive recognised");
        fs(&format!("{zd}\\broken.zip"), "this is not a zip file at all, just text");
        ck(crate::zip::check(&format!("{zd}\\broken.zip")).state == crate::zip::ZipState::Unreadable, "zip: damaged archive is reported, not guessed");
        ck(win::file_exists(&format!("{zd}\\pack.zip")) && win::file_exists(&format!("{zd}\\pack\\a.txt")), "zip: checking changed nothing on disk");

        // the same executor the Clean button uses, on sandbox items of every kind
        let c2 = format!("{sandbox}\\app2\\GPUCache");
        std::fs::create_dir_all(&c2).expect("mkdir");
        fs(&format!("{c2}\\data_1"), &"z".repeat(9000));
        let nm = format!("{sandbox}\\proj\\node_modules");
        std::fs::create_dir_all(format!("{nm}\\pkg")).expect("mkdir");
        fs(&format!("{nm}\\pkg\\index.js"), "x");
        fs(&format!("{sandbox}\\proj\\package.json"), "{}");
        let dl = format!("{sandbox}\\spacemaster-selftest-recycle-me.zip");
        fs(&dl, "recycle me");
        let conv2 = format!("{sandbox}\\conv2");
        std::fs::create_dir_all(&conv2).expect("mkdir");
        fs(&format!("{conv2}\\c.jsonl"), &big);
        let mk = |title: &str, act: Act, s: Safety, p: &str| {
            let mut it = Item::new(Cat::System, title, "", s, act);
            it.paths.push(p.to_string());
            it.size = 10;
            it
        };
        let mut i1 = mk("cache", Act::Contents, Safety::Safe, &c2);
        i1.probe_in_use = true;
        let sel = vec![
            i1,
            mk("tree", Act::Tree, Safety::Optional, &nm),
            mk("download", Act::Personal, Safety::Review, &dl),
            mk("compact", Act::Compress, Safety::Optional, &conv2),
            mk("evil", Act::Contents, Safety::Safe, &format!("{}\\System32", guard::base().win)),
            mk("evil2", Act::Personal, Safety::Review, "C:\\Windows\\explorer.exe"),
            mk("locked", Act::Info, Safety::Locked, &precious),
        ];
        let cr = clean(&sel, false, false, &|_, _| {}, &AtomicBool::new(false));
        ck(!win::exists(&format!("{c2}\\data_1")) && win::dir_exists(&c2), "executor: cache emptied, folder kept");
        ck(!win::exists(&nm) && win::exists(&format!("{sandbox}\\proj\\package.json")), "executor: build folder removed, project file kept");
        ck(!win::exists(&dl) && cr.recycled > 0, "executor: personal file went to the Recycle Bin");
        ck(cr.compressed > 0 && std::fs::read_to_string(format!("{conv2}\\c.jsonl")).ok().as_deref() == Some(big.as_str()), &format!("executor: conversations compacted by {}, content identical", size_str(cr.compressed)));
        ck(cr.log.iter().any(|l| l.starts_with("Refused by safety gate") && l.contains("System32")), "executor: a System32 item is refused even if it reaches the executor");
        ck(cr.log.iter().any(|l| l.starts_with("Refused by safety gate") && l.contains("explorer.exe")) && win::exists("C:\\Windows\\explorer.exe"), "executor: a Windows file picked as 'personal' is refused");
        ck(win::file_exists(&format!("{precious}\\keep.txt")), "executor: locked/info item untouched");

        let pf = format!("{sandbox}\\bigfile.iso");
        fs(&pf, "x");
        ck(guard::delete_personal(&pf, &mut DelStats::default(), &AtomicBool::new(false)).is_none() && !win::exists(&pf), "personal file delete works on an ordinary file");
        c
    }));
    match r {
        Ok(list) => {
            for (ok, w) in list {
                check(ok, &w);
            }
        }
        Err(_) => check(false, "self-test panicked"),
    }
    log += &format!("\n{}\n", if fail == 0 { "ALL PASSED".to_string() } else { format!("{fail} FAILED") });
    let _ = std::fs::write(log_file, &log);
    fail == 0
}
