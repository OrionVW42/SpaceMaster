//! Thin, read-mostly access to the Windows functions SpaceMaster needs, plus small path/text helpers.
#![allow(non_snake_case, dead_code)]
use std::ffi::c_void;
use std::ptr::{null, null_mut};

pub const A_READONLY: u32 = 0x1;
pub const A_SYSTEM: u32 = 0x4;
pub const A_DIR: u32 = 0x10;
pub const A_REPARSE: u32 = 0x400;
pub const A_COMPRESSED: u32 = 0x800;
pub const A_OFFLINE: u32 = 0x1000;
pub const A_RECALL_OPEN: u32 = 0x40000;
pub const A_RECALL_DATA: u32 = 0x400000;
pub const NO_ATTR: u32 = 0xFFFF_FFFF;

#[repr(C)]
struct FindData {
    attr: u32,
    create: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    size_hi: u32,
    size_lo: u32,
    r0: u32,
    r1: u32,
    name: [u16; 260],
    alt: [u16; 14],
}

#[repr(C)]
struct ProcEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    pri: i32,
    flags: u32,
    exe: [u16; 260],
}

#[repr(C)]
#[derive(Default)]
struct SysTime {
    year: u16,
    month: u16,
    dow: u16,
    day: u16,
    hour: u16,
    min: u16,
    sec: u16,
    ms: u16,
}

#[repr(C)]
struct ShFileOp {
    hwnd: isize,
    func: u32,
    from: *const u16,
    to: *const u16,
    flags: u16,
    aborted: i32,
    mappings: *mut c_void,
    title: *const u16,
}

#[repr(C)]
struct RbInfo {
    cb: u32,
    size: i64,
    items: i64,
}

