//! Made-up sample results for screenshots (`--demo`): no real files, folders or names from the PC it runs on.
use crate::rules::{Act, Cat, Item, Safety};
use crate::zip::{ZipCheck, ZipState};

const GB: i64 = 1024 * 1024 * 1024;
const MB: i64 = 1024 * 1024;
const U: &str = "C:\\Users\\Alex";

fn days(n: i64) -> i64 {
    crate::win::now_ft() - n * 864_000_000_000
}

fn cache(cat: Cat, title: &str, detail: &str, s: Safety, size: i64, paths: &[&str]) -> Item {
    let mut it = Item::new(cat, title, detail, s, Act::Contents);
    it.size = size;
    it.paths = paths.iter().map(|p| p.replace("{U}", U)).collect();
    it
}

fn file(cat: Cat, path: &str, kind: &str, size: i64, age: i64) -> Item {
    let path = path.replace("{U}", U);
    let mut it = Item::new(cat, crate::win::leaf(&path), "Your file. Nothing is pre-selected here; if you pick it, it goes to the Recycle Bin.", Safety::Review, Act::Personal);
    it.paths.push(path);
    it.kind = kind.into();
    it.size = size;
    it.write = days(age);
    it
}

fn zipped(mut it: Item, state: ZipState, files: usize, folder: &str) -> Item {
    let folder = folder.replace("{U}", U);
    it.note = match state {
        ZipState::Full => format!("Already extracted: all {files} files are in {folder} with the same sizes"),
        ZipState::Partial => format!("Partly extracted: about {} of {files} files are in {folder}", files / 2),
        _ => format!("Not extracted next to it ({files} files inside)"),
    };
    it.zip = Some(ZipCheck { state, files, matched: files, folder });
    it
}

