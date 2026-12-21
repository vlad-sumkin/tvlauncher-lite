use super::*;

#[derive(Clone, Copy)]
enum Target {
    Profile,
    Picture(usize),
}

struct Card {
    avatar: usize,
    name: Option<Tex>,
}

pub(super) struct Picker {
    target: Target,
    title: Option<Tex>,
    note: Option<Tex>,
    help: Option<Tex>,
    cards: Vec<Card>,
    selected: usize,
}

const COLS: usize = 7;
const VISIBLE_ROWS: usize = 2;

fn move_card(i: usize, count: usize, dx: i32, dy: i32) -> usize {
    let row = i / COLS;
    let first = row * COLS;
    if dy < 0 && row > 0 {
        return i - COLS;
    }
    if dy > 0 && first + COLS < count {
        return (i + COLS).min(count - 1);
    }
    i.saturating_add_signed(dx as isize)
        .clamp(first, (first + COLS).min(count) - 1)
}

impl Picker {
    fn new(g: &Gfx, target: Target, cards: Vec<Card>, selected: usize, note: &str) -> Self {
        let (title, help) = match target {
            Target::Profile => ("Кто смотрит?", "Выберите профиль и нажмите OK"),
            Target::Picture(_) => ("Выберите аватар профиля", "OK — применить   Назад — отмена"),
        };
        Self {
            target,
            title: g.text(g.f_hero, title, 0),
            note: (!note.is_empty()).then(|| g.text(g.f_sub, note, 0)).flatten(),
            help: g.text(g.f_label, help, 0),
            cards,
            selected,
        }
    }

    pub(super) fn draw(&self, g: &Gfx) {
        let center = |t: Option<&Tex>, x: f32, y, color| {
            g.put(t, x - t.map_or(0.0, |t| t.w as f32 / 2.0), y, color, 1.0);
        };
        avatars::backdrop(g);
        let pictures = matches!(self.target, Target::Picture(_));
        let many = self.cards.len() > COLS;
        let title_y = if many { 88.0 } else { 120.0 };
        center(self.title.as_ref(), W / 2.0, title_y, TEXT);
        center(self.note.as_ref(), W / 2.0, title_y + 105.0, YELLOW);
        center(self.help.as_ref(), W / 2.0, 1000.0, DIM);
        let visible_rows = if pictures { 3 } else { VISIBLE_ROWS };
        let first_row = (self.selected / COLS).saturating_sub(visible_rows - 1);
        let size = if pictures { 168.0 } else { 220.0 };
        for (row, cards) in self.cards.chunks(COLS).enumerate().skip(first_row).take(visible_rows) {
            let step = if pictures {
                240.0
            } else if cards.len() == COLS {
                252.0
            } else {
                292.0
            };
            let cols = if pictures { COLS } else { cards.len() };
            let margin = (W - (cols - 1) as f32 * step - size) / 2.0;
            let y = if pictures {
                230.0 + (row - first_row) as f32 * 245.0
            } else if many {
                262.0 + (row - first_row) as f32 * 344.0
            } else {
                390.0
            };
            for (col, card) in cards.iter().enumerate() {
                let x = margin + col as f32 * step;
                let on = row * COLS + col == self.selected;
                if on {
                    g.rounded(
                        x - 7.0,
                        y - 7.0,
                        size + 14.0,
                        size + 14.0,
                        (size + 14.0) / 2.0,
                        WHITE,
                        1.0,
                    );
                }
                avatars::draw(g, card.avatar, x, y, size);
                let name_y = y + size + 20.0;
                center(
                    card.name.as_ref(),
                    x + size / 2.0,
                    name_y,
                    if on { WHITE } else { TEXT },
                );
            }
        }
    }
}

impl App {
    pub(super) fn choose_profile(&mut self, i: usize, note: &str) {
        let cards = self
            .profiles
            .iter()
            .map(|p| Card {
                avatar: p.avatar,
                name: self.g.text(self.g.f_row, &p.name, 222),
            })
            .collect();
        self.mode = Mode::Picker(Box::new(Picker::new(&self.g, Target::Profile, cards, i, note)));
    }

    pub(super) fn switch_profiles(&mut self) {
        let Some(selected) = self.active else { return };
        self.reload_profile(None, None);
        self.switch_from = Some(selected);
        self.choose_profile(selected, "");
    }

