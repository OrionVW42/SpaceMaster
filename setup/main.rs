#![windows_subsystem = "windows"]
//! SpaceMaster installer. Per-user (no administrator prompt): copies the app to %LocalAppData%\Programs\SpaceMaster,
//! adds Start menu / Desktop shortcuts and an entry in Windows' "Installed apps". The app carries its own uninstaller.
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Rounding, Sense, Stroke, Vec2};
use std::ffi::c_void;
use std::ptr::null_mut;

const APP: &[u8] = include_bytes!(env!("SM_APP_EXE"));
const VERSION: &str = env!("CARGO_PKG_VERSION");

const BG: Color32 = Color32::from_rgb(7, 9, 14);
const CARD: Color32 = Color32::from_rgb(16, 21, 33);
const LINE: Color32 = Color32::from_rgb(30, 38, 56);
const TEXT: Color32 = Color32::from_rgb(232, 236, 245);
const SUB: Color32 = Color32::from_rgb(170, 178, 196);
const ACCENT: Color32 = Color32::from_rgb(94, 234, 212);
const ACCENT2: Color32 = Color32::from_rgb(129, 140, 255);
const SAFE: Color32 = Color32::from_rgb(52, 211, 153);
const OPT: Color32 = Color32::from_rgb(251, 191, 36);
const DANGER: Color32 = Color32::from_rgb(248, 113, 113);

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetFolderPathW(hwnd: isize, csidl: i32, token: isize, flags: u32, buf: *mut u16) -> i32;
    fn ShellExecuteW(hwnd: isize, verb: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> i32;
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn folder(csidl: i32) -> String {
    let mut b = [0u16; 300];
    unsafe { SHGetFolderPathW(0, csidl, 0, 0, b.as_mut_ptr()) };
    let n = b.iter().position(|&c| c == 0).unwrap_or(0);
    String::from_utf16_lossy(&b[..n])
}
fn install_dir() -> String {
    format!("{}\\Programs\\SpaceMaster", folder(0x1c))
}

/// Creates a .lnk through the shell's own ShellLink object.
fn shortcut(lnk: &str, target: &str) -> bool {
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
        let dir = target.rsplit_once('\\').map(|x| x.0).unwrap_or("");
        set_path(link, w(target).as_ptr());
        set_desc(link, w("SpaceMaster - safe disk space cleaner").as_ptr());
        set_dir(link, w(dir).as_ptr());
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

/// The installed copy is running when Windows won't let us open its exe for writing.
fn app_running() -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    let exe = format!("{}\\SpaceMaster.exe", install_dir());
    if !std::path::Path::new(&exe).exists() {
        return false;
    }
    match std::fs::OpenOptions::new().write(true).share_mode(0).open(&exe) {
        Ok(_) => false,
        Err(e) => matches!(e.raw_os_error(), Some(32) | Some(33)),
    }
}

fn do_install(desktop: bool) -> Result<String, String> {
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = format!("{dir}\\SpaceMaster.exe");
    let tmp = format!("{dir}\\SpaceMaster.exe.new");
    std::fs::write(&tmp, APP).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &exe).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    shortcut(&format!("{}\\SpaceMaster.lnk", folder(0x02)), &exe);
    let desk = format!("{}\\SpaceMaster.lnk", folder(0x10));
    if desktop {
        shortcut(&desk, &exe);
    }
    let (k, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\SpaceMaster")
        .map_err(|e| e.to_string())?;
    let _ = k.set_value("DisplayName", &"SpaceMaster");
    let _ = k.set_value("DisplayVersion", &VERSION);
    let _ = k.set_value("Publisher", &"SpaceMaster");
    let _ = k.set_value("DisplayIcon", &exe);
    let _ = k.set_value("InstallLocation", &dir);
    let _ = k.set_value("UninstallString", &format!("\"{exe}\" --uninstall"));
    let _ = k.set_value("QuietUninstallString", &format!("\"{exe}\" --uninstall --quiet"));
    let _ = k.set_value("NoModify", &1u32);
    let _ = k.set_value("NoRepair", &1u32);
    let _ = k.set_value("EstimatedSize", &((APP.len() / 1024) as u32));
    Ok(exe)
}

struct Setup {
    desktop: bool,
    launch: bool,
    /// The installed program, opened when Finish is pressed (if "open" is ticked) - never before.
    exe: Option<String>,
    note: (String, Color32),
    done: bool,
}

fn fonts(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    let dir = format!("{}\\Fonts", std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()));
    let fallback = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (key, file) in [("ui", "segoeui.ttf"), ("sb", "seguisb.ttf"), ("b", "segoeuib.ttf")] {
        if let Ok(bytes) = std::fs::read(format!("{dir}\\{file}")) {
            f.font_data.insert(key.into(), egui::FontData::from_owned(bytes));
            let mut v = vec![key.to_string()];
            v.extend(fallback.iter().cloned());
            if key == "ui" {
                f.families.insert(FontFamily::Proportional, v);
            } else {
                f.families.insert(FontFamily::Name(key.into()), v);
            }
        } else if key != "ui" {
            f.families.insert(FontFamily::Name(key.into()), fallback.clone());
        }
    }
    ctx.set_fonts(f);
}
fn fam(n: &str, s: f32) -> FontId {
    FontId::new(s, FontFamily::Name(n.into()))
}

