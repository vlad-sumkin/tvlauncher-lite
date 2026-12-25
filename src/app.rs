//! The launcher's state: rows of cards, focus, the options menu, and one frame of drawing.
mod search;
use crate::data::{self, boot_on, set_boot, Item, Kind, Luna, Prefs, Row};
use crate::gfx::*;
use crate::jellyfin::{self, Watch, DEFAULT_APP};
use crate::keyboard::{Prompt, Typed};
use crate::lampa::{self, Tile as LampaTile};
use crate::library;
use crate::login::{Login, Signed};
use crate::sdl::*;
use crate::settings::{Act, Category, Entry, Out, Page, Value};
use crate::youtube::{self, Tile};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};

const SHELF: f32 = 0.84;
const HOLD_MS: u32 = 700;
const DISMISSED_MAX: usize = 200;
const FEATURED_MS: u32 = 30_000;
const PIC_DEBOUNCE_MS: u32 = 180;

const PINNED: usize = 0;
const WATCH: usize = 1;
const LAMPA: usize = 2;
const YOUTUBE: usize = 3;
const APPS: usize = 4;
const INPUTS: usize = 5;
const ROW_COUNT: usize = 6;

fn card_size(row: usize) -> (f32, f32) {
    match row {
        WATCH | LAMPA | YOUTUBE => (384.0, 216.0),
        _ => (256.0, 144.0),
    }
}

fn row_height(row: usize) -> f32 {
    LABEL_H + card_size(row).1 + 76.0
}

enum Opt {
    Move,
    Hide,
    Show,
    Pin,
    Unpin,
    HideWatching { row: usize, key: String, days: Option<u64> },
    AskUninstall,
    Uninstall,
    RefreshJellyfin,
    SignOut,
    RefreshYoutube,
    YoutubeSignOut,
    UseYtApp(String),
    RefreshLampa,
    LampaSignOut,
    UseLampaApp(String),
    UseApp(String),
    LibSort(&'static str),
    RefreshLib,
    TabMove(String, i32),
    TabRename(String),
    Close,
}

enum Ask {
    TabName(String),
}

struct Menu {
    title: Option<Tex>,
    opts: Vec<(Opt, Option<Tex>)>,
    sel: usize,
}

enum Mode {
    Browse,
    Search,
    Menu(Menu),
    Moving(Vec<String>),
    Login(Box<Login>),
    Settings(Box<Page>),
    Prompt(Box<Prompt>, Ask),
}

struct Background {
    req: Sender<(u64, Option<String>)>,
    res: Receiver<(u64, Option<Surf>)>,
}

impl Background {
    fn new(wake: u32) -> Self {
        let (req, rx) = channel::<(u64, Option<String>)>();
        let (tx, res) = channel();
        std::thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    job = newer;
                }
                let surf = job.1.and_then(|p| {
                    let s = Surf::load(&p)?;
                    if p.contains("/cache/yt-") {
                        return Some(blur(&s).unwrap_or(s));
                    }
                    let (sw, sh) = s.size();
                    if sw > W as i32 || sh > H as i32 {
                        return Some(cover(&s, W as i32, H as i32, 0).unwrap_or(s));
                    }
                    Some(s)
                });
                if tx.send((job.0, surf)).is_err() {
                    break;
                }
                unsafe { SDL_PushEvent(&mut Event::new(wake)) };
            }
        });
        Self { req, res }
    }
}

struct Jelly {
    pub cfg: jellyfin::Config,
    pub refresh: Sender<()>,
    pub res: Receiver<Option<Vec<Watch>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LibKind {
    Jellyfin,
    Lampa,
}

impl LibKind {
    fn pre(self) -> &'static str {
        match self {
            LibKind::Jellyfin => library::JELLYFIN,
            LibKind::Lampa => library::LAMPA,
        }
    }
}

struct Lib {
    kind: LibKind,
    refresh: Sender<bool>,
    res: Receiver<library::Got>,
    views: Vec<library::View>,
    pages: HashMap<String, library::Page>,
    pics: Sender<Vec<(String, String)>>,
    saved: Receiver<String>,
    asked: String,
    asked_tab: String,
    pending_key: Option<String>,
    pending_at: u32,
}

struct Lmp {
    cfg: lampa::Config,
    refresh: Sender<bool>,
    res: Receiver<Option<Vec<LampaTile>>>,
}

struct Yt {
    cfg: youtube::Config,
    refresh: Sender<bool>,
    res: Receiver<Option<Vec<Tile>>>,
}

pub struct App {
    g: Rc<Gfx>,
    luna: Luna,
    win: *mut Opaque,
    prefs: Prefs,
    rows: Vec<Row>,
    pool: Vec<Item>,
    show_hidden: bool,
    mode: Mode,
    cur_row: usize,
    touched: bool,
    pub animating: bool,
    row_scroll: f32,
    hero_a: f32,
    hero_key: Option<String>,
    glow: [f32; 3],
    bg: [Option<Tex>; 2],
    bg_a: [f32; 2],
    bg_path: Option<String>,
    bg_slow: bool,
    home_bg: Option<jellyfin::Backdrop>,
    home_bg_at: u32,
    home_hero: Option<(String, Option<Tex>, Option<Tex>)>,
    bg_gen: u64,
    bg_pending: bool,
    jf_pending: bool,
    yt_pending: bool,
    lmp_pending: bool,
    rm_rx: Option<Receiver<()>>,
    luna_rx: Option<Receiver<(Vec<u8>, Vec<u8>)>>,
    tv_info: Option<[String; 2]>,
    tv_info_rx: Option<Receiver<[String; 2]>>,
    bgl: Background,
    jf: Option<Jelly>,
    yt: Option<Yt>,
    lmp: Option<Lmp>,
    libs: Vec<Lib>,
    tab: String,
    tabs_f: bool,
    search_f: bool,
    search_origin: (f32, f32),
    search: Option<search::Search>,
    tab_tex: HashMap<String, Option<Tex>>,
    clock: Option<Tex>,
    clock_min: i32,
    loaded_at: u32,
    hint_options: Option<Tex>,
    hint_move: Option<Tex>,
    wake: u32,
    just_signed_in: bool,
    cog: bool,
    last_settings: (usize, usize, bool),
    in_settings: bool,
    ok_down: Option<u32>,
    cog_f: f32,
    next_snooze: Option<u64>,
    suspended: bool,
}

impl App {
    pub fn new(g: Rc<Gfx>, luna: Luna, win: *mut Opaque, wake: u32) -> App {
        let mut prefs = Prefs::load(&luna.root);
        let now = unix_secs();
        let next_snooze = prefs.expire_snoozes(now);
        let jf = jellyfin::Config::load(&luna.root).map(|cfg| {
            let (refresh, res) = jellyfin::spawn(luna.root.clone(), cfg.clone(), wake);
            Jelly { cfg, refresh, res }
        });
        let rows = vec![
            Row::new("Закреплённые"),
            Row::new("Продолжить в Jellyfin"),
            Row::new("Продолжить в Lampa"),
            Row::new("Рекомендации YouTube"),
            Row::new("Приложения"),
            Row::new("Входы"),
        ];
        let mut app = App {
            g,
            luna,
            win,
            prefs,
            rows,
            pool: vec![],
            show_hidden: false,
            mode: Mode::Browse,
            cur_row: 0,
            touched: false,
            animating: false,
            row_scroll: 0.0,
            hero_a: 0.0,
            hero_key: None,
            glow: [0.0; 3],
            bg: [None, None],
            bg_a: [0.0; 2],
            bg_path: None,
            bg_slow: false,
            home_bg: None,
            home_bg_at: 0,
            home_hero: None,
            bg_gen: 0,
            bg_pending: false,
            jf_pending: false,
            yt_pending: false,
            lmp_pending: false,
            rm_rx: None,
            luna_rx: None,
            tv_info: None,
            tv_info_rx: None,
            bgl: Background::new(wake),
            jf,
            yt: None,
            lmp: None,
            libs: vec![],
            tab: String::new(),
            tabs_f: false,
            search_f: false,
            search_origin: (MARGIN, 76.0),
            search: None,
            tab_tex: HashMap::new(),
            clock: None,
            clock_min: -1,
            loaded_at: 0,
            hint_options: None,
            hint_move: None,
            wake,
            just_signed_in: false,
            cog: false,
            last_settings: (0, 0, false),
            in_settings: false,
            ok_down: None,
            cog_f: 0.0,
            next_snooze,
            suspended: false,
        };
        if let Some(jf) = &app.jf {
            let jf_app = app.jf_app();
            let cached: Vec<Item> = jellyfin::cached(&app.luna.root)
                .iter()
                .map(|w| jf.cfg.item(w, &jf_app))
                .filter(|i| !app.prefs.watching_hidden(&i.key, now))
                .collect();
            if !app.row_off(WATCH) {
                app.rows[WATCH].items = cached;
            }
            app.jf_pending = jf.refresh.send(()).is_ok();
            app.start_lib(LibKind::Jellyfin);
        }
        if let Some(cfg) = lampa::Config::load(&app.luna.root) {
            let lampa_app = app.lampa_app();
            if !app.row_off(LAMPA) {
                app.rows[LAMPA].items = lampa::cached(&app.luna.root)
                    .iter()
                    .map(|t| t.item(&lampa_app))
                    .filter(|i| !app.prefs.watching_hidden(&i.key, now))
                    .collect();
            }
            app.start_lampa(cfg, false);
        }
        if let Some(cfg) = youtube::Config::load(&app.luna.root) {
            let yt_app = app.yt_app();
            app.rows[YOUTUBE].items = youtube::cached(&app.luna.root)
                .iter()
                .map(|t| t.item(&yt_app))
                .collect();
            app.start_youtube(cfg, false);
        }
        if app.luna.root.is_empty() {
            if let Some(lists) = data::cached_launch_lists(&app.luna.root) {
                app.apply_launch_lists(lists);
            } else {
                app.refocus(None, 0);
                app.settle();
            }
            app.luna_rx = Some(data::fetch_launch_lists(app.luna.clone(), app.wake));
            app.loaded_at = unsafe { SDL_GetTicks() };
        } else {
            app.load();
        }
        app.tab = app.landing_tab();
        app.pick_home_bg(true);
        app
    }

    pub fn suspended(&self) -> bool {
        self.suspended
    }

    pub fn idle_timeout_ms(&self) -> i32 {
        if self.suspended {
            return 60_000;
        }
        if self.ok_down.is_some() {
            return 50;
        }
        let mut wait = 60_000u32;
        if let Some(until) = self.next_snooze {
            let left = until.saturating_sub(unix_secs()).min(60) as u32 * 1000;
            wait = wait.min(left.max(250));
        }
        if matches!(self.mode, Mode::Browse) && self.featured(self.focused()).is_some() {
            let elapsed = unsafe { SDL_GetTicks() }.wrapping_sub(self.home_bg_at);
            wait = wait.min(FEATURED_MS.saturating_sub(elapsed).max(100));
        }
        // Wake right after the minute turns so the clock stays accurate with zero polling.
        let now_ticks = unsafe { SDL_GetTicks() };
        for lib in &self.libs {
            if lib.pending_key.is_some() {
                let left = PIC_DEBOUNCE_MS.saturating_sub(now_ticks.wrapping_sub(lib.pending_at));
                wait = wait.min(left.max(15));
            }
        }
        let now = unsafe { libc::time(std::ptr::null_mut()) } as i64;
        let to_min = ((60 - now.rem_euclid(60)) * 1000 + 250) as u32;
        wait.min(to_min) as i32
    }