    fn choose_picture(&mut self, i: usize) {
        let cards = avatars::NAMES
            .iter()
            .enumerate()
            .map(|(avatar, name)| Card {
                avatar,
                name: self.g.text(self.g.f_row, name, 222),
            })
            .collect();
        let selected = self.profiles[i].avatar;
        self.mode = Mode::Picker(Box::new(Picker::new(&self.g, Target::Picture(i), cards, selected, "")));
    }

    pub(super) fn picker_key(&mut self, dx: i32, dy: i32, ok: bool, back: bool) {
        let editing = self.editing.filter(|_| self.manager());
        let Mode::Picker(p) = &mut self.mode else { return };
        let selected = p.selected;
        match p.target {
            Target::Profile if back => {
                if let Some(i) = self.switch_from.take() {
                    self.reload_profile(Some(i), None);
                }
            }
            Target::Profile if ok => self.select_profile(selected),
            Target::Picture(i) if back => self.manage_profile(i),
            Target::Picture(i) if ok && editing == Some(i) => {
                let mut list = self.profiles.clone();
                list[i].avatar = selected;
                if self.update_profiles(list) {
                    self.manage_profile(i);
                }
            }
            _ => p.selected = move_card(selected, p.cards.len(), dx, dy),
        }
    }

    fn select_profile(&mut self, i: usize) {
        if self.active.is_some() {
            return;
        }
        if self.profiles[i].pin.is_empty() {
            self.reload_profile(Some(i), None);
        } else if self.pin_retry.is_some_and(|until| until > Instant::now()) {
            self.choose_profile(i, "Повторите попытку через несколько секунд");
        } else {
            self.ask(Ask::Unlock(i), "", &self.profiles[i].name.clone(), "ПИН-код", "");
        }
    }

    pub(super) fn profile_entries(&self) -> Vec<Entry> {
        self.profiles
            .iter()
            .enumerate()
            .map(|(i, p)| Entry {
                act: Act::Profile(i),
                title: p.name.clone(),
                desc: if Some(i) == self.active {
                    "Сейчас активен"
                } else if p.pin.is_empty() {
                    "Без ПИН-кода"
                } else {
                    "Защищён ПИН-кодом"
                }
                .into(),
                value: Value::Profile {
                    avatar: p.avatar,
                    role: p.role.display_label().into(),
                },
            })
            .chain(std::iter::once(Entry {
                act: Act::AddProfile,
                title: "Добавить профиль".into(),
                desc: "Создать профиль: администратор, взрослый или детский.".into(),
                value: Value::Text("Добавить".into()),
            }))
            .collect()
    }

    pub(super) fn add_profile(&mut self) {
        self.show_menu(
            "Выберите роль",
            Role::ALL
                .into_iter()
                .map(|r| (Opt::NewProfile(r), r.display_label().into()))
                .collect(),
            0,
        );
    }

    pub(super) fn manage_profile(&mut self, i: usize) {
        if self.editing == Some(i) {
            self.show_settings();
        } else {
            self.reload_profile(self.active, Some(i));
        }
    }

    pub(super) fn identity_entries(&self, i: usize) -> Vec<Entry> {
        let p = &self.profiles[i];
        let row = |act, title: &str, desc: &str, value: &str| Entry {
            act,
            title: title.into(),
            desc: desc.into(),
            value: Value::Text(value.into()),
        };
        let mut rows = vec![
            row(
                Act::ProfileName,
                "Имя",
                "Имя, отображаемое при выборе профиля.",
                &p.name,
            ),
            row(
                Act::ProfilePicture,
                "Аватар профиля",
                "Выберите персонажа для профиля.",
                avatars::NAMES[p.avatar],
            ),
            row(
                Act::ProfilePin,
                "ПИН-код профиля",
                "Необязательный 4-значный код для входа.",
                if p.pin.is_empty() {
                    "Задать ПИН"
                } else {
                    "Сменить ПИН"
                },
            ),
        ];
        if !p.pin.is_empty() {
            rows.push(row(
                Act::RemovePin,
                "Удалить ПИН-код",
                "Профиль будет открываться без кода.",
                "Удалить",
            ));
        }
        if self.can_delete_profile(i) {
            rows.push(row(
                Act::DeleteProfile,
                "Удалить профиль",
                "Удаляет настройки, аккаунты и кэш этого профиля с ТВ.",
                "Удалить",
            ));
        }
        rows
    }

