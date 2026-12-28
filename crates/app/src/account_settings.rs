//! Each account's own settings. `settings.json` holds, as it always did, the settings in force:
//! those of the account in use ([`Settings::settings_of`]) and those of the TV itself ([`TV`]).
//! What the other accounts set waits beside them ([`Settings::other_accounts`]) until one of them
//! is switched to. So a backup stays one file that older versions and YTNative read (they see the
//! settings of the account in use), and a file or backup of theirs starts every account off with
//! the settings in it.

use crate::settings::Settings;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub type Part = Map<String, Value>;

/// The guest's key among the accounts (their ids are never empty).
pub const GUEST: &str = "";

/// The settings every account shares, by their names in the file: what depends on the TV, its
/// network or its room, and what governs things kept once for the whole TV (the downloads, the
/// "Play next" queue, the search history, the settings PIN). All others are each account's own.
pub const TV: &[&str] = &[
    // The picture and sound the TV can do.
    "max_height",
    "min_height",
    "codec",
    "hdr",
    "engine",
    "fast_video_start",
    "audio_delay_ms",
    "device_checked",
    // The screen, and how fast the TV is.
    "ui_scale",
    "liquid_glass",
    "idle_blank_secs",
    "frame_meter",
    "tv_warnings",
    "tv_warn_temp",
    "tv_warn_cpu",
    "tv_keyboard",
    "home_recommendations",
    // The network, and the phones.
    "proxy_url",
    "doh",
    "sb_alt_server",
    "dial_enabled",
    "device_name",
    "lounge_enabled",
    "lounge_connect_notice",
    "lounge_close_on_disconnect",
    // The app and its accounts.
    "auto_update",
    "show_whats_new",
    "last_seen_version",
    "ask_sign_in",
    "ask_who_at_start",
    "account_one_press",
    "hide_guest",
    "settings_pin",
    // Kept once for the TV.
    "download_quality",
    "download_usb",
    "download_while_watching",
    "auto_channels",
    "auto_quality",
    "auto_keep",
    "keep_play_next",
    "search_history",
    "ai_reported",
];

/// What says whose settings these are; no settings themselves.
const KEEPING: [&str; 2] = ["settings_of", "other_accounts"];

fn own(key: &str) -> bool {
    !TV.contains(&key) && !KEEPING.contains(&key)
}

/// What [`Settings::adopt`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Adopted {
    /// Something to save.
    pub changed: bool,
    /// The settings in force may be others than before.
    pub switched: bool,
}

