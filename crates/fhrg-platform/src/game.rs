//! Finding the game, and knowing whether it is the one that gets our keys.

use crate::sys;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Title {
    Fh4,
    Fh5,
    Fh6,
}

impl Title {
    pub const ALL: [Title; 3] = [Title::Fh4, Title::Fh5, Title::Fh6];

    /// Name of the Microsoft Store package.
    pub const fn package_family(self) -> &'static str {
        match self {
            Title::Fh4 => "Microsoft.SunriseBaseGame_8wekyb3d8bbwe",
            Title::Fh5 => "Microsoft.624F8B84B80_8wekyb3d8bbwe",
            Title::Fh6 => "Microsoft.ForteBaseGame_8wekyb3d8bbwe",
        }
    }

    pub fn from_package_family(family: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.package_family().eq_ignore_ascii_case(family))
    }

    /// Whether the Store version is expected to run in an AppContainer, which
    /// cannot send to this PC. Judging by the store catalogue only FH4 does:
    /// FH5 and FH6 are packaged, but run with full trust. The running process
    /// has the last word, see [`GameProcess::app_container`].
    pub const fn store_version_is_sandboxed(self) -> bool {
        matches!(self, Title::Fh4)
    }

    fn from_exe(exe: &str) -> Option<Self> {
        let exe = exe.to_ascii_lowercase();
        // The Store version of FH4 goes by its working title.
        if exe.starts_with("sunrisereleasefinal") {
            return Some(Title::Fh4);
        }
        match exe.strip_prefix(EXE_PREFIX)?.chars().next()? {
            '4' => Some(Title::Fh4),
            '5' => Some(Title::Fh5),
            '6' => Some(Title::Fh6),
            _ => None,
        }
    }
}

const EXE_PREFIX: &str = "forzahorizon";

fn is_game(exe: &str, extra: Option<&str>) -> bool {
    let starts_with = |prefix: &str| {
        exe.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    };
    let stem = |name: &str| {
        let name = name.trim().to_lowercase();
        name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name)
    };
    starts_with(EXE_PREFIX)
        || starts_with("sunrisereleasefinal")
        || extra.is_some_and(|extra| !stem(extra).is_empty() && stem(extra) == stem(exe))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameProcess {
    pub pid: u32,
    pub exe: String,
    /// `None` for a future title, or a program named by the user.
    pub title: Option<Title>,
    /// Set for the Microsoft Store and Game Pass version.
    pub package_family: Option<String>,
    /// Whether it runs in a sandbox that cannot reach this PC over the network.
    /// `None` if Windows would not tell.
    pub app_container: Option<bool>,
    /// It has more rights than we do. Windows then discards our key presses
    /// without telling anyone.
    pub elevated_above_us: bool,
    /// When the process has started, if Windows tells.
    pub started: Option<Instant>,
}

impl GameProcess {
    fn inspect(pid: u32, exe: String) -> Self {
        let details = sys::process::inspect(pid);
        let from_package = details.package_family.as_deref().and_then(Title::from_package_family);
        Self {
            pid,
            title: from_package.or_else(|| Title::from_exe(&exe)),
            exe,
            package_family: details.package_family,
            app_container: details.app_container,
            elevated_above_us: details.elevated_above_us,
            started: details.started,
        }
    }

    /// Whether the sandbox stands between the game and us, as far as known.
    pub fn is_sandboxed(&self) -> bool {
        self.app_container.unwrap_or_else(|| {
            self.package_family.is_some()
                && self.title.is_some_and(Title::store_version_is_sandboxed)
        })
    }
}

/// Looks for a running Horizon game.
pub fn find_game() -> Option<GameProcess> {
    find_game_or(None)
}

/// Like [`find_game`], but also accepts a program the user has named.
pub fn find_game_or(extra_exe: Option<&str>) -> Option<GameProcess> {
    let all = sys::process::list();
    let found = pick(&all, extra_exe, &sys::process::foreground());
    if let Some((pid, exe)) = found {
        return Some(GameProcess::inspect(*pid, exe.clone()));
    }
    // The file name of a Store game is not documented, its package is.
    all.into_iter()
        .find(|(pid, _)| {
            sys::process::package_family(*pid)
                .is_some_and(|family| Title::from_package_family(&family).is_some())
        })
        .map(|(pid, exe)| GameProcess::inspect(pid, exe))
}

/// Prefers the active one: launchers and crash reporters share the name.
fn pick<'a>(
    all: &'a [(u32, String)],
    extra: Option<&str>,
    foreground: &[u32],
) -> Option<&'a (u32, String)> {
    let candidates = || all.iter().filter(|(_, exe)| is_game(exe, extra));
    candidates().find(|(pid, _)| foreground.contains(pid)).or_else(|| candidates().next())
}

/// Whether key presses currently go to the game.
pub fn is_foreground(game: &GameProcess) -> bool {
    sys::process::foreground().contains(&game.pid)
}