    pub fn needs_redraw(&self) -> bool {
        if self.suspended {
            return false;
        }
        if self.ok_down.is_some() {
            return true;
        }
        if local_time().1 != self.clock_min {
            return true;
        }
        if self.next_snooze.is_some_and(|until| until <= unix_secs()) {
            return true;
        }
        let now_ticks = unsafe { SDL_GetTicks() };
        if self
            .libs
            .iter()
            .any(|l| l.pending_key.is_some() && now_ticks.wrapping_sub(l.pending_at) >= PIC_DEBOUNCE_MS)
        {
            return true;
        }
        matches!(self.mode, Mode::Browse)
            && self.featured(self.focused()).is_some()
            && now_ticks.wrapping_sub(self.home_bg_at) >= FEATURED_MS
    }

    fn pick_home_bg(&mut self, fresh: bool) {
        let mut pool = if self.jf.is_some() {
            jellyfin::backdrops(&self.luna.root)
        } else {
            vec![]
        };
        if pool.is_empty() && self.lmp.is_some() {
            pool = lampa::backdrops(&self.luna.root);
        }
        let current = self.home_bg.as_ref().map(|b| b.path.clone());
        let keep = current.as_ref().is_some_and(|c| pool.iter().any(|b| b.path == *c));
        if pool.is_empty() || (keep && !fresh) {
            self.home_bg = self.home_bg.take().filter(|b| pool.iter().any(|p| p.path == b.path));
            return;
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as usize);
        let others: Vec<&jellyfin::Backdrop> = pool.iter().filter(|p| Some(&p.path) != current.as_ref()).collect();
        let from = if others.is_empty() {
            pool.iter().collect()
        } else {
            others
        };
        self.home_bg = Some(from[nanos % from.len()].clone());
        self.home_bg_at = unsafe { SDL_GetTicks() };
    }

    fn featured(&self, focus: Option<(usize, usize)>) -> Option<&jellyfin::Backdrop> {
        let own = focus.is_some_and(|(r, c)| self.rows[r].items[c].bg.is_some());
        self.home_bg.as_ref().filter(|b| !own && !b.title.is_empty())
    }

    pub fn busy(&self) -> bool {
        self.bg_pending
            || self.jf_pending
            || self.yt_pending
            || self.lmp_pending
            || self.rm_rx.is_some()
            || self.tv_info_rx.is_some()
            || matches!(&self.mode, Mode::Login(l) if l.busy())
    }

    fn jf_app(&self) -> String {
        if let Some(id) = &self.prefs.jf_app {
            return id.clone();
        }
        self.all_apps()
            .map(|i| i.id.as_str())
            .find(|id| *id == DEFAULT_APP)
            .or_else(|| {
                self.all_apps()
                    .find(|i| {
                        let name = format!("{} {}", i.id, i.title).to_lowercase();
                        ["litefin", "jelly", "moonfin", "moonfish"]
                            .iter()
                            .any(|k| name.contains(k))
                    })
                    .map(|i| i.id.as_str())
            })
            .unwrap_or(DEFAULT_APP)
            .into()
    }

    fn yt_app(&self) -> String {
        if let Some(id) = &self.prefs.yt_app {
            return id.clone();
        }
        self.all_apps()
            .map(|i| i.id.as_str())
            .find(|id| *id == "org.bolli.youtube")
            .or_else(|| self.all_apps().map(|i| i.id.as_str()).find(|id| *id == youtube::APP))
            .or_else(|| {
                self.all_apps()
                    .find(|i| {
                        let name = format!("{} {}", i.id, i.title).to_lowercase();
                        ["youtube", "bolli", "smarttube"].iter().any(|k| name.contains(k))
                    })
                    .map(|i| i.id.as_str())
            })
            .unwrap_or(youtube::APP)
            .into()
    }

    fn lampa_app(&self) -> String {
        if let Some(id) = &self.prefs.lampa_app {
            return id.clone();
        }
        self.all_apps()
            .map(|i| i.id.as_str())
            .find(|id| *id == lampa::DEFAULT_APP)
            .or_else(|| self.all_apps().map(|i| i.id.as_str()).find(|id| id.contains("lampa")))
            .unwrap_or(lampa::DEFAULT_APP)
            .into()
    }

    fn all_apps(&self) -> impl Iterator<Item = &Item> {
        self.rows[APPS]
            .items
            .iter()
            .chain(&self.rows[PINNED].items)
            .chain(&self.pool)
            .filter(|i| i.kind == Kind::App)
    }

    fn settings_cats(&self) -> Vec<Category> {
        use crate::icons::Icon;
        let text = |t: &str| Value::Text(t.to_string());
        let entry = |act, title: &str, desc: &str, value| Entry {
            act,
            title: title.into(),
            desc: desc.into(),
            value,
        };
        let category = |name: &str, icon, entries| Category {
            name: name.into(),
            icon,
            entries,
        };
        let app_label = |id: &str| {
            self.all_apps()
                .find(|i| i.id == id)
                .map_or_else(|| format!("{id} (не установлено)"), |i| i.title.clone())
        };
        let jf_id = self.jf_app();
        let yt_id = self.yt_app();
        let lmp_id = self.lampa_app();
        let services = vec![
            entry(
                Act::Jellyfin,
                "Аккаунт Jellyfin",
                "Библиотеки и «Продолжить просмотр» из Jellyfin.",
                match &self.jf {
                    Some(jf) => text(&jf.cfg.user),
                    None => text("Войти"),
                },
            ),
            entry(
                Act::JfApp,
                "Приложение Jellyfin",
                "Открывать фильмы и сериалы Jellyfin в этом приложении.",
                text(&app_label(&jf_id)),
            ),
            entry(
                Act::Youtube,
                "Аккаунт YouTube",
                "Общие рекомендации с главной YouTube TV.",
                text(if self.yt.is_some() {
                    "Вход выполнен"
                } else {
                    "Войти"
                }),
            ),
            entry(
                Act::YtApp,
                "Приложение YouTube",
                "Открывать видео YouTube в этом приложении.",
                text(&app_label(&yt_id)),
            ),
            entry(
                Act::Lampa,
                "Lampa (CUB)",
                "Синхронизация избранного, «Смотрю» и истории из аккаунта CUB.",
                match &self.lmp {
                    Some(l) => text(&l.cfg.display_name()),
                    None => text("Войти"),
                },
            ),
            entry(
                Act::LampaApp,
                "Приложение Lampa",
                "Открывать карточки фильмов и сериалов Lampa в этом приложении.",
                text(&app_label(&lmp_id)),
            ),
        ];
        let mut home: Vec<Entry> = self
            .all_tabs()
            .into_iter()
            .enumerate()
            .map(|(i, (key, name, on))| {
                let what = if key.is_empty() {
                    "Приложения и строки «Продолжить просмотр»."
                } else if key == lampa::VIEW_ID {
                    "Избранное Lampa (CUB) по категориям."
                } else if key == lampa::TRENDS_VIEW_ID {
                    "Тренды и новинки фильмов и сериалов из Lampa (CUB)."
                } else {
                    "Библиотека на сервере Jellyfin."
                };
                entry(
                    Act::Tab(i),
                    &name,
                    &format!("{what} OK — вкл./выкл. · Вправо — опции."),
                    Value::Switch(on),
                )
            })
            .collect();
        home.push(entry(
            Act::Watching(WATCH),
            "Продолжить в Jellyfin",
            "Показывать недосмотренные фильмы и сериалы Jellyfin на главной.",
            Value::Switch(!self.row_off(WATCH)),
        ));
        home.push(entry(
            Act::Watching(LAMPA),
            "Продолжить в Lampa",
            "Показывать недавние фильмы и сериалы Lampa на главной.",
            Value::Switch(!self.row_off(LAMPA)),
        ));
        let startup = vec![entry(
            Act::Boot,
            "Запускать вместо Главной LG",
            "Открывать этот лаунчер при каждом включении ТВ. При сбоях вернётся стандартный экран LG.",
            Value::Switch(boot_on(&self.luna.root)),
        )];
        let info = |i: usize| self.tv_info.as_ref().map_or("Чтение…", |info| info[i].as_str());
        let refresh = |signed_in: bool, source| {
            if !signed_in {
                text("Не выполнен вход")
            } else {
                Value::Text(
                    library::last_refresh(&self.luna.root, source)
                        .and_then(local_date)
                        .unwrap_or_else(|| "Пока не обновлялось".into()),
                )
            }
        };
        let about = vec![
            entry(
                Act::None,
                "Лаунчер",
                "Облегчённая сборка tvlauncher Lite.",
                text(&format!("{} Lite", env!("CARGO_PKG_VERSION"))),
            ),
            entry(
                Act::ClearCache,
                "Очистить кэш изображений",
                "Удалить сохранённые постеры и фоны (аккаунты и настройки сохранятся). OK — очистить.",
                text(&crate::net::format_bytes(crate::net::cache_size_bytes(&self.luna.root))),
            ),
            entry(Act::None, "Модель ТВ", "Модель по данным webOS.", text(info(0))),
            entry(Act::None, "Прошивка", "Версия ПО телевизора.", text(info(1))),
            entry(
                Act::None,
                "Библиотеки Jellyfin",
                "Последнее обновление библиотек (время ТВ).",
                refresh(self.jf.is_some(), library::JELLYFIN),
            ),
            entry(
                Act::None,
                "Избранное Lampa",
                "Последнее обновление закладок CUB (время ТВ).",
                refresh(self.lmp.is_some(), library::LAMPA),
            ),
        ];
        vec![
            category("Сервисы", Icon::Server, services),
            category("Главная и вкладки", Icon::Tabs, home),
            category("Автозапуск", Icon::Power, startup),
            category("О системе", Icon::Info, about),
        ]
    }

    fn show_settings(&mut self) {
        let focus = match &self.mode {
            Mode::Settings(p) => (p.cat, p.row, p.pane),
            _ => self.last_settings,
        };
        let page = Page::new(&self.g, ("Настройки", "TVLauncher Lite"), self.settings_cats(), focus);
        self.in_settings = true;
        self.mode = Mode::Settings(Box::new(page));
    }

    fn open_settings(&mut self) {
        self.last_settings = (0, 0, false);
        if self.tv_info.is_none() && self.tv_info_rx.is_none() {
            let (tx, rx) = channel();
            self.tv_info_rx = Some(rx);
            let (luna, wake) = (self.luna.clone(), self.wake);
            std::thread::spawn(move || {
                let _ = tx.send(luna.tv_info());
                unsafe { SDL_PushEvent(&mut Event::new(wake)) };
            });
        }
        self.show_settings();
    }

    fn close_dialog(&mut self) {
        if self.in_settings {
            self.show_settings();
        } else {
            self.mode = Mode::Browse;
        }
    }

    fn signed_in(&mut self, signed: Signed) {
        self.just_signed_in = true;
        match signed {
            Signed::Jellyfin(cfg) => {
                self.prefs.jf_server = Some(cfg.server.clone());
                self.prefs.save();
                let (refresh, res) = jellyfin::spawn(self.luna.root.clone(), cfg.clone(), self.wake);
                self.jf_pending = refresh.send(()).is_ok();
                self.jf = Some(Jelly { cfg, refresh, res });
                self.start_lib(LibKind::Jellyfin);
            }
            Signed::Youtube => {
                if let Some(cfg) = youtube::Config::load(&self.luna.root) {
                    self.start_youtube(cfg, true);
                }
            }
            Signed::Lampa => {
                if let Some(cfg) = lampa::Config::load(&self.luna.root) {
                    self.start_lampa(cfg, true);
                }
            }
        }
        self.close_dialog();
    }

