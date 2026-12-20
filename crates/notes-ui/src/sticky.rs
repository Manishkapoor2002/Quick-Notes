use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::{NewNote, Note, NoteStyle, RichDoc};
use notes_db::DbHandle;

use crate::appearance::{apply_note_style, build_appearance_popover};
use crate::formatting_bar::{
    attach_editor_shortcuts, attach_undo_redo_shortcuts, load_shortcut_config,
};
use crate::rich_codec::{
    DocUndoStack, attach_link_click_handler, create_tag_table, cursor_char_offset,
    extract_rich_doc, load_rich_doc,
};
use crate::sync_bus::{SyncBus, SyncEvent};

/// Tracks open detached sticky windows by `note_id` to prevent duplicates.
#[derive(Clone, Default)]
pub struct StickyManager {
    windows: Rc<RefCell<HashMap<i64, adw::Window>>>,
}

impl StickyManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Closes all currently open detached sticky windows.
    pub fn close_all(&self) {
        let open: Vec<adw::Window> = self.windows.borrow_mut().drain().map(|(_, w)| w).collect();
        for w in open {
            w.close();
        }
    }

    /// Creates a brand-new sticky note and opens it in a detached window.
    pub fn create_and_open_new(&self, app: &adw::Application, db: &DbHandle, bus: &SyncBus) {
        if let Ok(note) = db.create_note(NewNote {
            is_sticky_open: true,
            ..Default::default()
        }) {
            self.open_note(app, db, bus, note.id);
        }
    }

    /// Reopens all notes flagged `is_sticky_open = 1` from SQLite on startup.
    pub fn reopen_saved_stickies(&self, app: &adw::Application, db: &DbHandle, bus: &SyncBus) {
        if let Ok(notes) = db.list_open_sticky_notes() {
            for note in notes {
                self.open_note(app, db, bus, note.id);
            }
        }
    }

    /// Opens (or focuses) a detached Sticky Window for `note_id`.
    pub fn open_note(&self, app: &adw::Application, db: &DbHandle, bus: &SyncBus, note_id: i64) {
        if let Some(existing) = self.windows.borrow().get(&note_id) {
            existing.present();
            return;
        }

        let Ok(Some(note)) = db.get_note(note_id) else {
            return;
        };
        if note.is_trashed || note.is_locked {
            return;
        }
        if let Some(fid) = note.folder_id {
            let folder_locked = db
                .list_folders()
                .unwrap_or_default()
                .into_iter()
                .find(|f| f.id == fid)
                .is_some_and(|f| f.is_locked);
            if folder_locked {
                return;
            }
        }

        let _ = db.set_note_sticky_state(note.id, true, note.sticky_width, note.sticky_height);

        let win = build_sticky_window(app, db.clone(), bus.clone(), self.clone(), note);
        self.windows.borrow_mut().insert(note_id, win.clone());
        win.present();
    }
}

