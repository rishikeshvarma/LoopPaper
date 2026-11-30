<p align="center"><img src="docs/icon.png" width="96" alt="LoopPaper icon"></p>

<h1 align="center">LoopPaper</h1>

<p align="center">A lightweight video wallpaper for the Windows desktop and lock screen, written in Rust.</p>

<p align="center"><a href="https://apps.microsoft.com/detail/9NGZT22ZS927?referrer=appbadge&mode=direct"><img src="https://get.microsoft.com/images/en-us%20dark.svg" width="200" alt="Download from the Microsoft Store"></a></p>

<p align="center"><a href="https://rishikeshvarma.github.io/LoopPaper/">Website</a> ·
<a href="https://github.com/rishikeshvarma/LoopPaper/releases/latest/download/LoopPaper.exe">Download LoopPaper.exe</a> ·
<a href="https://github.com/rishikeshvarma/LoopPaper/releases">Releases</a></p>

---

LoopPaper plays a video behind your desktop icons, fades it into a picture you choose, holds it, and loops.
The graphics card does the decoding and Windows' own compositor shows the frames, so the app itself stays almost idle.

| While playing (1080p loop, 1440p screen, AMD iGPU) | |
|---|---|
| CPU | ~1.7% of one core |
| Memory (Task Manager) | ~6 MB |
| CPU while paused | 0% |
| Download | 3.3 MB, one file |

## Features

- **Behind your icons**: works with both the Windows 11 24H2+ desktop and the classic Windows 10/11 desktop.
- **Fade to a picture, then loop**: the end image fades in over the last seconds, holds, then fades back into the video, so there's no visible jump.
- **Matching lock screen**: the end image becomes the Windows lock screen and desktop background. <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>L</kbd> (or being away for a while) shows a full-screen *video* lock screen with a clock; any key hands over to the real Windows password screen.
- **Your own videos**: add or drag in any video Windows can play. 4K, 60 fps and non-H.264 videos are re-encoded on the GPU to your screen size at 30 fps, without audio, so they cost less battery.
- **Battery smart**: pauses during full-screen games and films, while locked, when the screen is off, and on Battery saver (optionally also on battery power or when a window is maximized).
- **Clean uninstall**: Settings → Apps → LoopPaper → Uninstall puts your previous wallpaper and lock screen picture back.

> **About Win+L:** Windows only allows a still picture on its real lock and sign-in screens. They run in a protected part of the system that no app can draw on. That's why LoopPaper sets the matching picture there and offers its own video lock screen on <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>L</kbd>.

## Install

**Recommended: [get it from the Microsoft Store](https://apps.microsoft.com/detail/9NGZT22ZS927).** It's signed by Microsoft (no SmartScreen warning), updates automatically and uninstalls cleanly. If you had the downloaded version installed, it offers to bring over your videos and settings.

**Or download the exe:** run `LoopPaper.exe` from the [latest release](https://github.com/rishikeshvarma/LoopPaper/releases/latest). It copies itself to `%LOCALAPPDATA%\LoopPaper`, adds itself to start-up and to *Installed apps*, and opens its settings. No admin rights are needed. The exe isn't code-signed, so Windows SmartScreen may show *"Windows protected your PC"*. Click **More info → Run anyway**. Each release lists the file's SHA-256 checksum.

Either way, on first run it asks whether to match your Windows lock screen picture and desktop background. Nothing is changed unless you say yes.

## Releases and privacy

- Releases are built only by [GitHub Actions](.github/workflows/release.yml) from the source in this repository.
- Maintainer: [rishikeshvarma](https://github.com/rishikeshvarma)
- **Privacy:** LoopPaper collects nothing. The Store version never goes online; the downloaded version only does if you turn on *Tell me about new versions* (off by default), which checks GitHub once a day and downloads verified updates. See the [privacy policy](https://rishikeshvarma.github.io/LoopPaper/privacy.html).

## Updates

- **Microsoft Store version:** the Store updates it automatically.
- **Downloaded exe:** tick *Tell me about new versions* in the settings. When a new release is out, LoopPaper downloads it in the background, checks its SHA-256 against the release notes, and shows a notification. Click it (or **Update to x.y.z** in the settings or the tray menu) and it updates itself in a few seconds, keeping your videos and settings.

## Build from source

Requirements: Windows 10/11, [Rust](https://rustup.rs) (MSVC toolchain) and the Visual Studio C++ build tools (for `rc.exe`).

```powershell
cd app
.\tools\package.ps1          # builds a release exe with assets\builtin compiled in -> ..\dist\LoopPaper.exe
```

Official releases come from the GitHub Actions workflow: push a tag like `v1.2.0` and it builds and publishes the release, plus the Microsoft Store package as a workflow artifact.

Build the Store package locally with `.\tools\msix.ps1` (add `-Register` to install it for testing with Developer Mode on).

Use your own built-in wallpaper with `.\tools\package.ps1 -Video my.mp4 -Image end.png -Name "My loop"`.

Run in test mode (separate data folder, never changes Windows settings, never locks the PC):

```powershell
.\target\release\LoopPaper.exe --dev
```

Command-line switches: `--show`, `--autostart`, `--uninstall`, `--add <video> [--image <picture>]`, `--portable`, `--dev`.

## How it stays light

| File | What it does |
|---|---|
| `app/src/engine.rs` | Media Foundation decodes on the GPU. A small frame-pump thread copies each new frame into a 2-buffer DirectComposition swap chain and sleeps until the next frame is due; it blocks completely while paused. The end-image fade is a DirectComposition animation run by Windows' compositor. Audio streams are switched off. |
| `app/src/desktop.rs` | One child window per monitor behind the desktop icons. Re-attaches after Explorer restarts or monitors change. |
| `app/src/overlay.rs` | The video lock screen. It shows the same decoder output, so it stays in sync; the clock redraws once per minute, and it hands over to `LockWorkStation`. |
| `app/src/system.rs` | Lock screen picture (WinRT `LockScreen`), desktop background, start-up entry, install/uninstall, video snapshots, and GPU re-encoding of added videos (`MediaTranscoder`). |
| `app/src/app.rs`, `app/src/ui.rs` | Tray icon, power, lock and display events, pause rules, and the Win32 settings window. |
| `app/build.rs`, `app/src/payload.rs` | The built-in wallpaper is compiled into the exe's resources and streamed to disk on first run. The exe stays a normal, signable PE file. |

The built-in "Aurora" loop and end card are generated (FFmpeg gradients and the app icon), so they're free to redistribute.

## License

[MIT](LICENSE)
