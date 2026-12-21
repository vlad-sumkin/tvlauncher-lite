use super::*;
use crate::data::DIR;
use crate::discovery::{self, Config, Details, Key, Row, Service, Status, Title, Translation, Watched};
use std::collections::{HashSet, VecDeque};

const PAGE: usize = 6;
const POSTER: (f32, f32) = (248.0, 372.0);

pub(super) enum Link {
    Address(Service, bool),
    User(Service, bool, String),
    Password(Service, bool, String, String),
}

type SessionResult = Result<serde_json::Value, String>;
pub(super) type Linked = (Service, SessionResult);

#[derive(Clone)]
pub(super) enum Action {
    Request(Key, Option<u64>, String),
    Send(Key, Option<u64>),
    Seen(Key, String),
    Rate(Key, String),
    SaveRating(Key, String, u8),
    Hide(Key),
}

enum Job {
    History,
    Browse(Vec<(Key, String)>),
    Related(Key, String),
    Details(Key),
    Translate(Key),
    Seasons(Key),
    Request(Key, Option<u64>),
    Record(Key, String, Option<u8>),
}

enum Reply {
    Browse(Result<Vec<Row>, String>),
    Related(Key, Result<Vec<Row>, String>),
    Details(Key, Result<Details, String>),
    Translation(Key, Result<Translation, String>),
    Seasons(Key, Result<Vec<(u64, String)>, String>),
    Requested(Key, Option<u64>, Result<Status, String>),
    Record(Result<Watched, String>),
    History(Result<Vec<Watched>, String>),
}

type PosterResult = (String, Option<Surf>);

fn poster_loader(wake: u32) -> (Sender<Vec<String>>, Receiver<PosterResult>) {
    let (request, queue) = channel::<Vec<String>>();
    let (send, loaded) = channel();
    std::thread::spawn(move || {
        let mut pending = Vec::new();
        loop {
            let first = if pending.is_empty() {
                let Ok(list) = queue.recv() else { return };
                Some(list)
            } else {
                None
            };
            if let Some(list) = queue.try_iter().last().or(first) {
                pending = list;
                pending.reverse();
            }
            let Some(url) = pending.pop() else { continue };
            let image = crate::net::send(&url, None, &[], 4)
                .ok()
                .filter(|r| r.status == 200 && r.body.len() <= 2_000_000)
                .and_then(|r| Surf::from_bytes(&r.body))
                .and_then(|s| cover(&s, 300, 450, 22));
            if send.send((url, image)).is_err() {
                return;
            }
            unsafe { SDL_PushEvent(&mut Event::new(wake)) };
        }
    });
    (request, loaded)
}

struct Poster {
    url: Option<String>,
    item: Item,
}

impl Poster {
    fn new(title: &Title) -> Self {
        let mut item = Item::new(
            title.key.library_key(),
            String::new(),
            Kind::Watch,
            Some(title.name.clone()),
        );
        item.cover = true;
        item.color = PANEL;
        item.icon_tried = true;
        Self {
            url: title.picture(),
            item,
        }
    }

    fn load(&mut self, g: &Gfx, images: &HashMap<String, Option<Surf>>) {
        if self.item.icon.is_none() {
            self.item.icon = self
                .url
                .as_ref()
                .and_then(|url| images.get(url))
                .and_then(Option::as_ref)
                .and_then(|s| Tex::new(g.ren, s));
        }
    }
}

#[derive(Default)]
struct Deck {
    source: Vec<Row>,
    rows: Vec<Row>,
    row: usize,
    col: usize,
    cards: Vec<Poster>,
    section: Option<Tex>,
    title: Option<Tex>,
    description: Option<Tex>,
    status: Option<Tex>,
    loading: bool,
}

impl Deck {
    fn selection(&self) -> Option<&Title> {
        self.rows.get(self.row)?.1.get(self.col)
    }

    fn refilter(&mut self, owned: &HashMap<Key, bool>, history: &[Watched], hidden: &HashSet<Key>) {
        let selected = self.selection().map(|t| t.key);
        self.rows.clone_from(&self.source);
        discovery::filter(&mut self.rows, owned, history, hidden);
        if let Some((r, i)) = selected.and_then(|key| {
            self.rows
                .iter()
                .enumerate()
                .find_map(|(r, row)| row.1.iter().position(|t| t.key == key).map(|i| (r, i)))
        }) {
            (self.row, self.col) = (r, i);
        } else {
            self.row = self.row.min(self.rows.len().saturating_sub(1));
            self.col = self
                .col
                .min(self.rows.get(self.row).map_or(0, |row| row.1.len().saturating_sub(1)));
        }
        self.cards.clear();
    }

