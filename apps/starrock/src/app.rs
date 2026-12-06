//! What the launcher shows and how it answers the mouse and the keys, with
//! nothing of the window in it: the window (`window.rs`) gives it input and
//! does what it asks for ([`Do`]), the previews make it in any state.

use std::ffi::OsString;
use std::path::PathBuf;

use starrock_gpu::ui::menu::{self, Spot};
use starrock_hle::settings::{self, Offline};

use crate::checks::{self, Check, Mark};
use crate::places::{self, Places};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    Settings,
}

/// HOME's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Choose the game's folder (HOME's first step, else CHANGE).
    Choose,
    /// Choose the game's program in place of its folder.
    ChooseFile,
    ChooseShaders,
    Scan,
    Launch,
    MemorySaver,
    Settings,
    Log,
    Saves,
}

/// What the mouse can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Button(Button),
    /// A spot of the settings menu.
    Menu(Spot),
}

/// What the window is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    PickFolder,
    PickFile,
    PickShaders,
    ConfirmScan,
    Scan,
    Launch,
    OpenLog,
    OpenSaves,
}

/// Something HOME says in large letters.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// What the user picked holds no game.
    NoGame,
    ShaderError(String),
    SettingsError(String),
    ScanResult(bool, String),
    /// The game stopped with an error: the log's line that says why.
    Stopped(Option<String>),
    /// The engine did not start.
    NotStarted(String),
}

pub struct App {
    pub places: Places,
    /// The user's environment, as the game will get it.
    pub user_env: Box<dyn Fn(&str) -> Option<OsString>>,
    /// The game's program, as chosen; it may have gone since.
    pub game: Option<PathBuf>,
    pub checks: Vec<Check>,
    pub screen: Screen,
    pub notice: Option<Notice>,
    pub running: bool,
    pub scanning: bool,
    pub can_scan: bool,
    pub log_exists: bool,
    pub settings: Option<Offline>,
    pub memory_saver: Option<bool>,
    /// The settings' tab shown last.
    pub tab: usize,
    pub hover: Option<Target>,
    pub pressed: Option<Target>,
    /// The button the keys move between; `None`: the main one.
    pub focus: Option<Button>,
    /// The keys were used last: the focus is drawn.
    pub keys: bool,
    /// The last place of the mouse, to find what it points at after a
    /// scroll.
    pub mouse: Option<(i32, i32)>,
    /// The size and scale drawn at, for what the mouse points at.
    pub size: (u32, u32, u32),
}

/// What changed for the window: draw again, and what to do.
#[derive(Default, Debug, PartialEq)]
pub struct Reply {
    pub redraw: bool,
    pub then: Option<Do>,
}

impl Reply {
    fn redraw() -> Reply {
        Reply { redraw: true, then: None }
    }

    fn then(d: Do) -> Reply {
        Reply { redraw: true, then: Some(d) }
    }
}

impl App {
    /// The launcher as it starts: the game its file names, everything
    /// checked.
    pub fn new(places: Places, user_env: Box<dyn Fn(&str) -> Option<OsString>>) -> App {
        let game = places::load_game(&places);
        let mut app = App {
            places,
            user_env,
            game,
            checks: Vec::new(),
            screen: Screen::Home,
            notice: None,
            running: false,
            scanning: false,
            can_scan: false,
            log_exists: false,
            settings: None,
            memory_saver: None,
            tab: 0,
            hover: None,
            pressed: None,
            focus: None,
            keys: false,
            mouse: None,
            size: (0, 0, 100),
        };
        app.recheck();
        app
    }

    /// Everything checked again (cheap: a few files).
    pub fn recheck(&mut self) {
        self.memory_saver = self.settings_path()
            .and_then(|path| Offline::open(path).memory_saver());
        self.checks = checks::run(&self.places, self.game.as_deref(), &*self.user_env);
        self.can_scan = self.places.pipeline_history(&*self.user_env).is_some_and(|p| p.is_file());
        self.log_exists = self.shown_log().is_some_and(|l| l.is_file());
    }

    pub fn shown_log(&self) -> Option<PathBuf> {
        if self.scanning || matches!(self.notice, Some(Notice::ScanResult(..))) {
            self.places.scan_log()
        } else {
            self.places.log()
        }
    }

