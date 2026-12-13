//! Release builder, run with `cargo ship` (an alias in .cargo/config.toml).
//! 1. builds SpaceMaster.exe and writes the icon + manifest into it,
//! 2. builds SpaceMasterSetup.exe with that exe inside, and stamps it too,
//! 3. writes dist/spacemaster-update.json (version, SHA-256, size) for the self-updater,
//! 4. refuses to finish if the builder's user name or home folder ended up inside either exe.
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const TARGET: &str = "x86_64-pc-windows-gnullvm";

fn fail(msg: &str) -> ! {
    eprintln!("ship: {msg}");
    std::process::exit(1);
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The GNU-LLVM linker resolves Windows DLLs from import copies; make them from the system's own DLLs.
fn implibs() {
    let dir = root().join("implibs");
    let _ = std::fs::create_dir_all(&dir);
    let sys = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("System32");
    for (src, dst) in [
        ("opengl32.dll", "opengl32.dll"),
        ("shell32.dll", "shell32.dll"),
        ("gdi32.dll", "gdi32.dll"),
        ("advapi32.dll", "advapi32.dll"),
        ("msimg32.dll", "msimg32.dll"),
        ("winspool.drv", "winspool.dll"),
    ] {
        if !dir.join(dst).exists() {
            std::fs::copy(sys.join(src), dir.join(dst)).unwrap_or_else(|e| fail(&format!("cannot copy {src}: {e}")));
        }
    }
}

fn rustflags() -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let cargo_home = std::env::var("CARGO_HOME").unwrap_or_else(|_| format!("{home}\\.cargo"));
    let rustup_home = std::env::var("RUSTUP_HOME").unwrap_or_else(|_| format!("{home}\\.rustup"));
    let r = root().to_string_lossy().to_string();
    // Separated by 0x1f (CARGO_ENCODED_RUSTFLAGS) so paths with spaces survive.
    [
        "-C",
        "linker-flavor=ld.lld",
        "-C",
        "link-self-contained=yes",
        "-L",
        &format!("native={}", root().join("implibs").display()),
        &format!("--remap-path-prefix={cargo_home}=cargo"),
        &format!("--remap-path-prefix={rustup_home}=rustup"),
        &format!("--remap-path-prefix={r}=spacemaster"),
        &format!("--remap-path-prefix={home}=home"),
    ]
    .join("\u{1f}")
}

