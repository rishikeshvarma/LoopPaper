//! Settings and the wallpaper library, stored as a simple text file (settings.ini).

use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub video: String,
    /// Picture that fades in at the end of every loop (also used for the lock screen). May be empty.
    pub image: String,
    /// Still frame of the video, used for the lock screen when there is no end image. May be empty.
    pub snapshot: String,
    pub builtin: bool,
}

impl Item {
    pub fn has_image(&self) -> bool {
        !self.image.is_empty() && Path::new(&self.image).exists()
    }
    /// The still picture that represents this wallpaper (lock screen / desktop background).
    pub fn still(&self) -> Option<String> {
        if self.has_image() {
            Some(self.image.clone())
        } else if !self.snapshot.is_empty() && Path::new(&self.snapshot).exists() {
            Some(self.snapshot.clone())
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub items: Vec<Item>,
    pub current: String,

    pub fade_secs: f64,
    pub hold_secs: f64,

    /// Minutes of inactivity before the video lock screen appears. 0 = never.
    pub idle_lock_minutes: u32,
    pub require_password: bool,
    pub sync_lock_screen: bool,
    pub sync_desktop_background: bool,
    pub start_with_windows: bool,
    pub pause_fullscreen: bool,
    pub pause_maximized: bool,
    pub pause_on_battery: bool,
    pub pause_battery_saver: bool,
    /// Re-encode uploaded videos to the screen size / 30 fps / no audio.
    pub optimize_uploads: bool,
    /// Downloaded version only: check GitHub about once a day for a newer release. Off by default.
    pub check_updates: bool,
    /// Unix time of the last update check.
    pub last_update_check: u64,
    /// Newest version we already told the user about (so we notify once per version).
    pub update_notified: String,

    pub builtin_extracted: bool,
    /// The first-run question about changing the lock screen / desktop background was answered.
    pub setup_asked: bool,
    /// Store version: already asked about moving over from the downloaded version.
    pub move_asked: bool,

    // What Windows had before LoopPaper changed anything (restored on uninstall).
    pub wallpaper_backed_up: bool,
    pub original_wallpaper: String,
    pub original_wallpaper_style: String,
    pub original_tile: String,
    pub lock_backed_up: bool,
    pub original_lock: String,

    pub applied_lock_key: String,
    pub applied_desktop_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            items: Vec::new(),
            current: String::new(),
            fade_secs: 1.5,
            hold_secs: 2.5,
            idle_lock_minutes: 5,
            require_password: true,
            sync_lock_screen: true,
            sync_desktop_background: true,
            start_with_windows: true,
            pause_fullscreen: true,
            pause_maximized: false,
            pause_on_battery: false,
            pause_battery_saver: true,
            optimize_uploads: true,
            check_updates: false,
            last_update_check: 0,
            update_notified: String::new(),
            builtin_extracted: false,
            setup_asked: false,
            move_asked: false,
            wallpaper_backed_up: false,
            original_wallpaper: String::new(),
            original_wallpaper_style: String::new(),
            original_tile: String::new(),
            lock_backed_up: false,
            original_lock: String::new(),
            applied_lock_key: String::new(),
            applied_desktop_key: String::new(),
        }
    }
}

fn b(v: &str) -> bool {
    v == "1" || v.eq_ignore_ascii_case("true")
}
fn s(v: bool) -> &'static str {
    if v {
        "1"
    } else {
        "0"
    }
}