    /// The game, if it is where it was chosen.
    pub fn game_found(&self) -> Option<&PathBuf> {
        self.game.as_ref().filter(|g| g.is_file())
    }

    pub fn primary(&self) -> Button {
        if self.checks.iter().any(|c| c.name == "SHADERS" && c.mark == Mark::Bad) {
            Button::ChooseShaders
        } else {
            Button::Launch
        }
    }

    /// What stops LAUNCH, said short; `None` when it can start.
    pub fn launch_blocked(&self) -> Option<String> {
        if self.scanning {
            return Some("SCANNING PIPELINES FOR THIS GPU".to_owned());
        }
        if self.running {
            return Some("THE GAME IS RUNNING. THIS WINDOW COMES BACK WHEN IT ENDS.".to_owned());
        }
        if self.game_found().is_none() {
            return Some("CHOOSE YOUR GAME FOLDER FIRST".to_owned());
        }
        match self.checks.iter().filter(|c| c.mark == Mark::Bad).count() {
            0 => None,
            1 => Some("FIX THE PROBLEM ABOVE FIRST".to_owned()),
            n => Some(format!("FIX THE {n} PROBLEMS ABOVE FIRST")),
        }
    }

    /// Why a button does nothing now; `None` when it works.
    pub fn disabled(&self, b: Button) -> Option<String> {
        if self.scanning && !matches!(b, Button::Log | Button::Saves) {
            return Some("SCANNING PIPELINES FOR THIS GPU".to_owned());
        }
        match b {
            Button::Scan if !self.can_scan => Some("PLAY ONCE BEFORE USING THE OPTIONAL SCAN".to_owned()),
            Button::Scan => self.launch_blocked(),
            Button::ChooseShaders if self.running => Some("THE GAME IS RUNNING".to_owned()),
            Button::Choose | Button::ChooseFile if self.running => {
                Some("THE GAME IS RUNNING: CHANGE IT WHEN IT HAS ENDED".to_owned())
            }
            Button::Launch => self.launch_blocked(),
            Button::Settings | Button::MemorySaver if self.running => {
                Some("THE GAME IS RUNNING: PRESS F1 IN THE GAME FOR ITS SETTINGS".to_owned())
            }
            Button::Settings | Button::MemorySaver if self.game_found().is_none() => {
                Some("CHOOSE YOUR GAME FIRST: ITS SETTINGS ARE KEPT WITH ITS SAVES".to_owned())
            }
            Button::MemorySaver if self.places.data(&*self.user_env).is_none() => {
                Some("WINDOWS USER FOLDER UNAVAILABLE".to_owned())
            }
            Button::Log if !self.log_exists => {
                Some("NO LOG FILE YET: THE GAME WRITES ONE EACH TIME IT STARTS".to_owned())
            }
            Button::Saves if self.places.data(&*self.user_env).is_none() => {
                Some("WINDOWS DOES NOT SAY WHERE YOUR APP FILES GO".to_owned())
            }
            _ => None,
        }
    }

    /// HOME's buttons, in the order the keys go through them.
    pub fn buttons(&self) -> Vec<Button> {
        let mut out = vec![Button::Choose];
        if self.game_found().is_none() {
            out.push(Button::ChooseFile);
        } else {
            out.push(self.primary());
        }
        out.extend([Button::Settings, Button::Log, Button::Saves, Button::Scan, Button::MemorySaver]);
        out
    }

    /// The button Enter presses on HOME: the one the keys chose, else LAUNCH
    /// once there is a game, else choosing it.
    pub fn focused(&self) -> Button {
        match self.focus {
            Some(b) if self.buttons().contains(&b) => b,
            _ if self.game_found().is_some() => self.primary(),
            _ => Button::Choose,
        }
    }

    /// Whether `t` does something now.
    pub fn live(&self, t: Target) -> bool {
        match t {
            Target::Button(b) => self.disabled(b).is_none(),
            Target::Menu(Spot::Less(k) | Spot::More(k)) => self
                .settings
                .as_ref()
                .is_some_and(|s| s.view().rows.get(k).is_some_and(|r| r.tag != menu::Tag::Fixed)),
            Target::Menu(_) => true,
        }
    }