/// Whether a shift may be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Open,
    GameNotRunning,
    /// The keys would end up in a chat window.
    NotForeground,
    /// The game runs as administrator and we do not.
    NeedsElevation,
}

/// How often to search all processes for the game, at most.
const RESCAN: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Cache {
    extra_exe: Option<String>,
    game: Option<GameProcess>,
    /// When the last search began.
    scanned: Option<Instant>,
}

/// Keeps track of the game. Clones share what they know.
///
/// Searching all processes takes milliseconds, which is too long right before a
/// gear change. As long as the remembered game is in the foreground it is
/// evidently running, and nothing else needs to be checked. For the same reason
/// nobody searches while holding the lock: others go by the last result.
#[derive(Clone, Default)]
pub struct GameWatch(Arc<Mutex<Cache>>);

impl GameWatch {
    /// `extra_exe` is accepted in addition to the known names.
    pub fn new(extra_exe: Option<String>) -> Self {
        let watch = Self::default();
        watch.set_extra_exe(extra_exe);
        watch
    }

    pub fn set_extra_exe(&self, extra_exe: Option<String>) {
        *self.lock() = Cache { extra_exe, ..Cache::default() };
    }

    /// The game, as of about two seconds ago at worst.
    pub fn game(&self) -> Option<GameProcess> {
        self.look(Instant::now(), find_game_or, is_foreground).0
    }

    /// Cheap enough to ask before every key press.
    pub fn gate(&self) -> Gate {
        self.gate_with(Instant::now(), find_game_or, is_foreground)
    }

    fn gate_with(
        &self,
        now: Instant,
        find: impl Fn(Option<&str>) -> Option<GameProcess>,
        is_foreground: impl Fn(&GameProcess) -> bool,
    ) -> Gate {
        match self.look(now, find, is_foreground) {
            (None, _) => Gate::GameNotRunning,
            (Some(_), false) => Gate::NotForeground,
            (Some(game), true) if game.elevated_above_us => Gate::NeedsElevation,
            (Some(_), true) => Gate::Open,
        }
    }

    /// The game, and whether it is active.
    fn look(
        &self,
        now: Instant,
        find: impl Fn(Option<&str>) -> Option<GameProcess>,
        is_foreground: impl Fn(&GameProcess) -> bool,
    ) -> (Option<GameProcess>, bool) {
        let known = self.lock().game.clone();
        if known.as_ref().is_some_and(&is_foreground) {
            return (known, true);
        }
        let game = self.refresh(now, find);
        let is_active = game.as_ref().is_some_and(is_foreground);
        (game, is_active)
    }

    /// Searches again if the last result is too old.
    fn refresh(
        &self,
        now: Instant,
        find: impl Fn(Option<&str>) -> Option<GameProcess>,
    ) -> Option<GameProcess> {
        let mut cache = self.lock();
        if cache.scanned.is_some_and(|at| now.saturating_duration_since(at) < RESCAN) {
            return cache.game.clone();
        }
        // Keeps others from searching at the same time. The very first result
        // is worth waiting for though: until then nothing is known at all.
        if cache.scanned.is_some() {
            cache.scanned = Some(now);
        }
        let extra_exe = cache.extra_exe.clone();
        drop(cache);

        let game = find(extra_exe.as_deref());
        let mut cache = self.lock();
        // Otherwise it was a search for something no longer wanted.
        if cache.extra_exe == extra_exe {
            cache.game = game.clone();
            cache.scanned = Some(now);
        }
        game
    }

    fn lock(&self) -> MutexGuard<'_, Cache> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::thread;

    fn game(pid: u32) -> GameProcess {
        GameProcess {
            pid,
            exe: "ForzaHorizon6.exe".into(),
            title: Some(Title::Fh6),
            package_family: None,
            app_container: Some(false),
            elevated_above_us: false,
            started: None,
        }
    }

    #[test]
    fn recognises_the_games() {
        for (exe, title) in [
            ("ForzaHorizon4.exe", Some(Title::Fh4)),
            ("forzahorizon5.exe", Some(Title::Fh5)),
            ("FORZAHORIZON6.EXE", Some(Title::Fh6)),
            ("SunriseReleaseFinal.exe", Some(Title::Fh4)),
            ("ForzaHorizon7.exe", None),
            ("ForzaHorizon", None),
        ] {
            assert!(is_game(exe, None), "{exe}");
            assert_eq!(Title::from_exe(exe), title, "{exe}");
        }
        for exe in ["explorer.exe", "forza.exe", "MyForzaHorizon5Tool.exe", "", "ö"] {
            assert!(!is_game(exe, None), "{exe}");
        }
        assert!(is_game("Game.exe", Some("game")));
        assert!(is_game("game.exe", Some(" GAME.EXE ")));
        assert!(!is_game("", Some("")));
        assert!(!is_game("games.exe", Some("game")));
        for title in Title::ALL {
            assert_eq!(Title::from_package_family(title.package_family()), Some(title));
        }
    }