fn cargo(args: &[&str], extra_env: &[(&str, String)]) {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.args(args).current_dir(root()).env("CARGO_ENCODED_RUSTFLAGS", rustflags()).env("CARGO_TARGET_DIR", root().join("target").join("ship"));
    for (k, v) in extra_env {
        c.env(k, v);
    }
    let ok = c.status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        fail(&format!("cargo {} failed", args.join(" ")));
    }
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn BeginUpdateResourceW(file: *const u16, delete_existing: i32) -> isize;
    fn UpdateResourceW(h: isize, typ: *const u16, name: *const u16, lang: u16, data: *const u8, len: u32) -> i32;
    fn EndUpdateResourceW(h: isize, discard: i32) -> i32;
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn int_res(id: u16) -> *const u16 {
    id as usize as *const u16
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(Some(0)).flat_map(|c| c.to_le_bytes()).collect()
}
fn pad4(b: &mut Vec<u8>) {
    while b.len() % 4 != 0 {
        b.push(0);
    }
}
/// One node of a VS_VERSIONINFO tree: length, value length, type, key, value, children.
fn vnode(key: &str, value: &[u8], value_len: u16, kind: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    b.extend(value_len.to_le_bytes());
    b.extend(kind.to_le_bytes());
    b.extend(utf16z(key));
    pad4(&mut b);
    b.extend(value);
    for c in children {
        pad4(&mut b);
        b.extend(c);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}
/// The "Details" tab of the file's Properties: product, publisher, version, copyright.
fn version_info(description: &str, original: &str) -> Vec<u8> {
    let v: Vec<u32> = env!("CARGO_PKG_VERSION").split('.').map(|x| x.parse().unwrap_or(0)).collect();
    let (ma, mi, pa) = (v[0], *v.get(1).unwrap_or(&0), *v.get(2).unwrap_or(&0));
    let ms = (ma << 16) | mi;
    let ls = pa << 16;
    let mut fixed = Vec::new();
    for x in [0xFEEF_04BDu32, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0] {
        fixed.extend(x.to_le_bytes());
    }
    let ver = format!("{ma}.{mi}.{pa}.0");
    let pairs = [
        ("CompanyName", "OrionVW42"),
        ("FileDescription", description),
        ("FileVersion", ver.as_str()),
        ("InternalName", original.trim_end_matches(".exe")),
        ("LegalCopyright", "Copyright (c) 2026 OrionVW42. MIT License."),
        ("OriginalFilename", original),
        ("ProductName", "SpaceMaster"),
        ("ProductVersion", env!("CARGO_PKG_VERSION")),
        ("Comments", "Open source: github.com/OrionVW42/SpaceMaster"),
    ];
    let strings: Vec<Vec<u8>> = pairs.iter().map(|(k, val)| vnode(k, &utf16z(val), (val.encode_utf16().count() + 1) as u16, 1, &[])).collect();
    let table = vnode("040904b0", &[], 0, 1, &strings);
    let sfi = vnode("StringFileInfo", &[], 0, 1, &[table]);
    let var = vnode("Translation", &0x04b0_0409u32.to_le_bytes(), 4, 0, &[]);
    let vfi = vnode("VarFileInfo", &[], 0, 1, &[var]);
    vnode("VS_VERSION_INFO", &fixed, 52, 0, &[sfi, vfi])
}

/// Writes the icon (all sizes), the application manifest and the version info into a finished exe.
fn stamp(exe: &Path, description: &str) {
    let original = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let vinfo = version_info(description, &original);
    let ico = std::fs::read(root().join("assets/app.ico")).unwrap_or_else(|e| fail(&format!("icon: {e}")));
    let manifest = std::fs::read(root().join("assets/app.manifest")).unwrap_or_else(|e| fail(&format!("manifest: {e}")));
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    unsafe {
        let h = BeginUpdateResourceW(wide(exe).as_ptr(), 0);
        if h == 0 {
            fail("cannot open exe for resource update");
        }
        let mut group: Vec<u8> = ico[0..6].to_vec();
        let mut ok = true;
        for i in 0..count {
            let e = &ico[6 + i * 16..6 + (i + 1) * 16];
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            let id = (i + 1) as u16;
            group.extend_from_slice(&e[0..12]);
            group.extend_from_slice(&id.to_le_bytes());
            ok &= UpdateResourceW(h, int_res(3), int_res(id), 0x0409, ico[off..off + size].as_ptr(), size as u32) != 0;
        }
        ok &= UpdateResourceW(h, int_res(14), int_res(1), 0x0409, group.as_ptr(), group.len() as u32) != 0;
        ok &= UpdateResourceW(h, int_res(24), int_res(1), 0x0409, manifest.as_ptr(), manifest.len() as u32) != 0;
        ok &= UpdateResourceW(h, int_res(16), int_res(1), 0x0409, vinfo.as_ptr(), vinfo.len() as u32) != 0;
        if EndUpdateResourceW(h, if ok { 0 } else { 1 }) == 0 || !ok {
            fail("resource update failed");
        }
    }
}

// SHA-256 (FIPS 180-4), small and dependency-free.
fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    let bits = (data.len() as u64) * 8;
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend(bits.to_be_bytes());
    for chunk in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// Fails if anything that identifies the builder (user name, home folder) is inside the file, as UTF-8 or UTF-16.
fn privacy_check(file: &Path) {
    let data = std::fs::read(file).unwrap_or_default().to_ascii_lowercase();
    let mut needles: Vec<String> = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        needles.push(home.to_lowercase());
        needles.push(home.to_lowercase().replace('\\', "/"));
    }
    if let Ok(user) = std::env::var("USERNAME") {
        needles.push(format!("users\\{}", user.to_lowercase()));
        needles.push(format!("users/{}", user.to_lowercase()));
    }
    if let Ok(pc) = std::env::var("COMPUTERNAME") {
        if pc.len() >= 4 {
            needles.push(pc.to_lowercase());
        }
    }
    for n in needles {
        let utf16: Vec<u8> = n.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        for pat in [n.as_bytes().to_vec(), utf16] {
            if !pat.is_empty() && data.windows(pat.len()).any(|w| w == pat.as_slice()) {
                fail(&format!("{} contains a personal path or name; not shipping it", file.display()));
            }
        }
    }
}

fn main() {
    let version = env!("CARGO_PKG_VERSION");
    implibs();
    let dist = root().join("dist");
    let _ = std::fs::create_dir_all(&dist);
    let built = root().join("target").join("ship").join(TARGET).join("release");

    println!("ship: building SpaceMaster {version}");
    cargo(&["build", "--release", "--bin", "SpaceMaster"], &[]);
    let app = dist.join("SpaceMaster.exe");
    std::fs::copy(built.join("SpaceMaster.exe"), &app).unwrap_or_else(|e| fail(&e.to_string()));
    stamp(&app, "SpaceMaster - safe disk space cleaner");
    privacy_check(&app);

    println!("ship: building the installer");
    cargo(&["build", "--release", "-p", "spacemaster-setup"], &[("SM_APP_EXE", app.to_string_lossy().to_string())]);
    let setup = dist.join("SpaceMasterSetup.exe");
    std::fs::copy(built.join("SpaceMasterSetup.exe"), &setup).unwrap_or_else(|e| fail(&e.to_string()));
    stamp(&setup, "SpaceMaster Setup");
    privacy_check(&setup);

    let bytes = std::fs::read(&app).unwrap_or_default();
    let manifest = format!("{{\n  \"version\": \"{version}\",\n  \"sha256\": \"{}\",\n  \"size\": {}\n}}\n", sha256(&bytes), bytes.len());
    std::fs::write(dist.join("spacemaster-update.json"), manifest).unwrap_or_else(|e| fail(&e.to_string()));
    for f in ["SpaceMaster.exe", "SpaceMasterSetup.exe", "spacemaster-update.json"] {
        let len = std::fs::metadata(dist.join(f)).map(|m| m.len()).unwrap_or(0);
        println!("ship: dist\\{f:<26} {:>10} KB", len / 1024);
    }
    println!("ship: done, no personal paths or names inside");
}