    /// What is under the mouse at `x`, `y`.
    pub fn at(&self, x: i32, y: i32) -> Option<Target> {
        let (w, h, pct) = self.size;
        let inside = |r: &[i32; 4]| x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        match self.screen {
            Screen::Home => crate::home::layout(self, w, h, pct)
                .buttons
                .iter()
                .find(|(_, r)| inside(r))
                .map(|(b, _)| Target::Button(*b)),
            Screen::Settings => {
                let view = self.settings.as_ref()?.view();
                menu::spots(&view, w, h, pct).iter().find(|(_, r)| inside(r)).map(|(s, _)| Target::Menu(*s))
            }
        }
    }

    pub fn mouse_move(&mut self, x: i32, y: i32) -> Reply {
        self.mouse = Some((x, y));
        let hit = self.at(x, y);
        let mut redraw = hit != self.hover;
        self.hover = hit;
        // The row under the mouse is the chosen one: its description shows.
        if let (Some(s), Some(Target::Menu(Spot::Row(k) | Spot::Less(k) | Spot::More(k)))) = (self.settings.as_mut(), hit) {
            let was = s.view().at;
            s.choose(k);
            redraw |= s.view().at != was;
        }
        Reply { redraw, then: None }
    }

    pub fn mouse_leave(&mut self) -> Reply {
        self.mouse = None;
        let redraw = self.hover.is_some() || self.pressed.is_some();
        self.hover = None;
        self.pressed = None;
        Reply { redraw, then: None }
    }

    pub fn mouse_down(&mut self, x: i32, y: i32) -> Reply {
        self.keys = false;
        self.pressed = self.at(x, y).filter(|&t| self.live(t));
        Reply::redraw()
    }

    /// A click is a press and a let-go on the same thing.
    pub fn mouse_up(&mut self, x: i32, y: i32) -> Reply {
        let pressed = self.pressed.take();
        match pressed {
            Some(t) if self.at(x, y) == Some(t) => {
                let mut reply = self.click(t);
                // What is under the mouse now (the screen may have changed).
                reply.redraw |= self.mouse_move(x, y).redraw;
                reply.redraw = true;
                reply
            }
            _ => Reply::redraw(),
        }
    }

    /// The wheel turned by `notches` (away from the user when positive).
    pub fn wheel(&mut self, notches: i32) -> Reply {
        let Some(s) = self.settings.as_mut().filter(|_| self.screen == Screen::Settings) else {
            return Reply::default();
        };
        s.scroll(-notches as isize);
        if let Some((x, y)) = self.mouse {
            self.mouse_move(x, y);
        }
        Reply::redraw()
    }

    fn click(&mut self, t: Target) -> Reply {
        match t {
            Target::Button(b) => self.press(b),
            Target::Menu(spot) => {
                let Some(s) = self.settings.as_mut() else { return Reply::default() };
                match spot {
                    Spot::Back => return self.home(),
                    Spot::Tab(t) => {
                        s.show_tab(t);
                        self.tab = t;
                    }
                    Spot::Row(k) => s.choose(k),
                    Spot::Less(k) => {
                        s.choose(k);
                        s.act(settings::LEFT);
                    }
                    Spot::More(k) => {
                        s.choose(k);
                        s.act(settings::RIGHT);
                    }
                }
                Reply::redraw()
            }
        }
    }

    /// HOME's button `b` pressed.
    pub fn press(&mut self, b: Button) -> Reply {
        if self.disabled(b).is_some() {
            return Reply::default();
        }
        match b {
            Button::Choose => Reply::then(Do::PickFolder),
            Button::ChooseFile => Reply::then(Do::PickFile),
            Button::ChooseShaders => Reply::then(Do::PickShaders),
            Button::Scan => Reply::then(Do::ConfirmScan),
            Button::Launch => Reply::then(Do::Launch),
            Button::MemorySaver => {
                if let Some(path) = self.settings_path() {
                    let mut settings = Offline::open(path);
                    let on = settings.memory_saver().unwrap_or_else(starrock_gpu::memory_saver::automatic);
                    match settings.set_memory_saver(!on) {
                        Ok(()) => {
                            self.memory_saver = Some(!on);
                            if matches!(self.notice, Some(Notice::SettingsError(_))) {
                                self.notice = None;
                            }
                        }
                        Err(e) => self.notice = Some(Notice::SettingsError(e.to_string())),
                    }
                }
                Reply::redraw()
            }
            Button::Settings => self.open_settings(),
            Button::Log => Reply::then(Do::OpenLog),
            Button::Saves => Reply::then(Do::OpenSaves),
        }
    }