    fn visible(&self) -> &[Title] {
        let Some(row) = self.rows.get(self.row) else { return &[] };
        let first = self.col / PAGE * PAGE;
        &row.1[first..(first + PAGE).min(row.1.len())]
    }

    fn move_by(&mut self, dx: i32, dy: i32) {
        let (row, col) = (self.row, self.col);
        self.row = self
            .row
            .saturating_add_signed(dy as isize)
            .min(self.rows.len().saturating_sub(1));
        if self.row != row {
            self.col = 0;
        }
        let len = self.rows.get(self.row).map_or(0, |r| r.1.len());
        self.col = self.col.saturating_add_signed(dx as isize).min(len.saturating_sub(1));
        if (row, col) != (self.row, self.col) {
            self.cards.clear();
        }
    }

    fn draw(&mut self, g: &Gfx, related: bool, active: bool, images: &HashMap<String, Option<Surf>>) {
        if self.rows.is_empty() {
            let msg = if self.loading {
                "Загрузка рекомендаций…"
            } else {
                "Нет рекомендаций для показа"
            };
            g.put(g.text(g.f_title, msg, 0).as_ref(), MARGIN, 260.0, TEXT, 1.0);
            return;
        }
        if self.cards.is_empty() {
            let row = &self.rows[self.row];
            let title = &row.1[self.col];
            let count = if related || self.rows.len() <= 1 {
                String::new()
            } else {
                format!("   {} / {}   ↕", self.row + 1, self.rows.len())
            };
            self.section = g.text(g.f_row, &format!("{}{count}", jellyfin::clip(&row.0, 58)), 0);
            self.title = g.text(g.f_title, &jellyfin::clip(&title.name, 58), 0);
            self.status = g.text(
                g.f_label,
                &format!(
                    "{}{}{} · {}",
                    if title.key.0 { "Сериал" } else { "Фильм" },
                    if title.year.is_empty() { "" } else { " · " },
                    title.year,
                    title.status.label()
                ),
                0,
            );
            self.description = g.text(g.f_sub, &jellyfin::clip(&title.overview, 240), 1120);
            self.cards = self
                .visible()
                .iter()
                .map(|t| {
                    let mut poster = Poster::new(t);
                    poster.item.label = g.text(g.f_label, &jellyfin::clip(&t.name, 35), 220);
                    poster
                })
                .collect();
        }
        let y = if related { 110.0 } else { 190.0 };
        g.put(self.section.as_ref(), MARGIN, y, DIM, 1.0);
        g.put(self.title.as_ref(), MARGIN, y + 52.0, TEXT, 1.0);
        g.put(self.status.as_ref(), MARGIN, y + 112.0, DIM, 1.0);
        g.put(self.description.as_ref(), MARGIN, y + 162.0, TEXT, 1.0);
        let selected = self.col % PAGE;
        for (i, poster) in self.cards.iter_mut().enumerate() {
            poster.load(g, images);
            let item = &mut poster.item;
            item.focus = f32::from(active && i == selected);
            g.card(item, POSTER, MARGIN + 13.0 + i as f32 * 283.0, 546.0, 1.0, 0.0);
            if item.icon.is_some() {
                g.put(
                    item.label.as_ref().filter(|t| t.h <= 66),
                    MARGIN + 13.0 + i as f32 * 283.0,
                    949.0,
                    TEXT,
                    1.0,
                );
            }
        }
    }
}

struct TitlePage {
    title: Title,
    details: Option<Details>,
    loading: bool,
    poster: Poster,
    focus: usize,
    actions: Vec<(Action, String)>,
    text: Vec<(Option<Tex>, Color, f32)>,
    buttons: Vec<Option<Tex>>,
}

impl TitlePage {
    fn new(title: Title, loading: bool) -> Self {
        Self {
            poster: Poster::new(&title),
            title,
            details: None,
            loading,
            focus: 0,
            actions: vec![],
            text: vec![],
            buttons: vec![],
        }
    }

    fn update_actions(&mut self, watcharr: bool, history: &[Watched]) {
        let title = &self.title;
        let mut actions = Vec::new();
        if title.can_request() {
            actions.push((
                Action::Request(title.key, None, title.name.clone()),
                if title.key.0 {
                    "Выбрать сезон"
                } else {
                    "Запросить фильм"
                }
                .into(),
            ));
        }
        tracking(watcharr, history, title.key, &title.name, &mut actions);
        actions.push((Action::Hide(title.key), "Не интересует".into()));
        self.focus = self
            .actions
            .get(self.focus)
            .and_then(|(previous, _)| {
                actions
                    .iter()
                    .position(|(current, _)| std::mem::discriminant(current) == std::mem::discriminant(previous))
            })
            .unwrap_or_else(|| self.focus.min(actions.len() - 1));
        self.actions = actions;
        self.buttons.clear();
    }

