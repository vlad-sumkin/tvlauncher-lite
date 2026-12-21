//! The launcher's state: rows of cards, focus, the options menu, and one frame of drawing.
mod accounts;
mod discover;
mod search;
use crate::avatars;
use crate::data::{self, apply_debloat, boot_on, set_boot, Item, Kind, Luna, Prefs, Row, DEBLOAT};
use crate::gfx::*;
use crate::iptv::{self, Channel, Got, Guide};
use crate::jellyfin::{self, Watch, DEFAULT_APP};
use crate::keyboard::{Prompt, Typed};
use crate::lampa::{self, Tile as LampaTile};
use crate::login::{Login, Signed};
use crate::plex::{self, Tile as PlexTile};
use crate::profiles::{self, Profile, Role};
use crate::sdl::*;
use crate::settings::{Act, Category, Entry, Out, Page, Value};
use crate::tv;
use crate::youtube::{self, Tile};
use crate::{detail, library};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How much of the background picture the rows cover: the rest shows through, as on Android TV.
const SHELF: f32 = 0.84;
/// How long OK is held on an app before its options open.
const HOLD_MS: u32 = 700;
const DISMISSED_MAX: usize = 200;

/// How films are delivered (`film::DIRECT`), as Settings words it.
const DIRECT_MODES: [(&str, &str); 3] = [("auto", "Авто"), ("off", "Выкл."), ("force", "Принудительно")];

/// What follows an episode (`Prefs::next_ep`), as Settings words it.
const NEXT_MODES: [(&str, &str); 3] = [
    ("countdown", "Обратный отсчёт"),
    ("credits", "После титров"),
    ("off", "Выкл."),
];

/// The choices of the server's streaming quality, in Mbps; 0 is no limit.
const QUALITIES: [u32; 7] = [0, 40, 20, 12, 8, 4, 2];

/// How subtitles start (`film::pick`), as Settings words it.
const SUB_MODES: [(&str, &str); 5] = [
    ("default", "Выбор сервера"),
    ("off", "Выкл."),
    ("on", "Всегда вкл."),
    ("forced", "Только форсированные"),
    ("smart", "Только на иностр. аудио"),
];
/// How long a featured movie or series stays on Home before the next one.
const FEATURED_MS: u32 = 30_000;
const PINNED: usize = 0;
const WATCH: usize = 1;
const PLEX: usize = 2;
const LAMPA: usize = 3;
const YOUTUBE: usize = 4;
const APPS: usize = 5;
const INPUTS: usize = 6;

/// The size of a row's cards, as on Android TV: pictures to watch are large, apps and inputs small.
fn card_size(row: usize) -> (f32, f32) {
    match row {
        WATCH | PLEX | LAMPA | YOUTUBE => (384.0, 216.0),
        _ => (256.0, 144.0),
    }
}

/// The space a row takes: its title, its cards and the labels under them.
fn row_height(row: usize) -> f32 {
    LABEL_H + card_size(row).1 + 76.0
}