    fn settings_path(&self) -> Option<PathBuf> {
        Some(places::settings_file(&self.places.data(&*self.user_env)?, self.game_found()?))
    }

    /// The settings file read again (the game may have changed it) and
    /// shown.
    fn open_settings(&mut self) -> Reply {
        let Some(path) = self.settings_path() else { return Reply::default() };
        let mut s = Offline::open(path);
        s.show_tab(self.tab);
        self.settings = Some(s);
        self.screen = Screen::Settings;
        self.hover = None;
        self.pressed = None;
        Reply::redraw()
    }

    fn home(&mut self) -> Reply {
        self.screen = Screen::Home;
        self.settings = None;
        self.hover = None;
        self.pressed = None;
        self.recheck();
        if let Some((x, y)) = self.mouse {
            self.mouse_move(x, y);
        }
        Reply::redraw()
    }

    /// A key pressed (a virtual-key code), `shift` held or not.
    pub fn key(&mut self, vk: u16, shift: bool) -> Reply {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        self.keys = true;
        match self.screen {
            Screen::Home => {
                let step = match vk {
                    VK_LEFT | VK_UP => -1,
                    VK_TAB if shift => -1,
                    VK_RIGHT | VK_DOWN | VK_TAB => 1,
                    VK_RETURN | VK_SPACE => return self.press(self.focused()),
                    _ => return Reply::redraw(),
                };
                let order: Vec<Button> = self.buttons().into_iter().filter(|&b| self.disabled(b).is_none()).collect();
                if order.is_empty() {
                    return Reply::redraw();
                }
                let at = order.iter().position(|&b| b == self.focused());
                let n = order.len() as i32;
                let next = match at {
                    Some(i) => (i as i32 + step).rem_euclid(n),
                    None => 0,
                };
                self.focus = Some(order[next as usize]);
                Reply::redraw()
            }
            Screen::Settings => {
                let act = match vk {
                    VK_ESCAPE | VK_BACK => return self.home(),
                    VK_UP => settings::UP,
                    VK_DOWN => settings::DOWN,
                    VK_LEFT => settings::LEFT,
                    VK_RIGHT => settings::RIGHT,
                    VK_RETURN | VK_SPACE => settings::CONFIRM,
                    VK_Q | VK_PRIOR => settings::PREV_PAGE,
                    VK_TAB if shift => settings::PREV_PAGE,
                    VK_E | VK_NEXT | VK_TAB => settings::NEXT_PAGE,
                    _ => return Reply::default(),
                };
                if let Some(s) = self.settings.as_mut() {
                    s.act(act);
                    self.tab = s.view().tab;
                }
                Reply::redraw()
            }
        }
    }

    /// The user picked or dropped `path`: the game in it, kept, or why not.
    pub fn picked_shaders(&mut self, picked: PathBuf) -> Reply {
        self.notice = match crate::shaders::find(&picked) {
            Some(dir) => crate::shaders::remember(&self.places, &dir).err()
                .map(|e| Notice::ShaderError(format!("COULD NOT SAVE THE FOLDER: {e}"))),
            None => Some(Notice::ShaderError("CHOOSE A COMPLETE SHADER-REPLACE FOLDER FROM YOUR EXISTING INSTALLATION.".into())),
        };
        self.focus = None;
        self.recheck();
        Reply::redraw()
    }

    pub fn picked(&mut self, path: PathBuf) -> Reply {
        if self.running || self.scanning {
            return Reply::default();
        }
        match places::find_game(&path) {
            Some(game) => {
                let _ = places::save_game(&self.places, &game);
                self.game = Some(game);
                self.notice = None;
                self.focus = None;
            }
            None => self.notice = Some(Notice::NoGame),
        }
        self.recheck();
        Reply::redraw()
    }

    /// The game was started, or not.
    pub fn started(&mut self, result: Result<(), String>) -> Reply {
        match result {
            Ok(()) => {
                self.running = true;
                self.notice = None;
            }
            Err(why) => self.notice = Some(Notice::NotStarted(why)),
        }
        self.recheck();
        Reply::redraw()
    }

