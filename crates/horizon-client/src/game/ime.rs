//! Input method (IME) text: committed composition goes to the focused text
//! field through the same sinks the keyboard and `horizon-ctl type` use.
//! The window only asks the OS for an input method while such a field has
//! focus, so movement keys keep arriving as plain key events.
use super::{Game, Screen, books::BookScreen};
use horizon_client::{
    hud::HudBatch,
    preedit::{self, PreeditEvent},
};

impl Game<'_> {
    /// Whether a text box has focus right now (the fields `ime_commit` can fill).
    pub(super) fn text_field_focused(&mut self) -> bool {
        if self.dialog_open() {
            return self.dialog_has_text_field();
        }
        if self.title_input_active()
            && let Some(title) = self.title.as_mut()
        {
            // A caret field, an append-only one (`focused_field`), or a game
            // rule's box (`has_caret_field` asks the rules screen itself, and
            // `title_edit` types into it).
            return title.has_caret_field() || title.focused_field().is_some();
        }
        if self.sign_edit.is_some() || matches!(self.book, Some(BookScreen::Edit { .. })) {
            return true;
        }
        match self.screen {
            Screen::Chat | Screen::CommandBlock | Screen::Social => true,
            Screen::DebugOptions => self
                .debug_options
                .as_ref()
                .is_some_and(|s| s.search_focused()),
            // The language list's search, the settings search and the pack
            // screen's search (OptionsUi::typing).
            Screen::Options => self.ui.options.typing(),
            Screen::WorldOptions => self.world_options_typing(),
            Screen::Creative => self.mod_browser_typing() || self.creative_screen.tab().search,
            Screen::BlockEditor => self.block_editor.as_ref().is_some_and(|s| s.text_focused()),
            Screen::Inventory => {
                self.mod_browser_typing() || self.recipe_search_focused() || self.station_typing()
            }
            _ => false,
        }
    }

    /// Allow the input method only while a text box has focus.
    pub(super) fn sync_ime(&mut self) {
        let want = self.text_field_focused();
        if want != self.ime_allowed
            && let Some(window) = &self.window
        {
            window.set_ime_allowed(want);
            self.ime_allowed = want;
            horizon_client::web_options::notify_web_text_input(want);
            // The field lost the focus (or a new one took it): the composition
            // and the candidate window's place belong to the old one.
            self.ime_area = None;
            if !want {
                preedit::reset();
            }
        }
    }

    /// `WindowEvent::Ime(Preedit)`: `KeyboardHandler.textEditing`. The text
    /// still being composed is shown under the focused field's caret.
    pub(super) fn ime_preedit(&mut self, text: &str, cursor: Option<(usize, usize)>) {
        if !self.text_field_focused() {
            preedit::reset();
            return;
        }
        if text.is_empty() {
            preedit::set_preedit(None);
            return;
        }
        preedit::set_preedit(PreeditEvent::from_winit(text, cursor));
    }

    /// With the frame's GUI built: draw the composition over it and move the
    /// input method's candidate window to the caret
    /// (`TextInputManager.setTextInputArea`, in window pixels).
    pub(super) fn flush_ime(&mut self, hud: &mut HudBatch) {
        preedit::draw_overlay(hud, &self.gui.atlas);
        let Some([x0, y0, x1, y1]) = preedit::take_text_input_area() else {
            return;
        };
        let scale = hud.scale;
        let x = (x0 * scale).round() as i32;
        let y = (y0 * scale).round() as i32;
        let width = (((x1 - x0) * scale).round() as i32).max(1);
        let height = (((y1 - y0) * scale).round() as i32).max(1);
        let area = [x, y, width, height];
        if self.ime_area == Some(area) {
            return;
        }
        if let Some(window) = &self.window
            && self.ime_allowed
        {
            window.set_ime_cursor_area(
                winit::dpi::PhysicalPosition::new(x, y),
                winit::dpi::PhysicalSize::new(width as u32, height as u32),
            );
            self.ime_area = Some(area);
        }
    }

    /// Text the input method committed (`WindowEvent::Ime(Commit)`).
    pub(super) fn ime_commit(&mut self, text: &str) {
        preedit::mark_committed();
        if text.is_empty() {
            return;
        }
        // Dialogs have their own fields; the other topmost prompts take no text.
        if self.prompt_open() && !self.dialog_open() {
            return;
        }
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if let Some(result) = self.type_text_field_input(&text) {
            if let Err(error) = result {
                log::warn!("Horizon: text input: {error}");
            }
            return;
        }
        // ScreenEvent.CharacterTyped.Pre: the input method's committed text
        // reaches a text box by characters, as a key's own text does, so the
        // open screen hears of each of them first and a cancelled one never
        // reaches the box.
        let Some(text) = self.screen_text_typed(&text) else {
            return;
        };
        if text.is_empty() || !self.text_field_focused() {
            return;
        }
        if self.dialog_type(&text) {
            return;
        }
        if self.title_input_active() {
            self.title_edit(Some(&text), false);
        } else if self.book.is_some() {
            self.book_input(None, Some(&text));
        } else if self.sign_edit.is_some() {
            self.sign_input(None, Some(&text));
        } else {
            match self.screen {
                Screen::Chat => self.chat_type(&text),
                Screen::CommandBlock => self.command_block_type(&text),
                Screen::Social => self.social_type(&text),
                Screen::DebugOptions => self.debug_options_type(&text),
                Screen::Options => self.ui.options.type_text(&self.gui.atlas, &text),
                Screen::WorldOptions => self.world_options_text(Some(&text)),
                Screen::BlockEditor => self.block_editor_type(&text),
                Screen::Inventory | Screen::Creative if self.mod_browser_typing() => {
                    self.mod_browser_text(Some(&text), false)
                }
                Screen::Creative => self.creative_search_edit(Some(&text)),
                Screen::Inventory if self.recipe_search_focused() => {
                    self.recipe_text(Some(&text), false)
                }
                Screen::Inventory => self.station_text(Some(&text), false),
                _ => {}
            }
        }
    }

    /// Drain committed text and control keys queued from the mobile virtual keyboard bridge.
    pub(super) fn drain_web_text_events(&mut self) {
        use horizon_client::web_options::WebTextEvent;
        use winit::keyboard::KeyCode;

        let events = horizon_client::web_options::take_web_text_events();
        if events.is_empty() {
            return;
        }
        for ev in events {
            match ev {
                WebTextEvent::Commit(text) => self.ime_commit(&text),
                WebTextEvent::Key(name) => {
                    let key = match name.as_str() {
                        "Backspace" => KeyCode::Backspace,
                        "Enter" => KeyCode::Enter,
                        "Escape" => KeyCode::Escape,
                        _ => continue,
                    };
                    self.handle_web_text_key(key);
                }
            }
        }
    }

    fn handle_web_text_key(&mut self, key: winit::keyboard::KeyCode) {
        use winit::keyboard::KeyCode;
        if self.dialog_open() {
            let _ = self.dialog_key(key, None, None);
            return;
        }
        if self.screen == Screen::Chat && self.title.is_none() {
            self.chat_key_code(key, None);
            return;
        }
        if self.sign_edit.is_some() {
            self.sign_input(Some(key), None);
            return;
        }
        if self.book.is_some() {
            self.book_input(Some(key), None);
            return;
        }
        if key == KeyCode::Escape {
            let _ = self.key_pressed(KeyCode::Escape, KeyCode::Escape);
            return;
        }
        if self.title_input_active() {
            if key == KeyCode::Backspace
                && let Some(t) = self.title.as_mut()
            {
                if t.has_caret_field() {
                    t.field_key(KeyCode::Backspace, false, false);
                } else {
                    self.title_edit(None, true);
                }
            }
            return;
        }
        if key == KeyCode::Backspace {
            match self.screen {
                Screen::Creative if self.creative_screen.tab().search && !self.mod_browser_typing() => {
                    let before = self.creative_screen.search.value.clone();
                    if self.creative_screen.search.key(KeyCode::Backspace, false, false)
                        && self.creative_screen.search.value != before
                    {
                        self.creative_screen.scroll = 0.0;
                    }
                }
                Screen::Inventory | Screen::Creative if self.mod_browser_typing() => {
                    self.mod_browser_text(None, true);
                }
                Screen::Inventory if self.recipe_search_focused() => {
                    self.recipe_text(None, true);
                }
                Screen::Inventory if self.station_typing() => {
                    self.station_text(None, true);
                }
                Screen::Options => {
                    let _ = self.options_key(KeyCode::Backspace, None);
                }
                _ => {}
            }
        }
    }
}