#[repr(C)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn FindFirstFileExW(name: *const u16, level: i32, data: *mut FindData, op: i32, filter: *mut c_void, flags: u32) -> isize;
    fn FindNextFileW(h: isize, data: *mut FindData) -> i32;
    fn FindClose(h: isize) -> i32;
    fn DeleteFileW(p: *const u16) -> i32;
    fn RemoveDirectoryW(p: *const u16) -> i32;
    fn SetFileAttributesW(p: *const u16, a: u32) -> i32;
    fn GetFileAttributesW(p: *const u16) -> u32;
    fn GetCompressedFileSizeW(p: *const u16, hi: *mut u32) -> u32;
    fn CreateFileW(p: *const u16, access: u32, share: u32, sec: *mut c_void, disp: u32, flags: u32, tmpl: isize) -> isize;
    fn DeviceIoControl(h: isize, code: u32, inb: *const c_void, insz: u32, outb: *mut c_void, outsz: u32, ret: *mut u32, ov: *mut c_void) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn GetLastError() -> u32;
    fn SetLastError(e: u32);
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetLogicalDrives() -> u32;
    fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetVolumeInformationW(root: *const u16, name: *mut u16, nlen: u32, serial: *mut u32, maxc: *mut u32, flags: *mut u32, fs: *mut u16, fslen: u32) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(h: isize, e: *mut ProcEntry) -> i32;
    fn Process32NextW(h: isize, e: *mut ProcEntry) -> i32;
    fn GetCurrentProcessId() -> u32;
    fn FileTimeToSystemTime(ft: *const i64, st: *mut SysTime) -> i32;
    fn SystemTimeToTzSpecificLocalTime(tz: *const c_void, utc: *const SysTime, local: *mut SysTime) -> i32;
    fn GetWindowsDirectoryW(buf: *mut u16, len: u32) -> u32;
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHFileOperationW(op: *mut ShFileOp) -> i32;
    fn SHEmptyRecycleBinW(hwnd: isize, root: *const u16, flags: u32) -> i32;
    fn SHQueryRecycleBinW(root: *const u16, info: *mut RbInfo) -> i32;
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, path: *mut *mut u16) -> i32;
    fn SHGetFolderPathW(hwnd: isize, csidl: i32, token: isize, flags: u32, buf: *mut u16) -> i32;
    fn IsUserAnAdmin() -> i32;
    fn ShellExecuteW(hwnd: isize, verb: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoTaskMemFree(p: *mut c_void);
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> i32;
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[link(name = "version", kind = "raw-dylib")]
extern "system" {
    fn GetFileVersionInfoSizeW(p: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(p: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
    fn VerQueryValueW(block: *const c_void, sub: *const u16, buf: *mut *mut c_void, len: *mut u32) -> i32;
}

#[link(name = "msi", kind = "raw-dylib")]
extern "system" {
    fn MsiOpenDatabaseW(path: *const u16, persist: *const u16, h: *mut u32) -> u32;
    fn MsiDatabaseOpenViewW(db: u32, q: *const u16, view: *mut u32) -> u32;
    fn MsiViewExecute(view: u32, rec: u32) -> u32;
    fn MsiViewFetch(view: u32, rec: *mut u32) -> u32;
    fn MsiRecordGetStringW(rec: u32, field: u32, buf: *mut u16, len: *mut u32) -> u32;
    fn MsiCloseHandle(h: u32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, l: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn MessageBoxW(hwnd: isize, text: *const u16, title: *const u16, flags: u32) -> i32;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attr: u32, val: *const c_void, size: u32) -> i32;
}

// ---------- text / path helpers ----------
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn from_w(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}
/// Long-path form, so nothing fails just because a path is deeper than 260 characters.
pub fn lp(p: &str) -> Vec<u16> {
    if p.starts_with("\\\\") {
        w(p)
    } else {
        w(&format!("\\\\?\\{}", p))
    }
}
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}
pub fn eq_ic(a: &str, b: &str) -> bool {
    if a.len() == b.len() && a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}
/// True when `path` is `root` itself or somewhere inside it.
pub fn under(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('\\');
    if root.is_empty() || path.is_empty() {
        return false;
    }
    match path.get(..root.len()) {
        Some(head) if eq_ic(head, root) => path.len() == root.len() || path.as_bytes()[root.len()] == b'\\',
        _ => false,
    }
}
pub fn leaf(p: &str) -> &str {
    let p = p.trim_end_matches('\\');
    match p.rfind('\\') {
        Some(i) => &p[i + 1..],
        None => p,
    }
}
pub fn parent(p: &str) -> &str {
    let p = p.trim_end_matches('\\');
    match p.rfind('\\') {
        Some(i) => &p[..i],
        None => "",
    }
}
pub fn ext_of(name: &str) -> String {
    let l = leaf(name);
    match l.rfind('.') {
        Some(i) if i > 0 => l[i..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn size_str(b: i64) -> String {
    if b <= 0 {
        return "0 B".into();
    }
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    if i <= 1 || v >= 100.0 {
        format!("{:.0} {}", v, u[i])
    } else if v >= 10.0 {
        format!("{:.1} {}", v, u[i])
    } else {
        format!("{:.2} {}", v, u[i])
    }
}

const EPOCH_DIFF: i64 = 116_444_736_000_000_000;
pub fn now_ft() -> i64 {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    d.as_secs() as i64 * 10_000_000 + d.subsec_nanos() as i64 / 100 + EPOCH_DIFF
}
pub fn days_old(ft: i64) -> i64 {
    if ft <= 0 {
        return 0;
    }
    ((now_ft() - ft) / 864_000_000_000).max(0)
}
pub fn ago(ft: i64) -> String {
    if ft <= 0 {
        return "unknown age".into();
    }
    let d = (now_ft() - ft) as f64 / 864_000_000_000.0;
    if d < 1.0 {
        "today".into()
    } else if d < 2.0 {
        "1 day old".into()
    } else if d < 60.0 {
        format!("{} days old", d as i64)
    } else if d < 730.0 {
        format!("{} months old", (d / 30.4) as i64)
    } else {
        format!("{} years old", (d / 365.25) as i64)
    }
}
pub fn date_str(ft: i64) -> String {
    if ft <= 0 {
        return "unknown date".into();
    }
    let (mut utc, mut loc) = (SysTime::default(), SysTime::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 {
            return "unknown date".into();
        }
        if SystemTimeToTzSpecificLocalTime(null(), &utc, &mut loc) == 0 {
            loc = utc;
        }
    }
    let m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {} {}", loc.day, m[(loc.month.clamp(1, 12) - 1) as usize], loc.year)
}

// ---------- file system ----------
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub attr: u32,
    pub size: i64,
    pub write: i64,
    pub create: i64,
}
impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attr & A_DIR != 0
    }
    pub fn is_reparse(&self) -> bool {
        self.attr & A_REPARSE != 0
    }
}

/// Lists one directory. Never follows anything; the caller decides. Returns false if it cannot be opened.
pub fn list(dir: &str, into: &mut Vec<Entry>) -> bool {
    let q = lp(&join(dir, "*"));
    unsafe {
        let mut d: FindData = std::mem::zeroed();
        let h = FindFirstFileExW(q.as_ptr(), 1, &mut d, 0, null_mut(), 2);
        if h == -1 {
            return false;
        }
        loop {
            let n = d.name.iter().position(|&c| c == 0).unwrap_or(260);
            let dot = (n == 1 && d.name[0] == 46) || (n == 2 && d.name[0] == 46 && d.name[1] == 46);
            if !dot {
                into.push(Entry {
                    name: String::from_utf16_lossy(&d.name[..n]),
                    attr: d.attr,
                    size: ((d.size_hi as i64) << 32) | d.size_lo as i64,
                    write: ((d.write[1] as i64) << 32) | d.write[0] as i64,
                    create: ((d.create[1] as i64) << 32) | d.create[0] as i64,
                });
            }
            if FindNextFileW(h, &mut d) == 0 {
                break;
            }
        }
        FindClose(h);
    }
    true
}

pub fn attrs(p: &str) -> u32 {
    unsafe { GetFileAttributesW(lp(p).as_ptr()) }
}
pub fn dir_exists(p: &str) -> bool {
    let a = attrs(p);
    a != NO_ATTR && a & A_DIR != 0
}
pub fn file_exists(p: &str) -> bool {
    let a = attrs(p);
    a != NO_ATTR && a & A_DIR == 0
}
pub fn exists(p: &str) -> bool {
    attrs(p) != NO_ATTR
}
pub fn is_reparse(p: &str) -> bool {
    let a = attrs(p);
    a != NO_ATTR && a & A_REPARSE != 0
}
pub fn file_size(p: &str) -> i64 {
    std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0)
}
pub fn delete_file(p: &str) -> bool {
    unsafe { DeleteFileW(lp(p).as_ptr()) != 0 }
}
pub fn remove_dir(p: &str) -> bool {
    unsafe { RemoveDirectoryW(lp(p).as_ptr()) != 0 }
}
pub fn set_attrs(p: &str, a: u32) -> bool {
    unsafe { SetFileAttributesW(lp(p).as_ptr(), a) != 0 }
}

pub fn size_on_disk(p: &str) -> i64 {
    unsafe {
        let mut hi = 0u32;
        SetLastError(0);
        let lo = GetCompressedFileSizeW(lp(p).as_ptr(), &mut hi);
        if lo == 0xFFFF_FFFF && GetLastError() != 0 {
            return -1;
        }
        ((hi as i64) << 32) | lo as i64
    }
}

/// Turns on transparent NTFS compression for one file or folder. Content is unchanged.
pub fn set_compressed(p: &str, is_dir: bool) -> bool {
    unsafe {
        let h = CreateFileW(lp(p).as_ptr(), 0xC000_0000, 7, null_mut(), 3, if is_dir { 0x0200_0000 } else { 0 }, 0);
        if h == -1 {
            return false;
        }
        let fmt: u16 = 1;
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 0x9C040, &fmt as *const u16 as *const c_void, 2, null_mut(), 0, &mut ret, null_mut()) != 0;
        CloseHandle(h);
        ok
    }
}