impl Settings {
    fn whole(&self) -> Part {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m,
            _ => Part::new(),
        }
    }

    /// The account's own settings among these.
    fn own_part(&self) -> Part {
        let mut m = self.whole();
        m.retain(|k, _| own(k));
        m
    }

    /// The TV's settings of these, with an account's own. One `part` does not have (it is newer
    /// than the last time the account was used) is at its default, not at this account's.
    fn with_part(&self, part: Part) -> Settings {
        let mut m = self.whole();
        m.retain(|k, _| TV.contains(&k.as_str()));
        m.extend(part.into_iter().filter(|(k, _)| own(k)));
        Settings::from_json(Some(Value::Object(m)))
    }

    /// Puts in force the settings of `current` ([`GUEST`]: nobody signed in), the one in use of
    /// the accounts `ids`. An account new on this TV starts with a copy of the settings in force
    /// when it came, limits included; so does each one after the update that brought this.
    pub fn adopt(&mut self, current: &str, ids: &[String]) -> Adopted {
        let mut done = Adopted::default();
        // Playlists pinned before pins were kept per account belong to the one in use (#71).
        let pinned_by = self.settings_of.clone().unwrap_or_else(|| current.to_string());
        if pinned_by != GUEST {
            self.bind_pins(&pinned_by);
        }
        if self.settings_of.as_deref() != Some(current) {
            let mut others = std::mem::take(&mut self.other_accounts);
            let next = others.remove(current);
            if let Some(old) = self.settings_of.take() {
                // An account's first, made-up id: it goes on under its real one.
                if !(old.starts_with("local-") && !ids.contains(&old)) {
                    others.insert(old, self.own_part());
                }
                done.switched = true;
            }
            // The last account signed out: the TV goes on as it was (its limits too).
            if let Some(part) = next.filter(|_| current != GUEST || !ids.is_empty()) {
                *self = self.with_part(part);
                done.switched = true;
            }
            self.other_accounts = others;
            self.settings_of = Some(current.to_string());
            done.changed = true;
        }
        let guest = (!ids.is_empty()).then_some(GUEST);
        let new: Vec<&str> = ids.iter().map(String::as_str).chain(guest).filter(|id| *id != current && !self.other_accounts.contains_key(*id)).collect();
        if !new.is_empty() {
            let part = self.own_part();
            self.other_accounts.extend(new.into_iter().map(|id| (id.to_string(), part.clone())));
            done.changed = true;
        }
        done
    }

    /// The settings `account` would have in force.
    fn of(&self, account: &str) -> Settings {
        match self.other_accounts.get(account) {
            Some(part) if self.settings_of.as_deref() != Some(account) => self.with_part(part.clone()),
            _ => self.clone(),
        }
    }

    /// Makes a change in every account's settings: one that follows from something the whole TV
    /// shares (a playlist on this TV renamed or deleted).
    pub fn edit_all(&mut self, f: impl Fn(&mut Settings)) {
        let others = std::mem::take(&mut self.other_accounts);
        let edited: BTreeMap<String, Part> = others
            .into_iter()
            .map(|(id, part)| {
                let mut s = self.with_part(part);
                f(&mut s);
                (id, s.own_part())
            })
            .collect();
        self.other_accounts = edited;
        f(self);
    }

    /// The account in use has limits (child mode, a daily watch limit) that the PIN guards.
    pub fn limits_locked(&self) -> bool {
        !self.settings_pin.is_empty() && (self.child_mode || self.watch_limit_mins > 0)
    }

    /// Going from this account to `to` takes the settings PIN: it would get around the limits of
    /// this one. Each account has its own minutes, so under a watch limit every switch counts.
    pub fn switch_locked(&self, to: &str) -> bool {
        if !self.limits_locked() || self.watch_limit_mins > 0 {
            return self.limits_locked();
        }
        let to = self.of(to);
        let as_strict = to.child_mode
            && (!self.approved_only || to.approved_only && to.approved_channels.iter().all(|c| crate::approved::contains(&self.approved_channels, &c.id)));
        !as_strict
    }

    /// An option (its change) is one of the TV's, the same for every account.
    pub fn is_tv_wide(&self, change: fn(&mut Settings, i32)) -> bool {
        let mut s = self.clone();
        s.other_accounts.clear();
        let before = s.whole();
        change(&mut s, 1);
        let after = s.whole();
        let mut changed = after.iter().filter(|(k, v)| before.get(*k) != Some(v)).peekable();
        changed.peek().is_some() && changed.all(|(k, _)| !own(k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yt_core::channel_groups::ChannelRef;

    fn ids(l: &[&str]) -> Vec<String> {
        l.iter().map(|x| x.to_string()).collect()
    }

    /// Through the file and back.
    fn saved(s: &Settings) -> Settings {
        Settings::from_json(Some(serde_json::to_value(s).unwrap()))
    }

    #[test]
    fn the_tvs_settings_exist() {
        let all = Settings::default().whole();
        for k in TV {
            assert!(all.contains_key(*k), "{k}");
        }
    }

    #[test]
    fn an_update_gives_every_account_the_settings_there_were() {
        let old = serde_json::json!({ "accent": "green", "max_height": 2160, "device_checked": true });
        let mut s = Settings::from_json(Some(old));
        assert_eq!(s.adopt("a", &ids(&["a", "b"])), Adopted { changed: true, switched: false });
        assert_eq!(s.accent, "green");
        s.accent = "blue".into();
        s.max_height = 1440;
        let mut s = saved(&s);
        assert!(s.adopt("b", &ids(&["a", "b"])).switched);
        // Its own from before; the TV's are shared.
        assert_eq!((s.accent.as_str(), s.max_height), ("green", 1440));
        s.accent = "purple".into();
        s.adopt(GUEST, &ids(&["a", "b"]));
        assert_eq!(s.accent, "green");
        let mut s = saved(&s);
        s.adopt("a", &ids(&["a", "b"]));
        assert_eq!(s.accent, "blue");
        s.adopt("b", &ids(&["a", "b"]));
        assert_eq!(s.accent, "purple");
        assert_eq!(s.adopt("b", &ids(&["a", "b"])), Adopted::default(), "nothing to save");
    }

    #[test]
    fn a_new_account_starts_with_the_settings_in_force() {
        let mut s = Settings::default();
        s.adopt(GUEST, &[]);
        s.child_mode = true;
        s.adopt("a", &ids(&["a"]));
        assert!(s.child_mode);
        s.accent = "blue".into();
        // A brand account found later, and a second sign-in.
        s.adopt("a", &ids(&["a", "brand"]));
        s.accent = "orange".into();
        s.adopt("b", &ids(&["a", "brand", "b"]));
        assert_eq!(s.accent, "orange");
        s.adopt("brand", &ids(&["a", "brand", "b"]));
        assert_eq!((s.accent.as_str(), s.child_mode), ("blue", true));
    }

    #[test]
    fn signing_out_keeps_the_settings_and_signing_in_again_finds_them() {
        let mut s = Settings::default();
        s.adopt("a", &ids(&["a"]));
        s.accent = "blue".into();
        s.child_mode = true;
        s.adopt(GUEST, &[]);
        assert_eq!((s.accent.as_str(), s.child_mode), ("blue", true));
        s.accent = "green".into();
        s.adopt("a", &ids(&["a"]));
        assert_eq!(s.accent, "blue");
    }

    #[test]
    fn a_made_up_id_becomes_the_real_one() {
        let mut s = Settings::default();
        s.adopt("local-12", &ids(&["local-12"]));
        s.accent = "blue".into();
        s.adopt("a", &ids(&["a"]));
        assert_eq!(s.accent, "blue");
        assert!(!s.other_accounts.contains_key("local-12"));
    }

    #[test]
    fn an_older_backup_is_everyones() {
        let mut s = Settings::default();
        s.adopt("a", &ids(&["a", "b"]));
        s.adopt("b", &ids(&["a", "b"]));
        s.accent = "blue".into();
        // Restored over them: a file from YTNative, or from before this.
        let mut s = Settings::from_json(Some(serde_json::json!({ "accent": "orange" })));
        s.adopt("b", &ids(&["a", "b"]));
        assert_eq!(s.accent, "orange");
        s.adopt("a", &ids(&["a", "b"]));
        assert_eq!(s.accent, "orange");
    }

    #[test]
    fn pinned_playlists_stay_with_the_account_that_pinned_them() {
        let mut s = Settings::default();
        s.pinned.push(("Mine".into(), "VLPL1".into(), None));
        s.adopt("a", &ids(&["a", "b"]));
        assert!(s.pin_shown_for("VLPL1", "a"));
        s.adopt("b", &ids(&["a", "b"]));
        assert!(!s.pin_shown_for("VLPL1", "b"));
    }

    #[test]
    fn a_change_for_every_account() {
        let mut s = Settings::default();
        s.pinned.push(("List".into(), "tv-1".into(), None));
        s.adopt("a", &ids(&["a", "b"]));
        s.edit_all(|s| s.unpin("tv-1"));
        assert!(s.pinned.is_empty());
        s.adopt("b", &ids(&["a", "b"]));
        assert!(s.pinned.is_empty());
    }

    #[test]
    fn limits_are_not_left_without_the_pin() {
        let all = ids(&["kid", "kid2", "parent"]);
        let mut s = Settings { child_mode: true, ..Default::default() };
        s.adopt("kid", &all);
        s.adopt("parent", &all);
        s.child_mode = false;
        assert!(!s.switch_locked("kid"));
        s.settings_pin = "hash".into();
        assert!(!s.switch_locked("kid"), "from an account without limits");
        s.adopt("kid", &all);
        assert!(s.switch_locked("parent"));
        assert!(!s.switch_locked("kid2"), "as strict");
        assert!(!s.switch_locked("new"), "it would start with this one's limits");
        // Approved channels: no others may be allowed there.
        s.approved_only = true;
        assert!(s.switch_locked("kid2"));
        s.adopt("kid2", &all);
        s.approved_only = true;
        s.approved_channels = vec![ChannelRef { id: "UC1".into(), title: "One".into(), icon: None }];
        s.adopt("kid", &all);
        assert!(s.switch_locked("kid2"));
        s.approved_channels = vec![ChannelRef { id: "UC1".into(), title: "One".into(), icon: None }];
        assert!(!s.switch_locked("kid2"));
        // Another account has its own minutes.
        s.watch_limit_mins = 30;
        assert!(s.switch_locked("kid2"));
        s.settings_pin.clear();
        assert!(!s.switch_locked("parent"), "no PIN to ask for");
    }

    #[test]
    fn options_say_whether_they_are_the_tvs() {
        let s = Settings::default();
        assert!(s.is_tv_wide(|s, _| s.liquid_glass = !s.liquid_glass));
        assert!(!s.is_tv_wide(|s, _| s.subtitles = !s.subtitles));
        assert!(!s.is_tv_wide(|_, _| {}));
    }
}