    fn start_lampa(&mut self, cfg: lampa::Config, force: bool) {
        let (refresh, res) = lampa::spawn(self.luna.root.clone(), cfg.clone(), self.wake);
        self.lmp_pending = refresh.send(force).is_ok();
        self.lmp = Some(Lmp { cfg, refresh, res });
        self.start_lib(LibKind::Lampa);
    }

    fn sign_out_lampa(&mut self) {
        self.lmp = None;
        self.libs.retain(|l| l.kind != LibKind::Lampa);
        lampa::sign_out(&self.luna.root);
        self.lmp_pending = false;
        self.rows[LAMPA].items.clear();
        self.pick_home_bg(false);
        self.refocus(None, self.rows[self.cur_row].col);
    }

    fn refresh_lampa_home(&mut self, force: bool) {
        if let Some(lmp) = &self.lmp {
            self.lmp_pending = lmp.refresh.send(force).is_ok();
        }
    }

    fn refresh_lampa(&mut self, force: bool) {
        self.refresh_lampa_home(force);
        for lib in self.libs.iter().filter(|l| l.kind == LibKind::Lampa) {
            let _ = lib.refresh.send(force);
        }
    }

    fn start_youtube(&mut self, cfg: youtube::Config, force: bool) {
        let (refresh, res) = youtube::spawn(self.luna.root.clone(), cfg.clone(), self.wake);
        self.yt_pending = refresh.send(force).is_ok();
        self.yt = Some(Yt { cfg, refresh, res });
    }

    fn sign_out_youtube(&mut self) {
        if let Some(yt) = self.yt.take() {
            youtube::sign_out(&self.luna.root, &yt.cfg);
        }
        self.yt_pending = false;
        self.rows[YOUTUBE].items.clear();
        self.refocus(None, self.rows[self.cur_row].col);
    }

    fn refresh_youtube(&mut self, force: bool) {
        if let Some(yt) = &self.yt {
            self.yt_pending = yt.refresh.send(force).is_ok();
        }
    }

    fn start_lib(&mut self, kind: LibKind) {
        let root = self.luna.root.clone();
        let (src, (refresh, res)) = match (kind, &self.jf, &self.lmp) {
            (LibKind::Jellyfin, Some(jf), _) => {
                let (r, cfg) = (root.clone(), jf.cfg.clone());
                let src = library::Source::Jellyfin(cfg.server.clone());
                let thread = library::spawn(move |f, s| library::refresh(&r, &cfg, f, s), self.wake);
                (src, thread)
            }
            (LibKind::Lampa, _, Some(lmp)) => {
                let (r, cfg) = (root.clone(), lmp.cfg.clone());
                let thread = library::spawn(move |f, s| lampa::libraries(&r, &cfg, f, s), self.wake);
                (library::Source::Lampa, thread)
            }
            _ => return,
        };
        let pre = kind.pre();
        let (pics, saved) = crate::net::pictures(root.clone(), self.wake);
        let by_name = self.prefs.lib_sort != "added";
        let views = library::cached_views(&root, pre);
        let pages = views
            .iter()
            .map(|v| {
                let titles = library::cached_titles(&root, pre, &v.id);
                (
                    v.id.clone(),
                    library::Page::new(&self.g, pre, &v.id, src.clone(), titles, by_name),
                )
            })
            .collect();
        let _ = refresh.send(false);
        self.libs.retain(|l| l.kind != kind);
        self.libs.push(Lib {
            kind,
            refresh,
            res,
            views,
            pages,
            pics,
            saved,
            asked: String::new(),
            asked_tab: String::new(),
            pending_key: None,
            pending_at: 0,
        });
    }

    fn lib_page(&self) -> Option<&library::Page> {
        self.libs.iter().find_map(|l| l.pages.get(&self.tab))
    }

    fn lib_page_mut(&mut self) -> Option<&mut library::Page> {
        let tab = &self.tab;
        self.libs.iter_mut().find_map(|l| l.pages.get_mut(tab))
    }

    fn set_titles(&mut self, lib: usize, view: &str, titles: Vec<library::Title>, src: Option<library::Source>) {
        let by_name = self.prefs.lib_sort != "added";
        let lib = &mut self.libs[lib];
        let old = lib.pages.get(view);
        let src = src
            .or_else(|| old.map(library::Page::source))
            .unwrap_or(library::Source::None);
        let pre = lib.kind.pre();
        let mut page = library::Page::new(&self.g, pre, view, src, titles, by_name);
        if let Some(old) = old {
            page.keep(old);
        }
        lib.pages.insert(view.to_string(), page);
        lib.asked.clear();
        lib.asked_tab.clear();
        lib.pending_key = None;
        if let Some(s) = &mut self.search {
            s.invalidate();
        }
    }

    fn open_in_app(&mut self) {
        let Some(lib) = self.libs.iter().find(|l| l.pages.contains_key(&self.tab)) else {
            return;
        };
        let Some(t) = lib.pages[&self.tab].title() else { return };
        match lib.kind {
            LibKind::Lampa => {
                let card = t.lampa_card.clone().unwrap_or_else(
                    || serde_json::json!({ "id": t.id, "title": t.name, "method": "movie", "source": "tmdb" }),
                );
                let item = lampa::card_item(&self.lampa_app(), &card, &t.id, &t.name);
                self.luna.launch(&item);
            }
            LibKind::Jellyfin => {
                if let Some(item) = self.jf_item(&t.id, &t.name) {
                    self.luna.launch(&item);
                }
            }
        }
    }

    fn jf_item(&self, id: &str, name: &str) -> Option<Item> {
        let jf = self.jf.as_ref()?;
        let app = self.jf_app();
        let mut it = Item::new(format!("jf:{id}"), app.clone(), Kind::Watch, Some(name.to_string()));
        it.restart = app.contains("litefin");
        it.params = Some(serde_json::json!({
            "itemId": id,
            "userId": jf.cfg.user_id,
            "serverId": jf.cfg.server_id,
            "title": name,
            "play": true,
        }));
        Some(it)
    }

    fn all_tabs(&self) -> Vec<(String, String, bool)> {
        let mut v = vec![(String::new(), "Главная".to_string())];
        v.extend(
            self.libs
                .iter()
                .flat_map(|l| &l.views)
                .map(|v| (v.id.clone(), v.name.clone())),
        );
        for (k, name) in &mut v {
            if let Some(n) = self.prefs.tab_names.get(k) {
                name.clone_from(n);
            }
        }
        let pos = |k: &str| self.prefs.tabs.iter().position(|t| t == k);
        v.sort_by_key(|(k, _)| match pos(k) {
            Some(i) => (true, i),
            None => (!k.is_empty(), usize::MAX),
        });
        v.into_iter()
            .map(|(k, n)| {
                let on = !self.prefs.tabs_off.contains(&k);
                (k, n, on)
            })
            .collect()
    }

    fn tabs(&self) -> Vec<(String, String)> {
        visible_tabs(self.all_tabs())
    }

    fn landing_tab(&self) -> String {
        let tabs = self.tabs();
        if tabs.iter().any(|(k, _)| k.is_empty()) {
            String::new()
        } else {
            tabs.into_iter().next().unwrap().0
        }
    }

    fn sign_out(&mut self) {
        self.libs.retain(|l| l.kind != LibKind::Jellyfin);
        if let Some(jf) = self.jf.take() {
            jellyfin::sign_out(&self.luna.root, &jf.cfg);
        }
        self.jf_pending = false;
        self.home_bg = None;
        self.rows[WATCH].items.clear();
        self.pick_home_bg(false);
        self.refocus(None, self.rows[self.cur_row].col);
    }

    fn refresh_jellyfin(&mut self) {
        if let Some(jf) = &self.jf {
            self.jf_pending = jf.refresh.send(()).is_ok();
        }
        for lib in self.libs.iter().filter(|l| l.kind == LibKind::Jellyfin) {
            let _ = lib.refresh.send(false);
        }
    }

    fn focused(&self) -> Option<(usize, usize)> {
        let r = &self.rows[self.cur_row];
        (!r.items.is_empty() && !self.top() && self.tab.is_empty()).then_some((self.cur_row, r.col))
    }

    fn focused_key(&self) -> Option<String> {
        self.focused().map(|(r, c)| self.rows[r].items[c].key.clone())
    }

    fn first_row(&self) -> usize {
        self.rows.iter().position(|r| !r.items.is_empty()).unwrap_or(0)
    }

    fn vpos(&self, r: usize) -> usize {
        self.rows[..r].iter().filter(|r| !r.items.is_empty()).count()
    }

    fn refocus(&mut self, key: Option<String>, col: usize) {
        if let Some(k) = key {
            for (r, row) in self.rows.iter_mut().enumerate() {
                if let Some(i) = row.items.iter().position(|it| it.key == k) {
                    self.cur_row = r;
                    row.col = i;
                    return;
                }
            }
        }
        if self.rows[self.cur_row].items.is_empty() {
            self.cur_row = self.first_row();
        }
        let row = &mut self.rows[self.cur_row];
        row.col = col.min(row.items.len().saturating_sub(1));
    }

    fn settle(&mut self) {
        self.row_scroll = self.vpos(self.cur_row) as f32;
        for (r, row) in self.rows.iter_mut().enumerate() {
            row.scroll = row.col as f32 * (card_size(r).0 + GAP);
            row.active = f32::from(r == self.cur_row);
            if let Some(it) = row.items.get_mut(row.col) {
                it.focus = f32::from(r == self.cur_row);
            }
        }
    }

    fn refresh_launch_lists(&mut self) {
        if self.luna.root.is_empty() {
            if self.luna_rx.is_none() {
                self.luna_rx = Some(data::fetch_launch_lists(self.luna.clone(), self.wake));
            }
        } else {
            self.load();
        }
    }

    fn release_background_vram(&mut self) {
        if !self.luna.root.is_empty() {
            return;
        }
        self.bg = [None, None];
        self.bg_a = [0.0; 2];
        self.bg_path = None;
        self.bg_gen += 1;
        self.bg_pending = false;
        self.home_hero = None;
        for p in self.libs.iter_mut().flat_map(|l| l.pages.values_mut()) {
            p.sleep();
        }
        if let Some(s) = &mut self.search {
            s.invalidate();
        }
    }

    fn load(&mut self) {
        self.apply_launch_lists(data::launch_lists(&self.luna));
    }