/// Sends paths to the Recycle Bin. Windows warns by itself if something is too big for the bin.
pub fn recycle(paths: &[String]) -> bool {
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.encode_utf16());
        from.push(0);
    }
    from.push(0);
    // FO_DELETE = 3; flags: ALLOWUNDO | NOCONFIRMATION | SILENT | NOERRORUI | WANTNUKEWARNING
    let mut op = ShFileOp { hwnd: 0, func: 3, from: from.as_ptr(), to: null(), flags: 0x40 | 0x10 | 0x4 | 0x400 | 0x4000, aborted: 0, mappings: null_mut(), title: null() };
    unsafe { SHFileOperationW(&mut op) == 0 }
}

pub fn query_recycle_bin() -> (i64, i64) {
    let mut i = RbInfo { cb: std::mem::size_of::<RbInfo>() as u32, size: 0, items: 0 };
    unsafe {
        if SHQueryRecycleBinW(null(), &mut i) == 0 {
            return (i.size, i.items);
        }
    }
    (0, 0)
}
pub fn empty_recycle_bin() -> bool {
    unsafe { SHEmptyRecycleBinW(0, null(), 7) == 0 }
}

pub fn windows_dir() -> String {
    let mut b = [0u16; 300];
    unsafe { GetWindowsDirectoryW(b.as_mut_ptr(), 300) };
    from_w(&b)
}
/// Classic shell folder lookup (follows OneDrive/relocated Documents, Desktop, ...).
pub fn shell_folder(csidl: i32) -> String {
    let mut b = [0u16; 300];
    unsafe {
        if SHGetFolderPathW(0, csidl, 0, 0, b.as_mut_ptr()) != 0 {
            return String::new();
        }
    }
    from_w(&b)
}
pub fn downloads_folder(profile: &str) -> String {
    let id = Guid(0x374DE290, 0x123F, 0x4565, [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B]);
    unsafe {
        let mut p: *mut u16 = null_mut();
        if SHGetKnownFolderPath(&id, 0, 0, &mut p) == 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            CoTaskMemFree(p as *mut c_void);
            if !s.is_empty() {
                return s;
            }
        }
    }
    join(profile, "Downloads")
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}
/// 2 = removable, 3 = fixed.
pub fn drive_type(root: &str) -> u32 {
    unsafe { GetDriveTypeW(w(root).as_ptr()) }
}
pub fn fixed_drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    let mut v = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) != 0 {
            let root = format!("{}:\\", (b'A' + i as u8) as char);
            if drive_type(&root) == 3 {
                v.push(root);
            }
        }
    }
    v
}
/// (total bytes, free bytes available to this user)
pub fn disk_space(root: &str) -> Option<(u64, u64)> {
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    unsafe {
        if GetDiskFreeSpaceExW(w(root).as_ptr(), &mut avail, &mut total, &mut free) == 0 {
            return None;
        }
    }
    Some((total, avail))
}
pub fn volume_info(root: &str) -> (String, String) {
    let (mut name, mut fs) = ([0u16; 64], [0u16; 32]);
    unsafe {
        GetVolumeInformationW(w(root).as_ptr(), name.as_mut_ptr(), 64, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), 32);
    }
    (from_w(&name), from_w(&fs))
}