    fn draw(&mut self, g: &Gfx, active: bool, images: &HashMap<String, Option<Surf>>) {
        const X: f32 = MARGIN + 462.0;
        const WRAP: u32 = (W - MARGIN - X) as u32;
        let title = &self.title;
        if self.text.is_empty() {
            let mut meta = vec![if title.key.0 { "Сериал" } else { "Фильм" }];
            if !title.year.is_empty() {
                meta.push(&title.year);
            }
            if let Some(extra) = self.details.as_ref().filter(|d| !d.facts.is_empty()) {
                meta.push(&extra.facts);
            }
            let overview = self
                .details
                .as_ref()
                .map(|d| d.overview.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&title.overview);
            let heading = jellyfin::clip(&title.name, 92);
            let name = g
                .text(g.f_hero, &heading, WRAP)
                .filter(|t| t.h <= 190)
                .or_else(|| g.text(g.f_title, &heading, WRAP));
            let synopsis = if overview.is_empty() {
                if self.loading {
                    "Загрузка описания…"
                } else {
                    "Описание недоступно"
                }
                .into()
            } else {
                jellyfin::clip(&overview.split_whitespace().collect::<Vec<_>>().join(" "), 620)
            };
            self.text = vec![
                (name, TEXT, 14.0),
                (g.text(g.f_label, &meta.join(" · "), WRAP), DIM, 14.0),
                (g.text(g.f_label, title.status.label(), WRAP), DIM, 28.0),
                (g.text(g.f_sub, &synopsis, WRAP), TEXT, 28.0),
            ];
            if let Some(d) = self.details.as_ref().filter(|d| !d.cast.is_empty()) {
                let cast = format!("В ролях: {}", jellyfin::clip(&d.cast, 118));
                self.text.push((g.text(g.f_label, &cast, WRAP), DIM, 0.0));
            }
            self.poster.item.label = g.text(g.f_row, &jellyfin::clip(&title.name, 38), 320);
        }
        if self.buttons.is_empty() {
            self.buttons = self
                .actions
                .iter()
                .map(|(_, label)| g.text(g.f_label, label, 0))
                .collect();
        }
        self.poster.load(g, images);
        g.card(&mut self.poster.item, (390.0, 585.0), MARGIN, 182.0, 1.0, 0.0);
        let mut y = 182.0;
        for (text, color, gap) in &self.text {
            if let Some(text) = text.as_ref().filter(|t| y + (t.h as f32) < 820.0) {
                g.put(Some(text), X, y, *color, 1.0);
                y += text.h as f32 + gap;
            }
        }
        let mut x = X;
        let y = 848.0;
        for (i, t) in self.buttons.iter().enumerate() {
            let Some(t) = t else { continue };
            let on = active && i == self.focus;
            let w = t.w as f32 + 52.0;
            g.rounded(x, y, w, 64.0, 32.0, if on { WHITE } else { PANEL }, 1.0);
            g.put(
                Some(t),
                x + 26.0,
                y + (64.0 - t.h as f32) / 2.0,
                if on { BLACK } else { TEXT },
                1.0,
            );
            x += w + 14.0;
        }
    }
}

pub(super) struct Discovery {
    seerr: bool,
    watcharr: bool,
    root: String,
    browse: Deck,
    related: Option<(Key, Deck)>,
    page: Option<TitlePage>,
    fetched: Option<Instant>,
    asked_history: Option<Instant>,
    history: Vec<Watched>,
    hidden: HashSet<Key>,
    note: Option<Tex>,
    busy: bool,
    seasons_for: Option<Key>,
    jobs: Sender<Job>,
    replies: Receiver<Reply>,
    poster_requests: Sender<Vec<String>>,
    poster_replies: Receiver<PosterResult>,
    poster_urls: Vec<String>,
    poster_images: HashMap<String, Option<Surf>>,
    translate: bool,
    translating: bool,
    translation_focus: Option<Key>,
    translate_after: Option<Instant>,
    translations: VecDeque<(Key, Translation)>,
}