    pub fn scan_started(&mut self, result: Result<(), String>) -> Reply {
        self.scanning = result.is_ok();
        self.notice = result.err().map(|why| Notice::ScanResult(false, why));
        self.log_exists = self.shown_log().is_some_and(|p| p.is_file());
        Reply::redraw()
    }

    pub fn scan_ended(&mut self, code: Option<i32>) -> Reply {
        self.scanning = false;
        let success = code == Some(0);
        let text = if success {
            "YOUR NEXT LAUNCH WILL USE THE RESULTS.".to_owned()
        } else {
            self.places.scan_log().and_then(|p| crate::launch::last_words(&crate::launch::tail(&p)))
                .unwrap_or_else(|| "TRY AGAIN AFTER PLAYING ONCE.".into())
        };
        self.notice = Some(Notice::ScanResult(success, text));
        self.recheck();
        Reply::redraw()
    }

    /// The game ended with `code` (`None`: unknown).
    pub fn ended(&mut self, code: Option<i32>) -> Reply {
        self.running = false;
        self.recheck();
        if code != Some(0) {
            let log = self.places.log().map(|l| crate::launch::tail(&l)).unwrap_or_default();
            self.notice = Some(Notice::Stopped(crate::launch::last_words(&log)));
        }
        Reply::redraw()
    }

    /// Whether `t` is to look pointed at and pressed.
    pub fn looks(&self, t: Target) -> (bool, bool) {
        let live = self.live(t);
        (live && self.hover == Some(t), live && self.pressed == Some(t))
    }