pub fn process_running(names: &[&str]) -> bool {
    unsafe {
        let h = CreateToolhelp32Snapshot(2, 0);
        if h == -1 {
            return false;
        }
        let mut e: ProcEntry = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcEntry>() as u32;
        let mut found = false;
        if Process32FirstW(h, &mut e) != 0 {
            loop {
                let exe = from_w(&e.exe).to_lowercase();
                if names.iter().any(|n| exe == format!("{}.exe", n.to_lowercase())) {
                    found = true;
                    break;
                }
                if Process32NextW(h, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(h);
        found
    }
}

/// True when another program holds this file open (sharing violation on an exclusive open).
pub fn locked_by_other(p: &str) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new().read(true).share_mode(0).open(p) {
        Ok(_) => false,
        Err(e) => matches!(e.raw_os_error(), Some(32) | Some(33)),
    }
}

// ---------- installers ----------
pub struct VerInfo {
    pub product: String,
    pub product_version: String,
    pub file_version: String,
}
pub fn version_info(path: &str) -> Option<VerInfo> {
    unsafe {
        let wp = w(path);
        let mut dummy = 0u32;
        let len = GetFileVersionInfoSizeW(wp.as_ptr(), &mut dummy);
        if len == 0 || len > 16 * 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        if GetFileVersionInfoW(wp.as_ptr(), 0, len, buf.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let mut langs: Vec<String> = Vec::new();
        let (mut p, mut n): (*mut c_void, u32) = (null_mut(), 0);
        if VerQueryValueW(buf.as_ptr() as *const c_void, w("\\VarFileInfo\\Translation").as_ptr(), &mut p, &mut n) != 0 && n >= 4 && !p.is_null() {
            let t = p as *const u16;
            langs.push(format!("{:04x}{:04x}", *t, *t.add(1)));
        }
        langs.extend(["040904b0".to_string(), "040904e4".to_string(), "04090000".to_string()]);
        let get = |key: &str| -> String {
            for l in &langs {
                let (mut p, mut n): (*mut c_void, u32) = (null_mut(), 0);
                let q = w(&format!("\\StringFileInfo\\{}\\{}", l, key));
                if VerQueryValueW(buf.as_ptr() as *const c_void, q.as_ptr(), &mut p, &mut n) != 0 && n > 0 && !p.is_null() {
                    let s = from_w(std::slice::from_raw_parts(p as *const u16, n as usize));
                    if !s.trim().is_empty() {
                        return s.trim().to_string();
                    }
                }
            }
            String::new()
        };
        Some(VerInfo { product: get("ProductName"), product_version: get("ProductVersion"), file_version: get("FileVersion") })
    }
}

/// Reads one value from an .msi package's Property table (read-only).
pub fn msi_property(path: &str, prop: &str) -> Option<String> {
    if !prop.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    unsafe {
        let (mut db, mut view, mut rec) = (0u32, 0u32, 0u32);
        if MsiOpenDatabaseW(w(path).as_ptr(), null(), &mut db) != 0 {
            return None;
        }
        let mut out = None;
        let q = w(&format!("SELECT `Value` FROM `Property` WHERE `Property`='{}'", prop));
        if MsiDatabaseOpenViewW(db, q.as_ptr(), &mut view) == 0 {
            if MsiViewExecute(view, 0) == 0 && MsiViewFetch(view, &mut rec) == 0 {
                let mut buf = [0u16; 512];
                let mut n = 512u32;
                if MsiRecordGetStringW(rec, 1, buf.as_mut_ptr(), &mut n) == 0 {
                    out = Some(from_w(&buf));
                }
                MsiCloseHandle(rec);
            }
            MsiCloseHandle(view);
        }
        MsiCloseHandle(db);
        out
    }
}

// ---------- shell ----------
pub fn shell_open(verb: &str, file: &str, params: &str) -> bool {
    unsafe { ShellExecuteW(0, w(verb).as_ptr(), w(file).as_ptr(), w(params).as_ptr(), null(), 1) > 32 }
}

/// Shows a file selected in Explorer, or opens the nearest folder that still exists.
pub fn reveal(path: &str) {
    use std::os::windows::process::CommandExt;
    let mut p = path.to_string();
    if file_exists(&p) {
        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", p)).spawn();
        return;
    }
    while p.len() > 3 && !dir_exists(&p) {
        p = parent(&p).to_string();
    }
    if p.len() == 2 {
        p.push('\\');
    }
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("\"{}\"", p)).spawn();
}

pub fn message_box(text: &str, title: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(0, w(text).as_ptr(), w(title).as_ptr(), flags) }
}

unsafe extern "system" fn enum_cb(hwnd: isize, l: isize) -> i32 {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 {
        *(l as *mut isize) = hwnd;
        return 0;
    }
    1
}
/// Gives this app's own window a dark title bar that blends into the page (Windows 11; dark only on Windows 10).
pub fn style_own_window(caption_bgr: u32, text_bgr: u32) -> bool {
    unsafe {
        let mut hwnd: isize = 0;
        EnumWindows(enum_cb, &mut hwnd as *mut isize as isize);
        if hwnd == 0 {
            return false;
        }
        let on: i32 = 1;
        DwmSetWindowAttribute(hwnd, 20, &on as *const i32 as *const c_void, 4);
        DwmSetWindowAttribute(hwnd, 35, &caption_bgr as *const u32 as *const c_void, 4);
        DwmSetWindowAttribute(hwnd, 34, &caption_bgr as *const u32 as *const c_void, 4);
        DwmSetWindowAttribute(hwnd, 36, &text_bgr as *const u32 as *const c_void, 4);
        true
    }
}

// ---------- links (used by the self-test to build traps) ----------
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateHardLinkW(new: *const u16, existing: *const u16, sec: *mut c_void) -> i32;
}
pub fn hard_link(new: &str, existing: &str) -> bool {
    unsafe { CreateHardLinkW(lp(new).as_ptr(), lp(existing).as_ptr(), null_mut()) != 0 }
}
/// Creates a directory junction `link` -> `target` (what `mklink /J` does).
pub fn junction(link: &str, target: &str) -> bool {
    if std::fs::create_dir(link).is_err() {
        return false;
    }
    let subst: Vec<u16> = format!("\\??\\{}", target.trim_end_matches('\\')).encode_utf16().collect();
    let print: Vec<u16> = target.encode_utf16().collect();
    let mut path: Vec<u16> = subst.clone();
    path.push(0);
    path.extend(&print);
    path.push(0);
    let mut buf: Vec<u8> = Vec::new();
    buf.extend(0xA000_0003u32.to_le_bytes()); // IO_REPARSE_TAG_MOUNT_POINT
    buf.extend(((8 + path.len() * 2) as u16).to_le_bytes());
    buf.extend(0u16.to_le_bytes());
    buf.extend(0u16.to_le_bytes());
    buf.extend(((subst.len() * 2) as u16).to_le_bytes());
    buf.extend((((subst.len() + 1) * 2) as u16).to_le_bytes());
    buf.extend(((print.len() * 2) as u16).to_le_bytes());
    for c in path {
        buf.extend(c.to_le_bytes());
    }
    unsafe {
        let h = CreateFileW(lp(link).as_ptr(), 0x4000_0000, 0, null_mut(), 3, 0x0200_0000 | 0x0020_0000, 0);
        if h == -1 {
            return false;
        }
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 0x0009_00A4, buf.as_ptr() as *const c_void, buf.len() as u32, null_mut(), 0, &mut ret, null_mut()) != 0;
        CloseHandle(h);
        ok
    }
}