impl Discovery {
    pub(super) fn new(root: String, wake: u32, config: Config, lib_lang: String) -> Self {
        let (seerr, watcharr) = (config.seerr.is_some(), config.watcharr.is_some());
        let translate = seerr && crate::lang::LANGS.iter().any(|l| l.1 == lib_lang);
        let (jobs, queue) = channel();
        let (send, replies) = channel();
        std::thread::spawn(move || {
            let mut history = Vec::<Watched>::new();
            let mut last_history: Option<Instant> = None;
            let reply = |r| {
                send.send(r).ok()?;
                unsafe { SDL_PushEvent(&mut Event::new(wake)) };
                Some(())
            };
            while let Ok(job) = queue.recv() {
                let seerr = config.seerr.as_ref();
                let watcharr = config.watcharr.as_ref();
                if let Some(watcharr) = watcharr.filter(|_| {
                    matches!(&job, Job::History | Job::Browse(_) | Job::Related(..) | Job::Record(..))
                        && last_history.is_none_or(|t| t.elapsed() >= Duration::from_secs(300))
                }) {
                    match watcharr.history() {
                        Ok(new) => {
                            last_history = Some(Instant::now());
                            history = new;
                            if reply(Reply::History(Ok(history.clone()))).is_none() {
                                return;
                            }
                        }
                        Err(e) if matches!(&job, Job::Record(..)) => {
                            if reply(Reply::Record(Err(e))).is_none() {
                                return;
                            }
                            continue;
                        }
                        Err(e) => {
                            if reply(Reply::History(Err(e))).is_none() {
                                return;
                            }
                        }
                    }
                }
                let out = match job {
                    Job::History => continue,
                    Job::Browse(seeds) => Reply::Browse(seerr.unwrap().discover(&seeds, &history)),
                    Job::Related(key, name) => Reply::Related(
                        key,
                        seerr
                            .unwrap()
                            .related(key)
                            .map(|titles| vec![Row(format!("Похожее на {name}"), titles)]),
                    ),
                    Job::Details(key) => Reply::Details(key, seerr.unwrap().details(key)),
                    Job::Translate(key) => Reply::Translation(key, seerr.unwrap().translation(key, &lib_lang)),
                    Job::Seasons(key) => Reply::Seasons(key, seerr.unwrap().seasons(key)),
                    Job::Request(key, season) => Reply::Requested(key, season, seerr.unwrap().request(key, season)),
                    Job::Record(key, name, rating) => {
                        let result = watcharr
                            .unwrap()
                            .record(key, name, history.iter().find(|w| w.key == key), rating);
                        if let Ok(entry) = &result {
                            history.retain(|w| w.key != key);
                            history.push(entry.clone());
                        }
                        Reply::Record(result)
                    }
                };
                if reply(out).is_none() {
                    break;
                }
            }
        });
        let (poster_requests, poster_replies) = poster_loader(wake);
        let hidden = std::fs::read(format!("{root}{DIR}/discovery-hidden.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok())
            .unwrap_or_default()
            .iter()
            .filter_map(|s| Key::library(s))
            .collect();
        Self {
            seerr,
            watcharr,
            root,
            browse: Deck::default(),
            related: None,
            page: None,
            fetched: None,
            asked_history: None,
            history: vec![],
            hidden,
            note: None,
            busy: false,
            seasons_for: None,
            jobs,
            replies,
            poster_requests,
            poster_replies,
            poster_urls: vec![],
            poster_images: HashMap::new(),
            translate,
            translating: false,
            translation_focus: None,
            translate_after: None,
            translations: VecDeque::new(),
        }
    }

    fn translate_focus(&mut self, key: Option<Key>) {
        if self.translating || self.translation_focus == key {
            return;
        }
        self.translation_focus = key;
        if let Some(key) = key
            .filter(|&key| self.translation(key).is_none() && self.translate_after.is_none_or(|t| Instant::now() >= t))
        {
            self.translating = self.jobs.send(Job::Translate(key)).is_ok();
        }
    }

    pub(super) fn translation(&self, key: Key) -> Option<&Translation> {
        self.translations.iter().find(|(k, _)| *k == key).map(|(_, t)| t)
    }

    pub(super) fn has_seerr(&self) -> bool {
        self.seerr
    }
    pub(super) fn has_watcharr(&self) -> bool {
        self.watcharr
    }
    pub(super) fn related_open(&self) -> bool {
        self.related.is_some()
    }

    pub(super) fn show_top(&self) -> bool {
        self.related.is_none() && self.page.is_none()
    }

    pub(super) fn busy(&self) -> bool {
        self.busy
            || self.translating
            || self.browse.loading
            || self.related.as_ref().is_some_and(|(_, deck)| deck.loading)
            || self.page.as_ref().is_some_and(|p| p.loading)
            || self.poster_urls.iter().any(|url| !self.poster_images.contains_key(url))
    }

    pub(super) fn refresh_history(&mut self) {
        if self.watcharr
            && self
                .asked_history
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(300))
        {
            self.asked_history = Some(Instant::now());
            let _ = self.jobs.send(Job::History);
        }
    }

    pub(super) fn clear_note(&mut self) {
        self.note = None;
    }

    pub(super) fn close_related(&mut self) {
        if self.related.take().is_some() {
            self.poster_urls.clear();
            self.poster_images.clear();
            let _ = self.poster_requests.send(Vec::new());
        }
        self.close_page();
    }

    fn close_page(&mut self) {
        self.page = None;
        self.seasons_for = None;
        self.note = None;
    }

    fn deck(&mut self) -> &mut Deck {
        self.related.as_mut().map_or(&mut self.browse, |(_, deck)| deck)
    }

    fn pictures(&mut self) {
        let mut urls: Vec<_> = self.deck().visible().iter().filter_map(Title::picture).collect();
        if let Some(url) = self
            .page
            .as_ref()
            .and_then(|p| p.poster.url.as_ref())
            .filter(|url| !urls.contains(url))
        {
            urls.push(url.clone());
        }
        if urls != self.poster_urls {
            self.poster_images.retain(|url, _| urls.contains(url));
            let missing = urls
                .iter()
                .filter(|url| !self.poster_images.contains_key(*url))
                .cloned()
                .collect();
            self.poster_urls = urls;
            let _ = self.poster_requests.send(missing);
        }
    }

    fn refilter(&mut self, owned: &HashMap<Key, bool>) {
        self.browse.refilter(owned, &self.history, &self.hidden);
        if let Some((_, related)) = &mut self.related {
            related.refilter(owned, &self.history, &self.hidden);
        }
    }

    pub(super) fn draw(&mut self, g: &Gfx, active: bool) {
        if let Some(page) = &mut self.page {
            page.draw(g, active, &self.poster_images);
        } else if let Some((_, deck)) = &mut self.related {
            deck.draw(g, true, active, &self.poster_images);
        } else {
            self.browse.draw(g, false, active, &self.poster_images);
        }
        self.draw_note(g);
    }

    pub(super) fn draw_note(&self, g: &Gfx) {
        if let Some(note) = self.note.as_ref() {
            let y = H - 61.0;
            g.rounded(MARGIN, y, note.w as f32 + 44.0, 54.0, 14.0, PANEL, 1.0);
            g.put(Some(note), MARGIN + 22.0, y + (54.0 - note.h as f32) / 2.0, TEXT, 1.0);
        }
    }

    fn note(&mut self, g: &Gfx, text: &str) {
        self.note = g.text(g.f_label, text, 0);
    }
}

impl App {
    fn can_edit_discovery(&self) -> bool {
        self.in_settings && self.editing.is_some() && self.manager() && !self.kid()
    }