impl Settings {
    pub fn current_item(&self) -> Option<&Item> {
        self.items.iter().find(|i| i.id == self.current).or_else(|| self.items.first())
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    pub fn load(path: &Path) -> Settings {
        let mut st = Settings::default();
        let Ok(text) = std::fs::read_to_string(path) else { return st };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim_end_matches(['\r', '\n']));
            match k {
                "item" => {
                    let p: Vec<&str> = v.split('|').collect();
                    if p.len() >= 6 {
                        st.items.push(Item {
                            id: p[0].into(),
                            name: p[1].into(),
                            video: p[2].into(),
                            image: p[3].into(),
                            snapshot: p[4].into(),
                            builtin: b(p[5]),
                        });
                    }
                }
                "current" => st.current = v.into(),
                "fade_secs" => st.fade_secs = v.parse().unwrap_or(st.fade_secs),
                "hold_secs" => st.hold_secs = v.parse().unwrap_or(st.hold_secs),
                "idle_lock_minutes" => st.idle_lock_minutes = v.parse().unwrap_or(st.idle_lock_minutes),
                "require_password" => st.require_password = b(v),
                "sync_lock_screen" => st.sync_lock_screen = b(v),
                "sync_desktop_background" => st.sync_desktop_background = b(v),
                "start_with_windows" => st.start_with_windows = b(v),
                "pause_fullscreen" => st.pause_fullscreen = b(v),
                "pause_maximized" => st.pause_maximized = b(v),
                "pause_on_battery" => st.pause_on_battery = b(v),
                "pause_battery_saver" => st.pause_battery_saver = b(v),
                "optimize_uploads" => st.optimize_uploads = b(v),
                "check_updates" => st.check_updates = b(v),
                "last_update_check" => st.last_update_check = v.parse().unwrap_or(0),
                "update_notified" => st.update_notified = v.into(),
                "builtin_extracted" => st.builtin_extracted = b(v),
                "setup_asked" => st.setup_asked = b(v),
                "move_asked" => st.move_asked = b(v),
                "wallpaper_backed_up" => st.wallpaper_backed_up = b(v),
                "original_wallpaper" => st.original_wallpaper = v.into(),
                "original_wallpaper_style" => st.original_wallpaper_style = v.into(),
                "original_tile" => st.original_tile = v.into(),
                "lock_backed_up" => st.lock_backed_up = b(v),
                "original_lock" => st.original_lock = v.into(),
                "applied_lock_key" => st.applied_lock_key = v.into(),
                "applied_desktop_key" => st.applied_desktop_key = v.into(),
                _ => {}
            }
        }
        st.fade_secs = st.fade_secs.clamp(0.2, 10.0);
        st.hold_secs = st.hold_secs.clamp(0.0, 30.0);
        st
    }

    pub fn save(&self, path: &Path) {
        let mut o = String::with_capacity(2048);
        o.push_str("# LoopPaper settings\n");
        for i in &self.items {
            o.push_str(&format!(
                "item={}|{}|{}|{}|{}|{}\n",
                i.id,
                i.name.replace('|', " "),
                i.video,
                i.image,
                i.snapshot,
                s(i.builtin)
            ));
        }
        let kv = [
            ("current", self.current.clone()),
            ("fade_secs", format!("{:.2}", self.fade_secs)),
            ("hold_secs", format!("{:.2}", self.hold_secs)),
            ("idle_lock_minutes", self.idle_lock_minutes.to_string()),
            ("require_password", s(self.require_password).into()),
            ("sync_lock_screen", s(self.sync_lock_screen).into()),
            ("sync_desktop_background", s(self.sync_desktop_background).into()),
            ("start_with_windows", s(self.start_with_windows).into()),
            ("pause_fullscreen", s(self.pause_fullscreen).into()),
            ("pause_maximized", s(self.pause_maximized).into()),
            ("pause_on_battery", s(self.pause_on_battery).into()),
            ("pause_battery_saver", s(self.pause_battery_saver).into()),
            ("optimize_uploads", s(self.optimize_uploads).into()),
            ("check_updates", s(self.check_updates).into()),
            ("last_update_check", self.last_update_check.to_string()),
            ("update_notified", self.update_notified.clone()),
            ("builtin_extracted", s(self.builtin_extracted).into()),
            ("setup_asked", s(self.setup_asked).into()),
            ("move_asked", s(self.move_asked).into()),
            ("wallpaper_backed_up", s(self.wallpaper_backed_up).into()),
            ("original_wallpaper", self.original_wallpaper.clone()),
            ("original_wallpaper_style", self.original_wallpaper_style.clone()),
            ("original_tile", self.original_tile.clone()),
            ("lock_backed_up", s(self.lock_backed_up).into()),
            ("original_lock", self.original_lock.clone()),
            ("applied_lock_key", self.applied_lock_key.clone()),
            ("applied_desktop_key", self.applied_desktop_key.clone()),
        ];
        for (k, v) in kv {
            o.push_str(k);
            o.push('=');
            o.push_str(&v);
            o.push('\n');
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("ini.tmp");
        if std::fs::write(&tmp, o).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}