fn build_sticky_window(
    app: &adw::Application,
    db: DbHandle,
    bus: SyncBus,
    manager: StickyManager,
    note: Note,
) -> adw::Window {
    let source_id = bus.next_source_id();
    let note_id = note.id;

    let win = adw::Window::builder()
        .application(app)
        .title(if note.title.trim().is_empty() {
            "Sticky Note"
        } else {
            &note.title
        })
        .default_width(note.sticky_width.max(240))
        .default_height(note.sticky_height.max(240))
        .width_request(240)
        .height_request(220)
        .build();

    let header = adw::HeaderBar::builder()
        .show_end_title_buttons(true)
        .build();

    let add_btn = gtk4::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("New Sticky Note")
        .build();
    let pin_btn = gtk4::ToggleButton::builder()
        .icon_name("view-pin-symbolic")
        .active(note.is_pinned)
        .tooltip_text("Pin Note")
        .build();
    let appearance_btn = gtk4::MenuButton::builder()
        .icon_name("color-select-symbolic")
        .tooltip_text("Sticky Appearance")
        .build();
    let popin_btn = gtk4::Button::builder()
        .icon_name("window-restore-symbolic")
        .tooltip_text("Open in Notes Hub")
        .build();

    header.pack_start(&add_btn);
    header.pack_start(&pin_btn);
    header.pack_end(&popin_btn);
    header.pack_end(&appearance_btn);

    let title_entry = gtk4::Entry::builder()
        .text(&note.title)
        .placeholder_text("Title…")
        .css_classes(["note-title-entry"])
        .margin_start(10)
        .margin_end(10)
        .margin_top(4)
        .build();

    let buffer = gtk4::TextBuffer::new(Some(&create_tag_table()));
    buffer.set_enable_undo(true);
    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .vexpand(true)
        .hexpand(true)
        .css_classes(["note-editor-view"])
        .build();

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&text_view)
        .build();

    let surface = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    surface.append(&title_entry);
    surface.append(&scroll);

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&header);
    toolbar_view.set_content(Some(&surface));
    win.set_content(Some(&toolbar_view));

    let style_state = Rc::new(RefCell::new(note.style.clone()));
    let is_syncing = Rc::new(RefCell::new(false));
    let debounce: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

    let undo_stack = Rc::new(RefCell::new(DocUndoStack::default()));
    let schedule_save: Rc<dyn Fn()> = {
        let db = db.clone();
        let bus = bus.clone();
        let title_entry = title_entry.clone();
        let text_view = text_view.clone();
        let is_syncing = is_syncing.clone();
        let debounce = debounce.clone();
        let undo_s = undo_stack.clone();
        Rc::new(move || {
            if *is_syncing.borrow() {
                return;
            }
            if let Some(src) = debounce.borrow_mut().take() {
                src.remove();
            }
            let title = title_entry.text().to_string();
            let buf = text_view.buffer();
            let cursor_offset = cursor_char_offset(&buf);
            let doc = extract_rich_doc(&buf);
            undo_s.borrow_mut().push_full(
                title.clone(),
                doc.clone(),
                notes_core::NoteStyle::default(),
                cursor_offset,
            );
            undo_s.borrow().notify();
            bus.publish(SyncEvent::NoteContentUpdated {
                note_id,
                title: title.clone(),
                doc: doc.clone(),
                source_id,
            });
            let db_bg = db.clone();
            let debounce_clear = debounce.clone();
            let id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
                *debounce_clear.borrow_mut() = None;
                std::thread::spawn(move || {
                    let _ = db_bg.update_note_content(note_id, title, doc);
                });
            });
            *debounce.borrow_mut() = Some(id);
        })
    };

    // Initial load
    let doc = RichDoc::from_json(&note.body_json)
        .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
    undo_stack.borrow_mut().reset(doc.clone());
    *is_syncing.borrow_mut() = true;
    load_rich_doc(&text_view, &doc, schedule_save.clone());
    apply_note_style(note_id, &note.style, &surface, &text_view);
    *is_syncing.borrow_mut() = false;

    let shortcuts = Rc::new(RefCell::new(load_shortcut_config(&db)));
    attach_editor_shortcuts(&text_view, schedule_save.clone(), shortcuts.clone());
    attach_undo_redo_shortcuts(
        &surface,
        &text_view,
        schedule_save.clone(),
        shortcuts,
        undo_stack,
        None,
    );
    attach_link_click_handler(&text_view);

    // Wire edits
    {
        let cb = schedule_save.clone();
        title_entry.connect_changed(move |_| cb());
    }
    {
        let cb = schedule_save.clone();
        text_view.buffer().connect_changed(move |_| cb());
    }

    // Header buttons
    {
        let app = app.clone();
        let db = db.clone();
        let bus = bus.clone();
        let mgr = manager.clone();
        add_btn.connect_clicked(move |_| {
            mgr.create_and_open_new(&app, &db, &bus);
        });
    }
    {
        let bus = bus.clone();
        popin_btn.connect_clicked(move |_| {
            bus.publish(SyncEvent::FocusNoteInHub { note_id });
        });
    }
    {
        let db = db.clone();
        let bus = bus.clone();
        let is_syncing = is_syncing.clone();
        pin_btn.connect_toggled(move |btn| {
            if *is_syncing.borrow() {
                return;
            }
            let pinned = btn.is_active();
            let _ = db.set_note_pinned(note_id, pinned);
            bus.publish(SyncEvent::NotePinned {
                note_id,
                is_pinned: pinned,
                source_id,
            });
        });
    }

    // Appearance popover
    {
        let s_get = style_state.clone();
        let s_set = style_state.clone();
        let db = db.clone();
        let bus = bus.clone();
        let surface_c = surface.clone();
        let tv_c = text_view.clone();
        let pop = build_appearance_popover(
            &win,
            Rc::new(move || s_get.borrow().clone()),
            Rc::new(move |new_style: NoteStyle| {
                *s_set.borrow_mut() = new_style.clone();
                apply_note_style(note_id, &new_style, &surface_c, &tv_c);
                let _ = db.update_note_style(note_id, new_style.clone());
                bus.publish(SyncEvent::NoteStyleUpdated {
                    note_id,
                    style: new_style,
                    source_id,
                });
            }),
        );
        appearance_btn.set_popover(Some(&pop));
    }

    // SyncBus listener for updates coming from Main Hub or other views
    let sub_id = {
        let title_entry = title_entry.clone();
        let text_view = text_view.clone();
        let surface = surface.clone();
        let style_state = style_state.clone();
        let pin_btn = pin_btn.clone();
        let is_syncing = is_syncing.clone();
        let win_c = win.clone();
        let cb = schedule_save.clone();
        bus.subscribe(move |ev| match ev {
            SyncEvent::NoteContentUpdated {
                note_id: id,
                title,
                doc,
                source_id: src,
            } if *id == note_id && *src != source_id => {
                *is_syncing.borrow_mut() = true;
                if title_entry.text().as_str() != title.as_str() {
                    title_entry.set_text(title);
                }
                load_rich_doc(&text_view, doc, cb.clone());
                *is_syncing.borrow_mut() = false;
            }
            SyncEvent::NoteStyleUpdated {
                note_id: id,
                style,
                source_id: src,
            } if *id == note_id && *src != source_id => {
                *style_state.borrow_mut() = style.clone();
                apply_note_style(note_id, style, &surface, &text_view);
            }
            SyncEvent::NotePinned {
                note_id: id,
                is_pinned,
                source_id: src,
            } if *id == note_id && *src != source_id => {
                *is_syncing.borrow_mut() = true;
                pin_btn.set_active(*is_pinned);
                *is_syncing.borrow_mut() = false;
            }
            SyncEvent::NoteLocked { note_id: id } if *id == note_id => {
                win_c.close();
            }
            SyncEvent::NoteTrashed { note_id: id } if *id == note_id => {
                win_c.close();
            }
            _ => {}
        })
    };

    // Close handler: flush pending save, persist sticky size + is_sticky_open = 0, unsubscribe
    {
        let db = db.clone();
        let bus = bus.clone();
        let mgr = manager.clone();
        let debounce = debounce.clone();
        let title_entry = title_entry.clone();
        let text_view = text_view.clone();
        win.connect_close_request(move |w| {
            if let Some(src) = debounce.borrow_mut().take() {
                src.remove();
                let title = title_entry.text().to_string();
                let doc = extract_rich_doc(&text_view.buffer());
                let _ = db.update_note_content(note_id, title, doc);
            }
            let width = w.width().max(240);
            let height = w.height().max(220);
            let _ = db.set_note_sticky_state(note_id, false, width, height);
            bus.unsubscribe(sub_id);
            mgr.windows.borrow_mut().remove(&note_id);
            glib::Propagation::Proceed
        });
    }

    win
}