    pub(super) fn discovery_entries(&self) -> impl Iterator<Item = Entry> {
        let config = Config::load(&self.profile_root);
        Service::ALL.into_iter().map(move |service| Entry {
            act: Act::Discovery(service),
            title: format!("Аккаунт {}", service.name()),
            desc: match service {
                Service::Seerr => "Рекомендации и запросы фильмов/сериалов в разделе «Обзор».",
                Service::Watcharr => "Учитывать историю просмотров и оценки в разделе «Обзор».",
            }
            .into(),
            value: Value::Text(
                if config.as_ref().and_then(|c| c.server(service)).is_some() {
                    "Вход выполнен"
                } else {
                    "Войти"
                }
                .into(),
            ),
        })
    }

    pub(super) fn discovery_account(&mut self, service: Service) {
        if !self.can_edit_discovery() {
            return;
        }
        let mut options = vec![
            (
                Opt::LinkDiscovery(service, false),
                format!("Войти через аккаунт {}", service.name()),
            ),
            (Opt::LinkDiscovery(service, true), "Войти через Jellyfin".into()),
        ];
        if Config::load(&self.profile_root)
            .and_then(|c| c.server(service).map(|_| ()))
            .is_some()
        {
            options.push((Opt::UnlinkDiscovery(service), "Отключить от этого профиля".into()));
        }
        self.show_menu(service.name(), options, 0);
    }

    pub(super) fn link_discovery(&mut self, service: Service, jellyfin: bool) {
        if !self.can_edit_discovery() {
            return;
        }
        let config = Config::load(&self.profile_root);
        let address = config.as_ref().and_then(|c| c.server(service)).map_or("", |s| &s.base);
        self.ask(
            Ask::Discovery(Link::Address(service, jellyfin)),
            &format!("{} server", service.name()),
            "Введите адрес сервера (желательно HTTPS).",
            "https://",
            address,
        );
    }