    #[test]
    fn prefers_the_active_process() {
        let all = [
            (1, "explorer.exe".into()),
            (2, "ForzaHorizon5Launcher.exe".into()),
            (3, "ForzaHorizon5.exe".into()),
        ];
        assert_eq!(pick(&all, None, &[3]).map(|p| p.0), Some(3));
        assert_eq!(pick(&all, None, &[1]).map(|p| p.0), Some(2));
        assert_eq!(pick(&all[..1], None, &[1]), None);
    }

    #[test]
    fn only_a_sandboxed_process_counts_as_sandboxed() {
        let mut g = game(1);
        g.title = Some(Title::Fh4);
        g.package_family = Some(Title::Fh4.package_family().into());
        assert!(!g.is_sandboxed());
        g.app_container = None;
        assert!(g.is_sandboxed());
        g.title = Some(Title::Fh5);
        assert!(!g.is_sandboxed());
        g.app_container = Some(true);
        assert!(g.is_sandboxed());
    }

    #[test]
    fn scans_rarely_and_never_while_the_game_is_active() {
        let scans = Cell::new(0);
        let running = Cell::new(Some(7));
        let find = |_: Option<&str>| {
            scans.set(scans.get() + 1);
            running.get().map(game)
        };
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        let watch = GameWatch::default();

        assert_eq!(watch.gate_with(at(0.0), find, |_| true), Gate::Open);
        assert_eq!(watch.gate_with(at(60.0), find, |_| true), Gate::Open);
        assert_eq!(scans.get(), 1);

        assert_eq!(watch.gate_with(at(60.1), find, |_| false), Gate::NotForeground);
        assert_eq!(watch.gate_with(at(61.0), find, |_| false), Gate::NotForeground);
        assert_eq!(scans.get(), 2);

        running.set(None);
        assert_eq!(watch.gate_with(at(63.0), find, |_| false), Gate::GameNotRunning);
        running.set(Some(8));
        assert_eq!(watch.gate_with(at(63.5), find, |_| true), Gate::GameNotRunning);
        assert_eq!(watch.gate_with(at(65.1), find, |_| true), Gate::Open);
        assert_eq!(scans.get(), 4);
    }

    #[test]
    fn reports_an_elevated_game() {
        let find = |_: Option<&str>| Some(GameProcess { elevated_above_us: true, ..game(1) });
        let watch = GameWatch::default();
        assert_eq!(watch.gate_with(Instant::now(), find, |_| true), Gate::NeedsElevation);
    }

    #[test]
    fn passes_the_users_program_on() {
        let find = |extra: Option<&str>| (extra == Some("custom.exe")).then(|| game(3));
        let watch = GameWatch::new(Some("custom.exe".into()));
        assert_eq!(watch.gate_with(Instant::now(), find, |_| true), Gate::Open);
    }

    #[test]
    fn asking_for_the_game_does_not_search_while_it_is_active() {
        let watch = GameWatch::default();
        let start = Instant::now();
        watch.look(start, |_| Some(game(7)), |_| true);
        let later = start + RESCAN * 10;
        let unwanted = |_: Option<&str>| panic!("needless search");
        assert_eq!(watch.look(later, unwanted, |_| true).0.map(|g| g.pid), Some(7));
    }

    #[test]
    fn a_slow_search_holds_up_nobody() {
        let watch = GameWatch::default();
        let start = Instant::now();
        assert_eq!(watch.gate_with(start, |_| Some(game(7)), |_| true), Gate::Open);

        let (searching, wait_for_search) = mpsc::channel();
        let (finish, finished) = mpsc::channel::<()>();
        let theirs = watch.clone();
        let search = thread::spawn(move || {
            let find = |_: Option<&str>| {
                searching.send(()).unwrap();
                finished.recv().unwrap();
                None
            };
            theirs.look(start + RESCAN, find, |_| false).0
        });
        wait_for_search.recv().unwrap();
        // These would never return if they had to wait for the search.
        let unwanted = |_: Option<&str>| panic!("a second search");
        assert_eq!(watch.gate_with(start + RESCAN, unwanted, |_| true), Gate::Open);
        assert_eq!(watch.gate_with(start + RESCAN, unwanted, |_| false), Gate::NotForeground);
        finish.send(()).unwrap();
        assert_eq!(search.join().unwrap(), None);
        assert_eq!(watch.gate_with(start + RESCAN, unwanted, |_| true), Gate::GameNotRunning);
    }

    #[test]
    fn forgets_a_search_for_the_wrong_program() {
        let watch = GameWatch::default();
        let find = |_: Option<&str>| {
            watch.set_extra_exe(Some("custom.exe".into()));
            Some(game(1))
        };
        watch.look(Instant::now(), find, |_| true);
        assert_eq!(watch.lock().game, None);
        assert_eq!(watch.lock().scanned, None);
    }
}
