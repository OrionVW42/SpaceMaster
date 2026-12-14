# SpaceMaster

**A safe, fast disk space cleaner for Windows 10 and 11.** It scans every drive in seconds, explains every item in plain words, pre-selects only pure junk, and never touches anything until you confirm the final list.

Built for people whose drives fill up from AI tools, games and dev work: browser and app caches, finished installers, shader caches, pip/npm caches, stale `node_modules`, duplicate files, leftover game folders, and zips you already extracted.

![Overview](docs/screenshots/overview.png)

## The Master family

All free and open source, all made the same careful way. **[MasterSuite](https://github.com/OrionVW42/MasterSuite)** has every tool in one app, a tab each.

| App | What it does |
|---|---|
| [MasterSuite](https://github.com/OrionVW42/MasterSuite) | All of the tools below in one app, a tab each. Each tool only runs when you start it. |
| **SpaceMaster** (this one) | Safe disk space cleaner |
| [FrameMaster](https://github.com/OrionVW42/FrameMaster) | Safe gaming tune-up |
| [UpdateMaster](https://github.com/OrionVW42/UpdateMaster) | Keeps your whole PC up to date and healthy |

## Download

Get the latest version from **[Releases](https://github.com/OrionVW42/SpaceMaster/releases/latest)**:

| File | What it is |
|---|---|
| `SpaceMaster.exe` | **Standalone.** Double-click and go, nothing gets installed. |
| `SpaceMasterSetup.exe` | **Installer.** Installs for your Windows account only (no admin prompt), adds Start menu and Desktop shortcuts, and can be removed from Settings > Apps. The installer opens the app only when you press Finish. Silent install: `SpaceMasterSetup.exe /S` |

Nothing else needs to be installed. SpaceMaster **updates itself**: at start (or from Settings > Check for updates) it looks at this repository's Releases, downloads a newer version in the background, checks it against the published SHA-256 fingerprint, and swaps it in the next time it opens (or right away with *Restart to update*). You can turn automatic checks off in Settings.

> The exe isn't code-signed yet, so Windows SmartScreen may warn the first time: click **More info → Run anyway**. If an antivirus flags it, that's a false positive from a new, unsigned program; the full source is here, and SpaceMaster starts no helper programs, downloads only its own updates from this repo's Releases (checked against a SHA-256 fingerprint), and sends nothing about your files anywhere.

## Choose your drives

On the overview, click a drive to include it in the scan or skip it (the choice is remembered). Skipped drives aren't searched for large files, duplicates, downloads or leftovers; known caches such as browsers, Windows and pip are always checked.

## What it finds

- **Windows junk:** temporary files, finished Windows Update downloads, crash dumps and error reports, old servicing logs, Delivery Optimization cache, and Microsoft's own component-store cleanup (DISM).
- **Browsers and apps:** Chromium/Electron/Firefox caches (Chrome, Edge, Discord, Steam, VS Code…). Logins, history, settings and chats are never touched. Apps that are running are detected and skipped.
- **Games:** GPU driver installers that are already installed, NVIDIA/AMD/Intel/DirectX shader caches, Steam shader caches of uninstalled games, launcher caches.
- **AI and dev tools:** pip, npm, Yarn, uv, NuGet, Gradle, Playwright caches; ComfyUI temp previews; `node_modules`, Unity, Unreal and Rust build folders of projects you haven't touched in 30+ days; and **lossless compaction of Claude Code and Codex conversations** (Windows' own NTFS compression: every message stays, about 60% less disk). Models, outputs and chats are kept.
- **Downloads:** sorted into tabs (Archives, Installers, Videos/music/pictures, Folders, Other). Installers for programs that are already installed (same or newer version) are pre-selected. Repeat downloads and unfinished downloads are flagged.
- **Zips vs. their contents:** SpaceMaster reads each zip's file list (it never unpacks anything) and tells you whether the files are already extracted next to it with the same sizes, so the zip is only a spare copy.
- **Photos & media:** screenshots, screen and game recordings, videos and movies, music and photos from your Pictures, Videos, Music and Desktop folders, each in its own tab. Screenshots and recordings list oldest first (you're probably done with those). Movies and TV episodes are grouped by show, songs by album, photos by folder. Your own photos, videos and music are **never ticked for you**, not even by "tick all" buttons, and the final check asks once more before they go. Pictures and sounds that belong to apps, games or code projects are left out.
- **Large files:** the biggest files outside Windows and installed programs, groupable by folder, type, age or "extracted?".
- **Duplicates:** files with identical content, confirmed by reading them (byte for byte up to 64 MB, 16 sample points above). Hard links aren't counted. Every set keeps one copy: newest modified (default), oldest, shortest path, or the one you pick. One click selects every extra copy.
- **Leftovers:** folders that uninstalled games and apps left behind.

![Duplicates](docs/screenshots/duplicates.png)
![Archives](docs/screenshots/archives.png)

## Easy to use

- Three steps: **Scan**, look through the sections (pure junk is already ticked), then **Review & clean**.
- Every page has **Tick all shown / Untick all shown**, and **Clean this page** (or tab) cleans only what you're looking at; **Review everything** takes everything you ticked.
- The **final check** lists every item with its full path, grouped by what happens to it. Click any row (or a whole section) to untick it and keep it; **Tick all / Untick all** are there too.
- **Empty the Recycle Bin when done** is on by default, so the space comes back straight away; untick it on the final check to keep things restorable.
- While scanning, every drive gets its own progress bar that fills as that drive is looked through and turns green when it's done.

![Photos & media](docs/screenshots/media.png)

## Safety

- **Only pure junk is pre-selected**: caches that rebuild themselves and installers for things already installed. Your own files are always your call.
- **Never touches** Windows system files, System32, WinSxS, drivers, the Windows Installer cache, Program Files, programs, games, saves, AI models, ComfyUI outputs or AI conversations (those can only be compacted, losslessly).
- Every delete goes through one deny-by-default **safety gate**. It refuses system locations, personal folder roots and AI/credential folders (`.ssh`, `.claude`, `.codex`, Hugging Face, Ollama…), and **never follows links or junctions** into other folders.
- Files that are in use are **skipped, never forced**.
- Your own files go to the **Recycle Bin** unless you choose "Delete for good".
- Models that ComfyUI loads from its own folder are never ticked by "select all" buttons.
- Nothing happens until you press **Clean** on the final check, which lists every item grouped by what will happen to it, with full paths. Untick any item (or a whole section) there to keep it; only ticked items are cleaned.
- SpaceMaster never sends anything about your files anywhere. The only thing it contacts is GitHub, to look for updates.

![Final check](docs/screenshots/review.png)

## Build from source

Needs only the Rust toolchain ([rustup](https://rustup.rs)); no Visual Studio:

```
rustup target add x86_64-pc-windows-gnullvm
cargo ship
```

`cargo ship` builds `dist\SpaceMaster.exe`, `dist\SpaceMasterSetup.exe` and `dist\spacemaster-update.json` (version + SHA-256 for the updater). It also refuses to finish if the builder's user name or home folder ended up inside the exe files.

Test modes of `SpaceMaster.exe`:

- `--selftest <new empty folder> <log>`: proves the safety gate (130+ checks; real deletes happen only inside that new folder).
- `--report <file>`: read-only scan written to a text file.
- `--demo`: the window with made-up sample data (used for the screenshots above).

## License

MIT
