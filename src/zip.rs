//! Reads a .zip's table of contents (read-only, nothing is unpacked) and checks whether its files
//! already exist extracted on disk, so the user can see "zip vs the files from the zip".
use crate::win::{self, join, leaf, parent};
use std::io::{Read, Seek, SeekFrom};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum ZipState {
    Full,
    Partial,
    None,
    Unreadable,
}

#[derive(Clone, Debug)]
pub struct ZipCheck {
    pub state: ZipState,
    pub files: usize,
    pub matched: usize,
    pub folder: String,
}

fn u16le(b: &[u8], o: usize) -> u64 {
    u16::from_le_bytes([b[o], b[o + 1]]) as u64
}
fn u32le(b: &[u8], o: usize) -> u64 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as u64
}
fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap_or([0; 8]))
}

/// (relative path with backslashes, uncompressed size) of every file in the zip. None if it is not a readable zip.
pub fn entries(path: &str) -> Option<Vec<(String, u64)>> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(7).open(path).ok()?;
    let size = f.metadata().ok()?.len();
    if size < 22 {
        return None;
    }
    let tail_len = size.min(65_557 + 22);
    f.seek(SeekFrom::Start(size - tail_len)).ok()?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail).ok()?;
    let eocd = (0..=tail.len() - 22).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let (mut count, mut cd_size, mut cd_off) = (u16le(&tail, eocd + 10), u32le(&tail, eocd + 12), u32le(&tail, eocd + 16));
    if (cd_off == 0xFFFF_FFFF || count == 0xFFFF || cd_size == 0xFFFF_FFFF) && eocd >= 20 && tail[eocd - 20..eocd - 16] == [0x50, 0x4b, 0x06, 0x07] {
        // ZIP64
        let z_off = u64le(&tail, eocd - 20 + 8);
        let mut z = [0u8; 56];
        f.seek(SeekFrom::Start(z_off)).ok()?;
        f.read_exact(&mut z).ok()?;
        if z[0..4] != [0x50, 0x4b, 0x06, 0x06] {
            return None;
        }
        count = u64le(&z, 32);
        cd_size = u64le(&z, 40);
        cd_off = u64le(&z, 48);
    }
    if cd_size == 0 || cd_size > 128 * 1024 * 1024 || cd_off + cd_size > size {
        return None;
    }
    let mut cd = vec![0u8; cd_size as usize];
    f.seek(SeekFrom::Start(cd_off)).ok()?;
    f.read_exact(&mut cd).ok()?;
    let mut out = Vec::new();
    let mut p = 0usize;
    for _ in 0..count.min(500_000) {
        if p + 46 > cd.len() || cd[p..p + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let mut usize_ = u32le(&cd, p + 24);
        let (nl, el, cl) = (u16le(&cd, p + 28) as usize, u16le(&cd, p + 30) as usize, u16le(&cd, p + 32) as usize);
        if p + 46 + nl + el > cd.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd[p + 46..p + 46 + nl]).to_string();
        if usize_ == 0xFFFF_FFFF {
            let ex = &cd[p + 46 + nl..p + 46 + nl + el];
            let mut q = 0;
            while q + 4 <= ex.len() {
                let (id, len) = (u16le(ex, q), u16le(ex, q + 2) as usize);
                if id == 1 && q + 4 + 8 <= ex.len() {
                    usize_ = u64le(ex, q + 4);
                }
                q += 4 + len;
            }
        }
        if !name.ends_with('/') && !name.ends_with('\\') && !name.contains("..") {
            out.push((name.replace('/', "\\"), usize_));
        }
        p += 46 + nl + el + cl;
    }
    Some(out)
}

/// Does a copy of the zip's contents already sit on disk next to it?
/// Tries the places Windows and 7-Zip extract to: a folder named after the zip, or right beside it.
pub fn check(path: &str) -> ZipCheck {
    let Some(list) = entries(path) else {
        return ZipCheck { state: ZipState::Unreadable, files: 0, matched: 0, folder: String::new() };
    };
    let files = list.len();
    if files == 0 {
        return ZipCheck { state: ZipState::None, files, matched: 0, folder: String::new() };
    }
    let dir = parent(path).to_string();
    let name = leaf(path);
    let stem = match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    };
    let stem_dir = join(&dir, stem);
    // Look at up to 400 files spread across the archive: enough to tell, cheap even for huge zips.
    let step = (files / 400).max(1);
    let sample: Vec<&(String, u64)> = list.iter().step_by(step).collect();
    let strip_top = |rel: &str| -> String { rel.split_once('\\').map(|x| x.1.to_string()).unwrap_or_else(|| rel.to_string()) };
    let mut best = (0usize, String::new());
    for (base, strip) in [(stem_dir.clone(), false), (stem_dir.clone(), true), (dir.clone(), false)] {
        if !win::dir_exists(&base) {
            continue;
        }
        // Beside the zip only counts when the zip has its own top folder (otherwise any loose file could match).
        if base == dir && !list.iter().all(|(r, _)| r.contains('\\')) {
            continue;
        }
        let hit = sample
            .iter()
            .filter(|(rel, sz)| {
                let rel = if strip { strip_top(rel) } else { rel.clone() };
                std::fs::metadata(join(&base, &rel)).map(|m| m.is_file() && m.len() == *sz).unwrap_or(false)
            })
            .count();
        if hit > best.0 {
            let shown = if base == dir { join(&dir, list[0].0.split('\\').next().unwrap_or("")) } else { base.clone() };
            best = (hit, shown);
        }
    }
    let ratio = best.0 as f64 / sample.len() as f64;
    let matched = ((ratio * files as f64).round() as usize).min(files);
    let state = if ratio >= 0.98 {
        ZipState::Full
    } else if ratio >= 0.2 {
        ZipState::Partial
    } else {
        ZipState::None
    };
    ZipCheck { state, files, matched, folder: if state == ZipState::None { String::new() } else { best.1 } }
}