fn check(ui: &mut egui::Ui, on: &mut bool, label: &str, enabled: bool) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *on = !*on;
    }
    let p = ui.painter();
    let b = Rect::from_center_size(Pos2::new(r.left() + 10.0, r.center().y), Vec2::splat(20.0));
    if *on {
        p.rect_filled(b, Rounding::same(6.0), if enabled { ACCENT } else { ACCENT.gamma_multiply(0.4) });
        let c = b.center();
        p.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x - 1.5, c.y + 4.0)], Stroke::new(2.4, BG));
        p.line_segment([Pos2::new(c.x - 1.5, c.y + 4.0), Pos2::new(c.x + 5.5, c.y - 4.0)], Stroke::new(2.4, BG));
    } else {
        p.rect_stroke(b, Rounding::same(6.0), Stroke::new(1.4, Color32::from_rgb(58, 68, 92)));
    }
    p.text(Pos2::new(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), if enabled { TEXT } else { SUB });
}

fn btn(ui: &mut egui::Ui, label: &str, primary: bool) -> bool {
    let font = fam("sb", 14.0);
    let tw = ui.fonts(|f| f.layout_no_wrap(label.into(), font.clone(), TEXT).size().x);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(tw + 44.0, 40.0), Sense::click());
    let hov = resp.hovered();
    let p = ui.painter();
    if primary {
        p.rect_filled(r.expand(3.0), Rounding::same(23.0), ACCENT.gamma_multiply(if hov { 0.25 } else { 0.12 }));
        p.rect_filled(r, Rounding::same(20.0), ACCENT);
        p.text(r.center(), Align2::CENTER_CENTER, label, font, Color32::from_rgb(4, 30, 27));
    } else {
        p.rect_filled(r, Rounding::same(20.0), if hov { Color32::from_rgb(22, 29, 45) } else { CARD });
        p.rect_stroke(r, Rounding::same(20.0), Stroke::new(1.0, LINE));
        p.text(r.center(), Align2::CENTER_CENTER, label, font, TEXT);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl eframe::App for Setup {
    fn update(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::same(36.0))).show(ctx, |ui| {
            let p = ui.painter().clone();
            let full = ui.max_rect();
            p.rect_filled(Rect::from_min_size(Pos2::new(full.left() - 36.0, full.top() - 36.0), Vec2::new(full.width() + 72.0, 3.0)), Rounding::ZERO, ACCENT);
            let c = Pos2::new(full.left() + 26.0, full.top() + 26.0);
            p.circle_stroke(c, 22.0, Stroke::new(4.0, ACCENT2.gamma_multiply(0.4)));
            p.circle_stroke(c, 22.0, Stroke::new(4.0, ACCENT));
            p.circle_filled(c, 7.0, ACCENT2);
            ui.add_space(64.0);
            ui.label(egui::RichText::new("Install SpaceMaster").font(fam("b", 26.0)).color(TEXT));
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("Installs for your Windows account only. No administrator rights needed, nothing runs in the background, and it can be removed from Settings > Apps at any time.")
                    .font(FontId::proportional(13.5))
                    .color(SUB),
            );
            ui.add_space(16.0);
            let en = !self.done;
            check(ui, &mut self.desktop, "Add a shortcut to the Desktop", en);
            check(ui, &mut self.launch, "Open SpaceMaster when I press Finish", true);
            ui.add_space(10.0);
            ui.label(egui::RichText::new(&self.note.0).font(FontId::proportional(12.5)).color(self.note.1));
            let br = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - 44.0), full.max);
            ui.allocate_ui_at_rect(br, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.done {
                        if btn(ui, "Finish", true) {
                            if self.launch {
                                if let Some(exe) = &self.exe {
                                    unsafe { ShellExecuteW(0, w("open").as_ptr(), w(exe).as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
                                }
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    } else {
                        if btn(ui, "Install", true) {
                            if app_running() {
                                self.note = ("SpaceMaster is running. Close it, then press Install again.".into(), OPT);
                            } else {
                                match do_install(self.desktop) {
                                    Ok(exe) => {
                                        self.exe = Some(exe);
                                        self.note = ("Installed. You'll find SpaceMaster in the Start menu. Press Finish to close this window.".into(), SAFE);
                                        self.done = true;
                                    }
                                    Err(e) => self.note = (format!("Could not install: {e}"), DANGER),
                                }
                            }
                        }
                        if btn(ui, "Cancel", false) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                });
            });
        });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "/S" || a == "/silent") {
        // unattended install, no window
        std::process::exit(if do_install(true).is_ok() { 0 } else { 1 });
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("SpaceMaster Setup").with_inner_size([540.0, 420.0]).with_resizable(false),
        centered: true,
        ..Default::default()
    };
    let note = (format!("Location: {}", install_dir()), SUB);
    let _ = eframe::run_native(
        "SpaceMaster Setup",
        opts,
        Box::new(move |cc| {
            fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(Setup { desktop: true, launch: true, exe: None, note, done: false }))
        }),
    );
}
