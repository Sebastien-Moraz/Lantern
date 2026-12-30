//! Marks of a title (watched, resume point, favorite) in the rows of the home: shown at once,
//! before the server has them, and put back if it refuses.

use super::*;

/// Menu of a card of the home, open at a point of the window.
#[derive(Clone)]
pub(super) struct CardMenu {
    pub(super) item: Arc<Item>,
    /// The card is in the "Resume" row.
    pub(super) resuming: bool,
    pub(super) at: gpui::Point<gpui::Pixels>,
}

/// Where a title was in a row, and its record there.
type Place = Option<(usize, Item)>;

/// What the home told of a title before it was marked.
pub(super) struct Before {
    item: Item,
    resume: Place,
    next_up: Place,
}

impl Home {
    fn rows_mut(&mut self) -> impl Iterator<Item = &mut Vec<Item>> {
        [&mut self.resume, &mut self.next_up, &mut self.favorites]
            .into_iter()
            .chain(self.latest.iter_mut().map(|(_, items)| items))
    }

    fn copies_mut<'a>(&'a mut self, id: &'a str) -> impl Iterator<Item = &'a mut Item> {
        self.rows_mut().flatten().filter(move |i| i.id == id)
    }

    /// To be given to `restore` if the mark is refused.
    pub(super) fn before(&self, item: &Item) -> Before {
        let place = |row: &[Item]| row.iter().position(|i| i.id == item.id).map(|n| (n, row[n].clone()));
        Before { item: item.clone(), resume: place(&self.resume), next_up: place(&self.next_up) }
    }

    /// Watched or not, a title starts again from its beginning: it is no longer in progress.
    pub(super) fn mark_played(&mut self, id: &str, played: bool) {
        for item in self.copies_mut(id) {
            item.user_data.get_or_insert_default().rewind(played);
        }
        self.resume.retain(|i| i.id != id);
        if played {
            self.next_up.retain(|i| i.id != id);
        }
    }

    /// Takes a title out of the "Resume" row, without marking it as watched.
    pub(super) fn clear_resume(&mut self, id: &str) {
        self.mark_played(id, false);
    }

    /// The watched mark or the resume point was not changed. (Its favorite mark may have been
    /// meanwhile: it stays.)
    pub(super) fn restore(&mut self, before: Before) {
        let Before { item, resume, next_up } = before;
        let mark = |copy: &mut Item| {
            let known = item.user_data.clone().unwrap_or_default();
            let is_favorite = copy.favorite();
            copy.user_data = Some(crate::jellyfin::UserData { is_favorite, ..known });
        };
        let favorite = self.copies_mut(&item.id).next().map(|i| i.favorite());
        self.copies_mut(&item.id).for_each(mark);
        for (row, place) in [(&mut self.resume, resume), (&mut self.next_up, next_up)] {
            if let Some((n, mut old)) = place
                && row.iter().all(|i| i.id != old.id)
            {
                if let Some(favorite) = favorite {
                    old.user_data.get_or_insert_default().is_favorite = favorite;
                }
                row.insert(n.min(row.len()), old);
            }
        }
    }

    /// Puts the favorite mark on a title, and the title in the "Favorites" row (films and
    /// series, by name) or out of it.
    pub(super) fn mark_favorite(&mut self, item: &Item, favorite: bool) {
        for copy in self.copies_mut(&item.id) {
            copy.user_data.get_or_insert_default().is_favorite = favorite;
        }
        if !favorite {
            self.favorites.retain(|i| i.id != item.id);
        } else if matches!(item.kind.as_str(), "Movie" | "Series") && self.favorites.iter().all(|i| i.id != item.id) {
            let mut added = item.clone();
            added.user_data.get_or_insert_default().is_favorite = true;
            let name = added.name.to_lowercase();
            // (not quite the server's order, that the next loading brings)
            let n = self.favorites.iter().position(|i| i.name.to_lowercase() > name).unwrap_or(self.favorites.len());
            self.favorites.insert(n, added);
        }
    }
}

impl Browser {
    pub(super) fn open_card_menu(&mut self, menu: CardMenu, cx: &mut Context<Self>) {
        self.warming = None;
        self.hovered = None;
        self.card_menu = Some(menu);
        cx.notify();
    }