    pub(super) fn answer_discovery_link(&mut self, step: Link, text: String) {
        if !self.can_edit_discovery() {
            return;
        }
        match step {
            Link::Address(service, jellyfin) => {
                let address = if text.contains("://") {
                    text
                } else {
                    format!("https://{}", text.trim())
                };
                let Some(base) = discovery::server_url(&address).map(str::to_owned) else {
                    self.ask(
                        Ask::Discovery(Link::Address(service, jellyfin)),
                        &format!("{} server", service.name()),
                        "Введите корректный HTTP или HTTPS адрес сервера.",
                        "https://",
                        &address,
                    );
                    return;
                };
                let email = service == Service::Seerr && !jellyfin;
                let account = if jellyfin { "Jellyfin" } else { service.name() };
                self.ask(
                    Ask::Discovery(Link::User(service, jellyfin, base)),
                    &format!("{} sign-in", service.name()),
                    &format!(
                        "Enter your {account} {}.",
                        if email { "email address" } else { "username" }
                    ),
                    if email { "Email address" } else { "Username" },
                    "",
                );
            }
            Link::User(service, jellyfin, base) => {
                let user = text.trim();
                if user.is_empty() {
                    return self.close_dialog();
                }
                self.ask(
                    Ask::Discovery(Link::Password(service, jellyfin, base, user.into())),
                    &format!("{} sign-in", service.name()),
                    "Пароль не сохраняется.",
                    "Пароль",
                    "",
                );
            }
            Link::Password(service, jellyfin, base, user) => {
                let (tx, rx) = channel();
                self.discovery_link = Some(rx);
                let wake = self.wake;
                std::thread::spawn(move || {
                    if tx
                        .send((service, service.sign_in(&base, jellyfin, &user, &text)))
                        .is_ok()
                    {
                        unsafe { SDL_PushEvent(&mut Event::new(wake)) };
                    }
                });
                self.show_menu(
                    &format!("Вход в {}…", service.name()),
                    vec![(Opt::CancelDiscoveryLink, "Отмена".into())],
                    0,
                );
            }
        }
    }

    pub(super) fn poll_discovery_link(&mut self) {
        if let Some((service, result)) = self.discovery_link.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.discovery_link = None;
            self.save_discovery_link(service, result.map(Some));
        }
    }

    pub(super) fn save_discovery_link(&mut self, service: Service, result: Result<Option<serde_json::Value>, String>) {
        if !self.can_edit_discovery() {
            return;
        }
        match result.and_then(|session| service.save(&self.profile_root, session)) {
            Ok(()) => {
                self.seerr_linked = Config::load(&self.profile_root).is_some_and(|c| c.seerr.is_some());
                self.show_settings();
            }
            Err(e) => self.show_menu(
                &format!("{}: {e}", service.name()),
                vec![(Opt::Close, "Назад".into())],
                0,
            ),
        }
    }

    fn owned_titles(&self) -> HashMap<Key, bool> {
        let mut owned = HashMap::new();
        for t in self.libs.iter().flat_map(|l| l.pages.values()).flat_map(|p| p.titles()) {
            if let Some(key) = t.key.as_deref().and_then(Key::library) {
                *owned.entry(key).or_default() |= t.played();
            }
        }
        owned
    }