// ---------- HTTPS through Windows' own WinHTTP (no external programs) ----------
#[link(name = "winhttp", kind = "raw-dylib")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> isize;
    fn WinHttpSetTimeouts(h: isize, resolve: i32, connect: i32, send: i32, recv: i32) -> i32;
    fn WinHttpConnect(s: isize, host: *const u16, port: u16, r: u32) -> isize;
    fn WinHttpOpenRequest(c: isize, verb: *const u16, path: *const u16, ver: *const u16, refer: *const u16, accept: *const *const u16, flags: u32) -> isize;
    fn WinHttpSendRequest(r: isize, headers: *const u16, hlen: u32, opt: *const c_void, olen: u32, total: u32, ctx: usize) -> i32;
    fn WinHttpReceiveResponse(r: isize, res: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(r: isize, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpQueryOption(h: isize, opt: u32, buf: *mut c_void, len: *mut u32) -> i32;
    fn WinHttpQueryDataAvailable(r: isize, n: *mut u32) -> i32;
    fn WinHttpReadData(r: isize, buf: *mut c_void, n: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: isize) -> i32;
}

struct Hnd(isize);
impl Drop for Hnd {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// GET an https:// URL. With `out`, the body is streamed into that file; otherwise it is returned.
/// `allow` sees the final URL after redirects and can refuse it.
pub fn https_get(url: &str, out: Option<&str>, max: u64, allow: &dyn Fn(&str) -> bool) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("only https is allowed")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    unsafe {
        let s = Hnd(WinHttpOpen(w("SpaceMaster-updater").as_ptr(), 4, null(), null(), 0));
        if s.0 == 0 {
            return Err("could not start a web connection".into());
        }
        WinHttpSetTimeouts(s.0, 15_000, 15_000, 30_000, 60_000);
        let c = Hnd(WinHttpConnect(s.0, w(host).as_ptr(), 443, 0));
        if c.0 == 0 {
            return Err("could not reach GitHub".into());
        }
        let r = Hnd(WinHttpOpenRequest(c.0, w("GET").as_ptr(), w(&path).as_ptr(), null(), null(), null(), 0x0080_0000));
        if r.0 == 0 {
            return Err("could not reach GitHub".into());
        }
        let headers = w("Accept: application/vnd.github+json, application/octet-stream\r\n");
        if WinHttpSendRequest(r.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err("no connection to GitHub".into());
        }
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(r.0, 19 | 0x2000_0000, null(), &mut status as *mut u32 as *mut c_void, &mut len, null_mut());
        if status != 200 {
            return Err(format!("GitHub answered {status}"));
        }
        let mut ubuf = [0u16; 2048];
        let mut ulen = (ubuf.len() * 2) as u32;
        if WinHttpQueryOption(r.0, 34, ubuf.as_mut_ptr() as *mut c_void, &mut ulen) != 0 {
            let final_url = from_w(&ubuf);
            if !allow(&final_url) {
                return Err(format!("refused to download from {final_url}"));
            }
        }
        let mut file = match out {
            Some(p) => Some(std::fs::File::create(p).map_err(|e| e.to_string())?),
            None => None,
        };
        let mut body = Vec::new();
        let mut total = 0u64;
        let mut chunk = vec![0u8; 1 << 16];
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(r.0, &mut avail) == 0 {
                return Err("the download was interrupted".into());
            }
            if avail == 0 {
                break;
            }
            let mut read = 0u32;
            let want = avail.min(chunk.len() as u32);
            if WinHttpReadData(r.0, chunk.as_mut_ptr() as *mut c_void, want, &mut read) == 0 {
                return Err("the download was interrupted".into());
            }
            total += read as u64;
            if total > max {
                return Err("the download is unexpectedly large".into());
            }
            match &mut file {
                Some(f) => std::io::Write::write_all(f, &chunk[..read as usize]).map_err(|e| e.to_string())?,
                None => body.extend_from_slice(&chunk[..read as usize]),
            }
        }
        Ok(body)
    }
}