    fn apply_launch_lists(&mut self, (mut apps, mut inputs): (Vec<Item>, Vec<Item>)) {
        let focused_key = self.focused_key();
        let mut old_apps = std::mem::take(&mut self.rows[APPS].items);
        old_apps.append(&mut self.rows[PINNED].items);
        old_apps.append(&mut self.pool);
        for it in &mut apps {
            if let Some(o) = old_apps.iter_mut().find(|o| o.key == it.key) {
                it.focus = o.focus;
                if o.icons == it.icons {
                    (it.icon, it.icon_src, it.icon_tried) = (o.icon.take(), o.icon_src.take(), o.icon_tried);
                }
                if o.title == it.title {
                    (it.label, it.hero) = (o.label.take(), o.hero.take());
                }
                if o.sub == it.sub {
                    it.hero_sub = o.hero_sub.take();
                }
            }
        }
        let mut old_inputs = std::mem::take(&mut self.rows[INPUTS].items);
        for it in &mut inputs {
            if let Some(o) = old_inputs.iter_mut().find(|o| o.key == it.key) {
                it.focus = o.focus;
                if o.icons == it.icons {
                    (it.icon, it.icon_src, it.icon_tried) = (o.icon.take(), o.icon_src.take(), o.icon_tried);
                }
                if o.title == it.title {
                    (it.label, it.hero) = (o.label.take(), o.hero.take());
                }
                if o.sub == it.sub {
                    it.hero_sub = o.hero_sub.take();
                }
            }
        }
        self.rows[APPS].items = apps;
        self.rebuild_apps();
        self.rows[INPUTS].items = inputs;

        // Refresh cached media-row target app ids after installed apps are loaded.
        let jf_app = self.jf_app();
        let jf_restart = jf_app.contains("litefin");
        for it in &mut self.rows[WATCH].items {
            it.id = jf_app.clone();
            it.restart = jf_restart;
        }
        let lampa_app = self.lampa_app();
        for it in &mut self.rows[LAMPA].items {
            it.id = lampa_app.clone();
        }
        let yt_app = self.yt_app();
        for it in &mut self.rows[YOUTUBE].items {
            it.id = yt_app.clone();
        }

        if !self.touched {
            self.hero_key = None;
            for r in &mut self.rows {
                r.col = 0;
            }
            self.cur_row = self.first_row();
            self.settle();
        } else {
            self.refocus(focused_key, self.rows[self.cur_row].col);
            for r in &mut self.rows {
                r.col = r.col.min(r.items.len().saturating_sub(1));
            }
            self.cur_row = if self.rows[self.cur_row].items.is_empty() {
                self.first_row()
            } else {
                self.cur_row
            };
        }
        self.loaded_at = unsafe { SDL_GetTicks() };
        log(&format!(
            "{} watching, {} lampa, {} youtube, {} apps, {} inputs",
            self.rows[WATCH].items.len(),
            self.rows[LAMPA].items.len(),
            self.rows[YOUTUBE].items.len(),
            self.rows[APPS].items.len() + self.rows[PINNED].items.len() + self.pool.len(),
            self.rows[INPUTS].items.len()
        ));
    }

    fn rebuild_apps(&mut self) {
        let mut all = std::mem::take(&mut self.rows[APPS].items);
        all.append(&mut self.rows[PINNED].items);
        all.append(&mut self.pool);
        all.retain(|i| i.kind != Kind::Toggle);
        let prefs = &self.prefs;
        all.sort_by_key(|i| {
            (
                prefs.order.iter().position(|o| *o == i.key).unwrap_or(usize::MAX),
                i.tv_index,
            )
        });
        for i in &mut all {
            i.hidden = prefs.hidden.contains(&i.key);
        }
        let (mut pinned, all): (Vec<Item>, Vec<Item>) = all
            .into_iter()
            .partition(|i| !i.hidden && prefs.pinned.contains(&i.key));
        pinned.sort_by_key(|i| prefs.pinned.iter().position(|k| *k == i.key));
        self.rows[PINNED].items = pinned;
        let hidden = all.iter().filter(|i| i.hidden).count();
        if hidden == 0 {
            self.show_hidden = false;
        }
        let (mut shown, pool): (Vec<Item>, Vec<Item>) = all.into_iter().partition(|i| !i.hidden || self.show_hidden);
        self.pool = pool;
        if hidden > 0 {
            let title = if self.show_hidden {
                "Скрыть скрытые".to_string()
            } else {
                format!("Скрытые ({hidden})")
            };
            let mut t = Item::new("toggle".into(), "toggle".into(), Kind::Toggle, Some(title));
            t.color = rgb(30, 33, 37);
            t.sub = Some(if self.show_hidden {
                "Скрытые приложения приглушены. Откройте меню, чтобы вернуть на главную.".into()
            } else {
                "Показать приложения, скрытые с главной.".into()
            });
            shown.push(t);
        }
        self.rows[APPS].items = shown;
    }

    fn apply_watching(&mut self, list: Vec<Watch>) {
        log(&format!("jellyfin: {} items", list.len()));
        let Some(jf) = &self.jf else { return };
        let jf_app = self.jf_app();
        let items = list.iter().map(|w| jf.cfg.item(w, &jf_app)).collect();
        self.set_row(WATCH, items);
    }

    fn apply_lampa(&mut self, list: Vec<LampaTile>) {
        log(&format!("lampa: {} items", list.len()));
        let app = self.lampa_app();
        self.set_row(LAMPA, list.iter().map(|t| t.item(&app)).collect());
        self.pick_home_bg(false);
    }

    fn load_cached_watching(&mut self, row: usize) {
        match row {
            WATCH if self.jf.is_some() => self.apply_watching(jellyfin::cached(&self.luna.root)),
            LAMPA if self.lmp.is_some() => self.apply_lampa(lampa::cached(&self.luna.root)),
            _ => {}
        }
    }

    fn apply_youtube(&mut self, list: Vec<Tile>) {
        log(&format!("youtube: {} items", list.len()));
        let app = self.yt_app();
        self.set_row(YOUTUBE, list.iter().map(|t| t.item(&app)).collect());
    }

    fn set_row(&mut self, r: usize, mut items: Vec<Item>) {
        if self.row_off(r) {
            items.clear();
        } else if matches!(r, WATCH | LAMPA) {
            let now = unix_secs();
            items.retain(|i| !self.prefs.watching_hidden(&i.key, now));
        }
        let (key, col) = (self.focused_key(), self.rows[self.cur_row].col);
        let mut old = std::mem::take(&mut self.rows[r].items);
        for it in &mut items {
            if let Some(o) = old.iter_mut().find(|o| o.key == it.key) {
                it.focus = o.focus;
                if o.icons == it.icons {
                    (it.icon, it.icon_tried) = (o.icon.take(), o.icon_tried);
                }
                if o.title == it.title {
                    (it.label, it.hero) = (o.label.take(), o.hero.take());
                }
                if o.sub == it.sub {
                    it.hero_sub = o.hero_sub.take();
                }
            }
        }
        let first = old.is_empty() && !items.is_empty();
        let nothing_above = self.rows[..r].iter().all(|row| row.items.is_empty());
        self.rows[r].items = items;
        if !self.touched && nothing_above && !self.rows[r].items.is_empty() {
            self.cur_row = r;
            self.rows[r].col = 0;
        } else if first && nothing_above && self.just_signed_in {
            self.just_signed_in = false;
            self.cur_row = r;
            self.rows[r].col = 0;
        } else {
            self.refocus(key, col);
        }
    }

    fn row_off(&self, r: usize) -> bool {
        let key = match r {
            WATCH => "jellyfin",
            LAMPA => "lampa",
            _ => return false,
        };
        self.prefs.rows_off.iter().any(|k| k == key)
    }

    fn request_bg(&mut self, p: Option<&str>) {
        if p == self.bg_path.as_deref() {
            return;
        }
        self.bg_path = p.map(String::from);
        self.bg_gen += 1;
        self.bg_pending = true;
        let _ = self.bgl.req.send((self.bg_gen, p.map(|p| self.g.rp(p))));
    }

    fn take_bg(&mut self) {
        while let Ok((gen, surf)) = self.bgl.res.try_recv() {
            if gen != self.bg_gen {
                continue;
            }
            self.bg_pending = false;
            self.bg[1] = self.bg[0].take();
            self.bg_a[1] = self.bg_a[0];
            self.bg[0] = surf.and_then(|s| Tex::new(self.g.ren, &s));
            self.bg_a[0] = 0.0;
        }
    }

    pub fn frame(&mut self, dt: f32) {
        if self.tab.is_empty()
            && self.ok_down.is_none()
            && matches!(self.mode, Mode::Browse)
            && self.next_snooze.is_some_and(|until| until <= unix_secs())
        {
            self.next_snooze = self.prefs.expire_snoozes(unix_secs());
            self.load_cached_watching(WATCH);
            self.load_cached_watching(LAMPA);
        }
        if let Mode::Login(l) = &mut self.mode {
            if let Some(signed) = l.poll(&self.g) {
                self.signed_in(signed);
            }
        }
        while let Some(list) = self.jf.as_ref().and_then(|j| j.res.try_recv().ok()) {
            self.jf_pending = false;
            match list {
                Some(list) => self.apply_watching(list),
                None => self.pick_home_bg(false),
            }
        }
        if self.rm_rx.as_ref().is_some_and(|rx| rx.try_recv().is_ok()) {
            self.rm_rx = None;
            self.refresh_launch_lists();
        }
        if let Some(Ok(info)) = self.tv_info_rx.as_ref().map(Receiver::try_recv) {
            self.tv_info = Some(info);
            self.tv_info_rx = None;
            if matches!(self.mode, Mode::Settings(_)) {
                self.show_settings();
            }
        }
        if let Some(rx) = &self.luna_rx {
            if let Ok(bytes) = rx.try_recv() {
                self.luna_rx = None;
                self.apply_launch_lists(data::lists_from_bytes(&bytes.0, &bytes.1));
            }
        }
        while let Some(list) = self.yt.as_ref().and_then(|y| y.res.try_recv().ok()) {
            self.yt_pending = false;
            if let Some(list) = list {
                self.apply_youtube(list);
            }
        }
        while let Some(list) = self.lmp.as_ref().and_then(|l| l.res.try_recv().ok()) {
            self.lmp_pending = false;
            if let Some(list) = list {
                self.apply_lampa(list);
            }
        }
        let mut settings_changed = false;
        for i in 0..self.libs.len() {
            while let Ok(got) = self.libs[i].res.try_recv() {
                match got {
                    library::Got::Views(views) => {
                        let lib = &mut self.libs[i];
                        settings_changed |= lib
                            .views
                            .iter()
                            .map(|v| (&v.id, &v.name))
                            .ne(views.iter().map(|v| (&v.id, &v.name)));
                        lib.pages.retain(|id, _| views.iter().any(|v| v.id == *id));
                        lib.views = views;
                        if let Some(s) = &mut self.search {
                            s.invalidate();
                        }
                    }
                    library::Got::Refreshed => {
                        settings_changed = true;
                    }
                    library::Got::Titles(view, titles, src) => {
                        self.set_titles(i, &view, titles, Some(src));
                    }
                }
            }
        }
        if settings_changed && matches!(self.mode, Mode::Settings(_)) {
            self.show_settings();
        }
        let tabs = self.tabs();
        if !tabs.iter().any(|(k, _)| *k == self.tab) {
            self.tab = self.landing_tab();
        }
        let tab = self.tab.clone();
        self.update_search();
        let now_ticks = unsafe { SDL_GetTicks() };
        for lib in &mut self.libs {
            while let Ok(path) = lib.saved.try_recv() {
                if let Some(s) = &mut self.search {
                    s.saved(&path);
                }
                if let Some(p) = lib.pages.get_mut(&tab) {
                    p.saved(&path);
                }
            }
            if let Some(s) = self.search.as_ref().filter(|_| matches!(self.mode, Mode::Search)) {
                s.pictures(lib);
            } else if let Some(p) = lib.pages.get(&tab) {
                let key = format!("{tab}/{}", p.title().map_or("", |t| t.id.as_str()));
                if lib.asked != key {
                    if lib.asked_tab != tab {
                        let _ = lib.pics.send(p.wanted());
                        lib.asked = key;
                        lib.asked_tab = tab.clone();
                        lib.pending_key = None;
                    } else if lib.pending_key.as_deref() != Some(key.as_str()) {
                        lib.pending_key = Some(key);
                        lib.pending_at = now_ticks;
                    } else if now_ticks.wrapping_sub(lib.pending_at) >= PIC_DEBOUNCE_MS {
                        let _ = lib.pics.send(p.wanted());
                        lib.asked = key;
                        lib.pending_key = None;
                    }
                }
            }
        }
        let focus = self.focused();
        if matches!(self.mode, Mode::Browse)
            && self.featured(focus).is_some()
            && now_ticks.wrapping_sub(self.home_bg_at) >= FEATURED_MS
        {
            self.bg_slow = true;
            self.pick_home_bg(true);
        }
        let focus_key = match self.featured(focus) {
            Some(b) => Some(format!("featured:{}", b.path)),
            None => self.focused_key(),
        };
        if focus_key != self.hero_key {
            self.hero_key = focus_key;
            self.hero_a = 0.0;
        }
        match self.lib_page().map(|p| p.backdrop(&self.g)) {
            Some(Some(bg)) => self.request_bg(bg.as_deref()),
            Some(None) => {}
            None => {
                let bg = focus
                    .and_then(|(r, c)| self.rows[r].items[c].bg.clone())
                    .or_else(|| self.home_bg.as_ref().map(|b| b.path.clone()));
                self.request_bg(bg.as_deref());
            }
        }
        self.take_bg();
        if self
            .ok_down
            .is_some_and(|t| unsafe { SDL_GetTicks() }.wrapping_sub(t) >= HOLD_MS)
        {
            self.ok_down = None;
            self.open_menu();
        }
        let target = self.vpos(self.cur_row) as f32;
        let bg_k = if self.bg_slow { 1.8 } else { 4.5 };
        let hero_k = if self.bg_slow { 2.5 } else { 9.0 };
        let mut anim = ease(&mut self.row_scroll, target, dt, 12.0);
        anim |= ease(&mut self.hero_a, 1.0, dt, hero_k);
        if self.bg[0].is_some() {
            anim |= ease(&mut self.bg_a[0], 1.0, dt, bg_k);
            if self.bg_a[0] >= 1.0 {
                self.bg[1] = None;
                self.bg_a[1] = 0.0;
            }
        } else {
            anim |= ease(&mut self.bg_a[1], 0.0, dt, bg_k);
            if self.bg_a[1] == 0.0 {
                self.bg[1] = None;
            }
        }
        let fc = focus.map_or(BG, |(r, c)| self.rows[r].items[c].color);
        for (g, v) in self.glow.iter_mut().zip([fc.r, fc.g, fc.b]) {
            anim |= ease(g, f32::from(v), dt, 5.0);
        }
        anim |= ease(&mut self.cog_f, f32::from(self.cog), dt, 14.0);
        let top = self.top();
        let active = !top && matches!(self.mode, Mode::Browse);
        for (id, p) in self.libs.iter_mut().flat_map(|l| &mut l.pages) {
            if *id == self.tab {
                anim |= p.animate(dt, active);
            } else {
                p.sleep();
            }
        }
        for (r, row) in self.rows.iter_mut().enumerate() {
            anim |= ease(&mut row.scroll, row.col as f32 * (card_size(r).0 + GAP), dt, 12.0);
            anim |= ease(&mut row.active, f32::from(r == self.cur_row && !top), dt, 10.0);
            for (i, it) in row.items.iter_mut().enumerate() {
                anim |= ease(
                    &mut it.focus,
                    f32::from(r == self.cur_row && i == row.col && !top),
                    dt,
                    14.0,
                );
            }
        }
        if let Some(s) = self.search.as_mut().filter(|_| matches!(self.mode, Mode::Search)) {
            anim |= s.animate(dt);
        }
        self.animating = anim || self.ok_down.is_some();
        if self.hint_options.is_none() {
            self.hint_options = self.g.text(self.g.f_label, "Удерживайте OK для меню", 0);
            self.hint_move = self.g.text(
                self.g.f_label,
                "Стрелки — переместить   OK — готово   Назад — отмена",
                0,
            );
        }
        self.draw(focus, &tabs);
    }

