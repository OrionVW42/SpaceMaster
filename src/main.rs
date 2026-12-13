#![windows_subsystem = "windows"]
//! SpaceMaster 2: a safe disk space cleaner for Windows 10/11. Nothing to install; runs as a single .exe.
mod engine;
mod media;
mod guard;
mod rules;
mod scan;
mod theme;
mod ui;
mod demo;
mod update;
mod win;
mod zip;

use eframe::egui;
use std::sync::Arc;

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

fn logo_icon() -> Option<egui::IconData> {
    let mut dec = png::Decoder::new(LOGO_PNG);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some(egui::IconData { rgba, width: info.width, height: info.height })
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn page_from(name: &str) -> ui::Page {
    use rules::Cat::*;
    match name.to_lowercase().as_str() {
        "system" => ui::Page::Cat(System),
        "apps" => ui::Page::Cat(Apps),
        "games" => ui::Page::Cat(Games),
        "ai" => ui::Page::Cat(Ai),
        "downloads" => ui::Page::Cat(Downloads),
        "large" => ui::Page::Cat(Large),
        "dupes" => ui::Page::Cat(Dupes),
        "leftovers" => ui::Page::Cat(Leftovers),
        "settings" => ui::Page::Settings,
        "media" => ui::Page::Cat(Media),
        _ => ui::Page::Overview,
    }
}

fn uninstall(quiet: bool) {
    use winreg::enums::HKEY_CURRENT_USER;
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let expected = format!("{local}\\Programs\\SpaceMaster");
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string())).unwrap_or_default();
    if !quiet && win::message_box("Remove SpaceMaster from this PC?", "SpaceMaster", 0x4 | 0x20) != 6 {
        return;
    }
    for lnk in [format!("{}\\SpaceMaster.lnk", win::shell_folder(0x02)), format!("{}\\SpaceMaster.lnk", win::shell_folder(0x10))] {
        let _ = std::fs::remove_file(lnk);
    }
    let _ = winreg::RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\SpaceMaster");
    let _ = std::fs::remove_dir_all(update::data_dir()); // settings + any downloaded update
    if !local.is_empty() && win::eq_ic(dir.trim_end_matches('\\'), &expected) {
        // A running exe can't be deleted, but it can be moved: park it in Temp (Windows clears that), then remove the folder.
        if let Ok(me) = std::env::current_exe() {
            let parked = std::env::temp_dir().join(format!("SpaceMaster-removed-{}.tmp", std::process::id()));
            let _ = std::fs::rename(&me, &parked);
        }
        let _ = std::env::set_current_dir(std::env::temp_dir());
        let _ = std::fs::remove_dir_all(&expected);
    }
    if !quiet {
        win::message_box("SpaceMaster has been removed.", "SpaceMaster", 0x40);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 4 && args[1] == "--selftest" {
        let ok = engine::self_test(&args[2], &args[3]);
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.len() >= 3 && args[1] == "--report" {
        let skip: std::collections::HashSet<String> = arg(&args, "--skip").map(|s| s.split(';').map(|d| d.to_uppercase()).collect()).unwrap_or_default();
        engine::report(&args[2], &skip);
        return;
    }
    if args.len() >= 3 && args[1] == "--update-check" {
        // Headless check + download, for testing the updater: writes each status to the given file.
        let log = args[2].clone();
        let lines = std::sync::Mutex::new(String::new());
        update::check_and_download(&|s| lines.lock().map(|mut l| l.push_str(&format!("{s:?}\n"))).unwrap_or(()));
        let _ = std::fs::write(log, lines.into_inner().unwrap_or_default());
        return;
    }
    if args.len() >= 2 && args[1] == "--uninstall" {
        uninstall(args.iter().any(|a| a == "--quiet"));
        return;
    }
    let demo = args.iter().any(|a| a == "--demo");
    if arg(&args, "--shot").is_none() && !demo {
        std::thread::spawn(update::cleanup_old);
        // An update downloaded last time is swapped in before the window opens.
        if update::auto_update() && update::apply_and_restart(&args) {
            return;
        }
    }
    let shot = arg(&args, "--shot").map(|file| ui::ShotCfg {
        file,
        page: page_from(&arg(&args, "--page").unwrap_or_default()),
        review: args.iter().any(|a| a == "--review"),
        extras: args.iter().any(|a| a == "--extras"),
        group: arg(&args, "--group"),
        untick: args.iter().any(|a| a == "--untick"),
        scan_shot: arg(&args, "--page").as_deref() == Some("scanning"),
        tick_personal: args.iter().any(|a| a == "--tick-personal"),
        frames: 0,
        sent: false,
    });

    let mut vp = egui::ViewportBuilder::default().with_title("SpaceMaster").with_inner_size([1320.0, 860.0]).with_min_inner_size([1080.0, 700.0]);
    if let Some(icon) = logo_icon() {
        vp = vp.with_icon(Arc::new(icon));
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: true, ..Default::default() };
    let updated = args.iter().any(|a| a == "--updated");
    let result = eframe::run_native("SpaceMaster", opts, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, shot, demo, updated)))));
    if let Err(e) = result {
        win::message_box(
            &format!("SpaceMaster could not open its window on this PC, so it closed. Nothing was changed.\n\nDetails: {e}\n\nUpdating the graphics driver usually fixes this."),
            "SpaceMaster",
            0x30,
        );
    }
}
