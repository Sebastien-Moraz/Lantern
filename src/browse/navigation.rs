//! Sidebar navigation, preferences actions, and local files.

use super::*;

impl Browser {
    /// Navigation entry matching the displayed page (the root of the stack).
    pub fn nav(&self) -> Nav {
        match self.stack.first() {
            None if self.local_only => Nav::Local,
            None => Nav::Home,
            Some(Page::Search(_)) => Nav::Search,
            Some(Page::Library { lib, .. }) => Nav::Library(lib.id.clone()),
            Some(Page::Downloads) => Nav::Downloads,
            Some(Page::SyncPlay) => Nav::SyncPlay,
            Some(Page::Local) => Nav::Local,
            Some(Page::Prefs) => Nav::Prefs,
            // detail page opened from the home
            Some(_) => Nav::Home,
        }
    }

    /// Opens a sidebar navigation entry (starts again from its root).
    pub fn navigate(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        self.stack.clear();
        self.leave_page();
        self.drag_over = false;
        match nav {
            Nav::Home => self.load_home(cx),
            Nav::Search => {
                self.stack.push(Page::Search(SearchPage::default()));
                self.run_search(cx);
                self.search.update(cx, |field, cx| field.focus(window, cx));
            }
            Nav::Library(id) => {
                if let Some(lib) = self.home.views.iter().find(|v| v.id == id).cloned() {
                    self.open_library(lib, cx);
                }
            }
            Nav::Downloads => self.show_downloads(cx),
            Nav::SyncPlay => {
                self.groups.error = None;
                self.groups.joining = None;
                self.stack.push(Page::SyncPlay);
                self.load_groups(cx);
            }
            Nav::Local => {
                self.recents = crate::recent::load();
                self.stack.push(Page::Local);
            }
            Nav::Prefs => {
                self.pref_quality = crate::jellyfin::load_quality();
                self.pref_shaders = Self::load_pref_shaders();
                self.shortcut_note = None;
                self.stack.push(Page::Prefs);
            }
        }
        if !self.stack.is_empty() {
            self.reset_page_scroll();
        }
        cx.notify();
    }

