# Publishing LoopPaper on the Microsoft Store

> **Live since 30 Nov 2026:** https://apps.microsoft.com/detail/9NGZT22ZS927 (version 1.2.0.0, IARC-rated).
> To ship an update: bump `version` in `app/Cargo.toml`, build with `app\tools\msix.ps1` (or take the
> **LoopPaper-Store-package** artifact from a tagged release), then in Partner Center choose
> **Update your product → Start update** and upload the new `.msix`.

Microsoft signs Store packages, so the Store version installs **without the SmartScreen warning** and updates automatically.
The app already supports it: when it runs from its Store package it uses the Store's start-up task and data folder,
skips the self-install, and offers to bring over videos and settings from the downloaded version.

## 1. Create your developer account (free, once)

1. Go to https://storedeveloper.microsoft.com and choose **Get started** as an individual.
2. Sign in with your Microsoft account and complete the ID + selfie verification.

## 2. Reserve the name and get the identity

> **Done (29 Nov 2026):** name reserved, Store ID **9NGZT22ZS927**, identity saved in `app/store/identity.json`
> (package family name `Rishikesh9854.LoopPaper_1xyf08mya40qj`). Once it's live, the listing will be at
> https://apps.microsoft.com/detail/9NGZT22ZS927.

1. In [Partner Center](https://partner.microsoft.com/dashboard/apps-and-games/overview) choose **Apps and games → New product → MSIX or PWA app**.
2. Reserve the name **LoopPaper**. If it's taken, try *LoopPaper Video Wallpaper*.
3. Open **Product management → Product identity** and copy the three values into [`app/store/identity.json`](app/store/identity.json):

   | Partner Center | identity.json |
   |---|---|
   | Package/Identity/Name | `identityName` |
   | Package/Identity/Publisher | `publisher` (starts with `CN=`) |
   | Package/Properties/PublisherDisplayName | `publisherDisplayName` |

4. Commit, then build the package: `cd app; .\tools\msix.ps1` → `dist\LoopPaper_<version>_x64.msix`.
   (Tagged releases also attach it as the **LoopPaper-Store-package** workflow artifact.)

## 3. Fill in the submission

**Pricing and availability:** Free · all markets · public.

**Properties:** Category **Personalization**. The product doesn't access, collect or transmit personal information.
Privacy policy URL: `https://rishikeshvarma.github.io/LoopPaper/privacy.html`
Website: `https://rishikeshvarma.github.io/LoopPaper/` · Support: `https://github.com/rishikeshvarma/LoopPaper/issues`

**Age ratings:** answer *No* to everything (no violence, no user-generated sharing, no purchases). The result should be 3+ / Everyone.

**Packages:** upload the `.msix`. It targets Windows 10 (1809) and later, x64, desktop.

**Store listing (English):** use the text below and the images in [`app/store/screenshots`](app/store/screenshots).

**Submission options → Notes for certification:**

> LoopPaper is a video wallpaper app (desktop/Win32, packaged MSIX). It needs runFullTrust to place a window behind the desktop icons, which is how all video wallpaper apps work, to show its tray icon, and to set the lock screen picture and desktop background (only after the user agrees on first run).
> To test: launch LoopPaper. A built-in video plays behind the desktop icons and the settings window opens. "Add video..." adds your own video. Ctrl+Alt+L shows the full-screen video lock screen; any key hands over to the normal Windows lock screen. The app makes no network connections. Start-up uses the declared startup task and can be turned off in the app.

**Restricted capability (runFullTrust) justification:** same text as above.

Submit. Certification usually takes **1–3 business days**. Then send the Store link (or its 12-character Store ID) so the website can get a "Get it from Microsoft" button.

---

## Store listing text

**Product name:** LoopPaper

**Short description**
> Video wallpaper behind your desktop icons that fades into your picture and loops, using almost no CPU or battery.

**Description**
> LoopPaper turns any video into a live wallpaper. It plays behind your desktop icons, fades into a picture of your choice at the end of each loop, holds it for a moment, and fades back in so there's never a jump.
>
> It's built to stay out of your way. Your graphics card decodes the video and Windows' own compositor shows it, so LoopPaper itself barely uses your processor, memory or battery. It pauses on its own while you play a game or watch something full screen, while your PC is locked, when the screen turns off, and when battery saver is on.
>
> Your picture can also become your Windows lock screen and desktop background (LoopPaper asks first), so your PC looks the same from sign-in to desktop. Press Ctrl+Alt+L, or just step away, for a full-screen video lock screen with a clock. Press any key and the normal Windows sign-in screen appears.
>
> Add your own videos in a couple of clicks or by drag and drop. Large 4K or 60 fps videos are automatically shrunk to your screen size so they use less power.
>
> LoopPaper is free and open source, contains no ads or tracking, and never connects to the internet.

**What's new in this version**
> First Microsoft Store release.

**Product features**
- Video wallpaper behind your desktop icons
- Fades into your own picture at the end of every loop, then loops seamlessly
- Matching lock screen picture and desktop background (only if you allow it)
- Full-screen video lock screen with a clock (Ctrl+Alt+L)
- Add your own videos by drag and drop; big videos are shrunk to save battery
- GPU video decoding: almost no CPU or memory use
- Pauses for full-screen games and films, when locked, when the screen is off and on battery saver
- Starts with Windows (can be turned off)
- Free, open source, no ads, no tracking, no network access

**Search terms:** video wallpaper · live wallpaper · animated wallpaper · desktop background · lock screen · moving wallpaper · loop

**Copyright:** © 2026 Kucharlapati Sri Rishikesh varma

**Store logos** (optional but recommended, in [`app/store/logos`](app/store/logos); regenerate with `app\tools\make_store_logos.ps1`):

| Partner Center field | File |
|---|---|
| 1:1 box art | `box-art-2160.png` (2160×2160) |
| 2:3 poster art | `poster-1440x2160.png` (1440×2160) |
| 1:1 app tile icon | `tile-icon-300.png` (300×300) |
| 16:9 super hero art (only used if featured; no text) | `hero-3840x2160.png` (3840×2160) |

**Screenshots (1920×1080):**
1. `01-settings.png`: "Pick your videos and how they loop"
2. `02-video-lock-screen.png`: "A video lock screen with a clock: press Ctrl+Alt+L"
3. `03-end-picture.png`: "Every loop fades into a picture you choose"
