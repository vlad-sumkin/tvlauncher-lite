use crate::data::{write_private, DIR};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

pub const AVATAR_COUNT: usize = crate::avatars::NAMES.len();
pub const NEW_PIN_LEN: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Manager,
    Adult,
    Kid,
}

impl Role {
    pub const ALL: [Self; 3] = [Self::Manager, Self::Adult, Self::Kid];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manager => "Manager",
            Self::Adult => "Adult",
            Self::Kid => "Kid",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Manager => "Администратор",
            Self::Adult => "Взрослый",
            Self::Kid => "Детский",
        }
    }
}

#[derive(Clone)]
pub struct Profile {
    pub slot: usize,
    pub name: String,
    pub avatar: usize,
    pub role: Role,
    pub pin: String,
    pub apps: Vec<String>,
    pub recap_search: bool,
}

impl Profile {
    pub fn new(slot: usize, name: String, role: Role) -> Self {
        Self {
            slot,
            name,
            avatar: 0,
            role,
            pin: String::new(),
            apps: vec![],
            recap_search: role != Role::Kid,
        }
    }

    pub fn allows_recap_search(&self) -> bool {
        self.role != Role::Kid && self.recap_search
    }

    pub fn allows(&self, app: &str) -> bool {
        self.role != Role::Kid || self.apps.iter().any(|id| id == app)
    }
}

pub fn valid_pin(pin: &str) -> bool {
    pin.is_empty() || ((4..=8).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit()))
}

pub fn valid_name(name: &str) -> bool {
    (1..=20).contains(&name.chars().count()) && !name.chars().any(char::is_control)
}

pub fn load(root: &str) -> io::Result<Vec<Profile>> {
    let bytes = match fs::read(format!("{root}{DIR}/profiles.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(vec![Profile::new(0, "Владелец".into(), Role::Manager)])
        }
        Err(e) => return Err(e),
    };
    let v: Value = serde_json::from_slice(&bytes)?;
    let parse = || {
        let mut slots = HashSet::new();
        let list: Vec<_> = v
            .as_array()
            .or_else(|| v["profiles"].as_array())?
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let slot = match p.get("slot") {
                    Some(slot) => usize::try_from(slot.as_u64()?).ok()?,
                    None if v.is_array() => i,
                    None => return None,
                };
                let name = p["name"].as_str()?.to_string();
                let role = Role::ALL.into_iter().find(|r| p["role"].as_str() == Some(r.label()))?;
                let pin = p["pin"].as_str()?.to_string();
                let apps: Vec<String> = serde_json::from_value(p["apps"].clone()).ok()?;
                let avatar = p["avatar"]
                    .as_u64()
                    .and_then(|id| usize::try_from(id).ok())
                    .filter(|&id| id < AVATAR_COUNT)
                    .unwrap_or(i % 6); // Keep the original six-picture assignment for profiles without a saved choice.
                (valid_name(&name) && valid_pin(&pin) && slots.insert(slot)).then_some(Profile {
                    slot,
                    name,
                    role,
                    pin,
                    apps,
                    avatar,
                    recap_search: role != Role::Kid && p["recapSearch"].as_bool().unwrap_or(true),
                })
            })
            .collect::<Option<_>>()?;
        let owner = list.first()?;
        (owner.slot == 0 && owner.role == Role::Manager).then_some(list)
    };
    parse().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid profiles.json"))
}

pub fn save(root: &str, list: &[Profile]) -> io::Result<()> {
    fs::create_dir_all(format!("{root}{DIR}"))?;
    let shifted = list.iter().enumerate().any(|(i, p)| p.slot != i);
    let list: Vec<_> = list
        .iter()
        .map(|p| json!({"slot": p.slot, "name": p.name, "role": p.role.label(), "pin": p.pin, "apps": p.apps, "avatar": p.avatar, "recapSearch": p.allows_recap_search()}))
        .collect();
    // Older launchers must not interpret a shifted roster as directory indices.
    let roster = if shifted {
        json!({"profiles": list})
    } else {
        json!(list)
    };
    write_private(&format!("{root}{DIR}/profiles.json"), &serde_json::to_vec(&roster)?)
}

pub fn data_root(root: &str, slot: usize) -> String {
    if slot == 0 {
        root.into()
    } else {
        format!("{root}{DIR}/profiles/{slot}")
    }
}