    fn draw(&mut self, focus: Option<(usize, usize)>, tabs: &[(String, String)]) {
        let g = &self.g;
        if self.in_settings {
            if let Mode::Settings(page) = &self.mode {
                return page.draw(g);
            }
            g.fill(
                BG,
                1.0,
                FRect {
                    x: 0.0,
                    y: 0.0,
                    w: W,
                    h: H,
                },
            );
            return self.draw_dialog();
        }
        unsafe {
            SDL_SetRenderDrawColor(g.ren, BG.r, BG.g, BG.b, 255);
            SDL_RenderClear(g.ren);
        }
        if let Some(s) = self
            .search
            .as_mut()
            .filter(|s| matches!(self.mode, Mode::Search) && s.expanded())
        {
            return s.draw(g);
        }
        let glow = Color {
            r: self.glow[0] as u8,
            g: self.glow[1] as u8,
            b: self.glow[2] as u8,
            a: 255,
        };
        g.tint(&g.soft, glow, 0.45);
        g.copy(
            &g.soft,
            None,
            FRect {
                x: W * 0.25,
                y: -H * 0.9,
                w: W * 1.2,
                h: H * 1.6,
            },
        );
        for l in [1, 0] {
            if let Some(t) = &self.bg[l] {
                let src = cover_src((t.w, t.h), W as i32, H as i32);
                g.tint(t, WHITE, self.bg_a[l]);
                g.copy(
                    t,
                    Some(src),
                    FRect {
                        x: 0.0,
                        y: 0.0,
                        w: W,
                        h: H,
                    },
                );
            }
        }
        g.tint(&g.hgrad, BG, 0.82);
        g.copy(
            &g.hgrad,
            None,
            FRect {
                x: 0.0,
                y: 0.0,
                w: W * 0.62,
                h: H,
            },
        );
        g.tint(&g.vgrad, BG, SHELF);
        g.copy(
            &g.vgrad,
            None,
            FRect {
                x: 0.0,
                y: 280.0,
                w: W,
                h: 330.0,
            },
        );
        g.fill(
            BG,
            SHELF,
            FRect {
                x: 0.0,
                y: 610.0,
                w: W,
                h: H,
            },
        );
        g.tint(&g.vgrad, BG, 0.85);
        let top_rect = FRect {
            x: 0.0,
            y: 0.0,
            w: W,
            h: 280.0,
        };
        unsafe {
            SDL_RenderCopyExF(
                g.ren,
                g.vgrad.ptr(),
                std::ptr::null(),
                &top_rect,
                0.0,
                std::ptr::null(),
                FLIP_VERTICAL,
            )
        };

        if let Some(p) = self.libs.iter_mut().find_map(|l| l.pages.get_mut(&self.tab)) {
            p.draw(g);
            self.draw_top(tabs);
            return self.draw_dialog();
        }

        let featured = self.featured(focus).cloned();
        if let Some(b) = featured {
            if self.home_hero.as_ref().map(|h| &h.0) != Some(&b.path) {
                let sub = g.text(g.f_sub, &b.sub, 900).filter(|_| !b.sub.is_empty());
                self.home_hero = Some((b.path.clone(), g.text(g.f_hero, &b.title, 0), sub));
            }
            if let Some((_, title, sub)) = &self.home_hero {
                let dx = (1.0 - self.hero_a) * 32.0;
                g.put(title.as_ref(), MARGIN + dx, 200.0, TEXT, self.hero_a);
                g.put(sub.as_ref(), MARGIN + dx, 310.0, DIM, self.hero_a);
            }
        } else if let Some((r, c)) = focus {
            let it = &mut self.rows[r].items[c];
            if it.hero.is_none() {
                let title: String = if it.title.chars().count() > 36 {
                    let cut: String = it.title.chars().take(35).collect();
                    cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a).to_string() + "…"
                } else {
                    it.title.clone()
                };
                it.hero = g.text(g.f_hero, &title, 0);
            }
            if it.hero_sub.is_none() {
                it.hero_sub = it.sub.as_deref().and_then(|s| g.text(g.f_sub, s, 900));
            }
            let dx = (1.0 - self.hero_a) * 32.0;
            g.put(it.hero.as_ref(), MARGIN + dx, 200.0, TEXT, self.hero_a);
            g.put(it.hero_sub.as_ref(), MARGIN + dx, 310.0, DIM, self.hero_a);
        }

