//! "Video length": narrows Home and Subscriptions to short, medium or long videos. (Channel
//! groups come from feeds that give no length.)

use yt_core::model::{Item, ItemKind};

pub const ANY: &str = "any";
pub const ALL: &[&str] = &[ANY, "under 10", "10 to 30", "over 30"];
/// The menu of this choice alone, among the tabs' menus (`YtArg::SectionMenu`).
pub const MENU: &str = "video length";

pub fn index(v: &str) -> usize {
    ALL.iter().position(|l| *l == v).unwrap_or(0)
}

pub fn label(v: &str) -> &'static str {
    ["Any length", "Under 10 minutes", "10 to 30 minutes", "Over 30 minutes"][index(v)]
}

/// The card stays with length `v` chosen. A video whose length YouTube does not give stays (the
/// list signed out is made from feeds without lengths); what has none (a live stream, a mix, a
/// playlist) goes.
pub fn fits(v: &str, it: &Item) -> bool {
    let choice = index(v);
    if choice == 0 {
        return true;
    }
    let ms = match it.kind {
        ItemKind::Short => 60_000,
        ItemKind::Video => match it.badge.as_deref().and_then(crate::store::parse_duration) {
            Some(ms) => ms,
            None => return true,
        },
        _ => return false,
    };
    let of = match ms {
        0..600_000 => 1,
        600_000..=1_800_000 => 2,
        _ => 3,
    };
    of == choice
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(kind: ItemKind, badge: Option<&str>) -> Item {
        Item { kind, badge: badge.map(Into::into), ..Default::default() }
    }

    #[test]
    fn each_video_fits_one_length() {
        for (badge, at) in [("0:45", 1), ("9:59", 1), ("10:00", 2), ("30:00", 2), ("30:01", 3), ("1:02:03", 3)] {
            let v = card(ItemKind::Video, Some(badge));
            let hits: Vec<usize> = (1..ALL.len()).filter(|i| fits(ALL[*i], &v)).collect();
            assert_eq!(hits, [at], "{badge}");
            assert!(fits(ANY, &v));
        }
    }

    #[test]
    fn cards_without_a_length() {
        assert!(fits("over 30", &card(ItemKind::Video, None)), "unknown is not hidden");
        assert!(!fits("over 30", &card(ItemKind::Live, Some("LIVE"))));
        assert!(fits(ANY, &card(ItemKind::Live, Some("LIVE"))));
        assert!(fits("under 10", &card(ItemKind::Short, None)) && !fits("10 to 30", &card(ItemKind::Short, None)));
        assert!(!fits("under 10", &card(ItemKind::Playlist, Some("12 videos"))));
    }
}