pub fn reserve_slot(root: &str, list: &[Profile]) -> io::Result<usize> {
    fs::create_dir_all(format!("{root}{DIR}/profiles"))?;
    for slot in 1..=usize::MAX {
        let path = data_root(root, slot);
        if list.iter().any(|p| p.slot == slot) || Path::new(&format!("{path}.deleted")).try_exists()? {
            continue;
        }
        match fs::create_dir(&path) {
            Ok(()) => return Ok(slot),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free profile slots"))
}

pub fn clear_data(root: &str, slot: usize) -> io::Result<()> {
    if slot == 0 {
        return Err(io::Error::other("the owner shares the device data directory"));
    }
    fs::create_dir_all(format!("{root}{DIR}/profiles"))?;
    let path = data_root(root, slot);
    let deleted = format!("{path}.deleted");
    match fs::rename(&path, &deleted) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    // An empty file reserves the retired slot and blocks stale workers from recreating its cache.
    let retired = fs::OpenOptions::new().write(true).create_new(true).open(&path);
    let removed = match fs::remove_dir_all(&deleted) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    };
    retired.and(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn legacy_owner_and_isolated_restricted_profile() {
        let dir = std::env::temp_dir().join(format!("tvlauncher-profiles-{}", std::process::id()));
        let root = dir.to_str().unwrap();
        let mut list = load(root).unwrap();
        assert_eq!(data_root(root, 0), root);
        assert!(list[0].allows("any"));
        assert!(list[0].allows_recap_search());
        list[0].recap_search = false;
        let mut kid = Profile::new(1, "Kids".into(), Role::Kid);
        kid.apps.push("allowed".into());
        kid.pin = "0123".into();
        kid.avatar = 4;
        kid.recap_search = true;
        assert!(!kid.allows_recap_search());
        list.push(kid);
        list.push(Profile::new(2, "Guest".into(), Role::Adult));
        save(root, &list).unwrap();
        let list = load(root).unwrap();
        assert!(!list[0].allows_recap_search());
        assert!(!list[1].allows_recap_search());
        assert!(list[2].allows_recap_search());
        assert!(!list[1].allows("new"));
        assert!(list[1].allows("allowed"));
        assert_eq!(list[1].pin, "0123");
        assert_eq!(list[1].avatar, 4);
        assert_ne!(data_root(root, 0), data_root(root, 1));
        let path = format!("{root}{DIR}/profiles.json");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let mut stored: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        stored[1]["recapSearch"] = true.into();
        std::fs::write(&path, stored.to_string()).unwrap();
        assert!(!load(root).unwrap()[1].allows_recap_search());
        std::fs::write(path, "[]").unwrap();
        assert!(load(root).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_a_legacy_profile_keeps_other_accounts_in_their_slots() {
        let dir = std::env::temp_dir().join(format!("tvlauncher-delete-profile-{}", std::process::id()));
        let root = dir.to_str().unwrap();
        fs::create_dir_all(format!("{root}{DIR}")).unwrap();
        let roster = format!("{root}{DIR}/profiles.json");
        fs::write(
            &roster,
            br#"[
            {"name":"Owner","role":"Manager","pin":"","apps":[]},
            {"name":"Guest","role":"Adult","pin":"","apps":[]},
            {"name":"Kids","role":"Kid","pin":"0123","apps":["allowed"]}
        ]"#,
        )
        .unwrap();
        let mut list = load(root).unwrap();
        assert!(list[0].allows_recap_search());
        assert!(list[1].allows_recap_search());
        assert!(!list[2].allows_recap_search());
        for p in &list {
            let data = format!("{}{DIR}", data_root(root, p.slot));
            fs::create_dir_all(&data).unwrap();
            fs::write(format!("{data}/state.json"), &p.name).unwrap();
        }
        let removed = list.remove(1);
        save(root, &list).unwrap();
        clear_data(root, removed.slot).unwrap();
        assert!(Path::new(&data_root(root, 1)).is_file());
        assert!(fs::create_dir_all(format!("{}{DIR}/cache", data_root(root, 1))).is_err());
        assert!(clear_data(root, 0).is_err());
        let list = load(root).unwrap();
        assert_eq!(list.iter().map(|p| p.slot).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(list[1].pin, "0123");
        assert!(list[1].allows("allowed"));
        for p in &list {
            assert_eq!(
                fs::read_to_string(format!("{}{DIR}/state.json", data_root(root, p.slot))).unwrap(),
                p.name,
            );
        }
        let stored: Value = serde_json::from_slice(&fs::read(roster).unwrap()).unwrap();
        assert!(stored.as_array().is_none());
        assert_eq!(reserve_slot(root, &list).unwrap(), 3);
        fs::remove_dir_all(dir).unwrap();
    }
}