pub fn items() -> Vec<Item> {
    let mut v = Vec::new();
    let s = Safety::Safe;
    let o = Safety::Optional;
    v.push(cache(Cat::System, "Temporary files", "Leftover working files from apps and installers. Only files untouched for 24+ hours; anything in use is skipped.", s, 2 * GB + 310 * MB, &["{U}\\AppData\\Local\\Temp"]));
    v.push(cache(Cat::System, "Windows Update downloads (already installed)", "Installer payloads Windows keeps after updates finish. Windows re-downloads anything it still needs.", s, 3 * GB + 120 * MB, &["C:\\Windows\\SoftwareDistribution\\Download"]));
    v.push(cache(Cat::System, "Error reports", "Queued and archived crash reports for Microsoft.", s, 412 * MB, &["{U}\\AppData\\Local\\Microsoft\\Windows\\WER\\ReportArchive"]));
    v.push(cache(Cat::System, "App crash dumps", "Memory snapshots saved when a program crashed. Only useful to developers.", s, 1 * GB + 80 * MB, &["{U}\\AppData\\Local\\CrashDumps"]));
    let mut dism = Item::new(Cat::System, "Windows component store cleanup", "Runs Microsoft's own DISM cleanup to remove superseded update files from WinSxS. Takes a few minutes.", o, Act::Dism);
    dism.size_unknown = true;
    v.push(dism);
    let mut hib = Item::new(Cat::System, "Hibernation file (C:\\hiberfil.sys)", "Used by Hibernate and Fast Startup. Turn hibernation off yourself to remove it: powercfg /h off.", Safety::Locked, Act::Info);
    hib.lock_label = "INFO";
    hib.size = 12 * GB;
    v.push(hib);

    for (name, size) in [("Google Chrome", 2 * GB + 600 * MB), ("Microsoft Edge", 1 * GB + 200 * MB), ("Discord", 740 * MB), ("Spotify", 0)] {
        if size > 0 {
            let mut it = cache(Cat::Apps, &format!("{name} cache"), "Web cache, compiled scripts and GPU cache. Rebuilds by itself; logins, history, settings and chats are not touched.", s, size, &[&format!("{{U}}\\AppData\\Local\\{name}\\User Data\\Default\\Cache")]);
            it.probe_in_use = true;
            v.push(it);
        }
    }
    let mut busy = cache(Cat::Apps, "Steam cache", "Web cache, compiled scripts and GPU cache. Rebuilds by itself.", s, 690 * MB, &["{U}\\AppData\\Local\\Steam\\htmlcache"]);
    busy.safety = Safety::Locked;
    busy.lock_label = "IN USE";
    busy.note = "This app is running. Close it completely (check the tray) and scan again to clean its cache.".into();
    v.push(busy);
    v.push(cache(Cat::Apps, "VS Code editor caches", "Compiled-script cache, downloaded extension installers and old logs. Extensions, settings and chat history are not touched.", s, 380 * MB, &["{U}\\AppData\\Roaming\\Code\\CachedData"]));

    v.push(cache(Cat::Games, "NVIDIA shader cache", "Compiled shaders. Safe to clear; games rebuild them on next launch (first load may stutter briefly).", o, 4 * GB + 300 * MB, &["{U}\\AppData\\Local\\NVIDIA\\DXCache"]));
    v.push(cache(Cat::Games, "Steam shader caches of uninstalled games", "Shader caches Steam left behind for games that are no longer installed.", s, 2 * GB + 900 * MB, &["D:\\SteamLibrary\\steamapps\\shadercache\\1091500"]));
    v.push(cache(Cat::Games, "DirectX shader cache", "Windows' shared shader cache. Safe to clear; it refills as you play.", o, 860 * MB, &["{U}\\AppData\\Local\\D3DSCache"]));

    v.push(cache(Cat::Ai, "pip download cache", "Python packages pip already installed. pip re-downloads on demand; your environments are untouched.", s, 6 * GB + 400 * MB, &["{U}\\AppData\\Local\\pip\\Cache"]));
    v.push(cache(Cat::Ai, "npm download cache", "Packages npm already installed. npm re-downloads on demand; your projects are untouched.", s, 2 * GB + 100 * MB, &["{U}\\AppData\\Local\\npm-cache\\_cacache"]));
    v.push(cache(Cat::Ai, "ComfyUI temp previews", "Preview images ComfyUI wipes itself on every start. Only files 24+ hours old.", s, 920 * MB, &["{U}\\ComfyUI\\temp"]));
    let mut comp = Item::new(Cat::Ai, "Compact Claude Code conversations (lossless)", "Uses Windows' built-in NTFS compression: every message stays intact and opens normally, it just takes about 60% less disk.", o, Act::Compress);
    comp.size = 1 * GB + 300 * MB;
    comp.note = "2.1 GB of chat transcripts, not yet compressed".into();
    comp.paths.push(format!("{U}\\.claude\\projects"));
    v.push(comp);
    let mut nm = Item::new(Cat::Ai, "node_modules — old-website", "npm install brings it back. Your source code is not touched.", o, Act::Tree);
    nm.size = 1 * GB + 150 * MB;
    nm.note = "Project untouched for 214 days".into();
    nm.kind = "Build folder".into();
    nm.paths.push(format!("{U}\\Projects\\old-website\\node_modules"));
    v.push(nm);
    let mut models = Item::new(Cat::Ai, "ComfyUI models", "Your checkpoints, LoRAs and other models. Never touched.", Safety::Locked, Act::Info);
    models.size = 64 * GB;
    models.open_path = format!("{U}\\ComfyUI\\models");
    v.push(models);

    let mut setup = file(Cat::Downloads, "{U}\\Downloads\\VideoEditor-Setup-4.2.exe", "Installer", 412 * MB, 40);
    setup.safety = Safety::Safe;
    setup.note = "Already installed: Video Editor 4.3 (this installer is 4.2)".into();
    v.push(setup);
    let mut drv = file(Cat::Downloads, "{U}\\Downloads\\gpu-driver-551.86.exe", "Installer", 690 * MB, 60);
    drv.safety = Safety::Safe;
    drv.note = "Already installed: Graphics Driver 551.86".into();
    v.push(drv);
    v.push(zipped(file(Cat::Downloads, "{U}\\Downloads\\SampleProject-v3.zip", "Archive", 1 * GB + 200 * MB, 21), ZipState::Full, 4310, "{U}\\Downloads\\SampleProject-v3"));
    v.push(zipped(file(Cat::Downloads, "{U}\\Downloads\\texture-pack.zip", "Archive", 860 * MB, 33), ZipState::Partial, 1200, "{U}\\Downloads\\texture-pack"));
    v.push(zipped(file(Cat::Downloads, "{U}\\Downloads\\photos-backup-2025.zip", "Archive", 2 * GB + 400 * MB, 300), ZipState::None, 5800, ""));
    v.push(zipped(file(Cat::Downloads, "{U}\\Downloads\\mod-collection.zip", "Archive", 540 * MB, 90), ZipState::Full, 312, "{U}\\Downloads\\mod-collection"));
    v.push(file(Cat::Downloads, "{U}\\Downloads\\conference-talk.mp4", "Video", 1 * GB + 700 * MB, 120));
    let mut folder = file(Cat::Downloads, "{U}\\Downloads\\SampleProject-v3", "Folder", 1 * GB + 350 * MB, 21);
    folder.title = "SampleProject-v3\\".into();
    folder.note = "4310 files  ·  unpacked from SampleProject-v3.zip, which is still in Downloads".into();
    v.push(folder);

    // duplicates: the same video in three places, a model in two, an installer twice
    for (i, (p, age)) in [("{U}\\Videos\\trip-2025.mp4", 50), ("{U}\\Desktop\\old stuff\\trip-2025.mp4", 300), ("D:\\Backup\\Videos\\trip-2025.mp4", 200)].iter().enumerate() {
        let mut it = file(if i == 0 { Cat::Large } else { Cat::Large }, p, "Video", 3 * GB + 600 * MB, *age);
        it.dup = 1;
        it.dup_full = false;
        v.push(it);
    }
    for (p, age) in [("{U}\\Downloads\\sdxl-base.safetensors", 70), ("{U}\\ComfyUI\\models\\checkpoints\\sdxl-base.safetensors", 70)] {
        let mut it = file(Cat::Large, p, "AI model", 6 * GB + 900 * MB, age);
        it.dup = 2;
        if p.contains("ComfyUI") {
            it.bulk_skip = true;
            it.note = "ComfyUI loads models from here: removing it breaks workflows that use it. Tick it yourself only if you're sure".into();
        }
        v.push(it);
    }
    for (p, age) in [("{U}\\Downloads\\GameInstaller.exe", 12), ("{U}\\Downloads\\GameInstaller (1).exe", 11)] {
        let mut it = file(Cat::Downloads, p, "Installer", 480 * MB, age);
        it.dup = 3;
        it.dup_full = false;
        v.push(it);
    }
    for (p, age) in [("{U}\\Music\\album\\track01.wav", 400), ("{U}\\Desktop\\track01.wav", 30)] {
        let mut it = file(Cat::Dupes, p, "Audio", 48 * MB, age);
        it.dup = 4;
        it.dup_full = true;
        v.push(it);
    }
    v.push(file(Cat::Large, "{U}\\Videos\\Recordings\\stream-archive.mkv", "Video", 14 * GB, 400));
    v.push(file(Cat::Large, "D:\\ISOs\\linux-installer.iso", "Disk image", 5 * GB + 800 * MB, 700));
    v.push(file(Cat::Large, "{U}\\Documents\\Projects\\render-final.mov", "Video", 8 * GB + 200 * MB, 160));
    let mut vhd = file(Cat::Large, "{U}\\AppData\\Local\\Docker\\wsl\\disk\\docker_data.vhdx", "Virtual disk", 22 * GB, 3);
    vhd.safety = Safety::Locked;
    vhd.lock_label = "PROTECTED";
    vhd.note = "Virtual disk (WSL, Docker or a VM): deleting it destroys that whole system. Shrink or remove it from its own app".into();
    v.push(vhd);

    let mut left = Item::new(Cat::Leftovers, "OldGame (Steam leftover)", "Steam no longer lists this game as installed, but its folder is still here. May include mods or local saves.", Safety::Review, Act::Personal);
    left.size = 18 * GB;
    left.kind = "Game folder".into();
    left.write = days(500);
    left.paths.push("D:\\SteamLibrary\\steamapps\\common\\OldGame".into());
    v.push(left);
    let mut app = Item::new(Cat::Leftovers, "PhotoTool (AppData\\Roaming)", "No installed program matches this folder. May hold old settings or save games, so it goes to the Recycle Bin.", Safety::Review, Act::Personal);
    app.size = 1 * GB + 900 * MB;
    app.kind = "App folder".into();
    app.write = days(800);
    app.note = "Nothing in here has changed for 26 months".into();
    app.paths.push(format!("{U}\\AppData\\Roaming\\PhotoTool"));
    v.push(app);

    crate::rules::finalize(&mut v);
    v
}