/// Creates a .lnk shortcut through the shell's own ShellLink object.
pub fn create_shortcut(lnk: &str, target: &str, description: &str) -> bool {
    let clsid = Guid(0x00021401, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    let iid_link = Guid(0x000214F9, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    let iid_file = Guid(0x0000010b, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    type StrFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
    type IconFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32;
    type QiFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
    type RelFn = unsafe extern "system" fn(*mut c_void) -> u32;
    unsafe {
        CoInitializeEx(null_mut(), 2);
        let mut link: *mut c_void = null_mut();
        if CoCreateInstance(&clsid, null_mut(), 1, &iid_link, &mut link) < 0 || link.is_null() {
            return false;
        }
        let vt = *(link as *const *const usize);
        let slot = |i: usize| *vt.add(i);
        let set_path: StrFn = std::mem::transmute(slot(20));
        let set_desc: StrFn = std::mem::transmute(slot(7));
        let set_dir: StrFn = std::mem::transmute(slot(9));
        let set_icon: IconFn = std::mem::transmute(slot(17));
        let qi: QiFn = std::mem::transmute(slot(0));
        let release: RelFn = std::mem::transmute(slot(2));
        set_path(link, w(target).as_ptr());
        set_desc(link, w(description).as_ptr());
        set_dir(link, w(parent(target)).as_ptr());
        set_icon(link, w(target).as_ptr(), 0);
        let mut pf: *mut c_void = null_mut();
        let mut ok = false;
        if qi(link, &iid_file, &mut pf) >= 0 && !pf.is_null() {
            let fvt = *(pf as *const *const usize);
            let save: IconFn = std::mem::transmute(*fvt.add(6));
            let frel: RelFn = std::mem::transmute(*fvt.add(2));
            ok = save(pf, w(lnk).as_ptr(), 1) >= 0;
            frel(pf);
        }
        release(link);
        ok
    }
}