    fn installed_apps(&self) -> Vec<(&str, &str)> {
        let mut apps: Vec<_> = self
            .all_apps()
            .map(|app| (app.title.as_str(), app.id.as_str()))
            .collect();
        apps.sort_unstable();
        apps.dedup();
        apps
    }

    pub(super) fn allowed_app_entries(&self, i: usize) -> Vec<Entry> {
        let p = &self.profiles[i];
        let apps = self.installed_apps();
        let count = apps.iter().filter(|(_, id)| p.allows(id)).count();
        std::iter::once(Entry {
            act: Act::None,
            title: format!("Разрешено приложений: {count}"),
            desc: "В детском профиле видны только включённые приложения. OK — переключить.".into(),
            value: Value::Text(String::new()),
        })
        .chain(apps.into_iter().enumerate().map(|(n, (title, id))| Entry {
            act: Act::AllowedApp(n),
            title: jellyfin::clip(title, 40),
            desc: String::new(),
            value: Value::Switch(p.allows(id)),
        }))
        .collect()
    }

    pub(super) fn toggle_allowed_app(&mut self, i: usize, n: usize) {
        if self.profiles[i].role != Role::Kid {
            return;
        }
        let Some((_, id)) = self.installed_apps().get(n).copied() else {
            return;
        };
        let mut list = self.profiles.clone();
        let apps = &mut list[i].apps;
        if apps.iter().any(|app| app == id) {
            apps.retain(|app| app != id);
        } else {
            apps.push(id.into());
        }
        if self.update_profiles(list) {
            self.show_settings();
        }
    }

    pub(super) fn toggle_recap_search(&mut self, i: usize) {
        if self.profiles[i].role == Role::Kid {
            return;
        }
        let mut list = self.profiles.clone();
        list[i].recap_search = !list[i].recap_search;
        if self.update_profiles(list) {
            self.show_settings();
        }
    }

    fn update_profiles(&mut self, list: Vec<Profile>) -> bool {
        match profiles::save(&self.luna.root, &list) {
            Ok(()) => {
                self.profiles = list;
                self.profile_label = self.active.filter(|_| self.profiles.len() > 1).and_then(|i| {
                    self.g
                        .text(self.g.f_label, &jellyfin::clip(&self.profiles[i].name, 13), 0)
                });
                true
            }
            Err(e) => self.profile_save_error(e),
        }
    }

    fn profile_save_error(&mut self, e: std::io::Error) -> bool {
        log(&format!("profiles: {e}"));
        self.show_menu("Не удалось сохранить профиль", vec![(Opt::Close, "ОК".into())], 0);
        false
    }

    fn can_delete_profile(&self, i: usize) -> bool {
        self.manager()
            && self.editing == Some(i)
            && self.active != Some(i)
            && self.profiles.get(i).is_some_and(|p| p.slot != 0)
    }

    fn delete_profile(&mut self, i: usize) {
        let Some(active) = self.active.filter(|_| self.can_delete_profile(i)) else {
            return;
        };
        let mut list = self.profiles.clone();
        let slot = list.remove(i).slot;
        if let Err(e) = profiles::save(&self.luna.root, &list) {
            self.profile_save_error(e);
            return;
        }
        self.profiles = list;
        self.reload_profile(Some(active - usize::from(active > i)), None);
        self.last_settings = (0, i.min(self.profiles.len() - 1), true);
        self.show_settings();
        if let Err(e) = profiles::clear_data(&self.luna.root, slot) {
            log(&format!("profiles: could not clear deleted profile data: {e}"));
            self.show_menu(
                "Профиль удалён, но не удалось очистить локальные данные",
                vec![(Opt::Close, "ОК".into())],
                0,
            );
        }
    }