        self.draw_top(tabs);
        let g = &self.g;
        let focused_app = focus.is_some_and(|(r, c)| self.rows[r].items[c].kind == Kind::App);
        let mut tops = [0.0f32; ROW_COUNT];
        let mut n_tops = 0usize;
        let mut at = 0.0;
        for (r, row) in self.rows.iter().enumerate() {
            if !row.items.is_empty() {
                tops[n_tops] = at;
                n_tops += 1;
                at += row_height(r);
            }
        }
        if n_tops == 0 {
            n_tops = 1;
        }
        let i = (self.row_scroll.floor().max(0.0) as usize).min(n_tops - 1);
        let next = if i + 1 < n_tops { tops[i + 1] } else { tops[i] };
        let scroll_px = tops[i] + (next - tops[i]) * (self.row_scroll - i as f32).clamp(0.0, 1.0);
        let mut pos = 0;
        let top = self.top();
        for (r, row) in self.rows.iter_mut().enumerate() {
            for it in &mut row.items {
                it.rect.w = 0.0;
            }
            if row.items.is_empty() {
                continue;
            }
            let ry = ROW_Y + tops[pos] - scroll_px;
            let ra = clamp(1.0 - (self.row_scroll - pos as f32), 0.0, 1.0);
            pos += 1;
            if ra <= 0.0 || ry > H {
                continue;
            }
            if row.name_tex.is_none() {
                row.name_tex = g.text(g.f_row, row.name, 0);
            }
            let mix = |d: u8, t: u8| (f32::from(d) + (f32::from(t) - f32::from(d)) * row.active) as u8;
            g.put(
                row.name_tex.as_ref(),
                MARGIN,
                ry,
                rgb(mix(DIM.r, TEXT.r), mix(DIM.g, TEXT.g), mix(DIM.b, TEXT.b)),
                ra,
            );
            if r == self.cur_row && focused_app {
                let hint = if matches!(self.mode, Mode::Moving(_)) {
                    self.hint_move.as_ref()
                } else {
                    self.hint_options.as_ref()
                };
                if let Some(h) = hint {
                    g.put(Some(h), W - MARGIN - h.w as f32, ry, DIM, ra * row.active);
                }
            }
            let dim = 0.45 * (1.0 - row.active);
            for pass in 0..3 {
                for (i, it) in row.items.iter_mut().enumerate() {
                    let size = card_size(r);
                    let x = MARGIN + i as f32 * (size.0 + GAP) - row.scroll;
                    let own = if r == self.cur_row && i == row.col && !top {
                        2
                    } else {
                        i32::from(it.focus > 0.01)
                    };
                    if pass == own && x <= W && x + size.0 * 1.2 >= 0.0 {
                        g.card(it, size, x, ry + LABEL_H, ra, dim);
                    }
                }
            }
        }
        self.draw_dialog();
    }

    fn draw_top(&mut self, tabs: &[(String, String)]) {
        let g = &self.g;
        let (hour, min) = local_time();
        if min != self.clock_min {
            self.clock = g.text(g.f_clock, &format!("{hour:02}:{min:02}"), 0);
            self.clock_min = min;
        }
        let cw = self.clock.as_ref().map_or(0.0, |t| t.w as f32);
        g.put(self.clock.as_ref(), W - MARGIN - cw, 56.0, TEXT, 1.0);
        let ch = self.clock.as_ref().map_or(40.0, |t| t.h as f32);
        let (cx, cy) = (W - MARGIN - cw - 76.0, 56.0 + ch / 2.0);
        g.rounded(cx - 36.0, cy - 36.0, 72.0, 72.0, 36.0, WHITE, self.cog_f);
        let gc = rgb(
            (f32::from(DIM.r) * (1.0 - self.cog_f)) as u8,
            (f32::from(DIM.g) * (1.0 - self.cog_f)) as u8,
            (f32::from(DIM.b) * (1.0 - self.cog_f)) as u8,
        );
        g.tint(&g.gear, gc, 1.0);
        g.copy(
            &g.gear,
            None,
            FRect {
                x: cx - 22.0,
                y: cy - 22.0,
                w: 44.0,
                h: 44.0,
            },
        );
        for (_, name) in tabs {
            if !self.tab_tex.contains_key(name) {
                self.tab_tex
                    .insert(name.clone(), g.text(g.f_row, &jellyfin::clip(name, 28), 420));
            }
        }
        let texs: Vec<Option<&Tex>> = tabs.iter().map(|(_, n)| self.tab_tex[n].as_ref()).collect();
        let widths: Vec<f32> = texs.iter().map(|t| t.map_or(0.0, |t| t.w as f32) + 64.0).collect();
        let left = MARGIN + 24.0;
        let right = cx - 56.0;
        let total = widths.iter().map(|w| w + 16.0).sum::<f32>() + 64.0;
        let sx = ((W - total) / 2.0).max(left);
        self.search_origin = (sx, cy);
        if self.search_f {
            g.rounded(sx, cy - 32.0, 64.0, 64.0, 32.0, WHITE, 1.0);
        }
        g.icon(
            crate::icons::Icon::Search,
            sx + 13.0,
            cy - 19.0,
            38.0,
            if self.search_f { BLACK } else { DIM },
            1.0,
        );
        if tabs.is_empty() {
            return;
        }
        let left = sx + 80.0;
        let selected = if self.search_f {
            0
        } else {
            tabs.iter().position(|(key, _)| *key == self.tab).unwrap_or(0)
        };
        let before = widths[..selected].iter().map(|w| w + 16.0).sum::<f32>();
        let mut x = left.min(right - before - widths[selected]).max(left - before);
        for (i, t) in texs.into_iter().enumerate() {
            if i != selected && (x < left || x + widths[i] > right) {
                x += widths[i] + 16.0;
                continue;
            }
            let current = tabs[i].0 == self.tab;
            let th = t.as_ref().map_or(0.0, |t| t.h as f32);
            let colour = if current && self.tabs_f {
                g.rounded(x, cy - 32.0, widths[i], 64.0, 32.0, WHITE, 1.0);
                BLACK
            } else if current {
                g.rounded(x + 32.0, cy + th / 2.0 + 4.0, widths[i] - 64.0, 4.0, 2.0, TEXT, 1.0);
                TEXT
            } else {
                DIM
            };
            g.put(t, x + 32.0, cy - th / 2.0, colour, 1.0);
            x += widths[i] + 16.0;
        }
    }

    fn draw_dialog(&mut self) {
        let g = &self.g;
        match &self.mode {
            Mode::Menu(m) => draw_menu(g, m),
            Mode::Search => {
                if let Some(s) = &mut self.search {
                    s.draw(g);
                }
            }
            Mode::Settings(p) => p.draw(g),
            Mode::Prompt(p, _) => p.draw(g),
            Mode::Login(l) => l.draw(g),
            _ => {}
        }
    }

    fn nav(&mut self, dx: i32, dy: i32) {
        if self.cog {
            self.cog = dy <= 0;
            return;
        }
        let row = &mut self.rows[self.cur_row];
        let col = row.col as i32 + dx;
        if dx != 0 && col >= 0 && (col as usize) < row.items.len() {
            row.col = col as usize;
        }
        let mut non_empty = [false; ROW_COUNT];
        for (i, r) in self.rows.iter().enumerate() {
            non_empty[i] = !r.items.is_empty();
        }
        let (next, to_tabs) = step_row(self.cur_row, dy, &non_empty);
        self.cur_row = next;
        if to_tabs {
            self.tabs_f = true;
        }
    }

    fn top(&self) -> bool {
        self.cog || self.tabs_f || self.search_f
    }

    fn focus_top(&mut self) {
        self.tabs_f = true;
    }

    fn top_key(&mut self, dx: i32, dy: i32, ok: bool) {
        if self.search_f {
            if ok {
                self.open_search();
            } else if dy > 0 {
                self.search_f = false;
            } else if dx > 0 {
                self.search_f = false;
                self.tabs_f = true;
                if let Some((key, _)) = self.tabs().into_iter().next() {
                    self.select_tab(key);
                }
            }
            return;
        }
        if self.cog {
            if ok {
                self.open_settings();
            } else if dy > 0 {
                self.cog = false;
            } else if dx < 0 {
                self.cog = false;
                self.tabs_f = true;
            }
            return;
        }
        if dy > 0 || ok {
            self.tabs_f = false;
            return;
        }
        let tabs = self.tabs();
        let to = tabs.iter().position(|(k, _)| *k == self.tab).unwrap_or(0) as i32 + dx;
        if to >= tabs.len() as i32 {
            self.tabs_f = false;
            self.cog = true;
        } else if to < 0 {
            self.tabs_f = false;
            self.search_f = true;
        } else if dx != 0 {
            self.select_tab(tabs[to as usize].0.clone());
        }
    }

    fn select_tab(&mut self, key: String) {
        if self.tab != key {
            self.tab = key;
            if let Some(lib) = self.libs.iter().find(|l| l.pages.contains_key(&self.tab)) {
                let _ = lib.refresh.send(false);
            }
        }
    }

    fn activate(&mut self, r: usize, c: usize) {
        if self.rows[r].items[c].kind == Kind::Toggle {
            self.show_hidden = !self.show_hidden;
            let (key, col) = (self.focused_key(), self.rows[APPS].col);
            self.rebuild_apps();
            self.refocus(key, col);
        } else {
            self.luna.launch(&self.rows[r].items[c]);
        }
    }

    fn show_menu(&mut self, title: &str, list: Vec<(Opt, String)>, sel: usize) {
        let opts = list
            .into_iter()
            .map(|(o, s)| (o, self.g.text(self.g.f_menu, &s, 0)))
            .collect();
        self.mode = Mode::Menu(Menu {
            title: self.g.text(self.g.f_label, title, 0),
            opts,
            sel,
        });
    }

    fn open_menu(&mut self) {
        if let Some(t) = self.lib_page().and_then(library::Page::title) {
            let name = t.name.clone();
            let sort = if self.prefs.lib_sort == "added" {
                (Opt::LibSort("name"), "Сортировать по названию".to_string())
            } else {
                (Opt::LibSort("added"), "Сортировать по дате добавления".to_string())
            };
            return self.show_menu(&name, vec![sort, (Opt::RefreshLib, "Обновить библиотеки".into())], 0);
        }
        let Some((r, c)) = self.focused() else { return };
        let it = &self.rows[r].items[c];
        if matches!(r, WATCH | LAMPA) {
            let title = it.title.clone();
            let opts = [
                (Some(1), "Скрыть на 1 день"),
                (Some(7), "Скрыть на 1 неделю"),
                (Some(30), "Скрыть на 1 месяц"),
                (None, "Убрать из «Продолжить просмотр»"),
            ]
            .into_iter()
            .map(|(days, label)| {
                (
                    Opt::HideWatching {
                        row: r,
                        key: it.key.clone(),
                        days,
                    },
                    label.into(),
                )
            })
            .collect();
            return self.show_menu(&title, opts, 0);
        }
        if it.kind != Kind::App {
            return;
        }
        let list = if it.hidden {
            vec![(Opt::Show, "Показать на главной".to_string())]
        } else {
            let pin = if self.prefs.pinned.contains(&it.key) {
                (Opt::Unpin, "Открепить".to_string())
            } else {
                (Opt::Pin, "Закрепить".into())
            };
            let mut list = vec![
                (Opt::Move, "Переместить".into()),
                pin,
                (Opt::Hide, "Скрыть с главной".into()),
            ];
            if it.removable {
                list.push((Opt::AskUninstall, "Удалить".into()));
            }
            list
        };
        let title = it.title.clone();
        self.show_menu(&title, list, 0);
    }

    fn do_setting(&mut self, act: Act) {
        self.remember_settings_focus();
        match act {
            Act::None => (),
            Act::ClearCache => {
                let freed = crate::net::clear_image_cache(&self.luna.root);
                log(&format!("cache cleared: {}", crate::net::format_bytes(freed)));
                self.bg = [None, None];
                self.bg_a = [0.0; 2];
                self.bg_path = None;
                self.bg_gen += 1;
                self.bg_pending = false;
                self.home_bg = None;
                self.home_hero = None;
                for r in [WATCH, LAMPA, YOUTUBE] {
                    for it in &mut self.rows[r].items {
                        it.icon = None;
                        it.icon_tried = false;
                    }
                }
                for lib in &mut self.libs {
                    lib.asked.clear();
                    lib.asked_tab.clear();
                    lib.pending_key = None;
                    for p in lib.pages.values_mut() {
                        p.sleep();
                    }
                }
                if let Some(s) = &mut self.search {
                    s.invalidate();
                }
                self.refresh_jellyfin();
                self.refresh_lampa_home(true);
                self.refresh_youtube(true);
                self.show_settings();
            }
            Act::Boot => {
                set_boot(&self.luna.root, !boot_on(&self.luna.root));
                self.show_settings()
            }
            Act::Watching(r) => {
                let key = if r == LAMPA { "lampa" } else { "jellyfin" };
                let off = &mut self.prefs.rows_off;
                match off.iter().position(|k| k == key) {
                    Some(i) => drop(off.remove(i)),
                    None => off.push(key.into()),
                }
                self.prefs.save();
                self.load_cached_watching(r);
                if !self.rows[r].items.is_empty() && self.rows[..r].iter().all(|row| row.items.is_empty()) {
                    (self.cur_row, self.rows[r].col) = (r, 0);
                }
                self.show_settings()
            }
            Act::Tab(i) => {
                if let Some((key, _, on)) = self.all_tabs().into_iter().nth(i) {
                    if on {
                        self.prefs.tabs_off.push(key);
                    } else {
                        self.prefs.tabs_off.retain(|k| *k != key);
                    }
                    self.prefs.save();
                }
                self.show_settings()
            }
            Act::Youtube => {
                if self.yt.is_some() {
                    let list = vec![
                        (Opt::RefreshYoutube, "Обновить сейчас".to_string()),
                        (Opt::YoutubeSignOut, "Выйти".into()),
                    ];
                    return self.show_menu("YouTube", list, 0);
                }
                let l = Login::youtube(&self.g, &self.luna.root, self.wake);
                self.mode = Mode::Login(Box::new(l));
            }
            Act::YtApp => {
                let current = self.yt_app();
                let mut list: Vec<(Opt, String)> = self
                    .all_apps()
                    .filter(|i| {
                        let name = format!("{} {}", i.id, i.title).to_lowercase();
                        i.id == current || ["youtube", "bolli", "smarttube", "yt"].iter().any(|k| name.contains(k))
                    })
                    .map(|i| {
                        let mark = if i.id == current { "   (текущее)" } else { "" };
                        (Opt::UseYtApp(i.id.clone()), format!("{}{mark}", i.title))
                    })
                    .collect();
                if list.is_empty() {
                    list = self
                        .all_apps()
                        .map(|i| (Opt::UseYtApp(i.id.clone()), i.title.clone()))
                        .collect();
                }
                let sel = list
                    .iter()
                    .position(|(o, _)| matches!(o, Opt::UseYtApp(id) if *id == current))
                    .unwrap_or(0);
                if list.is_empty() {
                    list.push((Opt::Close, "Приложение YouTube не установлено".into()));
                }
                self.show_menu("Открывать YouTube в", list, sel);
            }
            Act::Lampa => {
                if let Some(lmp) = &self.lmp {
                    let title = format!("Lampa: {}", lmp.cfg.display_name());
                    let list = vec![
                        (Opt::RefreshLampa, "Обновить сейчас".to_string()),
                        (Opt::LampaSignOut, "Выйти".into()),
                    ];
                    return self.show_menu(&title, list, 0);
                }
                let l = Login::lampa(&self.g, &self.luna.root, self.wake);
                self.mode = Mode::Login(Box::new(l));
            }
            Act::LampaApp => {
                let current = self.lampa_app();
                let mut list: Vec<(Opt, String)> = self
                    .all_apps()
                    .filter(|i| {
                        let name = format!("{} {}", i.id, i.title).to_lowercase();
                        i.id == current || ["lampa", "lamp"].iter().any(|k| name.contains(k))
                    })
                    .map(|i| {
                        let mark = if i.id == current { "   (текущее)" } else { "" };
                        (Opt::UseLampaApp(i.id.clone()), format!("{}{mark}", i.title))
                    })
                    .collect();
                if list.is_empty() {
                    list = self
                        .all_apps()
                        .map(|i| (Opt::UseLampaApp(i.id.clone()), i.title.clone()))
                        .collect();
                }
                let sel = list
                    .iter()
                    .position(|(o, _)| matches!(o, Opt::UseLampaApp(id) if *id == current))
                    .unwrap_or(0);
                if list.is_empty() {
                    list.push((Opt::Close, "Приложение Lampa не установлено".into()));
                }
                self.show_menu("Открывать Lampa в", list, sel);
            }
            Act::Jellyfin => {
                if let Some(jf) = &self.jf {
                    let title = format!("Jellyfin: {}", jf.cfg.user);
                    let list = vec![
                        (Opt::RefreshJellyfin, "Обновить сейчас".to_string()),
                        (Opt::SignOut, "Выйти".into()),
                    ];
                    return self.show_menu(&title, list, 0);
                }
                let l = Login::new(&self.g, &self.luna.root, self.wake, self.prefs.jf_server.clone());
                self.mode = Mode::Login(Box::new(l));
            }
            Act::JfApp => {
                let current = self.jf_app();
                let mut list: Vec<(Opt, String)> = self
                    .all_apps()
                    .filter(|i| {
                        let name = format!("{} {}", i.id, i.title).to_lowercase();
                        i.id == current
                            || ["jelly", "litefin", "moonfin", "moonfish", "finamp", "swiftfin"]
                                .iter()
                                .any(|k| name.contains(k))
                    })
                    .map(|i| {
                        let mark = if i.id == current { "   (текущее)" } else { "" };
                        (Opt::UseApp(i.id.clone()), format!("{}{mark}", i.title))
                    })
                    .collect();
                if list.is_empty() {
                    list = self
                        .all_apps()
                        .map(|i| (Opt::UseApp(i.id.clone()), i.title.clone()))
                        .collect();
                }
                let sel = list
                    .iter()
                    .position(|(o, _)| matches!(o, Opt::UseApp(id) if *id == current))
                    .unwrap_or(0);
                if list.is_empty() {
                    list.push((Opt::Close, "Приложение Jellyfin не установлено".into()));
                }
                self.show_menu("Открывать Jellyfin в", list, sel);
            }
        }
    }

    fn run_option(&mut self, opt: &Opt) {
        let (key, col) = (self.focused_key().unwrap_or_default(), self.rows[self.cur_row].col);
        match opt {
            Opt::Move => {
                let row = &mut self.rows[self.cur_row];
                let orig = row.items.iter().map(|i| i.key.clone()).collect();
                row.items[col].moving = true;
                self.mode = Mode::Moving(orig);
                return;
            }
            Opt::Pin => {
                self.prefs.pinned.push(key.clone());
                self.prefs.save();
                self.rebuild_apps();
                return self.refocus(Some(key), col);
            }
            Opt::Unpin => {
                self.prefs.pinned.retain(|k| *k != key);
                self.prefs.save();
                self.rebuild_apps();
                return self.refocus(Some(key), col);
            }
            Opt::Hide => {
                self.prefs.pinned.retain(|k| *k != key);
                self.prefs.hidden.push(key);
            }
            Opt::Show => self.prefs.hidden.retain(|k| *k != key),
            Opt::HideWatching { row, key: target, days } => {
                if let Some(days) = days {
                    let until = unix_secs() + days * 86_400;
                    self.prefs.snoozed.insert(target.clone(), until);
                    self.next_snooze = Some(self.next_snooze.map_or(until, |next| next.min(until)));
                } else {
                    self.prefs.dismissed.retain(|k| k != target);
                    self.prefs.dismissed.push(target.clone());
                    let extra = self.prefs.dismissed.len().saturating_sub(DISMISSED_MAX);
                    self.prefs.dismissed.drain(..extra);
                }
                self.prefs.save();
                self.rows[*row].items.retain(|i| i.key != *target);
                return self.refocus((key != *target).then_some(key), col);
            }
            Opt::RefreshJellyfin => {
                jellyfin::clear_offline();
                return self.refresh_jellyfin();
            }
            Opt::SignOut => return self.sign_out(),
            Opt::RefreshYoutube => return self.refresh_youtube(true),
            Opt::YoutubeSignOut => return self.sign_out_youtube(),
            Opt::UseYtApp(id) => {
                self.prefs.yt_app = Some(id.clone());
                self.prefs.save();
                for it in &mut self.rows[YOUTUBE].items {
                    it.id = id.clone();
                }
                return;
            }
            Opt::RefreshLampa => return self.refresh_lampa(true),
            Opt::LampaSignOut => return self.sign_out_lampa(),
            Opt::UseLampaApp(id) => {
                self.prefs.lampa_app = Some(id.clone());
                self.prefs.save();
                for it in &mut self.rows[LAMPA].items {
                    it.id = id.clone();
                }
                return;
            }
            Opt::UseApp(id) => {
                self.prefs.jf_app = Some(id.clone());
                self.prefs.save();
                let restart = id.contains("litefin");
                for it in &mut self.rows[WATCH].items {
                    it.id = id.clone();
                    it.restart = restart;
                }
                return;
            }
            Opt::LibSort(by) => {
                self.prefs.lib_sort = by.to_string();
                self.prefs.save();
                let root = self.luna.root.clone();
                let views: Vec<(usize, String, &str)> = self
                    .libs
                    .iter()
                    .enumerate()
                    .flat_map(|(i, l)| {
                        let pre = l.kind.pre();
                        l.views.iter().map(move |v| (i, v.id.clone(), pre))
                    })
                    .collect();
                for (i, v, pre) in views {
                    self.set_titles(i, &v, library::cached_titles(&root, pre, &v), None);
                }
                return;
            }
            Opt::RefreshLib => {
                jellyfin::clear_offline();
                for lib in &self.libs {
                    let _ = lib.refresh.send(true);
                }
                return;
            }
            Opt::TabRename(k) => {
                let own = self.libs.iter().flat_map(|l| &l.views).find(|v| v.id == *k);
                let own = own.map_or_else(|| "Главная".into(), |v| v.name.clone());
                let now = self.prefs.tab_names.get(k).cloned().unwrap_or_default();
                let body = format!("Оставьте пустым для имени по умолчанию: {own}.");
                return self.ask(Ask::TabName(k.clone()), "Переименовать вкладку", &body, &own, &now);
            }
            Opt::TabMove(k, d) => {
                let mut keys: Vec<String> = self.all_tabs().into_iter().map(|t| t.0).collect();
                if let Some(i) = keys.iter().position(|t| t == k) {
                    let j = (i as i32 + d).clamp(0, keys.len() as i32 - 1) as usize;
                    keys.swap(i, j);
                    self.last_settings.1 = j;
                }
                self.prefs.tabs = keys;
                self.prefs.save();
                return;
            }
            Opt::AskUninstall => {
                let title = format!("Удалить {}?", self.rows[self.cur_row].items[col].title);
                let list = vec![(Opt::Uninstall, "Удалить".to_string()), (Opt::Close, "Отмена".into())];
                return self.show_menu(&title, list, 1);
            }
            Opt::Uninstall => {
                self.prefs.hidden.retain(|k| *k != key);
                self.prefs.pinned.retain(|k| *k != key);
                self.prefs.order.retain(|k| *k != key);
                self.rm_rx = self.luna.uninstall(&key, self.wake);
                for r in [PINNED, APPS] {
                    self.rows[r].items.retain(|i| i.key != key);
                }
                self.pool.retain(|i| i.key != key);
            }
            Opt::Close => return,
        }
        self.prefs.save();
        self.rebuild_apps();
        self.refocus(None, col);
    }

    fn ask(&mut self, ask: Ask, title: &str, body: &str, hint: &str, text: &str) {
        let p = Prompt::new(&self.g, title, body, hint, text, false);
        self.mode = Mode::Prompt(Box::new(p), ask);
    }

    fn answered(&mut self, ask: Ask, text: String) {
        match ask {
            Ask::TabName(k) => {
                if text.is_empty() {
                    self.prefs.tab_names.remove(&k);
                } else {
                    self.prefs.tab_names.insert(k, text);
                }
                self.prefs.save();
            }
        }
        self.close_dialog();
    }

    fn move_key(&mut self, dx: i32, ok: bool, back: bool) {
        let Mode::Moving(orig) = &self.mode else { return };
        let row = &mut self.rows[self.cur_row];
        let Some(from) = row.items.iter().position(|i| i.moving) else {
            return self.mode = Mode::Browse;
        };
        if !ok && !back {
            let to = from as i32 + dx;
            if to >= 0 && (to as usize) < row.items.len() && row.items[to as usize].kind != Kind::Toggle {
                row.items.swap(from, to as usize);
                row.col = to as usize;
            }
            return;
        }
        let key = row.items[from].key.clone();
        if back {
            let pos = |k: &str| orig.iter().position(|o| o == k).unwrap_or(usize::MAX);
            row.items.sort_by_key(|i| pos(&i.key));
        }
        row.items.iter_mut().for_each(|i| i.moving = false);
        row.col = row.items.iter().position(|i| i.key == key).unwrap_or(0);
        if ok {
            let mut order: Vec<String> = row
                .items
                .iter()
                .filter(|i| i.kind != Kind::Toggle)
                .map(|i| i.key.clone())
                .collect();
            if self.cur_row == PINNED {
                self.prefs.pinned = order;
            } else {
                order.extend(self.pool.iter().map(|i| i.key.clone()));
                self.prefs.order = order;
            }
            self.prefs.save();
        }
        self.mode = Mode::Browse;
    }

    pub fn handle(&mut self, e: &Event) -> bool {
        self.touched |= matches!(e.kind(), KEYDOWN | MOUSEBUTTONUP);
        match e.kind() {
            QUIT => return false,
            KEYUP if matches!(e.key_sym(), K_RETURN | K_KP_ENTER) => {
                log("key up: OK");
                self.ok_up();
            }
            KEYDOWN => {
                self.suspended = false;
                self.bg_slow = false;
                let (sym, wcode) = (e.key_sym(), e.key_wcode());
                log(&format!("key sym={sym} wcode={wcode}"));
                return self.key(sym, wcode, e.key_repeat());
            }
            MOUSEBUTTONDOWN if e.0[16] == BUTTON_LEFT => {
                self.suspended = false;
                return self.key(K_RETURN, 0, false);
            }
            MOUSEBUTTONUP if e.0[16] == BUTTON_LEFT => {
                self.bg_slow = false;
                self.ok_up();
            }
            WINDOWEVENT => {
                let kind = e.0[12];
                if matches!(kind, WINDOWEVENT_HIDDEN | WINDOWEVENT_FOCUS_LOST) && self.luna.root.is_empty() {
                    self.suspended = true;
                    self.animating = false;
                    self.release_background_vram();
                } else if kind == WINDOWEVENT_FOCUS_GAINED {
                    self.suspended = false;
                    self.bg_slow = false;
                    let now = unsafe { SDL_GetTicks() };
                    if now.wrapping_sub(self.loaded_at) > 3000 {
                        self.refresh_launch_lists();
                        self.pick_home_bg(true);
                        self.refresh_jellyfin();
                        self.refresh_youtube(false);
                        self.refresh_lampa_home(true);
                        for lib in self.libs.iter().filter(|l| l.kind == LibKind::Lampa) {
                            let _ = lib.refresh.send(false);
                        }
                        self.loaded_at = now;
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn key(&mut self, sym: i32, wcode: u32, repeat: bool) -> bool {
        let back = sym == K_ESCAPE || wcode == WCODE_BACK;
        let options = sym == K_M || wcode == WCODE_YELLOW;
        let enter = matches!(sym, K_RETURN | K_KP_ENTER);
        let ok = !repeat && enter;
        let dir = |l: i32, r: i32| i32::from(sym == r) - i32::from(sym == l);
        let (dx, dy) = (dir(K_LEFT, K_RIGHT), dir(K_UP, K_DOWN));
        if !enter {
            self.ok_down = None;
        }
        match &mut self.mode {
            Mode::Browse => {
                if back && !self.top() {
                    let tab = self.tab.clone();
                    if let Some(p) = self.libs.iter_mut().find_map(|l| l.pages.get_mut(&tab)) {
                        if p.rewind() {
                            return true;
                        }
                    }
                }
                if back && self.top() {
                    (self.tabs_f, self.cog, self.search_f) = (false, false, false);
                    return true;
                }
                if back {
                    let landing = self.landing_tab();
                    if self.tab != landing {
                        self.tab = landing;
                        return true;
                    }
                    return self.luna.root.is_empty();
                }
                if self.top() {
                    self.top_key(dx, dy, ok);
                } else if !self.tab.is_empty() {
                    self.lib_key(dx, dy, ok, options);
                } else if options {
                    self.open_menu();
                } else if ok {
                    match self.focused() {
                        Some((r, c)) if self.rows[r].items[c].kind == Kind::App || matches!(r, WATCH | LAMPA) => {
                            self.ok_down = self.ok_down.or(Some(unsafe { SDL_GetTicks() }));
                        }
                        Some((r, c)) => self.activate(r, c),
                        None => {}
                    }
                } else {
                    self.nav(dx, dy);
                }
            }
            Mode::Search => self.search_key(sym, dx, dy, ok, back),
            Mode::Menu(m) => {
                if back || options {
                    self.close_dialog();
                } else if ok {
                    self.menu_choose();
                } else {
                    m.sel = (m.sel as i32 + dy).clamp(0, m.opts.len() as i32 - 1) as usize;
                }
            }
            Mode::Moving(_) => self.move_key(dx, ok, back),
            Mode::Login(l) => {
                if !l.key(&self.g, sym, ok, back, dx, dy) {
                    self.close_dialog();
                }
            }
            Mode::Settings(p) => {
                let out = p.key(dx, dy, ok, back);
                self.settings_out(out);
            }
            Mode::Prompt(p, _) => match p.key(&self.g, sym, ok, back, dx, dy) {
                Typed::Stay => {}
                Typed::Cancel => self.close_dialog(),
                Typed::Done(text) => {
                    if let Mode::Prompt(_, ask) = std::mem::replace(&mut self.mode, Mode::Browse) {
                        self.answered(ask, text);
                    }
                }
            },
        }
        true
    }

    fn lib_key(&mut self, dx: i32, dy: i32, ok: bool, options: bool) {
        let Some(p) = self.lib_page_mut() else {
            if dy < 0 {
                self.focus_top();
            }
            return;
        };
        if options {
            self.open_menu();
        } else if ok {
            if p.title().is_some() {
                self.ok_down = self.ok_down.or(Some(unsafe { SDL_GetTicks() }));
            }
        } else if p.key(dx, dy) {
            self.focus_top();
        }
    }

    fn menu_choose(&mut self) {
        let Mode::Menu(m) = std::mem::replace(&mut self.mode, Mode::Browse) else {
            return;
        };
        self.run_option(&m.opts[m.sel].0);
        if matches!(self.mode, Mode::Browse) && self.in_settings {
            self.show_settings();
        }
    }

    fn settings_out(&mut self, out: Out) {
        match out {
            Out::Stay => {}
            Out::Back => {
                self.in_settings = false;
                self.mode = Mode::Browse;
            }
            Out::Do(act) => self.do_setting(act),
            Out::TabOptions(i) => self.tab_options(i),
        }
    }

    fn remember_settings_focus(&mut self) {
        if let Mode::Settings(page) = &self.mode {
            self.last_settings = (page.cat, page.row, page.pane);
        }
    }

    fn tab_options(&mut self, i: usize) {
        self.remember_settings_focus();
        let tabs = self.all_tabs();
        let Some((key, name, _)) = tabs.get(i) else { return };
        let mut options = vec![(Opt::TabRename(key.clone()), "Переименовать".into())];
        if i > 0 {
            options.push((Opt::TabMove(key.clone(), -1), "Сдвинуть влево".into()));
        }
        if i + 1 < tabs.len() {
            options.push((Opt::TabMove(key.clone(), 1), "Сдвинуть вправо".into()));
        }
        self.show_menu(name, options, 0);
    }

    fn ok_up(&mut self) {
        if !self.tab.is_empty() {
            if let (Some(_), Mode::Browse) = (self.ok_down.take(), &self.mode) {
                self.open_in_app();
            }
            return;
        }
        if self.ok_down.take().is_some() && matches!(self.mode, Mode::Browse) {
            if let Some((r, c)) = self.focused() {
                self.activate(r, c);
            }
        }
    }

    pub fn relaunch(&mut self) {
        unsafe {
            SDL_ShowWindow(self.win);
            SDL_RaiseWindow(self.win);
        }
        self.suspended = false;
        self.mode = Mode::Browse;
        self.in_settings = false;
        self.ok_down = None;
        self.cog = false;
        self.tabs_f = false;
        self.search_f = false;
        self.search = None;
        self.tab = self.landing_tab();
        self.refresh_launch_lists();
        for r in &mut self.rows {
            r.col = 0;
        }
        self.cur_row = self.first_row();
        self.settle();
        self.bg_slow = false;
        self.loaded_at = unsafe { SDL_GetTicks() };
        self.pick_home_bg(true);
        self.refresh_jellyfin();
        self.refresh_youtube(false);
        self.refresh_lampa_home(true);
        for lib in self.libs.iter().filter(|l| l.kind == LibKind::Lampa) {
            let _ = lib.refresh.send(false);
        }
    }
}

fn step_row(cur: usize, dy: i32, non_empty: &[bool]) -> (usize, bool) {
    let mut next = cur;
    let mut n = cur as i32 + dy;
    while dy != 0 && n >= 0 && (n as usize) < non_empty.len() {
        if non_empty[n as usize] {
            next = n as usize;
            break;
        }
        n += dy;
    }
    (next, dy < 0 && next == cur)
}

fn visible_tabs(tabs: Vec<(String, String, bool)>) -> Vec<(String, String)> {
    let mut home = None;
    let shown: Vec<_> = tabs
        .into_iter()
        .filter_map(|(key, name, on)| {
            if !on && key.is_empty() {
                home = Some((key, name));
                None
            } else {
                on.then_some((key, name))
            }
        })
        .collect();
    if shown.is_empty() {
        home.into_iter().collect()
    } else {
        shown
    }
}

fn menu_rows(m: &Menu) -> std::ops::Range<usize> {
    let shown = m.opts.len().min(9);
    let first = m.sel.saturating_sub(4).min(m.opts.len() - shown);
    first..first + shown
}

fn menu_panel(m: &Menu) -> (f32, f32, f32, f32) {
    let wide = m
        .opts
        .iter()
        .filter_map(|(_, t)| t.as_ref())
        .map(|t| t.w as f32)
        .fold(m.title.as_ref().map_or(0.0, |t| t.w as f32), f32::max);
    let (pw, ph) = (
        (wide + 112.0).clamp(640.0, W - 2.0 * MARGIN),
        124.0 + menu_rows(m).len() as f32 * 84.0,
    );
    ((W - pw) / 2.0, (H - ph) / 2.0, pw, ph)
}

fn draw_menu(g: &Gfx, m: &Menu) {
    g.fill(
        BLACK,
        0.6,
        FRect {
            x: 0.0,
            y: 0.0,
            w: W,
            h: H,
        },
    );
    let (px, py, pw, ph) = menu_panel(m);
    g.rounded(px, py, pw, ph, 28.0, PANEL, 1.0);
    g.put(m.title.as_ref(), px + 48.0, py + 36.0, DIM, 1.0);
    let rows = menu_rows(m);
    for (i, (_, tex)) in m.opts.iter().enumerate().skip(rows.start).take(rows.len()) {
        let oy = py + 100.0 + (i - rows.start) as f32 * 84.0;
        let th = tex.as_ref().map_or(0.0, |t| t.h as f32);
        if i == m.sel {
            g.rounded(px + 24.0, oy, pw - 48.0, 72.0, 18.0, WHITE, 1.0);
        }
        g.put(
            tex.as_ref(),
            px + 56.0,
            oy + (72.0 - th) / 2.0,
            if i == m.sel { BLACK } else { TEXT },
            1.0,
        );
    }
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn local_date(time: SystemTime) -> Option<String> {
    let seconds = time.duration_since(UNIX_EPOCH).ok()?.as_secs().try_into().ok()?;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return None;
    }
    let (year, month) = (tm.tm_year + 1900, tm.tm_mon + 1);
    Some(format!(
        "{year:04}-{month:02}-{:02} {:02}:{:02}",
        tm.tm_mday, tm.tm_hour, tm.tm_min
    ))
}

fn local_time() -> (i32, i32) {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        (tm.tm_hour, tm.tm_min)
    }
}

#[cfg(test)]
mod tests {
    use super::{step_row, visible_tabs};

    #[test]
    fn nav_up_from_lampa_stops_on_jellyfin_before_tabs() {
        let non_empty = [false, true, true, true, true, true];
        assert_eq!(step_row(2, -1, &non_empty), (1, false));
        assert_eq!(step_row(1, -1, &non_empty), (1, true));
        assert_eq!(step_row(1, 1, &non_empty), (2, false));
        let no_jf = [false, false, true, true, true, true];
        assert_eq!(step_row(2, -1, &no_jf), (2, true));
        let first_non_empty = non_empty.iter().position(|&x| x).unwrap();
        assert_eq!(first_non_empty, 1);
    }

    #[test]
    fn hidden_home_returns_only_when_no_other_tabs_are_visible() {
        let home = (String::new(), "Главная".into(), false);
        let films = ("films".into(), "Фильмы".into(), true);
        assert_eq!(
            visible_tabs(vec![home.clone(), films]),
            [("films".into(), "Фильмы".into())]
        );
        assert_eq!(visible_tabs(vec![home]), [(String::new(), "Главная".into())]);
    }
}
