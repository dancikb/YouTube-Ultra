//! Keeping YouTube's "Watch later" list tidy: what happens to a video of it that was watched to
//! its end (Settings > Content filters), and the page's "Remove watched" button. Both change the
//! list on the account, so the first is off until chosen and the second asks first.

use yt_core::actions::WATCH_LATER;
use yt_core::session::Session;

/// The setting's values.
pub const KEEP: &str = "keep";
pub const ASK: &str = "ask";
pub const REMOVE: &str = "remove";
pub const CHOICES: &[&str] = &[KEEP, ASK, REMOVE];

/// Videos taken out in one request.
const BATCH: usize = 40;

/// What became of the list (a worker's answer).
#[derive(Debug, PartialEq)]
pub enum Tidied {
    /// Nothing to do: the video that ended is not in it.
    Nothing,
    /// The video that ended is in it: ask whether it goes.
    Ask(String),
    /// These are out of it.
    Removed(Vec<String>),
}

/// The page of the list.
pub fn is_page(k: &crate::store::FeedKey) -> bool {
    matches!(k, crate::store::FeedKey::Browse { id, .. } if id == "VLWL" || id == WATCH_LATER)
}

/// Worker: `video` was watched to its end.
pub fn ended(s: &mut Session, video: &str, ask: bool) -> anyhow::Result<Tidied> {
    let listed = s.playlists_for(video)?.iter().any(|p| p.playlist_id == WATCH_LATER && p.contains);
    if !listed {
        return Ok(Tidied::Nothing);
    }
    if ask {
        return Ok(Tidied::Ask(video.to_string()));
    }
    s.watch_later_remove(video)?;
    Ok(Tidied::Removed(vec![video.to_string()]))
}

/// Worker: takes every watched video out (`watched` tells by its card).
pub fn remove_watched(s: &mut Session, watched: impl Fn(&yt_core::model::Item) -> bool) -> anyhow::Result<Tidied> {
    let mut ids: Vec<String> = Vec::new();
    let mut page = s.playlist_page(WATCH_LATER)?;
    // A bound on the pages read, should YouTube keep answering with more.
    for _ in 0..200 {
        for it in page.shelves.iter().flat_map(|x| &x.items) {
            if !it.id.is_empty() && watched(it) && !ids.contains(&it.id) {
                ids.push(it.id.clone());
            }
        }
        let Some(t) = page.continuation.take() else { break };
        page = if yt_core::playlist::is_panel_token(&t) { s.playlist_page_more(&t)? } else { s.more("browse", &t)? };
    }
    for some in ids.chunks(BATCH) {
        s.remove_many_from_playlist(WATCH_LATER, &some.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(Tidied::Removed(ids))
}