enum Opt {
    /// A choice of a title's page (see `detail`).
    Detail(detail::Act),
    Discovery(discover::Action),
    LinkDiscovery(crate::discovery::Service, bool),
    UnlinkDiscovery(crate::discovery::Service),
    CancelDiscoveryLink,
    Move,
    Hide,
    Show,
    Pin,
    Unpin,
    HideWatching {
        row: usize,
        key: String,
        days: Option<u64>,
    },
    /// Ask for confirmation before uninstalling the focused app.
    AskUninstall,
    Uninstall,
    RefreshJellyfin,
    SignOut,
    RefreshYoutube,
    YoutubeSignOut,
    UseYtApp(String),
    RefreshPlex,
    PlexSignOut,
    RefreshLampa,
    LampaSignOut,
    UseLampaApp(String),
    /// Open Plex items in the app with this id.
    UsePlexApp(String),
    /// Open Jellyfin items in the app with this id.
    UseApp(String),
    /// Ask for the address of an M3U playlist, or for an Xtream Codes login.
    AskM3u,
    AskXtream,
    RefreshTv,
    RemoveTv,
    /// Add or remove the focused channel (its key) from Favourites.
    Fav(String),
    Unfav(String),
    /// The details of the focused programme.
    TvDetails,
    DirectMode(&'static str),
    NextEp(&'static str),
    Quality(u32),
    /// The language films start in, how subtitles start, and their language ("" for none, else a `lang::LANGS` code).
    AudioLang(&'static str),
    SubMode(&'static str),
    SubLang(&'static str),
    LibLang(&'static str),
    /// Sort the library tabs by "name" or by date "added".
    LibSort(&'static str),
    RefreshLib,
    /// Move a tab by its key: left (-1) or right (1).
    TabMove(String, i32),
    TabRename(String),
    NewProfile(Role),
    RenameProfile(usize),
    ProfilePicture(usize),
    ProfilePin(usize),
    RemovePin(usize),
    ClearPin(usize),
    ConfirmDeleteProfile(usize),
    DeleteProfile(usize),
    Close,
}

/// What a text prompt is asking for; the Xtream login takes three in a row.
enum Ask {
    M3u,
    XtServer,
    XtUser(String),
    XtPass(String, String),
    Discovery(discover::Link),
    Guide,
    TabName(String),
    NewProfile(Role),
    ProfileName(usize),
    ProfilePin(usize),
    ConfirmPin(usize, String),
    Unlock(usize),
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
    Picker(Box<accounts::Picker>),
    /// Moving an app within its row; holds the order from before, for Back.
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
    Plex,
    Lampa,
}

impl LibKind {
    fn pre(self) -> &'static str {
        match self {
            LibKind::Jellyfin => library::JELLYFIN,
            LibKind::Plex => library::PLEX,
            LibKind::Lampa => library::LAMPA,
        }
    }
}

/// The Jellyfin, Plex or Lampa libraries, a tab each: their pages and the threads that refresh them and fetch their
/// pictures.
struct Lib {
    kind: LibKind,
    refresh: Sender<bool>,
    res: Receiver<library::Got>,
    views: Vec<library::View>,
    pages: HashMap<String, library::Page>,
    pics: Sender<Vec<(String, String)>>,
    saved: Receiver<String>,
    /// The tab and title the pictures were last asked for.
    asked: String,
}

/// The signed-in Plex account and its refresh thread.
struct Px {
    cfg: plex::Config,
    refresh: Sender<()>,
    res: Receiver<Option<Vec<PlexTile>>>,
}

/// The signed-in Lampa (CUB) account and its refresh thread.
struct Lmp {
    cfg: lampa::Config,
    refresh: Sender<bool>,
    res: Receiver<Option<Vec<LampaTile>>>,
}

/// The live TV source, its channels and guide, the TV tab and the threads that refresh them and fetch logos.
struct Tv {
    cfg: iptv::Config,
    refresh: Sender<bool>,
    res: Receiver<Got>,
    list: Vec<Channel>,
    guide: Guide,
    page: tv::Page,
    logo_req: Sender<Vec<(String, String)>>,
    logo_res: Receiver<String>,
}

/// The signed-in YouTube account and its refresh thread.
struct Yt {
    cfg: youtube::Config,
    refresh: Sender<bool>,
    res: Receiver<Option<Vec<Tile>>>,
}

pub struct App {
    g: Rc<Gfx>,
    luna: Luna,
    win: *mut Opaque,
    profiles: Vec<Profile>,
    active: Option<usize>,
    switch_from: Option<usize>,
    editing: Option<usize>,
    profile_root: String,
    profile_f: bool,
    profile_label: Option<Tex>,
    empty_profile: Option<Tex>,
    pin_retry: Option<Instant>,
    prefs: Prefs,
    rows: Vec<Row>,
    /// Hidden apps while they are not shown.
    pool: Vec<Item>,
    show_hidden: bool,
    mode: Mode,
    cur_row: usize,
    /// False until the first key or pointer move: a list that arrives before then takes the focus.
    touched: bool,
    pub animating: bool,
    row_scroll: f32,
    hero_a: f32,
    hero_key: Option<String>,
    glow: [f32; 3],
    /// The background image and the one fading out behind it.
    bg: [Option<Tex>; 2],
    bg_a: [f32; 2],
    bg_path: Option<String>,
    /// The picture behind Home while the focused card has none of its own.
    home_bg: Option<jellyfin::Backdrop>,
    /// When the featured backdrop last changed (SDL ticks).
    home_bg_at: u32,
    /// The hero text of the background's movie or series, made once per picture: (path, title, description).
    home_hero: Option<(String, Option<Tex>, Option<Tex>)>,
    bg_gen: u64,
    bg_pending: bool,
    jf_pending: bool,
    yt_pending: bool,
    px_pending: bool,
    lmp_pending: bool,
    /// Set while an app is being uninstalled; the app list is read again when it ends.
    rm_rx: Option<Receiver<()>>,
    /// `hbr.sh status` as last read, and the install or removal running now.
    hbr: Option<String>,
    hbr_rx: Option<Receiver<String>>,
    /// First paint on the TV: apps and inputs are fetched on a thread.
    luna_rx: Option<Receiver<(Vec<u8>, Vec<u8>)>>,
    tv_info: Option<[String; 2]>,
    tv_info_rx: Option<Receiver<[String; 2]>>,
    bgl: Background,
    jf: Option<Jelly>,
    yt: Option<Yt>,
    px: Option<Px>,
    lmp: Option<Lmp>,
    tv: Option<Tv>,
    tv_pending: bool,
    libs: Vec<Lib>,
    /// The tab shown: empty for Home, "tv", or a library's id.
    tab: String,
    /// The page of a library title, over its tab.
    detail: Option<Box<detail::Page>>,
    /// The title pages a related title was opened from, for Back.
    detail_back: Vec<String>,
    prefetch: Sender<(detail::Backend, &'static str, library::Source, Vec<String>)>,
    _prefetch_live: Arc<()>,
    /// The focus is on the tabs at the top.
    tabs_f: bool,
    search_f: bool,
    search_origin: (f32, f32),
    search: Option<search::Search>,
    discovery: Option<discover::Discovery>,
    seerr_linked: bool,
    discovery_link: Option<Receiver<discover::Linked>>,
    tab_tex: HashMap<String, Option<Tex>>,
    /// Made when the first channel is played, and kept (see `player::Player`).
    player: Option<crate::player::Player>,
    /// Why the last channel could not start, shown on the TV tab.
    tv_note: Option<Tex>,
    clock: Option<Tex>,
    clock_min: i32,
    loaded_at: u32,
    hint_options: Option<Tex>,
    hint_move: Option<Tex>,
    wake: u32,
    /// A list that arrives after signing in takes the focus even though a key was pressed.
    just_signed_in: bool,
    /// The cog at the top right has the focus instead of a card.
    cog: bool,
    /// Where the focus was on the settings page, so it is still there after a dialog or a change.
    last_settings: (usize, usize, bool),
    device_settings: Option<usize>,
    settings_context: Option<Tex>,
    /// The settings page is open, or a dialog that was opened from it: closing the dialog returns to it.
    in_settings: bool,
    /// OK is held on an app: since when. A tap launches it when OK is released, a hold opens its options.
    ok_down: Option<u32>,
    cog_f: f32,
    profile_expand: f32,
    next_snooze: Option<u64>,
}

impl App {
    pub fn new(g: Rc<Gfx>, luna: Luna, win: *mut Opaque, wake: u32, profiles: Vec<Profile>) -> App {
        for profile in &profiles {
            crate::discovery::clear_legacy_cache(&profiles::data_root(&luna.root, profile.slot));
        }
        let active = (profiles.len() == 1 && profiles[0].pin.is_empty()).then_some(0);
        Self::session(g, luna, win, wake, profiles, (active, None))
    }

    fn session(
        g: Rc<Gfx>,
        luna: Luna,
        win: *mut Opaque,
        wake: u32,
        profiles: Vec<Profile>,
        (active, editing): (Option<usize>, Option<usize>),
    ) -> App {
        let slot = editing.or(active).map_or(0, |i| profiles[i].slot);
        let profile_root = profiles::data_root(&luna.root, slot);
        g.media_root.replace(profile_root.clone());
        let mut prefs = active.map_or_else(Prefs::default, |_| Prefs::load(&profile_root));
        let now = unix_secs();
        let next_snooze = prefs.expire_snoozes(now);
        if editing.is_none() && active.is_some_and(|i| profiles[i].role != Role::Kid) {
            let device = Prefs::load(&luna.root);
            prefs.debloat = device.debloat;
        }
        let profile_label = active
            .filter(|_| profiles.len() > 1)
            .and_then(|i| g.text(g.f_label, &jellyfin::clip(&profiles[i].name, 13), 0));
        let empty_profile = g.text(
            g.f_row,
            "Нет разрешённых приложений. Нажмите Вверх для перехода к меню.",
            0,
        );
        let jf = active.and_then(|_| jellyfin::Config::load(&profile_root)).map(|cfg| {
            let (refresh, res) = jellyfin::spawn(profile_root.clone(), cfg.clone(), wake);
            Jelly { cfg, refresh, res }
        });
        let prefetch_live = Arc::new(());
        let prefetch = detail::prefetch(profile_root.clone(), Arc::downgrade(&prefetch_live));
        let rows = vec![
            Row::new("Закреплённые"),
            Row::new("Продолжить в Jellyfin"),
            Row::new("Продолжить в Plex"),
            Row::new("Продолжить в Lampa"),
            Row::new("Рекомендации YouTube"),
            Row::new("Приложения"),
            Row::new("Входы"),
        ];
        let discovery_config = active
            .filter(|&i| profiles[editing.unwrap_or(i)].role != Role::Kid)
            .and_then(|_| crate::discovery::Config::load(&profile_root));
        let seerr_linked = discovery_config.as_ref().is_some_and(|c| c.seerr.is_some());
        let discovery = discovery_config
            .filter(|_| editing.is_none())
            .map(|config| discover::Discovery::new(profile_root.clone(), wake, config, prefs.lib_lang.clone()));
        let mut app = App {
            g,
            luna,
            win,
            profiles,
            active,
            switch_from: None,
            editing,
            profile_root,
            profile_f: false,
            profile_label,
            empty_profile,
            pin_retry: None,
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
            home_bg: None,
            home_bg_at: 0,
            home_hero: None,
            bg_gen: 0,
            bg_pending: false,
            jf_pending: false,
            yt_pending: false,
            px_pending: false,
            lmp_pending: false,
            rm_rx: None,
            hbr: None,
            hbr_rx: None,
            luna_rx: None,
            tv_info: None,
            tv_info_rx: None,
            bgl: Background::new(wake),
            jf,
            yt: None,
            px: None,
            lmp: None,
            tv: None,
            tv_pending: false,
            libs: vec![],
            tab: String::new(),
            tabs_f: false,
            search_f: false,
            search_origin: (MARGIN, 76.0),
            search: None,
            discovery,
            seerr_linked,
            discovery_link: None,
            tab_tex: HashMap::new(),
            player: None,
            tv_note: None,
            clock: None,
            clock_min: -1,
            loaded_at: 0,
            hint_options: None,
            hint_move: None,
            wake,
            just_signed_in: false,
            cog: false,
            last_settings: (0, 0, false),
            device_settings: None,
            settings_context: None,
            in_settings: false,
            ok_down: None,
            detail: None,
            detail_back: vec![],
            prefetch,
            _prefetch_live: prefetch_live,
            cog_f: 0.0,
            profile_expand: 0.0,
            next_snooze,
        };
        if app.active.is_none() {
            app.choose_profile(0, "");
            return app;
        }
        if let Some(jf) = &app.jf {
            let jf_app = app.jf_app();
            let cached: Vec<Item> = jellyfin::cached(&app.profile_root)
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
        if let Some(cfg) = plex::Config::load(&app.profile_root) {
            let plex_app = app.plex_app();
            if !app.row_off(PLEX) {
                app.rows[PLEX].items = plex::cached(&app.profile_root)
                    .iter()
                    .map(|t| t.item(&plex_app))
                    .filter(|i| !app.prefs.watching_hidden(&i.key, now))
                    .collect();
            }
            app.start_plex(cfg);
        }
        if let Some(cfg) = lampa::Config::load(&app.profile_root) {
            let lampa_app = app.lampa_app();
            if !app.row_off(LAMPA) {
                app.rows[LAMPA].items = lampa::cached(&app.profile_root)
                    .iter()
                    .map(|t| t.item(&lampa_app))
                    .filter(|i| !app.prefs.watching_hidden(&i.key, now))
                    .collect();
            }
            app.start_lampa(cfg, false);
        }
        if !app.kid() {
            if app.editing.is_none() {
                if let Some(cfg) = youtube::Config::load(&app.luna.root) {
                    let yt_app = app.yt_app();
                    app.rows[YOUTUBE].items = youtube::cached(&app.luna.root)
                        .iter()
                        .map(|t| t.item(&yt_app))
                        .collect();
                    app.start_youtube(cfg, false);
                }
            }
            if let Some(cfg) = iptv::Config::load(&app.luna.root) {
                app.start_tv(cfg, false);
            }
        }
        if app.luna.root.is_empty() {
            app.luna_rx = Some(data::fetch_launch_lists(app.luna.clone()));
            app.loaded_at = unsafe { SDL_GetTicks() };
            app.refocus(None, 0);
            app.settle();
        } else {
            app.load();
        }
        app.tab = app.landing_tab();
        if app.editing.is_none() && app.tab == crate::discovery::TAB {
            app.discover_refresh();
        }
        app.pick_home_bg(true);
        if app.editing.is_some() {
            app.show_settings();
        }
        app
    }

    fn reload_profile(&mut self, active: Option<usize>, editing: Option<usize>) {
        let pin_retry = self.pin_retry;
        *self = Self::session(
            self.g.clone(),
            self.luna.clone(),
            self.win,
            self.wake,
            self.profiles.clone(),
            (active, editing),
        );
        self.pin_retry = pin_retry;
    }

    fn manager(&self) -> bool {
        self.active.is_some_and(|i| self.profiles[i].role == Role::Manager)
    }

    fn kid(&self) -> bool {
        self.editing
            .or(self.active)
            .is_some_and(|i| self.profiles[i].role == Role::Kid)
    }

    fn allows_recap_search(&self) -> bool {
        self.editing.is_none() && self.active.is_some_and(|i| self.profiles[i].allows_recap_search())
    }

    fn can_launch(&self, item: &Item) -> bool {
        self.editing.is_none()
            && self.active.is_some_and(|i| {
                self.profiles[i].role != Role::Kid || (item.kind == Kind::App && self.profiles[i].allows(&item.id))
            })
    }

    /// Shows the cached channels and guide at once, and asks for fresh ones (`force`, or when they are old).
    fn start_tv(&mut self, cfg: iptv::Config, force: bool) {
        let root = self.luna.root.clone();
        let (refresh, res) = iptv::spawn(root.clone(), cfg.clone(), self.wake);
        let (logo_req, logo_res) = crate::net::pictures(root.clone(), self.wake);
        let list = iptv::cached_channels(&root);
        let page = tv::Page::new(&self.g, &list, &self.prefs.tv_favs);
        let _ = logo_req.send(page.logos(&list));
        self.tv_pending = refresh.send(force).is_ok();
        self.tv = Some(Tv {
            cfg,
            refresh,
            res,
            list,
            guide: iptv::cached_guide(&root),
            page,
            logo_req,
            logo_res,
        });
    }

    fn refresh_tv(&mut self, force: bool) {
        if let Some(tv) = &self.tv {
            self.tv_pending = tv.refresh.send(force).is_ok();
        }
    }

    fn remove_tv(&mut self) {
        self.tv = None;
        self.tv_pending = false;
        self.tabs_f = false;
        iptv::sign_out(&self.luna.root);
    }

    /// Builds the TV tab again (new channels or favourites), keeping its focus.
    fn rebuild_tv(&mut self) {
        let Some(tv) = &mut self.tv else { return };
        let mut page = tv::Page::new(&self.g, &tv.list, &self.prefs.tv_favs);
        page.keep(&tv.page, &tv.list, &tv.guide);
        tv.page = page;
        let _ = tv.logo_req.send(tv.page.logos(&tv.list));
    }

    /// Saves what the TV settings asked for and loads the channels from it.
    fn set_tv(&mut self, source: Option<iptv::Source>, guide: Option<Option<String>>) {
        let old = self.tv.as_ref().map(|t| t.cfg.clone());
        let Some(source) = source.or_else(|| old.as_ref().map(|c| c.source.clone())) else {
            return;
        };
        let cfg = iptv::Config {
            source,
            guide: guide.unwrap_or_else(|| old.and_then(|c| c.guide)),
        };
        if let Err(e) = cfg.save(&self.luna.root) {
            log(&format!("iptv.json: {e}"));
        }
        iptv::sign_out_cache(&self.luna.root);
        self.start_tv(cfg, true);
    }

    /// Plays a channel full screen; back on the TV tab, the focus is on the channel it ended on.
    fn watch(&mut self, at: usize) {
        if !self.luna.root.is_empty() {
            return log("play: the simulator has no player");
        }
        let Some(tv) = self.tv.as_mut().filter(|t| at < t.list.len()) else {
            return;
        };
        if self.player.is_none() {
            match crate::player::Player::new() {
                Ok(p) => self.player = Some(p),
                Err(e) => {
                    log(&format!("play: {e}"));
                    self.tv_note = self
                        .g
                        .text(self.g.f_sub, &format!("Не удалось запустить плеер: {e}"), 1100);
                    return;
                }
            }
        }
        if let Some(p) = &mut self.player {
            let end = p.watch(&self.g, &tv.list, at, &tv.guide);
            tv.page.focus(end, &tv.list, &tv.guide);
        }
    }

    /// Chooses the picture behind the apps from the saved set: another one than now when `fresh`, else only
    /// when there is none yet or the one shown is gone.
    fn pick_home_bg(&mut self, fresh: bool) {
        if self.jf.is_none() {
            return;
        }
        let pool = jellyfin::backdrops(&self.profile_root);
        let current = self.home_bg.as_ref().map(|b| b.path.clone());
        let keep = current.as_ref().is_some_and(|c| pool.iter().any(|b| b.path == *c));
        if pool.is_empty() || (keep && !fresh) {
            self.home_bg = self.home_bg.take().filter(|b| pool.iter().any(|p| p.path == b.path));
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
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

    /// Home shows a featured movie or series (its backdrop, title and description) while the focused card has
    /// no picture of its own, as Android TV does.
    fn featured(&self, focus: Option<(usize, usize)>) -> Option<&jellyfin::Backdrop> {
        let own = focus.is_some_and(|(r, c)| self.rows[r].items[c].bg.is_some());
        self.home_bg.as_ref().filter(|b| !own && !b.title.is_empty())
    }

    pub fn busy(&self) -> bool {
        self.bg_pending
            || self.jf_pending
            || self.yt_pending
            || self.px_pending
            || self.lmp_pending
            || self.tv_pending
            || self.rm_rx.is_some()
            || self.tv_info_rx.is_some()
            || self.detail.as_ref().is_some_and(|d| d.busy())
            || self.discovery.as_ref().is_some_and(discover::Discovery::busy)
            || self.discovery_link.is_some()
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

    /// The app that opens Plex items: the one chosen in Settings, else PlxNative, else any Plex app that is installed.
    fn plex_app(&self) -> String {
        if let Some(id) = &self.prefs.plex_app {
            return id.clone();
        }
        self.all_apps()
            .map(|i| i.id.as_str())
            .find(|id| *id == plex::DEFAULT_APP)
            .or_else(|| self.all_apps().map(|i| i.id.as_str()).find(|id| id.contains("plex")))
            .unwrap_or(plex::DEFAULT_APP)
            .into()
    }

    /// Every installed app, hidden or not.
    fn all_apps(&self) -> impl Iterator<Item = &Item> {
        self.rows[APPS]
            .items
            .iter()
            .chain(&self.rows[PINNED].items)
            .chain(&self.pool)
            .filter(|i| i.kind == Kind::App)
    }

    fn settings_cats(&self) -> Vec<Category> {
        let text = |t: &str| Value::Text(t.to_string());
        let entry = |act, title: &str, desc: &str, value| Entry {
            act,
            title: title.into(),
            desc: desc.into(),
            value,
        };
        use crate::icons::Icon;
        let category = |name: &str, icon, entries| Category {
            name: name.into(),
            icon,
            entries,
        };
        let device_sections = [
            (
                "Общее медиа",
                Icon::Server,
                "Аккаунт YouTube, ТВ-каналы и программа передач.",
            ),
            ("Автозапуск", Icon::Power, "Запускать ли лаунчер вместе с телевизором."),
            (
                "Реклама и приватность",
                Icon::Lock,
                "Блокировка рекламы, трекинга и телеметрии LG.",
            ),
            (
                "Настройка ресивера",
                Icon::Audio,
                "Поддержка eARC для звука без потерь.",
            ),
            (
                "Диагностика",
                Icon::Info,
                "Версии ТВ и лаунчера, время обновления библиотек.",
            ),
        ];
        if self.editing.is_none() && self.device_settings.is_none() {
            return vec![
                category("Профили", Icon::Person, self.profile_entries()),
                category(
                    "Этот ТВ",
                    Icon::Tv,
                    device_sections
                        .iter()
                        .enumerate()
                        .map(|(i, (name, _, desc))| entry(Act::ThisTv(i), name, desc, text("Открыть")))
                        .collect(),
                ),
            ];
        }
        let id = self.jf_app();
        let app = self
            .all_apps()
            .find(|i| i.id == id)
            .map_or_else(|| format!("{id} (не установлено)"), |i| i.title.clone());
        let jellyfin = vec![
            entry(
                Act::Jellyfin,
                "Аккаунт Jellyfin",
                if self.kid() {
                    "Используйте ограниченный аккаунт Jellyfin. Скрытие вкладок не ограничивает доступ."
                } else {
                    "Библиотеки и «Продолжить просмотр» из Jellyfin."
                },
                match &self.jf {
                    Some(jf) => text(&jf.cfg.user),
                    None => text("Войти"),
                },
            ),
            entry(
                Act::JfApp,
                "Приложение Jellyfin",
                "Открывать фильмы Jellyfin в этом приложении (например, Litefin или Native Jelly).",
                text(&app),
            ),
            entry(
                Act::Watching(WATCH),
                "Продолжить в Jellyfin",
                "Показывать недосмотренные фильмы и сериалы Jellyfin на главной.",
                Value::Switch(!self.row_off(WATCH)),
            ),
        ];
        let yt_app = self.yt_app();
        let yt_title = self
            .all_apps()
            .find(|i| i.id == yt_app)
            .map_or_else(|| format!("{yt_app} (не установлено)"), |i| i.title.clone());
        let youtube = vec![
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
                "Открывать видео и поиск YouTube в этом приложении.",
                text(&yt_title),
            ),
        ];
        let lampa_app = self.lampa_app();
        let lampa_title = self
            .all_apps()
            .find(|i| i.id == lampa_app)
            .map_or_else(|| format!("{lampa_app} (не установлено)"), |i| i.title.clone());
        let lampa = vec![
            entry(
                Act::Lampa,
                "Lampa (CUB)",
                "Синхронизация закладок, «Смотрю» и истории из аккаунта CUB.",
                match &self.lmp {
                    Some(l) => text(&l.cfg.display_name()),
                    None => text("Войти"),
                },
            ),
            entry(
                Act::LampaApp,
                "Приложение Lampa",
                "Открывать карточки фильмов и сериалов Lampa в этом приложении.",
                text(&lampa_title),
            ),
            entry(
                Act::Watching(LAMPA),
                "Продолжить в Lampa",
                "Показывать недавние фильмы и сериалы Lampa на главной.",
                Value::Switch(!self.row_off(LAMPA)),
            ),
        ];
        let plex_app = self.plex_app();
        let plex_title = self
            .all_apps()
            .find(|i| i.id == plex_app)
            .map_or_else(|| format!("{plex_app} (не установлено)"), |i| i.title.clone());
        let plex = vec![
            entry(
                Act::Plex,
                "Аккаунт Plex",
                if self.kid() {
                    "Используйте ограниченный аккаунт Plex. Скрытие вкладок не ограничивает доступ."
                } else {
                    "Библиотеки и «Продолжить просмотр» из Plex."
                },
                match &self.px {
                    Some(px) => text(&px.cfg.user),
                    None => text("Войти"),
                },
            ),
            entry(
                Act::PlexApp,
                "Приложение Plex",
                "PlxNative открывает сразу нужный фильм; остальные приложения — просто запускаются.",
                text(&plex_title),
            ),
            entry(
                Act::Watching(PLEX),
                "Продолжить в Plex",
                "Показывать недосмотренные фильмы и сериалы Plex на главной.",
                Value::Switch(!self.row_off(PLEX)),
            ),
        ];
        let direct = DIRECT_MODES
            .iter()
            .find(|m| m.0 == self.prefs.direct)
            .map_or(DIRECT_MODES[0].1, |m| m.1);
        let quality = match self.prefs.max_mbps {
            0 => "Максимум".to_string(),
            m => format!("{m} Мбит/с"),
        };
        let player = vec![
            entry(
                Act::JfPlayer,
                "Встроенный плеер",
                "Воспроизводить фильмы Jellyfin и Plex встроенным плеером лаунчера.",
                Value::Switch(self.prefs.jf_player),
            ),
            entry(
                Act::Direct,
                "Прямое воспроизведение",
                "Авто — напрямую, если ТВ поддерживает. Выкл. — всегда конвертировать на сервере. Принудительно — только напрямую.",
                text(direct),
            ),
            entry(
                Act::Quality,
                "Качество потока",
                "Лимит битрейта при конвертации на сервере. Не ограничивает прямое воспроизведение.",
                text(&quality),
            ),
            entry(
                Act::NextEp,
                "Следующая серия",
                "Обратный отсчёт — при начале титров. После титров — в конце. Выкл. — остановить.",
                text(NEXT_MODES.iter().find(|m| m.0 == self.prefs.next_ep).map_or(NEXT_MODES[0].1, |m| m.1)),
            ),
        ];
        let language = |code: &str, none: &str| match code {
            "" => none.to_string(),
            c => crate::lang::name(c),
        };
        let sub_mode = SUB_MODES
            .iter()
            .find(|m| m.0 == self.prefs.sub_mode)
            .map_or(SUB_MODES[0].1, |m| m.1);
        let audio = vec![
            entry(
                Act::AudioLang,
                "Язык аудио",
                "Предпочитаемая звуковая дорожка, если она есть в файле.",
                text(&language(&self.prefs.audio_lang, "Выбор сервера")),
            ),
            entry(
                Act::SubMode,
                "Субтитры",
                "Когда включать субтитры. «Только на иностр. аудио» — если язык аудио отличается.",
                text(sub_mode),
            ),
            entry(
                Act::SubLang,
                "Язык субтитров",
                "Предпочитаемый язык субтитров при автоматическом включении.",
                text(&language(&self.prefs.sub_lang, "Как у аудио")),
            ),
            entry(
                Act::Lossless,
                "Звук без потерь (eARC)",
                "Передавать DTS и DTS-HD MA без перекодирования. Для TrueHD/Atmos см. «Настройка ресивера».",
                Value::Switch(self.prefs.lossless),
            ),
        ];
        let receiver = {
            let state = match self.hbr.as_deref() {
                _ if self.hbr_rx.is_some() => "Выполняется…",
                Some(s) if s.contains("not installed") => "Не установлен",
                Some(s) if s.contains("active") && !s.contains("not active") => "Установлен",
                Some(s) if s.contains("not active") => "Перезагрузите ТВ",
                Some(s) if s.contains("REFUSED") => "Отклонено",
                _ => "Неизвестно",
            };
            vec![entry(
                Act::Hbr,
                "Atmos, TrueHD и DTS:X (root)",
                "Модуль ядра для 8-канального eARC (TrueHD, Atmos, DTS:X). Проверен только на LG C1 (03.53.45).",
                text(state),
            )]
        };
        let host = |url: &str| {
            let rest = url.split_once("://").map_or(url, |(_, r)| r);
            rest.split(['/', '?']).next().unwrap_or(rest).to_string()
        };
        let tv_cfg = self.tv.as_ref().map(|t| &t.cfg);
        let tv = vec![
            entry(
                Act::TvSource,
                "Каналы",
                "Ваш плейлист M3U или аккаунт Xtream Codes (появится вкладка «ТВ»).",
                text(&match tv_cfg.map(|c| &c.source) {
                    Some(iptv::Source::M3u(url)) => jellyfin::clip(&host(url), 18),
                    Some(iptv::Source::Xtream { server, .. }) => jellyfin::clip(&host(server), 18),
                    None => "Настроить".into(),
                }),
            ),
            entry(
                Act::TvGuide,
                "Программа (EPG)",
                "Адрес XMLTV-телегида, если плейлист не содержит собственный.",
                text(&match tv_cfg.and_then(|c| c.guide.as_deref()) {
                    Some(url) => jellyfin::clip(&host(url), 18),
                    None => "Авто".into(),
                }),
            ),
        ];
        let describe = |key: &str| match key {
            "ads" => "Отключает рекламу на экране LG и серверы показа.",
            "tracking" => "Запрещает отслеживание просматриваемого контента.",
            "logs" => "Останавливает диагностическую и аналитическую телеметрию LG.",
            _ => "Отключает рекомендации и промо-баннеры LG.",
        };
        let privacy = DEBLOAT
            .iter()
            .map(|(key, title)| {
                let on = self.prefs.debloat.iter().any(|g| g == key);
                entry(Act::Debloat(key), title, describe(key), Value::Switch(on))
            })
            .collect();
        let startup = vec![entry(
            Act::Boot,
            "Запускать вместо Главной LG",
            "Открывать этот лаунчер при каждом включении ТВ. При сбоях вернётся стандартный экран LG.",
            Value::Switch(boot_on(&self.luna.root)),
        )];
        let tabs = self
            .all_tabs()
            .into_iter()
            .enumerate()
            .map(|(i, (key, name, on))| {
                let kind = self
                    .libs
                    .iter()
                    .find(|l| l.views.iter().any(|v| v.id == key))
                    .map(|l| l.kind);
                let what = match (key.as_str(), kind) {
                    ("", _) => "Приложения и строки «Продолжить просмотр». Главная откроется, если все вкладки скрыты.",
                    ("tv", _) => "Эфирное и IPTV-телевидение.",
                    (crate::discovery::TAB, _) => "Рекомендации и запросы из Seerr.",
                    (_, Some(LibKind::Plex)) => "Библиотека на сервере Plex.",
                    (_, Some(LibKind::Lampa)) => "Закладки и история из Lampa (CUB).",
                    _ => "Библиотека на сервере Jellyfin.",
                };
                let desc = format!("{what} OK — вкл./выкл. · Вправо — опции.");
                entry(Act::Tab(i), &name, &desc, Value::Switch(on))
            })
            .collect::<Vec<_>>();
        let Some(i) = self.editing else {
            let info = |i: usize| self.tv_info.as_ref().map_or("Чтение…", |info| info[i].as_str());
            let refresh = |signed_in: bool, source| {
                if !signed_in {
                    text("Не выполнен вход")
                } else {
                    Value::Text(
                        library::last_refresh(&self.profile_root, source)
                            .and_then(local_date)
                            .unwrap_or_else(|| "Пока не обновлялось".into()),
                    )
                }
            };
            let diagnostics = vec![
                entry(
                    Act::None,
                    "Лаунчер",
                    "Установленная версия tvlauncher.",
                    text(env!("CARGO_PKG_VERSION")),
                ),
                entry(Act::None, "Модель ТВ", "Модель по данным webOS.", text(info(0))),
                entry(Act::None, "Прошивка", "Версия ПО телевизора.", text(info(1))),
                entry(
                    Act::None,
                    "Библиотеки Jellyfin",
                    "Последнее обновление для этого профиля (время ТВ).",
                    refresh(self.jf.is_some(), library::JELLYFIN),
                ),
                entry(
                    Act::None,
                    "Библиотеки Plex",
                    "Последнее обновление для этого профиля (время ТВ).",
                    refresh(self.px.is_some(), library::PLEX),
                ),
                entry(
                    Act::None,
                    "Библиотека Lampa",
                    "Последнее обновление закладок CUB для этого профиля (время ТВ).",
                    refresh(self.lmp.is_some(), library::LAMPA),
                ),
            ];
            return device_sections
                .into_iter()
                .zip([
                    youtube.into_iter().chain(tv).collect(),
                    startup,
                    privacy,
                    receiver,
                    diagnostics,
                ])
                .map(|((name, icon, _), rows)| category(name, icon, rows))
                .collect();
        };
        let kid = self.kid();
        let (mut accounts, rows): (Vec<_>, Vec<_>) = jellyfin
            .into_iter()
            .chain(plex)
            .chain(lampa)
            .filter(|e| !kid || !matches!(e.act, Act::JfApp | Act::PlexApp | Act::LampaApp | Act::YtApp))
            .partition(|e| !matches!(e.act, Act::Watching(_)));
        if !kid {
            accounts.extend(self.discovery_entries());
        }
        let mut playback: Vec<_> = player
            .into_iter()
            .filter(|e| !kid || e.act != Act::JfPlayer)
            .chain(audio)
            .collect();
        if !kid {
            playback.push(entry(
                Act::RecapSearch,
                "Поиск пересказов в YouTube",
                "Если у сезона нет локального пересказа, искать его в приложении YouTube.",
                Value::Switch(self.profiles[i].allows_recap_search()),
            ));
        }
        let mut home: Vec<_> = tabs.into_iter().chain(rows).collect();
        if !kid {
            let name = crate::lang::name(&self.prefs.lib_lang);
            home.push(entry(
                Act::LibLang,
                "Язык библиотеки",
                "Перевод названий и описаний через связанный аккаунт Seerr.",
                text(if name.is_empty() {
                    "Выбор сервера"
                } else {
                    &name
                }),
            ));
        }
        let mut cats = vec![
            category("Профиль", Icon::Person, self.identity_entries(i)),
            category("Аккаунты медиа", Icon::Server, accounts),
            category("Главная и вкладки", Icon::Tabs, home),
            category("Воспроизведение", Icon::Play, playback),
        ];
        if kid {
            cats.push(category(
                "Разрешённые приложения",
                Icon::Lock,
                self.allowed_app_entries(i),
            ));
        }
        cats
    }

    fn show_settings(&mut self) {
        let (title, scope, avatar) = if let Some(i) = self.editing {
            let profile = &self.profiles[i];
            (
                profile.name.as_str(),
                format!("Настройки  /  Профили  /  {}", profile.role.display_label()),
                Some(profile.avatar),
            )
        } else if self.device_settings.is_some() {
            ("Этот ТВ", "Настройки  /  Общие для телевизора".into(), None)
        } else {
            ("Настройки", "Выберите раздел".into(), None)
        };
        let focus = match &self.mode {
            Mode::Settings(p) => (p.cat, p.row, p.pane),
            _ => self.last_settings,
        };
        let page = Page::new(&self.g, (title, &scope, avatar), self.settings_cats(), focus);
        self.settings_context = if self.editing.is_some() {
            self.g.text(self.g.f_label, &format!("Профиль: {title}"), 0)
        } else if self.device_settings.is_some() {
            self.g.text(self.g.f_label, "Этот ТВ", 0)
        } else {
            None
        };
        self.in_settings = true;
        self.mode = Mode::Settings(Box::new(page));
    }

    fn load_hbr(&mut self) {
        self.hbr = self.luna.root.is_empty().then(data::hbr_status);
    }

    fn open_settings(&mut self) {
        if !self.manager() {
            return;
        }
        self.device_settings = None;
        self.last_settings = (0, 0, false);
        self.show_settings();
    }

    /// A dialog is done: back to the settings page it was opened from, else to Home.
    fn close_dialog(&mut self) {
        self.discovery_link = None;
        if self.active.is_none() {
            self.choose_profile(0, "");
        } else if self.in_settings {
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
                let (refresh, res) = jellyfin::spawn(self.profile_root.clone(), cfg.clone(), self.wake);
                self.jf_pending = refresh.send(()).is_ok();
                self.jf = Some(Jelly { cfg, refresh, res });
                self.start_lib(LibKind::Jellyfin);
            }
            Signed::Youtube => {
                if let Some(cfg) = youtube::Config::load(&self.luna.root) {
                    self.start_youtube(cfg, true);
                }
            }
            Signed::Plex => {
                if let Some(cfg) = plex::Config::load(&self.profile_root) {
                    self.start_plex(cfg);
                }
            }
            Signed::Lampa => {
                if let Some(cfg) = lampa::Config::load(&self.profile_root) {
                    self.start_lampa(cfg, true);
                }
            }
        }
        self.close_dialog();
    }

    fn start_plex(&mut self, cfg: plex::Config) {
        let (refresh, res) = plex::spawn(self.profile_root.clone(), cfg.clone(), self.wake);
        self.px_pending = refresh.send(()).is_ok();
        self.px = Some(Px { cfg, refresh, res });
        self.start_lib(LibKind::Plex);
    }

    fn sign_out_plex(&mut self) {
        self.px = None;
        self.libs.retain(|l| l.kind != LibKind::Plex);
        plex::sign_out(&self.profile_root);
        self.px_pending = false;
        self.rows[PLEX].items.clear();
        self.refocus(None, self.rows[self.cur_row].col);
    }

    fn refresh_plex(&mut self) {
        if let Some(px) = &self.px {
            self.px_pending = px.refresh.send(()).is_ok();
        }
        for lib in self.libs.iter().filter(|l| l.kind == LibKind::Plex) {
            let _ = lib.refresh.send(false);
        }
    }

    fn start_lampa(&mut self, cfg: lampa::Config, force: bool) {
        let (refresh, res) = lampa::spawn(self.profile_root.clone(), cfg.clone(), self.wake);
        self.lmp_pending = refresh.send(force).is_ok();
        self.lmp = Some(Lmp { cfg, refresh, res });
        self.start_lib(LibKind::Lampa);
    }

    fn sign_out_lampa(&mut self) {
        self.lmp = None;
        self.libs.retain(|l| l.kind != LibKind::Lampa);
        lampa::sign_out(&self.profile_root);
        self.lmp_pending = false;
        self.rows[LAMPA].items.clear();
        self.refocus(None, self.rows[self.cur_row].col);
    }

    fn refresh_lampa(&mut self, force: bool) {
        if let Some(lmp) = &self.lmp {
            self.lmp_pending = lmp.refresh.send(force).is_ok();
        }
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

    /// Asks for the feed now, or unless the saved one is young (`force` false).
    fn refresh_youtube(&mut self, force: bool) {
        if let Some(yt) = &self.yt {
            self.yt_pending = yt.refresh.send(force).is_ok();
        }
    }

    /// Shows the cached libraries of Jellyfin, Plex or Lampa at once and asks for new lists when they are old.
    fn start_lib(&mut self, kind: LibKind) {
        let root = self.profile_root.clone();
        let (src, (refresh, res)) = match (kind, &self.jf, &self.px, &self.lmp) {
            (LibKind::Jellyfin, Some(jf), _, _) => {
                let (r, cfg) = (root.clone(), jf.cfg.clone());
                let src = library::Source::Jellyfin(cfg.server.clone());
                let thread = library::spawn(move |f, s| library::refresh(&r, &cfg, f, s), self.wake);
                (src, thread)
            }
            (LibKind::Plex, _, Some(px), _) => {
                let (r, cfg) = (root.clone(), px.cfg.clone());
                let thread = library::spawn(move |f, s| plex::libraries(&r, &cfg, f, s), self.wake);
                (library::Source::None, thread)
            }
            (LibKind::Lampa, _, _, Some(lmp)) => {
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
                let src = if kind == LibKind::Plex {
                    v.src.clone()
                } else {
                    src.clone()
                };
                (v.id.clone(), library::Page::new(&self.g, pre, src, titles, by_name))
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
        });
    }

    /// The library tab shown, if one is.
    fn lib_page(&self) -> Option<&library::Page> {
        self.libs.iter().find_map(|l| l.pages.get(&self.tab))
    }

    fn lib_page_mut(&mut self) -> Option<&mut library::Page> {
        let tab = &self.tab;
        self.libs.iter_mut().find_map(|l| l.pages.get_mut(tab))
    }

    /// A library's titles arrived, or the sort changed: its page is made again, with the focus kept. `src` None
    /// keeps where the page's pictures come from.
    fn set_titles(&mut self, lib: usize, view: &str, titles: Vec<library::Title>, src: Option<library::Source>) {
        let by_name = self.prefs.lib_sort != "added";
        let lib = &mut self.libs[lib];
        let old = lib.pages.get(view);
        let src = src
            .or_else(|| old.map(library::Page::source))
            .unwrap_or(library::Source::None);
        let pre = lib.kind.pre();
        let mut page = library::Page::new(&self.g, pre, src, titles, by_name);
        if let Some(old) = old {
            page.keep(old);
        }
        lib.pages.insert(view.to_string(), page);
        lib.asked.clear();
        if let Some(s) = &mut self.search {
            s.invalidate();
        }
        if self.tab == crate::discovery::TAB || self.discovery.as_ref().is_some_and(discover::Discovery::related_open) {
            self.filter_discovery();
        }
    }

    /// How a title page of library `view` reaches its server.
    fn backend(&self, lib: &Lib, view: &str, src: &library::Source) -> Option<detail::Backend> {
        match (src, &self.px, &self.jf) {
            (library::Source::Plex { base, token }, Some(px), _) => {
                let server = lib.views.iter().find(|v| v.id == view).map(|v| v.server.clone());
                Some(detail::Backend::Plex(
                    px.cfg.conn(base, token),
                    server.unwrap_or_default(),
                ))
            }
            (library::Source::Jellyfin(_), _, Some(jf)) => Some(detail::Backend::Jellyfin(jf.cfg.clone())),
            _ => None,
        }
    }

    /// Opens the focused title's page, or its page in the media app when films do not play in the launcher.
    fn open_title(&mut self) {
        let Some(lib) = self.libs.iter().find(|l| l.pages.contains_key(&self.tab)) else {
            return;
        };
        if lib.kind == LibKind::Lampa || !self.builtin_player() {
            return self.open_in_app();
        }
        let page = &lib.pages[&self.tab];
        let Some(t) = page.title().cloned() else { return };
        let src = page.source();
        let Some(backend) = self.backend(lib, &self.tab, &src) else {
            return self.open_in_app();
        };
        let pre = lib.kind.pre();
        self.show_detail_page(backend, t, pre, src);
    }

    fn open_watch(&mut self, key: &str) -> bool {
        let Some(item) = self.rows.iter().flat_map(|r| &r.items).find(|it| it.key == key) else {
            return false;
        };
        let (id, backend, pre, src) = if let (Some(id), Some(jf)) = (key.strip_prefix("jf:"), &self.jf) {
            (
                id,
                detail::Backend::Jellyfin(jf.cfg.clone()),
                library::JELLYFIN,
                library::Source::Jellyfin(jf.cfg.server.clone()),
            )
        } else if let (Some((server, id)), Some(px)) =
            (key.strip_prefix("plex:").and_then(|k| k.split_once(':')), &self.px)
        {
            (
                id,
                detail::Backend::PlexAccount(px.cfg.clone(), server.into()),
                library::PLEX,
                library::Source::None,
            )
        } else {
            return false;
        };
        let title = library::Title::from_watch(id, item);
        self.show_detail_page(backend, title, pre, src);
        true
    }

    fn show_detail_page(
        &mut self,
        backend: detail::Backend,
        title: library::Title,
        pre: &'static str,
        src: library::Source,
    ) {
        let mut page = detail::Page::new(backend, title, pre, src, self.wake, self.profile_root.clone());
        page.allow_recap_search = self.allows_recap_search();
        if let Some(d) = &mut self.discovery {
            d.clear_note();
            page.enable_discovery(d.has_seerr(), d.has_watcharr());
            d.refresh_history();
        }
        self.detail = Some(Box::new(page));
        if let Some(lib) = self.libs.iter_mut().find(|l| l.pages.contains_key(&self.tab)) {
            lib.asked.clear();
        }
        self.animating = true;
    }

    /// The page of the film or series `id` (Info → *Go to series* in the player), when a library tab has the title.
    fn go_to_page(&mut self, id: &str) {
        if self.detail.as_ref().is_some_and(|d| d.id() == id) {
            return;
        }
        let tabs = self.tabs();
        let origin = self.libs.iter().find_map(|l| {
            l.views
                .iter()
                .find(|v| v.id == self.tab)
                .map(|v| (l.kind, v.server.clone()))
        });
        let tab = self.libs.iter_mut().find_map(|l| {
            l.views.iter().find_map(|v| {
                if !tabs.iter().any(|(key, _)| *key == v.id)
                    || origin
                        .as_ref()
                        .is_some_and(|(kind, server)| *kind != l.kind || *server != v.server)
                {
                    return None;
                }
                l.pages.get_mut(&v.id)?.focus_id(id).then(|| v.id.clone())
            })
        });
        let Some(tab) = tab else {
            return log(&format!("player: no library tab has {id}"));
        };
        (self.tab, self.tabs_f, self.cog, self.profile_f) = (tab, false, false, false);
        self.mode = Mode::Browse;
        self.open_title();
    }

    /// What a title's page asked for.
    fn detail_act(&mut self, a: detail::Act) {
        match a {
            detail::Act::Discover => self.more_like(),
            detail::Act::Track => self.discover_track(),
            detail::Act::Clip(clip, parent) => self.play_clip(clip, &parent),
            detail::Act::FindRecap if self.allows_recap_search() => {
                if let Some((page, query)) = self.detail.as_ref().and_then(|d| Some((d, d.recap_search_query()?))) {
                    self.luna
                        .launch(&youtube::search_item(page.watch_key(), &query, &self.yt_app()));
                }
            }
            detail::Act::FindRecap => {}
            detail::Act::Play(spec) => {
                let watch = self.detail_watch_key();
                if self.film(&spec) {
                    if let Some(key) = watch {
                        self.launch_watch(&key);
                    } else {
                        self.open_in_app();
                    }
                }
                if let Some(d) = &mut self.detail {
                    d.reload();
                }
            }
            detail::Act::Open(id) => {
                let from = self
                    .detail_watch_key()
                    .or_else(|| self.detail.as_ref().map(|d| d.id().to_string()));
                self.go_to_page(&id);
                if self.detail.as_ref().is_some_and(|d| d.id() == id) {
                    self.detail_back.extend(from);
                }
            }
            detail::Act::Mark(id, played) => {
                if let Some(d) = &mut self.detail {
                    detail::mark(d.backend.clone(), id.clone(), played);
                    d.marked(&id, played);
                }
            }
        }
        self.animating = true;
    }

    fn detail_watch_key(&self) -> Option<String> {
        self.detail
            .as_ref()
            .filter(|_| self.tab.is_empty())
            .map(|d| d.watch_key())
    }

    fn launch_watch(&self, key: &str) {
        if let Some(item) = self
            .rows
            .iter()
            .flat_map(|r| &r.items)
            .find(|it| it.key == key && self.can_launch(it))
        {
            self.luna.launch(item);
        }
    }

    /// Opens the focused title in the Jellyfin or Plex app (Native Jelly and PlxNative show its page).
    fn open_in_app(&mut self) {
        if self.kid() || self.active.is_none() || self.editing.is_some() {
            return;
        }
        let Some(lib) = self.libs.iter().find(|l| l.pages.contains_key(&self.tab)) else {
            return;
        };
        let Some(t) = lib.pages[&self.tab].title() else { return };
        match lib.kind {
            LibKind::Plex => {
                let tile = plex::Tile {
                    server: lib
                        .views
                        .iter()
                        .find(|v| v.id == self.tab)
                        .map(|v| v.server.clone())
                        .unwrap_or_default(),
                    rating_key: t.id.clone(),
                    title: t.name.clone(),
                    sub: String::new(),
                    progress: 0.0,
                    card: None,
                    bg: None,
                };
                let item = tile.item(&self.plex_app());
                if !(self.prefs.jf_player && !self.film(&item.key)) {
                    self.luna.launch(&item);
                }
            }
            LibKind::Lampa => {
                let card = t.lampa_card.clone().unwrap_or_else(
                    || serde_json::json!({ "id": t.id, "title": t.name, "method": "movie", "source": "tmdb" }),
                );
                let item = lampa::card_item(&self.lampa_app(), &card, &t.id, &t.name);
                self.luna.launch(&item);
            }
            LibKind::Jellyfin => {
                if let Some(item) = self.jf_item(&t.id, &t.name) {
                    if !(self.prefs.jf_player && !self.film(&t.id.clone())) {
                        self.luna.launch(&item);
                    }
                }
            }
        }
    }

    /// The title's page in the Jellyfin app.
    fn jf_item(&self, id: &str, name: &str) -> Option<Item> {
        let jf = self.jf.as_ref()?;
        let mut it = Item::new(format!("jf:{id}"), self.jf_app(), Kind::Watch, Some(name.to_string()));
        it.params = Some(serde_json::json!({ "itemId": id, "userId": jf.cfg.user_id, "serverId": jf.cfg.server_id }));
        Some(it)
    }

    fn play_clip(&mut self, clip: crate::film::Clip, parent: &str) {
        if self.active.is_none() || self.editing.is_some() {
            return;
        }
        let spec = clip.spec(parent);
        if !self.luna.root.is_empty() {
            log(&format!("play: {spec}"));
            return;
        }
        let code = crate::player::run_child(self.win, self.wake, &["--film", &spec], &self.profile_root, false);
        if code.is_some_and(|status| status != 0) {
            self.show_menu("Не удалось воспроизвести ролик", vec![(Opt::Close, "ОК".into())], 0);
        }
    }

    /// Plays a Jellyfin or Plex title in the launcher's own player (a process of its own, see `player::run_child`).
    /// `spec` is a Jellyfin item id or `plex:<server>:<rating key>`. What it cannot play (a collection) or cannot
    /// start is left to the caller: this gives true then, and the caller opens the title in the media app.
    fn film(&mut self, spec: &str) -> bool {
        if self.active.is_none() || self.editing.is_some() {
            return false;
        }
        if !self.luna.root.is_empty() {
            log("play: the simulator has no player");
            return true;
        }
        let code = crate::player::run_child(
            self.win,
            self.wake,
            &["--film", spec],
            &self.profile_root,
            self.manager(),
        );
        let not_played = code.is_some_and(|c| c == 1 || c == i32::from(crate::film::ELSEWHERE));
        self.prefs.look = Prefs::load(&self.profile_root).look;
        if let Ok(id) = std::fs::read_to_string(crate::player::PAGE) {
            let _ = std::fs::remove_file(crate::player::PAGE);
            self.go_to_page(id.trim());
        }
        // What was watched moves up in Continue watching and in the libraries.
        self.refresh_jellyfin();
        self.refresh_plex();
        for lib in self.libs.iter().filter(|l| l.kind == LibKind::Jellyfin) {
            let _ = lib.refresh.send(true);
        }
        not_played
    }

    /// For testing without the remote: what `player::SPAWN` holds, `film:<item id>` or a stream address.
    pub fn spawn_file(&mut self) {
        let Ok(what) = std::fs::read_to_string(crate::player::SPAWN) else {
            return;
        };
        let _ = std::fs::remove_file(crate::player::SPAWN);
        if !self.manager() || self.editing.is_some() {
            return;
        }
        match what.trim().strip_prefix("film:") {
            Some(id) => drop(self.film(id)),
            None => drop(crate::player::run_child(
                self.win,
                self.wake,
                &["--player", what.trim()],
                "",
                false,
            )),
        }
        self.animating = true;
    }

    /// The available tabs in the user's order: (key, name, shown).
    fn all_tabs(&self) -> Vec<(String, String, bool)> {
        let mut v = vec![(String::new(), "Главная".to_string())];
        v.extend(
            self.libs
                .iter()
                .flat_map(|l| &l.views)
                .map(|v| (v.id.clone(), v.name.clone())),
        );
        if self.seerr_linked {
            v.push((crate::discovery::TAB.into(), "Обзор".into()));
        }
        if self.tv.is_some() {
            v.push(("tv".into(), "ТВ".into()));
        }
        for (k, name) in &mut v {
            if let Some(n) = self.prefs.tab_names.get(k) {
                name.clone_from(n);
            }
        }
        // A library that is new since the tabs were moved goes just before Live TV, which stays last.
        let pos = |k: &str| self.prefs.tabs.iter().position(|t| t == k);
        let new = pos("tv").unwrap_or(usize::MAX);
        v.sort_by_key(|(k, _)| match pos(k) {
            Some(i) => (true, i),
            None => (!k.is_empty(), new),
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

    fn on_tv(&self) -> bool {
        self.tab == "tv"
    }

    fn sign_out(&mut self) {
        self.libs.retain(|l| l.kind != LibKind::Jellyfin);
        if let Some(jf) = self.jf.take() {
            jellyfin::sign_out(&self.profile_root, &jf.cfg);
        }
        self.jf_pending = false;
        self.home_bg = None;
        self.rows[WATCH].items.clear();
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

    /// Position of row `r` among the rows that have cards.
    fn vpos(&self, r: usize) -> usize {
        self.rows[..r].iter().filter(|r| !r.items.is_empty()).count()
    }

    /// Puts the focus back on `key` after the rows changed, else keeps the column where it was.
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

    /// Start settled on the focus instead of sliding to it.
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

    fn load(&mut self) {
        if self.active.is_none() {
            return;
        }
        self.apply_launch_lists(data::launch_lists(&self.luna));
    }

    fn apply_launch_lists(&mut self, (mut apps, mut inputs): (Vec<Item>, Vec<Item>)) {
        if self.kid() && self.editing.is_none() {
            apps.retain(|app| self.can_launch(app));
            inputs.clear();
        }
        self.rows[APPS].items = apps;
        self.rows[PINNED].items.clear();
        self.pool.clear();
        self.rebuild_apps();
        self.rows[INPUTS].items = inputs;
        self.hero_key = None;
        self.refocus(None, self.rows[self.cur_row].col);
        for r in &mut self.rows {
            r.col = r.col.min(r.items.len().saturating_sub(1));
        }
        self.cur_row = if self.rows[self.cur_row].items.is_empty() {
            self.first_row()
        } else {
            self.cur_row
        };
        if self.luna.root.is_empty() {
            if let Ok(last) = std::fs::read_to_string(data::FOCUS_FILE) {
                self.refocus(Some(last), 0);
            }
        }
        self.settle();
        self.loaded_at = unsafe { SDL_GetTicks() };
        log(&format!(
            "{} watching, {} apps, {} inputs",
            self.rows[WATCH].items.len(),
            self.rows[APPS].items.len() + self.rows[PINNED].items.len() + self.pool.len(),
            self.rows[INPUTS].items.len()
        ));
    }

    /// Sorts the apps by the saved order, parks the hidden ones in the pool (or shows them dimmed) and adds the
    /// toggle card.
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

    fn apply_plex(&mut self, list: Vec<PlexTile>) {
        log(&format!("plex: {} items", list.len()));
        let app = self.plex_app();
        self.set_row(PLEX, list.iter().map(|t| t.item(&app)).collect());
    }

    fn apply_lampa(&mut self, list: Vec<LampaTile>) {
        log(&format!("lampa: {} items", list.len()));
        let app = self.lampa_app();
        self.set_row(LAMPA, list.iter().map(|t| t.item(&app)).collect());
    }

    fn load_cached_watching(&mut self, row: usize) {
        match row {
            WATCH if self.jf.is_some() => self.apply_watching(jellyfin::cached(&self.profile_root)),
            PLEX if self.px.is_some() => self.apply_plex(plex::cached(&self.profile_root)),
            LAMPA if self.lmp.is_some() => self.apply_lampa(lampa::cached(&self.profile_root)),
            _ => {}
        }
    }

    fn apply_youtube(&mut self, list: Vec<Tile>) {
        log(&format!("youtube: {} items", list.len()));
        let app = self.yt_app();
        self.set_row(YOUTUBE, list.iter().map(|t| t.item(&app)).collect());
    }

    /// Replaces a row of videos, keeping what is already drawn for the cards that stay. The first list takes the
    /// focus unless a key was pressed before it arrived, or the user just signed in.
    fn set_row(&mut self, r: usize, mut items: Vec<Item>) {
        if self.row_off(r) {
            items.clear();
        } else if matches!(r, WATCH | PLEX | LAMPA) {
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
        if first && nothing_above && (!self.touched || self.just_signed_in) {
            self.just_signed_in = false;
            self.cur_row = r;
            self.rows[r].col = 0;
        } else {
            self.refocus(key, col);
        }
    }

    /// A Continue watching row the user turned off in Settings.
    fn row_off(&self, r: usize) -> bool {
        let key = match r {
            WATCH => "jellyfin",
            PLEX => "plex",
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
        if self.active.is_none() {
            self.g.fill(
                BG,
                1.0,
                FRect {
                    x: 0.0,
                    y: 0.0,
                    w: W,
                    h: H,
                },
            );
            self.draw_dialog();
            self.animating = false;
            return;
        }
        self.discover_poll();
        if self.tab.is_empty()
            && self.detail.is_none()
            && self.ok_down.is_none()
            && matches!(self.mode, Mode::Browse)
            && self.next_snooze.is_some_and(|until| until <= unix_secs())
        {
            self.next_snooze = self.prefs.expire_snoozes(unix_secs());
            self.load_cached_watching(WATCH);
            self.load_cached_watching(PLEX);
        }
        self.poll_discovery_link();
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
        if let Some(Ok(line)) = self.hbr_rx.as_ref().map(|rx| rx.try_recv()) {
            self.hbr_rx = None;
            log(&format!("hbr: {line}"));
            self.load_hbr();
            if matches!(self.mode, Mode::Settings(_)) {
                self.show_settings();
            }
        }
        if self.rm_rx.as_ref().is_some_and(|rx| rx.try_recv().is_ok()) {
            self.rm_rx = None;
            self.load();
        }
        if let Some(Ok(info)) = self.tv_info_rx.as_ref().map(Receiver::try_recv) {
            self.tv_info = Some(info);
            self.tv_info_rx = None;
            if self.device_settings.is_some() && matches!(self.mode, Mode::Settings(_)) {
                self.show_settings();
            }
        }
        if let Some(rx) = &self.luna_rx {
            if let Ok(bytes) = rx.try_recv() {
                self.luna_rx = None;
                self.apply_launch_lists(data::lists_from_bytes(&bytes.0, &bytes.1));
                if self.editing.is_some() && matches!(self.mode, Mode::Settings(_)) {
                    self.show_settings();
                }
            }
        }
        while let Some(list) = self.px.as_ref().and_then(|p| p.res.try_recv().ok()) {
            self.px_pending = false;
            if let Some(list) = list {
                self.apply_plex(list);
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
        while let Some(got) = self.tv.as_ref().and_then(|t| t.res.try_recv().ok()) {
            match got {
                Got::Channels(list) => {
                    if let Some(tv) = &mut self.tv {
                        tv.list = list;
                    }
                    self.tv_note = None;
                    self.rebuild_tv();
                }
                Got::Guide(guide) => {
                    if let Some(tv) = &mut self.tv {
                        tv.guide = guide;
                        tv.page.forget();
                    }
                }
                Got::Failed(e) => {
                    self.tv_note = self
                        .g
                        .text(self.g.f_sub, &format!("Не удалось загрузить каналы: {e}"), 1100);
                }
                Got::Done => self.tv_pending = false,
            }
        }
        while let Some(tv) = &mut self.tv {
            let Ok(path) = tv.logo_res.try_recv() else { break };
            tv.page.logo_saved(&path);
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
                        settings_changed |= self.device_settings.is_some();
                    }
                    library::Got::Titles(view, titles, src) => {
                        // The server has just answered: a good time to save its title pages ahead of time.
                        if self.builtin_player() && self.editing.is_none() {
                            if let Some(b) = self.backend(&self.libs[i], &view, &src) {
                                let pre = self.libs[i].kind.pre();
                                let ids = titles.iter().map(|t| t.id.clone()).collect();
                                let _ = self.prefetch.send((b, pre, src.clone(), ids));
                            }
                        }
                        self.set_titles(i, &view, titles, Some(src))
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
            if self.detail.take().is_some() {
                self.return_to_search();
            }
            self.detail_back.clear();
        }
        match self.detail.as_mut().and_then(|d| d.poll(&self.g)) {
            Some(true) => {
                let watch = self.detail_watch_key();
                self.detail = None;
                self.detail_back.clear();
                if let Some(key) = watch {
                    self.launch_watch(&key);
                } else {
                    self.open_in_app();
                }
                if self.detail.is_none() {
                    self.return_to_search();
                }
            }
            Some(false) => {
                let libs = &self.libs;
                if let Some(d) = &mut self.detail {
                    d.keep_related(|id| {
                        libs.iter().any(|l| {
                            l.pages
                                .iter()
                                .any(|(key, p)| !self.prefs.tabs_off.contains(key) && p.has(id))
                        })
                    });
                }
            }
            None => {}
        }
        let tab = self.tab.clone();
        self.update_search();
        for lib in &mut self.libs {
            while let Ok(path) = lib.saved.try_recv() {
                if let Some(s) = &mut self.search {
                    s.saved(&path);
                }
                if let Some(p) = lib.pages.get_mut(&tab) {
                    p.saved(&path);
                }
                if let Some(d) = &mut self.detail {
                    d.saved(&path);
                }
            }
            if let Some(s) = self.search.as_ref().filter(|_| matches!(self.mode, Mode::Search)) {
                s.pictures(lib);
            } else if let Some(p) = lib.pages.get(&tab) {
                let asked = match &self.detail {
                    Some(d) => d.wanted_key(),
                    None => format!("{tab}/{}", p.title().map_or("", |t| t.id.as_str())),
                };
                if lib.asked != asked {
                    let _ = lib
                        .pics
                        .send(self.detail.as_ref().map_or_else(|| p.wanted(), |d| d.wanted()));
                    lib.asked = asked;
                }
            }
        }
        let focus = self.focused();
        if matches!(self.mode, Mode::Browse)
            && self.featured(focus).is_some()
            && unsafe { SDL_GetTicks() }.wrapping_sub(self.home_bg_at) >= FEATURED_MS
        {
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
            // The focused title's backdrop is on its way: the one shown stays until it is here.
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
        let mut anim = ease(&mut self.row_scroll, target, dt, 12.0);
        anim |= ease(&mut self.hero_a, 1.0, dt, 9.0);
        anim |= ease(&mut self.bg_a[0], 1.0, dt, 6.0);
        anim |= ease(&mut self.bg_a[1], 0.0, dt, 6.0);
        if self.bg_a[1] == 0.0 {
            self.bg[1] = None;
        }
        let fc = focus.map_or(BG, |(r, c)| self.rows[r].items[c].color);
        for (g, v) in self.glow.iter_mut().zip([fc.r, fc.g, fc.b]) {
            anim |= ease(g, f32::from(v), dt, 5.0);
        }
        anim |= ease(&mut self.cog_f, f32::from(self.cog), dt, 14.0);
        let target = f32::from(self.profile_f);
        let step = dt / 0.18;
        self.profile_expand += (target - self.profile_expand).clamp(-step, step);
        anim |= self.profile_expand != target;
        let top = self.top();
        if let Some(tv) = &mut self.tv {
            anim |= tv.page.animate(dt);
        }
        let active = !top && matches!(self.mode, Mode::Browse) && self.detail.is_none();
        if let Some(d) = &mut self.detail {
            d.away = top;
            anim |= d.animate(dt);
        }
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
        self.translate_focused_title();
        self.draw(focus);
    }

    fn draw(&mut self, focus: Option<(usize, usize)>) {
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
            self.draw_dialog();
            let g = &self.g;
            if let Some(t) = &self.settings_context {
                let w = t.w as f32 + 48.0;
                g.rounded(W - MARGIN - w, 50.0, w, 62.0, 31.0, PANEL, 1.0);
                g.put(Some(t), W - MARGIN - w + 24.0, 81.0 - t.h as f32 / 2.0, TEXT, 1.0);
            }
            return;
        }
        if let Mode::Picker(p) = &self.mode {
            return p.draw(g);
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
        let discovery_active = !self.top() && matches!(self.mode, Mode::Browse);
        if let Some(d) = self
            .discovery
            .as_mut()
            .filter(|d| self.tab == crate::discovery::TAB || d.related_open())
        {
            d.draw(g, discovery_active);
            if d.show_top() {
                self.draw_top();
            }
            return self.draw_dialog();
        }
        let glow = Color {
            r: self.glow[0] as u8,
            g: self.glow[1] as u8,
            b: self.glow[2] as u8,
            a: 255,
        };
        if self.on_tv() {
            return self.draw_tv();
        }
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
                g.tint(t, WHITE, self.bg_a[l]);
                g.copy(
                    t,
                    None,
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
        // A title's page shows the backdrop down to its buttons, and darkens the rest itself.
        if self.detail.is_none() {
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
        }
        g.tint(&g.vgrad, BG, 0.85);
        let top = FRect {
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
                &top,
                0.0,
                std::ptr::null(),
                FLIP_VERTICAL,
            )
        };

        let translation = |key| self.discovery.as_ref().and_then(|d| d.translation(key));
        if let Some(d) = &mut self.detail {
            let text = d.discover_title().and_then(|(key, _)| translation(key));
            d.set_translation(text);
            d.draw(g);
            if let Some(discovery) = &self.discovery {
                discovery.draw_note(g);
            }
            self.draw_top();
            return self.draw_dialog();
        }
        if let Some(p) = self.libs.iter_mut().find_map(|l| l.pages.get_mut(&self.tab)) {
            p.draw(g, |t| translation(crate::discovery::Key::library(t.key.as_deref()?)?));
            self.draw_top();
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
                // A long video title would run across the whole screen.
                let title: String = if it.title.chars().count() > 36 {
                    {
                        let cut: String = it.title.chars().take(35).collect();
                        cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a).to_string() + "…"
                    }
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

        self.draw_top();
        let g = &self.g;

        let focused_app = self.manager() && focus.is_some_and(|(r, c)| self.rows[r].items[c].kind == Kind::App);
        if self.kid() && self.rows.iter().all(|r| r.items.is_empty()) {
            g.put(self.empty_profile.as_ref(), MARGIN, 220.0, TEXT, 1.0);
        }
        // Rows differ in height, so their tops add up; the scroll position is a (fractional) row number.
        let mut tops = vec![];
        let mut at = 0.0;
        for r in (0..self.rows.len()).filter(|r| !self.rows[*r].items.is_empty()) {
            tops.push(at);
            at += row_height(r);
        }
        if tops.is_empty() {
            tops.push(0.0);
        }
        let i = (self.row_scroll.floor().max(0.0) as usize).min(tops.len().saturating_sub(1));
        let next = tops.get(i + 1).copied().unwrap_or(tops[i]);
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
                    let x = W - MARGIN - h.w as f32;
                    g.put(Some(h), x, ry, DIM, ra * row.active);
                }
            }
            let dim = 0.45 * (1.0 - row.active);
            // The focused card is drawn last, and one losing focus before it, so they overlap their neighbours.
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

    /// The clock, the cog and, once live TV is set up, the Home and TV tabs.
    fn draw_top(&mut self) {
        let tabs = self.tabs();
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
        let mut profile_width = 0.0;
        if let Some(i) = self.active.filter(|_| self.profiles.len() > 1) {
            const HEIGHT: f32 = 72.0;
            const AVATAR: f32 = 58.0;
            const NAME_X: f32 = 82.0;
            let name = self.profile_label.as_ref();
            profile_width = NAME_X + name.map_or(0.0, |t| t.w as f32) + 30.0;
            let t = self.profile_expand;
            let t = t * t * (3.0 - 2.0 * t);
            let width = HEIGHT + (profile_width - HEIGHT) * t;
            let border = 0.22 + 0.30 * t;
            g.rounded(MARGIN, cy - HEIGHT / 2.0, width, HEIGHT, HEIGHT / 2.0, WHITE, border);
            g.rounded(
                MARGIN + 2.0,
                cy - HEIGHT / 2.0 + 2.0,
                width - 4.0,
                HEIGHT - 4.0,
                HEIGHT / 2.0 - 2.0,
                BLACK,
                0.8,
            );
            avatars::draw(
                g,
                self.profiles[i].avatar,
                MARGIN + (HEIGHT - AVATAR) / 2.0,
                cy - AVATAR / 2.0,
                AVATAR,
            );
            if let Some(name) = name {
                let alpha = clamp((width - NAME_X - name.w as f32 - 12.0) / 18.0, 0.0, 1.0);
                if alpha > 0.0 {
                    g.put(Some(name), MARGIN + NAME_X, cy - name.h as f32 / 2.0, WHITE, alpha);
                }
            }
        }

        if self.manager() {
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
        }
        for (_, name) in &tabs {
            if !self.tab_tex.contains_key(name) {
                self.tab_tex
                    .insert(name.clone(), g.text(g.f_row, &jellyfin::clip(name, 28), 420));
            }
        }
        let texs: Vec<Option<&Tex>> = tabs.iter().map(|(_, n)| self.tab_tex[n].as_ref()).collect();
        let widths: Vec<f32> = texs.iter().map(|t| t.map_or(0.0, |t| t.w as f32) + 64.0).collect();
        let left = MARGIN + profile_width + 24.0;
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

    fn draw_tv(&mut self) {
        self.draw_top();
        let active = !self.top() && matches!(self.mode, Mode::Browse);
        if let Some(tv) = &mut self.tv {
            tv.page.draw(&self.g, &tv.list, &tv.guide, active);
        }
        self.g.put(self.tv_note.as_ref(), MARGIN, H - 80.0, YELLOW, 1.0);
        self.draw_dialog();
    }

    /// The menu, settings, prompt or sign-in over a tab other than Home.
    fn draw_dialog(&mut self) {
        let g = &self.g;
        match &self.mode {
            Mode::Picker(p) => p.draw(g),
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
        let mut n = self.cur_row as i32 + dy;
        while dy != 0 && n >= 0 && (n as usize) < self.rows.len() {
            if !self.rows[n as usize].items.is_empty() {
                self.cur_row = n as usize;
                break;
            }
            n += dy;
        }
        // Up from the top row reaches the tabs, or the cog when there are none.
        if dy < 0 && self.cur_row == self.first_row() {
            self.focus_top();
        }
    }

    /// The focus is on the bar at the top: the tabs or the cog.
    fn top(&self) -> bool {
        self.cog || self.tabs_f || self.profile_f || self.search_f
    }

    fn focus_top(&mut self) {
        self.tabs_f = true;
    }

    fn top_key(&mut self, dx: i32, dy: i32, ok: bool) {
        if self.profile_f {
            if ok {
                self.switch_profiles();
            } else if dy > 0 {
                self.profile_f = false;
            } else if dx > 0 {
                self.profile_f = false;
                self.search_f = true;
            }
            return;
        }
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
            } else if dx < 0 && self.profiles.len() > 1 {
                self.search_f = false;
                self.profile_f = true;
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
            if self.manager() {
                self.tabs_f = false;
                self.cog = true;
            }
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
            if let Some(d) = &mut self.discovery {
                d.clear_note();
            }
            if self.tab == crate::discovery::TAB {
                self.discover_refresh();
            }
            if let Some(lib) = self.libs.iter().find(|l| l.pages.contains_key(&self.tab)) {
                let _ = lib.refresh.send(false);
            }
        }
    }

    fn builtin_player(&self) -> bool {
        self.kid() || self.prefs.jf_player
    }

    fn activate(&mut self, r: usize, c: usize) {
        match self.rows[r].items[c].kind {
            Kind::Toggle => {
                self.show_hidden = !self.show_hidden;
                let (key, col) = (self.focused_key(), self.rows[APPS].col);
                self.rebuild_apps();
                self.refocus(key, col);
            }
            Kind::Watch
                if self.builtin_player()
                    && (self.rows[r].items[c].key.starts_with("jf:")
                        || self.rows[r].items[c].key.starts_with("plex:")) =>
            {
                let key = self.rows[r].items[c].key.clone();
                if !self.open_watch(&key) {
                    self.launch_watch(&key);
                }
            }
            _ if self.can_launch(&self.rows[r].items[c]) => self.luna.launch(&self.rows[r].items[c]),
            _ => {}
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
        if let Some(d) = &self.detail {
            if let Some((title, opts)) = d.options() {
                let list = opts.into_iter().map(|(label, a)| (Opt::Detail(a), label)).collect();
                self.show_menu(&title, list, 0);
            }
            return;
        }
        if !self.manager() {
            return;
        }
        if let Some(t) = self.lib_page().and_then(library::Page::title) {
            let name = t.name.clone();
            let sort = if self.prefs.lib_sort == "added" {
                (Opt::LibSort("name"), "Сортировать по названию".to_string())
            } else {
                (Opt::LibSort("added"), "Сортировать по дате добавления".to_string())
            };
            return self.show_menu(&name, vec![sort, (Opt::RefreshLib, "Обновить библиотеки".into())], 0);
        }
        if self.on_tv() {
            let Some(tv) = &self.tv else { return };
            let Some(i) = tv.page.channel() else { return };
            let (name, key) = (tv.list[i].name.clone(), tv.list[i].key());
            let mut list = vec![(Opt::TvDetails, "О передаче".to_string())];
            list.push(if self.prefs.tv_favs.contains(&key) {
                (Opt::Unfav(key), "Убрать из избранного".to_string())
            } else {
                (Opt::Fav(key), "Добавить в избранное".to_string())
            });
            return self.show_menu(&name, list, 0);
        }
        let Some((r, c)) = self.focused() else { return };
        let it = &self.rows[r].items[c];
        if matches!(r, WATCH | PLEX | LAMPA) {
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
        if !self.manager() {
            return;
        }
        self.remember_settings_focus();
        match act {
            Act::Profile(i) => return self.manage_profile(i),
            Act::AddProfile => return self.add_profile(),
            Act::ThisTv(section) => {
                self.device_settings = Some(section);
                self.load_hbr();
                if self.tv_info.is_none() && self.tv_info_rx.is_none() {
                    let (tx, rx) = channel();
                    self.tv_info_rx = Some(rx);
                    let (luna, wake) = (self.luna.clone(), self.wake);
                    std::thread::spawn(move || {
                        let _ = tx.send(luna.tv_info());
                        unsafe { SDL_PushEvent(&mut Event::new(wake)) };
                    });
                }
                self.last_settings = (section, 0, false);
                self.mode = Mode::Browse;
                return self.show_settings();
            }
            Act::None => return,
            Act::Discovery(service) => return self.discovery_account(service),
            _ => {}
        }
        if let Some(i) = self.editing {
            let option = match act {
                Act::ProfileName => Some(Opt::RenameProfile(i)),
                Act::ProfilePicture => Some(Opt::ProfilePicture(i)),
                Act::ProfilePin => Some(Opt::ProfilePin(i)),
                Act::RemovePin => Some(Opt::RemovePin(i)),
                Act::DeleteProfile => Some(Opt::ConfirmDeleteProfile(i)),
                Act::AllowedApp(n) => return self.toggle_allowed_app(i, n),
                Act::RecapSearch => return self.toggle_recap_search(i),
                _ => None,
            };
            if let Some(option) = option {
                return self.account_option(&option);
            }
        }
        if act == Act::Boot {
            set_boot(&self.luna.root, !boot_on(&self.luna.root));
            return self.show_settings();
        }
        if matches!(act, Act::AudioLang | Act::SubLang | Act::LibLang) {
            let (now, none, title, choice): (_, _, _, fn(&'static str) -> Opt) = match act {
                Act::AudioLang => (&self.prefs.audio_lang, "Выбор сервера", "Язык аудио", Opt::AudioLang),
                Act::SubLang => (&self.prefs.sub_lang, "Как у аудио", "Язык субтитров", Opt::SubLang),
                _ => (&self.prefs.lib_lang, "Выбор сервера", "Язык библиотеки", Opt::LibLang),
            };
            let mut list = vec![(None, none)];
            list.extend(crate::lang::LANGS.iter().map(|l| (Some(l.1), l.0)));
            let sel = list.iter().position(|l| l.0.unwrap_or("") == now).unwrap_or(0);
            let list = list
                .into_iter()
                .map(|(code, name)| {
                    let code = code.unwrap_or("");
                    let mark = if code == now { "   (текущее)" } else { "" };
                    (choice(code), format!("{name}{mark}"))
                })
                .collect();
            return self.show_menu(title, list, sel);
        }
        if act == Act::Direct {
            let sel = DIRECT_MODES.iter().position(|m| m.0 == self.prefs.direct).unwrap_or(0);
            let list = DIRECT_MODES
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    (
                        Opt::DirectMode(m.0),
                        format!("{}{}", m.1, if i == sel { "   (текущее)" } else { "" }),
                    )
                })
                .collect();
            return self.show_menu("Прямое воспроизведение", list, sel);
        }
        if act == Act::NextEp {
            let sel = NEXT_MODES.iter().position(|m| m.0 == self.prefs.next_ep).unwrap_or(0);
            let list = NEXT_MODES
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    (
                        Opt::NextEp(m.0),
                        format!("{}{}", m.1, if i == sel { "   (current)" } else { "" }),
                    )
                })
                .collect();
            return self.show_menu("Следующая серия", list, sel);
        }
        if act == Act::Quality {
            let sel = QUALITIES.iter().position(|m| *m == self.prefs.max_mbps).unwrap_or(0);
            let list = QUALITIES
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let name = if *m == 0 {
                        "Maximum".to_string()
                    } else {
                        format!("{m} Mbps")
                    };
                    (
                        Opt::Quality(*m),
                        format!("{name}{}", if i == sel { "   (current)" } else { "" }),
                    )
                })
                .collect();
            return self.show_menu("Качество потока", list, sel);
        }
        if act == Act::SubMode {
            let sel = SUB_MODES.iter().position(|m| m.0 == self.prefs.sub_mode).unwrap_or(0);
            let list = SUB_MODES
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    (
                        Opt::SubMode(m.0),
                        format!("{}{}", m.1, if i == sel { "   (current)" } else { "" }),
                    )
                })
                .collect();
            return self.show_menu("Subtitles", list, sel);
        }
        if act == Act::Lossless {
            self.prefs.lossless = !self.prefs.lossless;
            self.prefs.save();
            return self.show_settings();
        }
        if act == Act::Hbr {
            if self.hbr_rx.is_none() && self.luna.root.is_empty() {
                let remove = self.hbr.as_deref().is_some_and(|s| !s.contains("not installed"));
                self.hbr_rx = Some(data::hbr_run(if remove { "remove" } else { "install" }, self.wake));
            }
            return self.show_settings();
        }
        if act == Act::JfPlayer {
            self.prefs.jf_player = !self.prefs.jf_player;
            self.prefs.save();
            return self.show_settings();
        }
        if let Act::Watching(r) = act {
            let key = match r {
                PLEX => "plex",
                LAMPA => "lampa",
                _ => "jellyfin",
            };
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
            return self.show_settings();
        }
        if let Act::Debloat(group) = act {
            let on = &mut self.prefs.debloat;
            match on.iter().position(|g| g == group) {
                Some(i) => drop(on.remove(i)),
                None => on.push(group.into()),
            }
            let mut device = Prefs::load(&self.luna.root);
            device.debloat.clone_from(&self.prefs.debloat);
            device.save();
            apply_debloat(&self.luna.root);
            return self.show_settings();
        }
        if let Act::Tab(i) = act {
            if let Some((key, _, on)) = self.all_tabs().into_iter().nth(i) {
                if on {
                    self.prefs.tabs_off.push(key);
                } else {
                    self.prefs.tabs_off.retain(|k| *k != key);
                }
                self.prefs.save();
            }
            return self.show_settings();
        }
        if act == Act::TvSource {
            let mut list = vec![
                (Opt::AskM3u, "M3U playlist address".to_string()),
                (Opt::AskXtream, "Xtream Codes login".into()),
            ];
            if self.tv.is_some() {
                list.push((Opt::RefreshTv, "Обновить сейчас".into()));
                list.push((Opt::RemoveTv, "Удалить".into()));
            }
            return self.show_menu("ТВ-каналы", list, 0);
        }
        if act == Act::TvGuide {
            if self.tv.is_none() {
                return self.show_menu("Сначала настройте каналы", vec![(Opt::Close, "ОК".into())], 0);
            }
            let now = self.tv.as_ref().and_then(|t| t.cfg.guide.clone()).unwrap_or_default();
            return self.ask(
                Ask::Guide,
                "Программа (EPG)",
                "Адрес XMLTV-файла (.xml или .xml.gz). Оставьте пустым, чтобы использовать гид из плейлиста.",
                "http://example.com/guide.xml",
                &now,
            );
        }
        if act == Act::Plex {
            if let Some(px) = &self.px {
                let title = format!("Plex: {}", px.cfg.user);
                let list = vec![
                    (Opt::RefreshPlex, "Обновить сейчас".to_string()),
                    (Opt::PlexSignOut, "Выйти".into()),
                ];
                self.show_menu(&title, list, 0);
            } else {
                let l = Login::plex(&self.g, &self.profile_root, self.wake);
                self.mode = Mode::Login(Box::new(l));
            }
        } else if act == Act::PlexApp {
            let current = self.plex_app();
            let mut list: Vec<(Opt, String)> = self
                .all_apps()
                .filter(|i| {
                    let name = format!("{} {}", i.id, i.title).to_lowercase();
                    i.id == current || ["plex", "plx"].iter().any(|k| name.contains(k))
                })
                .map(|i| {
                    let mark = if i.id == current { "   (current)" } else { "" };
                    (Opt::UsePlexApp(i.id.clone()), format!("{}{mark}", i.title))
                })
                .collect();
            let sel = list
                .iter()
                .position(|(o, _)| matches!(o, Opt::UsePlexApp(id) if *id == current))
                .unwrap_or(0);
            if list.is_empty() {
                list.push((Opt::Close, "No Plex app is installed".into()));
            }
            self.show_menu("Open Plex items in", list, sel);
        } else if act == Act::Youtube {
            if self.yt.is_some() {
                let list = vec![
                    (Opt::RefreshYoutube, "Обновить сейчас".to_string()),
                    (Opt::YoutubeSignOut, "Выйти".into()),
                ];
                self.show_menu("YouTube", list, 0);
            } else {
                let l = Login::youtube(&self.g, &self.luna.root, self.wake);
                self.mode = Mode::Login(Box::new(l));
            }
        } else if act == Act::YtApp {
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
        } else if act == Act::Lampa {
            if let Some(lmp) = &self.lmp {
                let title = format!("Lampa: {}", lmp.cfg.display_name());
                let list = vec![
                    (Opt::RefreshLampa, "Обновить сейчас".to_string()),
                    (Opt::LampaSignOut, "Выйти".into()),
                ];
                self.show_menu(&title, list, 0);
            } else {
                let l = Login::lampa(&self.g, &self.profile_root, self.wake);
                self.mode = Mode::Login(Box::new(l));
            }
        } else if act == Act::LampaApp {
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
        } else if act == Act::Jellyfin {
            if let Some(jf) = &self.jf {
                let title = format!("Jellyfin: {}", jf.cfg.user);
                let list = vec![
                    (Opt::RefreshJellyfin, "Обновить сейчас".to_string()),
                    (Opt::SignOut, "Выйти".into()),
                ];
                self.show_menu(&title, list, 0);
            } else {
                let l = Login::new(&self.g, &self.profile_root, self.wake, self.prefs.jf_server.clone());
                self.mode = Mode::Login(Box::new(l));
            }
        } else {
            // Jellyfin clients: Native Jelly, Litefin, Moonfin, official app (or any app fallback).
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
                if !self.manager() {
                    return;
                }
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
            Opt::RefreshJellyfin => return self.refresh_jellyfin(),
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
            Opt::RefreshPlex => return self.refresh_plex(),
            Opt::PlexSignOut => return self.sign_out_plex(),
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
            Opt::UsePlexApp(id) => {
                self.prefs.plex_app = Some(id.clone());
                self.prefs.save();
                for it in &mut self.rows[PLEX].items {
                    it.id = id.clone();
                }
                return;
            }
            Opt::UseApp(id) => {
                self.prefs.jf_app = Some(id.clone());
                self.prefs.save();
                for it in &mut self.rows[WATCH].items {
                    it.id = id.clone();
                }
                return;
            }
            Opt::AskM3u => {
                let now = match self.tv.as_ref().map(|t| &t.cfg.source) {
                    Some(iptv::Source::M3u(url)) => url.clone(),
                    _ => String::new(),
                };
                return self.ask(
                    Ask::M3u,
                    "Плейлист M3U",
                    "Адрес плейлиста. Хранится только на этом телевизоре.",
                    "http://example.com/playlist.m3u",
                    &now,
                );
            }
            Opt::AskXtream => {
                let now = match self.tv.as_ref().map(|t| &t.cfg.source) {
                    Some(iptv::Source::Xtream { server, .. }) => server.clone(),
                    _ => String::new(),
                };
                return self.ask(
                    Ask::XtServer,
                    "Вход Xtream Codes (1 из 3)",
                    "Адрес сервера вместе с портом.",
                    "http://example.com:8080",
                    &now,
                );
            }
            Opt::RefreshTv => return self.refresh_tv(true),
            Opt::RemoveTv => return self.remove_tv(),
            Opt::Fav(k) => {
                self.prefs.tv_favs.push(k.clone());
                self.prefs.save();
                return self.rebuild_tv();
            }
            Opt::LibSort(by) => {
                self.prefs.lib_sort = by.to_string();
                self.prefs.save();
                let root = self.profile_root.clone();
                let views: Vec<(usize, String, &str)> = (self.libs.iter().enumerate())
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
            Opt::Detail(a) => return self.detail_act(a.clone()),
            Opt::Discovery(a) => return self.discovery_action(a.clone()),
            Opt::LinkDiscovery(service, jellyfin) => return self.link_discovery(*service, *jellyfin),
            Opt::UnlinkDiscovery(service) => return self.save_discovery_link(*service, Ok(None)),
            Opt::CancelDiscoveryLink => return self.close_dialog(),
            Opt::RefreshLib => {
                for lib in &self.libs {
                    let _ = lib.refresh.send(true);
                }
                return;
            }
            Opt::DirectMode(m) => {
                self.prefs.direct = m.to_string();
                self.prefs.save();
                return;
            }
            Opt::NextEp(m) => {
                self.prefs.next_ep = m.to_string();
                self.prefs.save();
                return;
            }
            Opt::Quality(m) => {
                self.prefs.max_mbps = *m;
                self.prefs.save();
                return;
            }
            Opt::LibLang(c) => {
                self.prefs.lib_lang = c.to_string();
                self.prefs.save();
                return;
            }
            Opt::AudioLang(c) => {
                self.prefs.audio_lang = c.to_string();
                self.prefs.save();
                return;
            }
            Opt::SubLang(c) => {
                self.prefs.sub_lang = c.to_string();
                self.prefs.save();
                return;
            }
            Opt::SubMode(m) => {
                self.prefs.sub_mode = m.to_string();
                self.prefs.save();
                return;
            }
            Opt::TabRename(k) => {
                let own = self.libs.iter().flat_map(|l| &l.views).find(|v| v.id == *k);
                let own = own.map_or_else(
                    || {
                        if k.is_empty() {
                            "Главная".into()
                        } else {
                            "ТВ".into()
                        }
                    },
                    |v| v.name.clone(),
                );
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
            Opt::TvDetails => {
                if let Some(tv) = &mut self.tv {
                    tv.page.open_details(&tv.list, &tv.guide);
                }
            }
            Opt::Unfav(k) => {
                self.prefs.tv_favs.retain(|f| f != k);
                self.prefs.save();
                return self.rebuild_tv();
            }
            Opt::AskUninstall => {
                let title = format!("Uninstall {}?", self.rows[self.cur_row].items[col].title);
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
            _ => return self.account_option(opt),
        }
        self.prefs.save();
        self.rebuild_apps();
        self.refocus(None, col);
    }

    fn ask(&mut self, ask: Ask, title: &str, body: &str, hint: &str, text: &str) {
        let pin = match &ask {
            Ask::ProfilePin(i) => Some((*i, profiles::NEW_PIN_LEN)),
            Ask::ConfirmPin(i, first) => Some((*i, first.len())),
            Ask::Unlock(i) => Some((*i, self.profiles[*i].pin.len())),
            _ => None,
        };
        let p = match pin {
            Some((i, len)) => Prompt::pin(&self.g, title, body, hint, self.profiles[i].avatar, len),
            None => Prompt::new(
                &self.g,
                title,
                body,
                hint,
                text,
                matches!(ask, Ask::XtPass(..) | Ask::Discovery(discover::Link::Password(..))),
            ),
        };
        self.mode = Mode::Prompt(Box::new(p), ask);
    }

    /// A prompt was answered: the next one of the Xtream login, or the change saved.
    fn answered(&mut self, ask: Ask, text: String) {
        let url = |t: &str| {
            if t.contains("://") {
                t.to_string()
            } else {
                format!("http://{t}")
            }
        };
        match ask {
            Ask::NewProfile(_) | Ask::ProfileName(_) | Ask::ProfilePin(_) | Ask::ConfirmPin(..) | Ask::Unlock(_) => {
                return self.answer_account(ask, text)
            }
            Ask::Discovery(step) => return self.answer_discovery_link(step, text),
            Ask::M3u if !text.is_empty() => self.set_tv(Some(iptv::Source::M3u(url(&text))), None),
            Ask::XtServer if !text.is_empty() => {
                let user = match self.tv.as_ref().map(|t| &t.cfg.source) {
                    Some(iptv::Source::Xtream { user, .. }) => user.clone(),
                    _ => String::new(),
                };
                let server = url(&text).trim_end_matches('/').to_string();
                return self.ask(
                    Ask::XtUser(server),
                    "Xtream Codes login (2 of 3)",
                    "Your user name.",
                    "user name",
                    &user,
                );
            }
            Ask::XtUser(server) if !text.is_empty() => {
                return self.ask(
                    Ask::XtPass(server, text),
                    "Xtream Codes login (3 of 3)",
                    "Your password. It is kept on this TV only.",
                    "password",
                    "",
                );
            }
            Ask::XtPass(server, user) if !text.is_empty() => self.set_tv(
                Some(iptv::Source::Xtream {
                    server,
                    user,
                    pass: text,
                }),
                None,
            ),
            Ask::Guide => self.set_tv(None, Some((!text.is_empty()).then(|| url(&text)))),
            Ask::TabName(k) => {
                match text.is_empty() {
                    true => drop(self.prefs.tab_names.remove(&k)),
                    false => drop(self.prefs.tab_names.insert(k, text)),
                }
                self.prefs.save();
            }
            _ => {}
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

    /// False when the launcher should exit.
    pub fn handle(&mut self, e: &Event) -> bool {
        self.touched |= matches!(e.kind(), KEYDOWN | MOUSEBUTTONUP);
        match e.kind() {
            QUIT => return false,
            KEYUP if matches!(e.key_sym(), K_RETURN | K_KP_ENTER) => {
                log("key up: OK");
                self.ok_up();
            }
            KEYDOWN => {
                let (sym, wcode) = (e.key_sym(), e.key_wcode());
                if !matches!(
                    self.mode,
                    Mode::Prompt(
                        _,
                        Ask::XtPass(..) | Ask::Discovery(_) | Ask::ProfilePin(_) | Ask::ConfirmPin(..) | Ask::Unlock(_)
                    )
                ) {
                    log(&format!("key sym={sym} wcode={wcode}"));
                }
                return self.key(sym, wcode, e.key_repeat());
            }
            // The Magic Remote's pointer is not used: moving it does nothing, and its click is OK.
            MOUSEBUTTONDOWN if e.0[16] == BUTTON_LEFT => return self.key(K_RETURN, 0, false),
            MOUSEBUTTONUP if e.0[16] == BUTTON_LEFT => self.ok_up(),
            WINDOWEVENT => {
                // Coming back to the front: pick up installed or removed apps, input changes and new progress.
                let now = unsafe { SDL_GetTicks() };
                if e.0[12] == WINDOWEVENT_FOCUS_GAINED && now.wrapping_sub(self.loaded_at) > 3000 {
                    self.load();
                    self.pick_home_bg(true);
                    self.refresh_jellyfin();
                    self.refresh_youtube(false);
                    self.refresh_plex();
                    self.refresh_lampa(false);
                    self.refresh_tv(false);
                    self.loaded_at = now;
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
        let top = self.top();
        match &mut self.mode {
            Mode::Browse
                if self.discovery.as_ref().is_some_and(discover::Discovery::related_open)
                    || (!top && self.tab == crate::discovery::TAB) =>
            {
                self.discover_input(dx, dy, ok, back)
            }
            // The tabs or the cog over a title's page: Down or Back returns to the page, another tab closes it.
            Mode::Browse if self.detail.is_some() && top => {
                let tab = self.tab.clone();
                if back {
                    (self.tabs_f, self.cog, self.profile_f, self.search_f) = (false, false, false, false);
                } else {
                    self.top_key(dx, dy, ok);
                }
                if self.tab != tab {
                    self.detail = None;
                    self.detail_back.clear();
                }
                self.animating = true;
                return true;
            }
            Mode::Browse if self.detail.is_some() => {
                if dy < 0 && self.detail.as_ref().is_some_and(|d| d.at_top()) {
                    if self.search.is_none() {
                        self.focus_top();
                    }
                } else if back {
                    match self.detail_back.pop() {
                        Some(prev) if prev.starts_with("jf:") || prev.starts_with("plex:") => {
                            self.tab.clear();
                            self.detail = None;
                            self.refocus(Some(prev.clone()), 0);
                            self.open_watch(&prev);
                        }
                        Some(prev) => self.go_to_page(&prev),
                        None => {
                            self.detail = None;
                            self.return_to_search();
                        }
                    }
                    self.animating = true;
                } else if ok {
                    self.ok_down = self.ok_down.or(Some(unsafe { SDL_GetTicks() }));
                } else if let Some(d) = &mut self.detail {
                    d.key(dx, dy);
                }
                return true;
            }
            Mode::Browse => {
                let details = self.tv.as_ref().is_some_and(|t| self.on_tv() && t.page.details);
                // The programme details: Back closes them, OK (below) watches the channel.
                if details && (back || options || dx != 0 || dy != 0) {
                    if let (true, Some(tv)) = (back, &mut self.tv) {
                        tv.page.details = false;
                    }
                    return true;
                }
                // Back goes to the start of a tab, then to Home.
                if back && self.on_tv() && !self.top() {
                    if let Some(tv) = &mut self.tv {
                        if tv.page.rewind(&tv.list, &tv.guide) {
                            return true;
                        }
                    }
                }
                if back && !self.top() {
                    let tab = self.tab.clone();
                    if let Some(p) = self.libs.iter_mut().find_map(|l| l.pages.get_mut(&tab)) {
                        if p.rewind() {
                            return true;
                        }
                    }
                }
                if back && self.top() {
                    (self.tabs_f, self.cog, self.profile_f, self.search_f) = (false, false, false, false);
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
                } else if self.on_tv() {
                    self.tv_key(dx, dy, ok, options);
                } else if !self.tab.is_empty() {
                    self.lib_key(dx, dy, ok, options);
                } else if options {
                    self.open_menu();
                } else if ok {
                    match self.focused() {
                        Some((r, c))
                            if self.rows[r].items[c].kind == Kind::App
                                || (matches!(r, WATCH | PLEX) && self.manager()) =>
                        {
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
            Mode::Picker(_) => self.picker_key(dx, dy, ok, back),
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
            Mode::Prompt(p, _) if repeat && p.is_pin() && (b'0' as i32..=b'9' as i32).contains(&sym) => {}
            Mode::Prompt(p, ask) => match p.key(&self.g, sym, ok, back, dx, dy) {
                Typed::Stay => {}
                Typed::Cancel => {
                    if let Ask::Unlock(i) = *ask {
                        self.choose_profile(i, "");
                    } else {
                        self.close_dialog();
                    }
                }
                Typed::Done(text) => {
                    if let Mode::Prompt(_, ask) = std::mem::replace(&mut self.mode, Mode::Browse) {
                        self.answered(ask, text);
                    }
                }
            },
        }
        true
    }

    /// The keys on the TV tab. OK waits for its release: a tap plays the channel (or shows a later programme's
    /// details), a hold opens the options.
    fn tv_key(&mut self, dx: i32, dy: i32, ok: bool, options: bool) {
        let Some(tv) = &mut self.tv else { return };
        if options {
            return self.open_menu();
        }
        if ok && tv.page.channel().is_some() {
            self.ok_down = self.ok_down.or(Some(unsafe { SDL_GetTicks() }));
            return;
        }
        let row = tv.page.row();
        match tv.page.key(&tv.list, &tv.guide, dx, dy) {
            tv::Out::Top => self.focus_top(),
            tv::Out::Ok(i) => self.watch(i),
            tv::Out::Stay => {}
        }
        if let Some(tv) = &self.tv {
            if tv.page.row() != row {
                let _ = tv.logo_req.send(tv.page.logos(&tv.list));
            }
        }
    }

    /// The keys on a library tab. OK waits for its release: a tap opens the title, a hold opens the options.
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

    /// For testing without the remote: plays what `player::TRIGGER` names, a channel number or a stream address.
    pub fn play_file(&mut self) {
        let Ok(what) = std::fs::read_to_string(crate::player::TRIGGER) else {
            return;
        };
        let _ = std::fs::remove_file(crate::player::TRIGGER);
        if !self.manager() || self.editing.is_some() {
            return;
        }
        let what = what.trim();
        if let Ok(n) = what.parse::<usize>() {
            self.tab = "tv".into();
            if let Some(tv) = &mut self.tv {
                while tv.list.is_empty() {
                    match tv.res.recv_timeout(std::time::Duration::from_secs(30)) {
                        Ok(Got::Channels(list)) => tv.list = list,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            self.rebuild_tv();
            return self.watch(n.saturating_sub(1));
        }
        let ch = Channel {
            name: "Test".into(),
            group: String::new(),
            url: what.into(),
            logo: None,
            epg: String::new(),
        };
        if self.player.is_none() {
            self.player = crate::player::Player::new()
                .map_err(|e| log(&format!("play: {e}")))
                .ok();
        }
        if let Some(p) = &mut self.player {
            p.watch(&self.g, &[ch], 0, &Guide::new());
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
            Out::Back if self.editing.is_some() => {
                let i = self.editing.unwrap();
                self.reload_profile(self.active, None);
                self.last_settings = (0, i, true);
                self.show_settings();
            }
            Out::Back if self.device_settings.is_some() => {
                self.last_settings = (1, self.device_settings.take().unwrap(), true);
                self.mode = Mode::Browse;
                self.show_settings();
            }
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
        if !self.manager() || self.editing.is_none() {
            return;
        }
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

    /// OK was released: a tap on an app launches it (a hold already opened its options).
    fn ok_up(&mut self) {
        if self.detail.is_some() {
            if let (Some(_), Mode::Browse) = (self.ok_down.take(), &self.mode) {
                if let Some(a) = self.detail.as_mut().and_then(|d| d.tap()) {
                    self.detail_act(a);
                }
            }
            return;
        }
        if !self.tab.is_empty() && !self.on_tv() {
            if let (Some(_), Mode::Browse) = (self.ok_down.take(), &self.mode) {
                self.open_title();
            }
            return;
        }
        if self.on_tv() {
            if let (Some(_), Mode::Browse) = (self.ok_down.take(), &self.mode) {
                let out = self.tv.as_mut().map(|t| t.page.tap(&t.list, &t.guide));
                if let Some(tv::Out::Ok(i)) = out {
                    self.watch(i);
                }
            }
            return;
        }
        if self.ok_down.take().is_some() && matches!(self.mode, Mode::Browse) {
            if let Some((r, c)) = self.focused() {
                self.activate(r, c);
            }
        }
    }

    /// The Home key while the launcher is already running (see `lifecycle::register`): bring the window back and start over.
    pub fn relaunch(&mut self) {
        unsafe {
            SDL_ShowWindow(self.win);
            SDL_RaiseWindow(self.win);
        }
        if self.active.is_none() {
            self.close_dialog();
            return;
        }
        if self.editing.is_some() {
            self.reload_profile(self.active, None);
            return;
        }
        self.mode = Mode::Browse;
        self.in_settings = false;
        self.ok_down = None;
        self.profile_f = false;
        self.profile_expand = 0.0;
        self.detail = None;
        self.detail_back.clear();
        self.cog = false;
        self.tabs_f = false;
        self.search_f = false;
        self.search = None;
        if let Some(d) = &mut self.discovery {
            d.close_related();
        }
        self.tab = self.landing_tab();
        self.refresh_tv(false);
        self.load();
        for r in &mut self.rows {
            r.col = 0;
        }
        self.cur_row = self.first_row();
        self.settle();
        self.pick_home_bg(true);
        self.refresh_jellyfin();
        self.refresh_youtube(false);
        self.refresh_plex();
    }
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

/// The panel of a menu and where its options are.
/// The options on screen: all of them, or nine around the selected one in a long list (the languages).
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
    let seconds = time
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs()
        .try_into()
        .ok()?;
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
    use super::visible_tabs;

    #[test]
    fn hidden_home_returns_only_when_no_other_tabs_are_visible() {
        let home = (String::new(), "Home".into(), false);
        let films = ("films".into(), "Films".into(), true);
        assert_eq!(
            visible_tabs(vec![home.clone(), films]),
            [("films".into(), "Films".into())]
        );
        assert_eq!(visible_tabs(vec![home]), [(String::new(), "Home".into())]);
    }
}