    pub(super) fn discover_refresh(&mut self) {
        let Some(d) = self.discovery.as_mut().filter(|d| d.seerr) else {
            return;
        };
        d.pictures();
        if d.browse.loading || d.fetched.is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
            return;
        }
        let seeds = self
            .libs
            .iter()
            .flat_map(|l| l.pages.values())
            .flat_map(|p| p.titles())
            .filter(|t| t.played())
            .filter_map(|t| Some((Key::library(t.key.as_deref()?)?, t.name.clone())))
            .take(40)
            .collect();
        d.fetched = Some(Instant::now());
        d.note = None;
        d.browse.loading = d.jobs.send(Job::Browse(seeds)).is_ok();
    }

    pub(super) fn more_like(&mut self) {
        let Some((key, name)) = self.detail.as_ref().and_then(|p| p.discover_title()) else {
            return;
        };
        let Some(d) = self.discovery.as_mut().filter(|d| d.seerr) else {
            return;
        };
        d.note = None;
        d.related = Some((
            key,
            Deck {
                loading: d.jobs.send(Job::Related(key, name.to_string())).is_ok(),
                ..Deck::default()
            },
        ));
        d.pictures();
    }

    pub(super) fn discover_track(&mut self) {
        let Some((key, name)) = self.detail.as_ref().and_then(|p| p.discover_title()) else {
            return;
        };
        let Some(d) = self.discovery.as_ref().filter(|d| d.watcharr) else {
            return;
        };
        let mut options = vec![];
        tracking(d.watcharr, &d.history, key, name, &mut options);
        self.show_menu(
            &jellyfin::clip(name, 44),
            options
                .into_iter()
                .map(|(a, label)| (Opt::Discovery(a), label))
                .collect(),
            0,
        );
    }

    pub(super) fn discover_input(&mut self, dx: i32, dy: i32, ok: bool, back: bool) {
        let Some(d) = &mut self.discovery else { return };
        if back {
            if d.page.is_some() {
                d.close_page();
                d.pictures();
            } else if d.related.is_some() {
                d.close_related();
            } else {
                self.tab = self.landing_tab();
            }
            return;
        }
        if let Some(page) = &mut d.page {
            page.focus = page
                .focus
                .saturating_add_signed(dx as isize)
                .min(page.actions.len() - 1);
            if ok && !d.busy {
                let action = page.actions[page.focus].0.clone();
                self.discovery_action(action);
            }
            return;
        }
        if dy < 0 && !d.related_open() && d.browse.row == 0 {
            self.focus_top();
            return;
        }
        if dx != 0 || dy != 0 {
            d.seasons_for = None;
            d.note = None;
            d.deck().move_by(dx, dy);
            d.pictures();
        }
        if !ok || d.busy {
            return;
        }
        let Some(title) = d.deck().selection().cloned() else {
            return;
        };
        let loading = d.jobs.send(Job::Details(title.key)).is_ok();
        let mut page = TitlePage::new(title, loading);
        page.update_actions(d.watcharr, &d.history);
        d.page = Some(page);
        d.note = None;
    }

    pub(super) fn discovery_action(&mut self, action: Action) {
        let Some(d) = &mut self.discovery else { return };
        if d.busy {
            return;
        }
        let job = match action {
            Action::Request(key, None, _) if key.0 && d.seerr => {
                d.seasons_for = Some(key);
                d.note(&self.g, "Проверка доступных сезонов…");
                Job::Seasons(key)
            }
            Action::Request(key, season, name) if d.seerr => {
                self.show_menu(
                    &format!("Запросить {}?", jellyfin::clip(&name, 38)),
                    vec![
                        (Opt::Close, "Отмена".into()),
                        (Opt::Discovery(Action::Send(key, season)), "Отправить запрос".into()),
                    ],
                    0,
                );
                return;
            }
            Action::Send(key, season) if d.seerr => {
                if !d
                    .page
                    .as_ref()
                    .is_some_and(|p| p.title.key == key && p.title.can_request())
                {
                    return;
                }
                d.note(&self.g, "Отправка запроса…");
                Job::Request(key, season)
            }
            Action::Seen(key, name) if d.watcharr => {
                d.note(&self.g, "Saving to Watcharr…");
                Job::Record(key, name, None)
            }
            Action::Rate(key, name) if d.watcharr => {
                let options = (1..=10)
                    .rev()
                    .map(|n| {
                        (
                            Opt::Discovery(Action::SaveRating(key, name.clone(), n)),
                            format!("{n} / 10"),
                        )
                    })
                    .collect();
                let sel = d
                    .history
                    .iter()
                    .find(|e| e.key == key && e.rating > 0.0)
                    .map_or(2, |w| 10 - (w.rating.round() as usize).clamp(1, 10));
                self.show_menu(&format!("Оценить {}", jellyfin::clip(&name, 42)), options, sel);
                return;
            }
            Action::SaveRating(key, name, rating) if d.watcharr => {
                d.note(&self.g, "Saving to Watcharr…");
                Job::Record(key, name, Some(rating))
            }
            Action::Hide(key) => {
                let mut hidden = d.hidden.clone();
                hidden.insert(key);
                let data = serde_json::json!(hidden.iter().map(|key| key.library_key()).collect::<Vec<_>>());
                if data::write_private(
                    &format!("{}{DIR}/discovery-hidden.json", d.root),
                    data.to_string().as_bytes(),
                )
                .is_ok()
                {
                    d.hidden = hidden;
                    d.close_page();
                    self.filter_discovery();
                } else {
                    d.note(&self.g, "Could not save dismissal");
                }
                return;
            }
            _ => return,
        };
        d.busy = d.jobs.send(job).is_ok();
    }

    pub(super) fn filter_discovery(&mut self) {
        if self.discovery.is_none() {
            return;
        }
        let owned = self.owned_titles();
        if let Some(d) = &mut self.discovery {
            d.refilter(&owned);
            if self.tab == discovery::TAB || d.related_open() {
                d.pictures();
            }
        }
    }

    pub(super) fn translate_focused_title(&mut self) {
        let Some(d) = self.discovery.as_ref().filter(|d| d.translate) else {
            return;
        };
        let key = if d.related_open() || self.top() || !matches!(self.mode, Mode::Browse) || self.search.is_some() {
            None
        } else if let Some(page) = &self.detail {
            page.discover_title().map(|(key, _)| key)
        } else {
            self.lib_page()
                .and_then(|page| Key::library(page.title()?.key.as_deref()?))
        };
        if let Some(d) = &mut self.discovery {
            d.translate_focus(key);
        }
    }

    pub(super) fn discover_poll(&mut self) {
        let mut filter = false;
        let mut season_menu = None;
        let Some(d) = &mut self.discovery else { return };
        while let Ok((url, image)) = d.poster_replies.try_recv() {
            if d.poster_urls.contains(&url) {
                d.poster_images.insert(url, image);
            }
        }
        while let Ok(reply) = d.replies.try_recv() {
            match reply {
                Reply::History(Ok(history)) => {
                    d.history = history;
                    if let Some(page) = &mut d.page {
                        page.update_actions(d.watcharr, &d.history);
                    }
                    filter = true;
                }
                Reply::History(Err(e)) => d.note(&self.g, &format!("Watcharr: {e}")),
                Reply::Browse(result) => {
                    d.browse.loading = false;
                    match result {
                        Ok(rows) => {
                            d.browse.source = rows;
                            filter = true;
                        }
                        Err(e) => d.note(&self.g, &format!("Seerr: {e}")),
                    }
                }
                Reply::Related(key, result) => {
                    if let Some((_, deck)) = d.related.as_mut().filter(|(k, _)| *k == key) {
                        deck.loading = false;
                        match result {
                            Ok(rows) => {
                                deck.source = rows;
                                filter = true;
                            }
                            Err(e) => d.note(&self.g, &format!("Seerr: {e}")),
                        }
                    }
                }
                Reply::Details(key, result) => {
                    if let Some(page) = d.page.as_mut().filter(|p| p.title.key == key) {
                        page.loading = false;
                        if let Ok(details) = result {
                            if let Some(status) = details.status {
                                page.title.status = status;
                                page.update_actions(d.watcharr, &d.history);
                            }
                            page.details = Some(details);
                        }
                        page.text.clear();
                    }
                }
                Reply::Translation(key, result) => {
                    d.translating = false;
                    match result {
                        Ok(text) => {
                            if d.translations.len() >= 128 {
                                d.translations.pop_front();
                            }
                            d.translations.push_back((key, text));
                        }
                        Err(_) => d.translate_after = Some(Instant::now() + Duration::from_secs(30)),
                    }
                }
                Reply::Seasons(key, result) => {
                    d.busy = false;
                    if d.seasons_for.take() != Some(key) {
                        continue;
                    }
                    let current = self.tab == discovery::TAB || d.related_open();
                    if !current
                        || !matches!(self.mode, Mode::Browse)
                        || d.page.as_ref().map(|p| p.title.key) != Some(key)
                    {
                        continue;
                    }
                    d.note = None;
                    match result {
                        Ok(seasons) if seasons.is_empty() => d.note(&self.g, "No seasons left to request"),
                        Ok(seasons) => season_menu = Some((key, seasons)),
                        Err(e) => d.note(&self.g, &format!("Seerr: {e}")),
                    }
                }
                Reply::Requested(key, season, result) => {
                    d.busy = false;
                    match result {
                        Ok(status) => {
                            if season.is_none() {
                                let rows = d
                                    .browse
                                    .source
                                    .iter_mut()
                                    .chain(d.related.iter_mut().flat_map(|(_, deck)| &mut deck.source));
                                for title in rows.flat_map(|r| &mut r.1).filter(|t| t.key == key) {
                                    title.status = status;
                                }
                                if let Some(page) = d.page.as_mut().filter(|p| p.title.key == key) {
                                    page.title.status = status;
                                    page.text.clear();
                                    page.update_actions(d.watcharr, &d.history);
                                }
                                filter = true;
                            }
                            d.note(&self.g, status.label());
                        }
                        Err(e) => d.note(&self.g, &format!("Seerr request not confirmed: {e}")),
                    }
                }
                Reply::Record(result) => {
                    d.busy = false;
                    match result {
                        Ok(entry) => {
                            d.history.retain(|w| w.key != entry.key);
                            d.history.push(entry);
                            if let Some(page) = &mut d.page {
                                page.update_actions(d.watcharr, &d.history);
                            }
                            d.note(&self.g, "Saved to Watcharr");
                            d.fetched = None;
                            filter = true;
                        }
                        Err(e) => d.note(&self.g, &format!("Watcharr: {e}")),
                    }
                }
            }
        }
        if filter {
            self.filter_discovery();
        }
        if let Some((key, seasons)) = season_menu {
            self.show_menu(
                "Choose a season",
                seasons
                    .into_iter()
                    .map(|(n, name)| {
                        (
                            Opt::Discovery(Action::Request(key, Some(n), name.clone())),
                            jellyfin::clip(&name, 52),
                        )
                    })
                    .collect(),
                0,
            );
        }
    }
}

fn tracking(watcharr: bool, history: &[Watched], key: Key, name: &str, options: &mut Vec<(Action, String)>) {
    if !watcharr {
        return;
    }
    let entry = history.iter().find(|w| w.key == key);
    if !entry.is_some_and(|w| w.seen) {
        options.push((Action::Seen(key, name.into()), "Уже просмотрено".into()));
    }
    let label = entry.filter(|w| w.rating > 0.0).map_or_else(
        || "Оценить 1–10".into(),
        |w| format!("Изменить оценку · {}/10", w.rating),
    );
    options.push((Action::Rate(key, name.into()), label));
}