    /// Closes the menu of a card. Returns `false` if none was open.
    pub(super) fn close_card_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.card_menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Takes a title out of the "Resume" row without marking it as watched: shown at once,
    /// undone if the server refuses.
    pub(super) fn clear_resume(&mut self, item: &Item, cx: &mut Context<Self>) {
        // one request at a time per item (with the watched mark, that it also changes)
        if self.client.is_none() || !self.marking.insert(item.id.clone()) {
            return;
        }
        self.news.changed_here(Instant::now());
        let before = self.home.before(item);
        self.home.clear_resume(&item.id);
        // a downloaded title keeps a position of its own, which would come back otherwise
        let recorded = self.offline.record_played(&self.session, &item.id, false);
        cx.notify();
        let (offline, session) = (self.offline.clone(), self.session.clone());
        let (kept, id, marked) = (recorded.is_some(), item.id.clone(), item.id.clone());
        self.fetch(
            false,
            cx,
            move |c| {
                c.clear_resume(&id)?;
                if let Some(progress) = recorded {
                    offline.mark_synced(&session, &id, &progress);
                }
                Ok(())
            },
            move |this, r, cx| {
                this.marking.remove(&marked);
                this.news.changed_here(Instant::now());
                match r {
                    // (a refresh under way may have brought it back)
                    Ok(()) => this.home.clear_resume(&marked),
                    // (a downloaded title: recorded here, sent later)
                    Err(_) if kept => {}
                    Err(_) => this.home.restore(before),
                }
                this.load_home_with(true, cx);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::UserData;

    fn title(id: &str, ticks: i64) -> Item {
        let percentage = (ticks > 0).then_some(40.);
        let user_data =
            UserData { playback_position_ticks: ticks, played_percentage: percentage, ..Default::default() };
        Item { id: id.into(), name: id.into(), kind: "Movie".into(), user_data: Some(user_data), ..Default::default() }
    }

    fn home() -> Home {
        Home {
            resume: vec![title("a", 10), title("b", 20), title("c", 30)],
            next_up: vec![title("n", 0)],
            favorites: vec![title("Alien", 0), title("Zodiac", 0)],
            latest: vec![(title("films", 0), vec![title("b", 20), title("n", 0)])],
            ..Default::default()
        }
    }

    fn ids(row: &[Item]) -> Vec<&str> {
        row.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn a_title_taken_out_of_the_resume_row_is_not_watched() {
        let mut home = home();
        home.clear_resume("b");
        assert_eq!(ids(&home.resume), ["a", "c"]);
        let copy = &home.latest[0].1[0];
        assert_eq!((copy.resume_secs(), copy.progress(), copy.played()), (0., None, false));
        assert_eq!(ids(&home.next_up), ["n"]);
    }

    #[test]
    fn a_title_watched_leaves_the_rows_of_what_is_to_watch() {
        let mut home = home();
        home.mark_played("b", true);
        home.mark_played("n", true);
        assert_eq!(ids(&home.resume), ["a", "c"]);
        assert!(home.next_up.is_empty());
        assert!(home.latest[0].1.iter().all(|i| i.played() && i.progress().is_none()));
        // unwatched again: the mark goes, the title stays
        home.mark_played("b", false);
        assert!(!home.latest[0].1[0].played());
    }

    #[test]
    fn a_refused_mark_is_undone_without_touching_the_favorite() {
        let mut home = home();
        let b = home.resume[1].clone();
        let before = home.before(&b);
        home.mark_played("b", true);
        home.mark_favorite(&b, true);
        home.restore(before);
        assert_eq!(ids(&home.resume), ["a", "b", "c"]);
        for copy in [&home.resume[1], &home.latest[0].1[0]] {
            assert!(!copy.played() && copy.favorite() && copy.progress().is_some(), "{copy:?}");
        }
        // a refresh has brought it back meanwhile: only once
        let before = home.before(&b);
        home.restore(before);
        assert_eq!(ids(&home.resume), ["a", "b", "c"]);
    }

    #[test]
    fn favorites_come_and_go_in_their_row() {
        let mut home = home();
        let b = home.resume[1].clone();
        home.mark_favorite(&b, true);
        home.mark_favorite(&b, true);
        assert_eq!(ids(&home.favorites), ["Alien", "b", "Zodiac"]);
        assert!(home.resume[1].favorite() && home.latest[0].1[0].favorite() && home.favorites[1].favorite());
        home.mark_favorite(&b, false);
        assert_eq!(ids(&home.favorites), ["Alien", "Zodiac"]);
        assert!(!home.resume[1].favorite());
        // the row only holds films and series
        let episode = Item { kind: "Episode".into(), ..title("e", 0) };
        home.mark_favorite(&episode, true);
        assert_eq!(home.favorites.len(), 2);
    }
}