    /// A preference changed: redraws the whole window (accent color).
    pub(super) fn prefs_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        cx.refresh_windows();
    }

    pub(super) fn set_accent(&mut self, hex: u32, cx: &mut Context<Self>) {
        crate::prefs::update(|p| p.accent = hex);
        self.accent_field.update(cx, |f, cx| f.set_text(&format!("#{hex:06X}"), cx));
        self.prefs_changed(cx);
    }

    /// The whole interface changes at once: texts are looked up at every rendering.
    pub(super) fn set_ui_lang(&mut self, lang: crate::i18n::UiLang, cx: &mut Context<Self>) {
        crate::prefs::update(|p| p.ui_lang = lang);
        // (written in the previous language)
        self.shortcut_note = None;
        self.prefs_changed(cx);
    }

    pub(super) fn set_default_quality(&mut self, q: Option<crate::jellyfin::Quality>, cx: &mut Context<Self>) {
        self.pref_quality = q;
        cx.emit(BrowseEvent::SetQuality(q));
        cx.notify();
    }

    pub(super) fn load_pref_shaders() -> [Vec<String>; 2] {
        use crate::shaders::{Category, load};
        [load(Category::Anime), load(Category::Other)]
    }

    pub(super) fn set_default_shaders(
        &mut self,
        category: crate::shaders::Category,
        list: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.pref_shaders[(category == crate::shaders::Category::Other) as usize] = list.clone();
        cx.emit(BrowseEvent::SetShaders(category, list));
        cx.notify();
    }

    pub(super) fn reset_prefs(&mut self, cx: &mut Context<Self>) {
        let p = crate::prefs::reset();
        self.accent_field.update(cx, |f, cx| f.set_text(&format!("#{:06X}", p.accent), cx));
        self.set_default_quality(None, cx);
        self.shortcut_note = None;
        keys::apply(&p.shortcuts, cx);
        self.prefs_changed(cx);
    }

    /// The next key pressed becomes the one of `shortcut` (a second click gives up).
    pub(super) fn capture_shortcut(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.capturing.as_ref().is_some_and(|(s, _)| *s == shortcut);
        self.stop_capture(window, cx);
        self.shortcut_note = None;
        if !again {
            self.capturing = Some((shortcut, window.focused(cx)));
            window.focus(&self.capture_focus, cx);
        }
    }

    pub(super) fn stop_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, before)) = self.capturing.take() else { return };
        // (unless the focus has already gone elsewhere)
        if self.capture_focus.is_focused(window)
            && let Some(before) = before
        {
            window.focus(&before, cx);
        }
        cx.notify();
    }

    pub(super) fn on_capture_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shortcut) = self.capturing.as_ref().map(|(s, _)| *s) else { return };
        cx.stop_propagation();
        match keys::capture(&e.keystroke) {
            Capture::Ignore => {}
            Capture::Cancel => self.stop_capture(window, cx),
            Capture::Reserved => {
                self.shortcut_note = Some((
                    shortcut,
                    tr(
                        "0–9, < et > sont réservées à la position et à la vitesse.",
                        "0–9, < and > are reserved for position and speed.",
                    )
                    .into(),
                ));
                cx.notify();
            }
            Capture::Key(key) => {
                let mut owner = None;
                self.change_shortcuts(|o| owner = keys::assign(o, shortcut, &key), cx);
                self.shortcut_note = owner.map(|o| {
                    (
                        shortcut,
                        trf!(
                            "{} ne sert plus à « {} ».",
                            "{} is no longer used for “{}”.",
                            keys::format(&key),
                            o.label()
                        ),
                    )
                });
                self.stop_capture(window, cx);
            }
        }
    }

    /// `None`: all of them.
    pub(super) fn reset_shortcuts(&mut self, shortcut: Option<Shortcut>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_capture(window, cx);
        self.shortcut_note = None;
        self.change_shortcuts(
            |o| match shortcut {
                Some(s) => keys::reset(o, s),
                None => o.clear(),
            },
            cx,
        );
    }

    /// Changes the keyboard shortcuts: saved, and in use at once.
    pub(super) fn change_shortcuts(&mut self, change: impl FnOnce(&mut keys::Overrides), cx: &mut Context<Self>) {
        let p = crate::prefs::update(|p| change(&mut p.shortcuts));
        keys::apply(&p.shortcuts, cx);
        self.prefs_changed(cx);
    }

    /// `PLAYER_START_PAGE` (diagnostics, screenshots): page opened at launch,
    /// `search:<text>`, `library:<name>`, `detail:<id>`, `series:<id>`, `downloads`, `syncplay`,
    /// `local`, `prefs`.
    pub(super) fn open_start_page(&mut self, cx: &mut Context<Self>) {
        // "Open Lantern on" preference, only once at launch
        if !self.started {
            self.started = true;
            if std::env::var_os("PLAYER_START_PAGE").is_none() && self.stack.is_empty() {
                match crate::prefs::get().start_page {
                    crate::prefs::StartPage::Home => {}
                    crate::prefs::StartPage::Local => {
                        self.recents = crate::recent::load();
                        self.stack.push(Page::Local);
                    }
                    crate::prefs::StartPage::LastLibrary => {
                        let last = crate::prefs::get().last_library;
                        if let Some(lib) = self.home.views.iter().find(|v| Some(&v.id) == last.as_ref()).cloned() {
                            self.open_library(lib, cx);
                        }
                    }
                }
                cx.notify();
            }
        }
        if std::mem::replace(&mut self.start_page_handled, true) {
            return;
        }
        let Some(spec) = std::env::var("PLAYER_START_PAGE").ok() else { return };
        let (kind, arg) = spec.split_once(':').unwrap_or((spec.as_str(), ""));
        match kind {
            "library" => {
                if let Some(lib) = self.home.views.iter().find(|v| v.name.eq_ignore_ascii_case(arg)).cloned() {
                    self.open_library(lib, cx);
                }
            }
            "detail" => self.open_detail(Item { id: arg.into(), ..Default::default() }, cx),
            "series" => self.open_series(Item { id: arg.into(), ..Default::default() }, cx),
            "search" => {
                self.stack.push(Page::Search(SearchPage::default()));
                self.search.update(cx, |f, cx| f.set_text(arg, cx));
                self.run_search(cx);
            }
            "downloads" => self.show_downloads(cx),
            "syncplay" => {
                self.stack.push(Page::SyncPlay);
                self.load_groups(cx);
            }
            "local" => {
                self.recents = crate::recent::load();
                self.stack.push(Page::Local);
            }
            "prefs" => {
                self.pref_quality = crate::jellyfin::load_quality();
                self.pref_shaders = Self::load_pref_shaders();
                self.stack.push(Page::Prefs);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Serverless mode (from the login screen).
    pub(super) fn use_local_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.local_only = true;
        self.navigate(Nav::Local, window, cx);
    }

    /// Signs out, back to the login screen.
    pub(super) fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.logout(cx);
        self.local_only = false;
        self.login.step = LoginStep::Server;
        self.login.error = None;
        self.login.server.update(cx, |field, cx| field.focus(window, cx));
        self.scan_network(cx);
    }

    // ------------------------------------------------------------ local files

    pub(super) fn play_local(&mut self, source: String, cx: &mut Context<Self>) {
        cx.emit(BrowseEvent::PlayLocal(source));
    }

    /// Opens the desktop file picker.
    pub(super) fn open_file_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Ouvrir une vidéo", "Open a video").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.play_local(p.to_string_lossy().into_owned(), cx));
            }
        })
        .detach();
    }

    /// Plays the URL (or path) from the clipboard.
    pub(super) fn paste_url(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let text = text.lines().next().unwrap_or("").trim().to_string();
        if !text.is_empty() {
            self.play_local(text, cx);
        }
    }

    pub(super) fn remove_recent(&mut self, source: &str, cx: &mut Context<Self>) {
        crate::recent::remove(source);
        self.recents = crate::recent::load();
        cx.notify();
    }

    /// Reloaded after a playback (the list has changed).
    pub fn refresh_recents(&mut self, cx: &mut Context<Self>) {
        self.recents = crate::recent::load();
        cx.notify();
    }
}