    /// The settings menu as shown.
    pub fn view(&self) -> Option<menu::View> {
        self.settings.as_ref().map(Offline::view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    /// A launcher whose folder has everything, a game in `game folder`.
    fn ready(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("starrock-test-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("StarRock");
        std::fs::create_dir_all(home.join("D3D12")).unwrap();
        std::fs::create_dir_all(home.join("shader-replace")).unwrap();
        std::fs::write(home.join("starrock-engine.exe"), b"MZ").unwrap();
        std::fs::write(home.join("D3D12").join("D3D12Core.dll"), b"MZ").unwrap();
        crate::preview::stand_in_shaders(&home.join("shader-replace")).unwrap();
        std::fs::write(home.join("bindings.ini"), b"").unwrap();
        let folder = dir.join("game folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(places::GAME_EXE), b"MZ").unwrap();
        let places = Places { home, user: Some(dir.join("user")) };
        let mut app = App::new(places, Box::new(|_| None));
        app.size = (1100, 772, 117);
        (app, dir)
    }

    #[test]
    fn a_first_run_asks_for_the_game_and_a_folder_with_it_makes_it_ready() {
        let (mut app, dir) = ready("first");
        assert_eq!(app.game, None);
        assert_eq!(app.focused(), Button::Choose);
        assert!(app.launch_blocked().is_some());
        assert!(app.disabled(Button::Settings).is_some());
        assert_eq!(app.key(VK_RETURN, false).then, Some(Do::PickFolder));
        // A folder without the game says so, and nothing is kept.
        app.picked(dir.join("StarRock"));
        assert_eq!(app.notice, Some(Notice::NoGame));
        assert_eq!(app.game, None);
        // The folder above the game's: one level down is looked in.
        app.picked(dir.clone());
        assert_eq!(app.notice, None);
        assert_eq!(app.game, Some(dir.join("game folder").join(places::GAME_EXE)));
        assert_eq!(app.launch_blocked(), None);
        assert_eq!(app.focused(), Button::Launch);
        assert_eq!(app.key(VK_RETURN, false).then, Some(Do::Launch));
        // It is kept for the next start.
        let again = App::new(app.places.clone(), Box::new(|_| None));
        assert_eq!(again.game, app.game);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn packaged_setup_remembers_the_selected_shader_folder() {
        let (mut app, dir) = ready("packaged");
        let bin = app.places.home.join("bin");
        std::fs::create_dir(&bin).unwrap();
        for name in ["D3D12", "starrock-engine.exe"] {
            std::fs::rename(app.places.home.join(name), bin.join(name)).unwrap();
        }
        let external = dir.join("other installation");
        std::fs::create_dir(&external).unwrap();
        let shaders = external.join("shader-replace");
        std::fs::rename(app.places.home.join("shader-replace"), &shaders).unwrap();
        app.picked(dir.join("game folder"));
        assert_eq!(app.focused(), Button::ChooseShaders);
        assert_eq!(app.key(VK_RETURN, false).then, Some(Do::PickShaders));
        app.picked_shaders(dir.join("nowhere"));
        assert!(app.launch_blocked().is_some());
        app.picked_shaders(external);
        let again = App::new(app.places.clone(), Box::new(|_| None));
        assert_eq!(again.launch_blocked(), None);
        let plan = crate::launch::plan(&again.places, again.game_found().unwrap(), &|_| None).unwrap();
        assert_eq!(plan.program, bin.join("starrock-engine.exe"));
        assert!(plan.env.contains(&("STARROCK_SHADER_REPLACE", shaders.clone())));
        std::fs::write(shaders.join("002e93a6cc2aa355.compute.dxil"), [0; 32]).unwrap();
        app.recheck();
        assert_eq!(app.focused(), Button::ChooseShaders);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn optional_scan_uses_the_same_shaders_and_preserves_the_game_log() {
        let (mut app, dir) = ready("scan");
        app.picked(dir.join("game folder"));
        assert!(app.disabled(Button::Scan).is_some());
        let history = app.places.pipeline_history(&|_| None).unwrap();
        std::fs::create_dir_all(history.parent().unwrap()).unwrap();
        std::fs::write(history, b"history").unwrap();
        app.recheck();
        assert_eq!(app.press(Button::Scan).then, Some(Do::ConfirmScan));
        app.focus = Some(Button::Scan);
        assert_eq!(app.key(VK_RETURN, false).then, Some(Do::ConfirmScan));
        assert!(!app.scanning);
        let game = app.game_found().unwrap();
        let launch = crate::launch::plan(&app.places, game, &|_| None).unwrap();
        let scan = crate::launch::scan_plan(&app.places, game, &|_| None).unwrap();
        assert_eq!(scan.env, launch.env);
        assert_ne!(scan.log, launch.log);
        assert_eq!(scan.args, [OsString::from("scan-pipelines")]);
        app.scan_started(Ok(()));
        assert!(app.disabled(Button::Launch).is_some());
        app.scan_ended(Some(0));
        assert_eq!(app.launch_blocked(), None);
        assert!(matches!(app.notice, Some(Notice::ScanResult(true, _))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn running_blocks_launch_and_settings_and_an_error_end_is_said() {
        let (mut app, dir) = ready("run");
        app.picked(dir.join("game folder"));
        app.started(Ok(()));
        assert!(app.disabled(Button::Launch).is_some() && app.disabled(Button::Settings).is_some());
        assert_eq!(app.press(Button::Launch).then, None);
        let log = app.places.log().unwrap();
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, "build x\nError: reading game_scarlett_master.exe\n").unwrap();
        app.ended(Some(1));
        assert!(!app.running && app.log_exists);
        assert_eq!(app.notice, Some(Notice::Stopped(Some("Error: reading game_scarlett_master.exe".to_owned()))));
        app.started(Ok(()));
        app.ended(Some(0));
        assert_eq!(app.notice, None);
        app.started(Err("NOT FOUND".to_owned()));
        assert!(matches!(app.notice, Some(Notice::NotStarted(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_saver_home_toggle_is_saved_in_game_settings() {
        let (mut app, dir) = ready("memory-saver");
        app.picked(dir.join("game folder"));
        let auto = starrock_gpu::memory_saver::automatic();
        assert_eq!(app.memory_saver, None);
        let layout = crate::home::layout(&app, 940, 660, 100);
        let rect = |b| layout.buttons.iter().find(|(kind, _)| *kind == b).unwrap().1;
        let saver = rect(Button::MemorySaver);
        assert!(rect(Button::Scan)[2] < saver[0] && saver[2] < rect(app.primary())[0]);
        app.press(Button::MemorySaver);
        app.recheck();
        assert_eq!(app.memory_saver, Some(!auto));
        app.press(Button::Settings);
        assert_eq!(app.settings.as_ref().unwrap().memory_saver(), Some(!auto));
        app.home();
        app.press(Button::MemorySaver);
        app.recheck();
        assert_eq!(app.memory_saver, Some(auto));
        app.press(Button::Settings);
        let settings = app.settings.as_mut().unwrap();
        let row = settings.view().rows.iter().position(|row| row.label == "MEMORY SAVER").unwrap();
        settings.choose(row);
        settings.act(if auto { settings::RIGHT } else { settings::LEFT });
        app.home();
        assert_eq!(app.memory_saver, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_keys_go_round_the_buttons_that_work() {
        let (mut app, dir) = ready("keys");
        app.picked(dir.join("game folder"));
        // LAUNCH, SETTINGS and SAVES work; there is no log yet.
        app.key(VK_RIGHT, false);
        assert_eq!(app.focused(), Button::Settings);
        app.key(VK_RIGHT, false);
        assert_eq!(app.focused(), Button::Saves);
        app.key(VK_TAB, false);
        assert_eq!(app.focused(), Button::MemorySaver);
        app.key(VK_TAB, false);
        assert_eq!(app.focused(), Button::Choose);
        app.key(VK_LEFT, false);
        assert_eq!(app.focused(), Button::MemorySaver);
        assert!(app.keys);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every button HOME draws is where the mouse finds it, and a click on
    /// one does what it says; SETTINGS opens on a click and Escape and BACK
    /// leave it; a click on a row's arrow steps it and saves.
    #[test]
    fn the_mouse_finds_and_presses_what_is_drawn() {
        let (mut app, dir) = ready("mouse");
        app.picked(dir.join("game folder"));
        let (w, h, pct) = app.size;
        let layout = crate::home::layout(&app, w, h, pct);
        let mid = |r: [i32; 4]| ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
        for &(b, r) in &layout.buttons {
            assert!(r[0] >= 0 && r[1] >= 0 && r[2] <= w as i32 && r[3] <= h as i32, "{b:?} {r:?}");
            let (x, y) = mid(r);
            assert_eq!(app.at(x, y), Some(Target::Button(b)));
        }
        let launch = layout.buttons.iter().find(|(b, _)| *b == Button::Launch).unwrap().1;
        let (x, y) = mid(launch);
        app.mouse_move(x, y);
        assert_eq!(app.looks(Target::Button(Button::Launch)), (true, false));
        app.mouse_down(x, y);
        assert_eq!(app.looks(Target::Button(Button::Launch)), (true, true));
        assert_eq!(app.mouse_up(x, y).then, Some(Do::Launch));
        // A press let go elsewhere does nothing.
        app.mouse_down(x, y);
        assert_eq!(app.mouse_up(1, 1).then, None);

        let settings = layout.buttons.iter().find(|(b, _)| *b == Button::Settings).unwrap().1;
        let (x, y) = mid(settings);
        app.mouse_down(x, y);
        app.mouse_up(x, y);
        assert_eq!(app.screen, Screen::Settings);
        let view = app.view().unwrap();
        assert!(view.launcher);
        let spots = menu::spots(&view, w, h, pct);
        let more = spots.iter().find(|(s, _)| *s == Spot::More(0)).unwrap().1;
        let (x, y) = mid(more);
        let before = app.view().unwrap().rows[0].value.clone();
        app.mouse_move(x, y);
        app.mouse_down(x, y);
        app.mouse_up(x, y);
        assert_ne!(app.view().unwrap().rows[0].value, before);
        let data = app.places.data(&|_| None).unwrap();
        assert!(places::settings_file(&data, app.game.as_ref().unwrap()).is_file());
        // A click anywhere on a row chooses it.
        let row = spots.iter().find(|(s, _)| *s == Spot::Row(2)).unwrap().1;
        app.mouse_move(row[0] + 4, row[1] + 4);
        assert_eq!(app.view().unwrap().at, 2);
        let tab = spots.iter().find(|(s, _)| *s == Spot::Tab(4)).unwrap().1;
        let (x, y) = mid(tab);
        app.mouse_down(x, y);
        app.mouse_up(x, y);
        assert_eq!(app.view().unwrap().tab, 4);
        app.wheel(-3);
        assert_eq!(app.view().unwrap().top, 3);
        app.key(VK_ESCAPE, false);
        assert_eq!(app.screen, Screen::Home);
        app.press(Button::Settings);
        assert_eq!(app.view().unwrap().tab, 4, "the tab shown last");
        let back = menu::back_box(pct);
        let (x, y) = mid(back);
        app.mouse_down(x, y);
        app.mouse_up(x, y);
        assert_eq!(app.screen, Screen::Home);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
