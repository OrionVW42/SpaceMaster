//! Works out what a picture, video or sound file is: a screenshot, a screen/game recording, a movie or TV
//! episode, a song, or a personal photo. Pure functions on the path, so the self-test can check them.
use crate::win::{ext_of, leaf, parent};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Media {
    Screenshot,
    Recording,
    Video,
    Music,
    Photo,
}

impl Media {
    /// Screenshots and recordings are usually done with; videos, music and photos are your keepsakes.
    pub fn personal(self) -> bool {
        matches!(self, Media::Video | Media::Music | Media::Photo)
    }
    pub fn tab_name(self) -> &'static str {
        match self {
            Media::Screenshot => "Screenshots",
            Media::Recording => "Screen recordings",
            Media::Video => "Videos & movies",
            Media::Music => "Music",
            Media::Photo => "Photos",
        }
    }
}

pub struct Class {
    pub media: Media,
    /// What it is, in plain words: "Screenshot", "TV episode", "Photo from a phone or camera"...
    pub label: &'static str,
    /// The heading it is grouped under: a show's name, an album folder, "Movies"...
    pub group: String,
}

const IMAGE: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".bmp", ".webp", ".heic", ".heif", ".tif", ".tiff", ".raw", ".cr2", ".cr3", ".nef", ".arw", ".dng", ".jxl", ".avif"];
const VIDEO: &[&str] = &[".mp4", ".mkv", ".mov", ".avi", ".webm", ".wmv", ".flv", ".m4v", ".ts", ".mpg", ".mpeg", ".m2ts", ".3gp"];
const AUDIO: &[&str] = &[".mp3", ".flac", ".wav", ".aac", ".ogg", ".m4a", ".wma", ".opus", ".aiff", ".alac"];

const SHOT_DIRS: &[&str] = &["screenshots", "screenshot", "screen shots", "sharex", "lightshot", "greenshot", "snips", "snipping tool"];
const REC_DIRS: &[&str] = &[
    "captures", "obs", "recordings", "screen recordings", "medal", "outplayed", "clips", "highlights", "replays", "shadowplay", "nvidia", "geforce", "steelseries moments",
    "radeon replay", "game dvr", "xbox game bar",
];

fn segs(path: &str) -> Vec<String> {
    parent(path).split('\\').map(|s| s.to_lowercase()).collect()
}
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
/// "2024-05-01 18-22-10.mkv" (OBS), "Game 2024.05.01 - 18.22.10.03.DVR.mp4" (NVIDIA), "20240501_182210" (phones/Game Bar)
fn looks_like_recording_name(name: &str) -> bool {
    let n = name.to_lowercase();
    if n.contains("recording") || n.contains(".dvr.") || n.contains("clip") || n.contains("replay") {
        return true;
    }
    let b = n.as_bytes();
    // OBS: dddd-dd-dd dd-dd-dd
    if b.len() >= 19 && digits(&n[0..4]) && b[4] == b'-' && digits(&n[5..7]) && b[7] == b'-' && digits(&n[8..10]) && b[10] == b' ' && digits(&n[11..13]) && b[13] == b'-' {
        return true;
    }
    // NVIDIA: "... dddd.dd.dd - dd.dd.dd"
    n.split(' ').any(|w| w.len() == 10 && w.as_bytes()[4] == b'.' && w.as_bytes()[7] == b'.' && digits(&w[0..4]) && digits(&w[5..7]) && digits(&w[8..10])) && n.contains(" - ")
}
/// "Show.Name.S02E05.1080p..." -> Some("Show Name")
pub fn tv_show(name: &str) -> Option<String> {
    let b = name.as_bytes();
    for i in 0..b.len().saturating_sub(5) {
        if (b[i] == b'S' || b[i] == b's') && b[i + 1].is_ascii_digit() {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() && j - i <= 2 {
                j += 1;
            }
            if j < b.len() && (b[j] == b'E' || b[j] == b'e') && j + 1 < b.len() && b[j + 1].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
                let show: String = name[..i].chars().map(|c| if c == '.' || c == '_' || c == '-' { ' ' } else { c }).collect();
                let show = show.split_whitespace().collect::<Vec<_>>().join(" ");
                return Some(if show.is_empty() { "TV episodes".into() } else { show });
            }
        }
    }
    None
}

pub fn classify(path: &str, size: i64) -> Option<Class> {
    let ext = ext_of(path);
    let name = leaf(path);
    let low = name.to_lowercase();
    let segs = segs(path);
    let folder = leaf(parent(path)).to_string();
    let in_dirs = |list: &[&str]| segs.iter().any(|s| list.contains(&s.as_str()));
    if IMAGE.contains(&ext.as_str()) {
        let shot = in_dirs(SHOT_DIRS)
            || low.contains("screenshot")
            || low.contains("screen shot")
            || low.starts_with("snip")
            || low.starts_with("capture")
            || (segs.iter().any(|s| s == "captures") && segs.iter().any(|s| s == "videos"));
        if shot {
            return Some(Class { media: Media::Screenshot, label: "Screenshot", group: String::new() });
        }
        let camera = ["img_", "img-", "dsc", "pxl_", "mvimg", "dcim", "photo_", "wp_", "signal-"].iter().any(|p| low.starts_with(p)) || segs.iter().any(|s| s == "dcim" || s.contains("camera roll") || s == "camera");
        return Some(Class { media: Media::Photo, label: if camera { "Photo from a phone or camera" } else { "Picture" }, group: folder });
    }
    if VIDEO.contains(&ext.as_str()) {
        if in_dirs(REC_DIRS) || looks_like_recording_name(name) {
            return Some(Class { media: Media::Recording, label: "Screen or game recording", group: String::new() });
        }
        if let Some(show) = tv_show(name) {
            return Some(Class { media: Media::Video, label: "TV episode", group: show });
        }
        let movie = size >= 600 * 1024 * 1024;
        return Some(Class { media: Media::Video, label: if movie { "Movie" } else { "Video" }, group: if movie { "Movies".into() } else { format!("Videos in {folder}") } });
    }
    if AUDIO.contains(&ext.as_str()) {
        return Some(Class { media: Media::Music, label: "Song or audio", group: folder });
    }
    None
}