    pub(super) fn account_option(&mut self, opt: &Opt) {
        if !self.manager() {
            return;
        }
        match *opt {
            Opt::NewProfile(r) if self.editing.is_none() && self.device_settings.is_none() => {
                self.ask(Ask::NewProfile(r), "Новый профиль", r.display_label(), "Имя", "")
            }
            Opt::RenameProfile(i) => self.ask(
                Ask::ProfileName(i),
                "Переименовать профиль",
                "Введите новое имя.",
                "Имя",
                &self.profiles[i].name.clone(),
            ),
            Opt::ProfilePin(i) => self.ask(
                Ask::ProfilePin(i),
                "ПИН-код профиля",
                "Введите 4-значный ПИН-код.",
                "Новый ПИН",
                "",
            ),
            Opt::RemovePin(i) => self.show_menu(
                "Удалить ПИН-код этого профиля?",
                vec![(Opt::Close, "Отмена".into()), (Opt::ClearPin(i), "Удалить ПИН".into())],
                0,
            ),
            Opt::ClearPin(i) => {
                let mut list = self.profiles.clone();
                list[i].pin.clear();
                if self.update_profiles(list) {
                    self.manage_profile(i);
                }
            }
            Opt::ProfilePicture(i) => self.choose_picture(i),
            Opt::ConfirmDeleteProfile(i) if self.can_delete_profile(i) => self.show_menu(
                &format!("Удалить «{}» и все его данные с этого ТВ?", self.profiles[i].name),
                vec![
                    (Opt::Close, "Отмена".into()),
                    (Opt::DeleteProfile(i), "Удалить профиль".into()),
                ],
                0,
            ),
            Opt::DeleteProfile(i) => self.delete_profile(i),
            _ => {}
        }
    }

    pub(super) fn answer_account(&mut self, ask: Ask, value: String) {
        if let Ask::Unlock(i) = ask {
            if self.active.is_some() {
                return;
            }
            if !self.profiles[i].pin.is_empty() && self.profiles[i].pin == value {
                self.reload_profile(Some(i), None);
            } else {
                self.pin_retry = Some(Instant::now() + Duration::from_secs(3));
                self.choose_profile(i, "Неверный ПИН-код · повторите через пару секунд");
            }
            return;
        }
        if !self.manager() {
            return;
        }
        let mut list = self.profiles.clone();
        let new = matches!(ask, Ask::NewProfile(_));
        let i = match ask {
            Ask::NewProfile(role) if profiles::valid_name(&value) => {
                let i = list.len();
                let slot = match profiles::reserve_slot(&self.luna.root, &list) {
                    Ok(slot) => slot,
                    Err(e) => {
                        self.profile_save_error(e);
                        return;
                    }
                };
                let root = profiles::data_root(&self.luna.root, slot);
                if let Err(e) = Prefs::init_profile(&self.luna.root, &root) {
                    self.profile_save_error(e);
                    return;
                }
                let mut profile = Profile::new(slot, value, role);
                profile.avatar = i % profiles::AVATAR_COUNT;
                list.push(profile);
                i
            }
            Ask::ProfileName(i) if profiles::valid_name(&value) => {
                list[i].name = value;
                i
            }
            Ask::ProfilePin(i) if value.len() == profiles::NEW_PIN_LEN && profiles::valid_pin(&value) => {
                return self.ask(
                    Ask::ConfirmPin(i, value),
                    "Подтвердите ПИН-код",
                    "Введите новый ПИН-код ещё раз.",
                    "ПИН-код",
                    "",
                );
            }
            Ask::ConfirmPin(i, first) if first == value => {
                list[i].pin = value;
                i
            }
            Ask::ConfirmPin(i, _) => {
                return self.ask(
                    Ask::ProfilePin(i),
                    "ПИН-код профиля",
                    "ПИН-коды не совпали. Введите новый код.",
                    "Новый ПИН",
                    "",
                );
            }
            Ask::ProfileName(i) => {
                return self.ask(
                    Ask::ProfileName(i),
                    "Переименовать профиль",
                    "Имя должно быть длиной от 1 до 20 символов.",
                    "Имя",
                    &value,
                )
            }
            Ask::NewProfile(r) => {
                return self.ask(
                    Ask::NewProfile(r),
                    "Новый профиль",
                    "Имя должно быть длиной от 1 до 20 символов.",
                    "Имя",
                    &value,
                )
            }
            _ => return,
        };
        if self.update_profiles(list) {
            if new {
                self.manage_profile(i);
                self.choose_picture(i);
            } else {
                self.manage_profile(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::move_card;

    #[test]
    fn profile_grid_does_not_wrap_or_select_missing_cards() {
        assert_eq!(move_card(6, 9, 1, 0), 6);
        assert_eq!(move_card(6, 9, 0, 1), 8);
        assert_eq!(move_card(7, 9, -1, 0), 7);
        assert_eq!(move_card(8, 9, 0, 1), 8);
        assert_eq!(move_card(8, 9, 0, -1), 1);
        assert_eq!(move_card(0, 1, 1, 0), 0);
    }
}
