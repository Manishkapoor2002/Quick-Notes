use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;
use chrono::{Local, TimeZone};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::{
    AppTheme, BackupPolicy, NewNote, NoteFilter, NoteStyle, RichDoc, ShortcutConfig,
    export_notes_to_zip, markdown_to_rich_doc, rich_doc_to_markdown, rich_doc_to_plain_text,
};
use notes_db::{DbHandle, repo::NoteSummary as NoteRowItem};
use notes_desktop::auth::verify_system_password_async;
use notes_desktop::shortcuts::HotkeyStatus;

use crate::appearance::{apply_note_style, build_appearance_popover, show_preferences_dialog};
use crate::dialogs::{
    show_add_tag_dialog, show_auth_cancelled_dialog, show_delete_folder_dialog,
    show_delete_note_dialog, show_empty_trash_dialog, show_new_folder_dialog, show_operation_error,
};
use crate::find_bar::{FindBar, build_find_bar};
use crate::formatting_bar::{
    attach_editor_shortcuts, attach_undo_redo_shortcuts, build_formatting_bar, load_shortcut_config,
    matches_shortcut,
};
use crate::history_ui::show_note_history_dialog;
use crate::pdf_export::export_note_to_pdf;
use crate::rich_codec::{
    DocUndoStack, UndoEntry, attach_link_click_handler, create_tag_table, cursor_char_offset,
    extract_rich_doc, load_rich_doc,
};
use crate::sticky::StickyManager;
use crate::sync_bus::{SaveStatus, SyncBus, SyncEvent, show_save_status};

struct HubState {
    app: adw::Application,
    db: DbHandle,
    bus: SyncBus,
    sticky_mgr: StickyManager,
    app_id: &'static str,
    hotkey_status: Rc<RefCell<HotkeyStatus>>,
    shortcuts: Rc<RefCell<ShortcutConfig>>,
    undo_stack: Rc<RefCell<DocUndoStack>>,
    is_quitting: Rc<RefCell<bool>>,
    hub_source_id: u64,
    filter: NoteFilter,
    selected_note_id: Option<i64>,
    selected_note_style: NoteStyle,
    unlocked_notes: HashSet<i64>,
    unlocked_folders: HashSet<i64>,
    is_loading_note: bool,
    is_refreshing_list: bool,
    list_generation: u64,
    restore_epoch: u64,
    cards: HashMap<i64, (NoteRowItem, gtk4::ListBoxRow)>,
    is_refreshing_folders: bool,
}

#[derive(Clone)]
struct HubWidgets {
    window: adw::ApplicationWindow,
    toast_overlay: adw::ToastOverlay,
    sidebar_list: gtk4::ListBox,
    folders_list: gtk4::ListBox,
    tags_list: gtk4::ListBox,
    new_folder_btn: gtk4::Button,
    new_note_btn: gtk4::Button,
    prefs_btn: gtk4::Button,
    export_pop: gtk4::Popover,
    export_md_btn: gtk4::Button,
    export_txt_btn: gtk4::Button,
    export_pdf_btn: gtk4::Button,
    export_zip_btn: gtk4::Button,
    import_btn: gtk4::Button,
    search_entry: gtk4::SearchEntry,
    notes_list: gtk4::ListBox,
    empty_trash_btn: gtk4::Button,
    editor_stack: gtk4::Stack,
    editor_vbox: gtk4::Box,
    title_entry: gtk4::Entry,
    text_view: gtk4::TextView,
    save_status: gtk4::Button,
    stats_label: gtk4::Label,
    pin_btn: gtk4::ToggleButton,
    lock_btn: gtk4::ToggleButton,
    move_folder_btn: gtk4::MenuButton,
    move_folder_pop_box: gtk4::Box,
    move_folder_pop: gtk4::Popover,
    history_btn: gtk4::Button,
    appearance_btn: gtk4::MenuButton,
    add_tag_btn: gtk4::Button,
    popout_btn: gtk4::Button,
    unlock_note_btn: gtk4::Button,
    trash_btn: gtk4::Button,
    restore_btn: gtk4::Button,
    delete_perm_btn: gtk4::Button,
    find_bar: FindBar,
    tags_wrap: gtk4::Box,
    theme_btn: gtk4::Button,
}

pub fn build_main_hub(
    app: &adw::Application,
    db: DbHandle,
    bus: SyncBus,
    sticky_mgr: StickyManager,
    app_id: &'static str,
    hotkey_status: Rc<RefCell<HotkeyStatus>>,
    is_quitting: Rc<RefCell<bool>>,
) -> adw::ApplicationWindow {
    build_hub_widgets(app, db, bus, sticky_mgr, app_id, hotkey_status, is_quitting)
        .1
        .window
}

fn build_hub_widgets(
    app: &adw::Application,
    db: DbHandle,
    bus: SyncBus,
    sticky_mgr: StickyManager,
    app_id: &'static str,
    hotkey_status: Rc<RefCell<HotkeyStatus>>,
    is_quitting: Rc<RefCell<bool>>,
) -> (Rc<RefCell<HubState>>, HubWidgets) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Quick Notes")
        .default_width(1120)
        .default_height(720)
        .width_request(680)
        .height_request(460)
        .build();

    // --- Left Sidebar ---
    let sidebar_header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let new_folder_btn = gtk4::Button::builder()
        .icon_name("folder-new-symbolic")
        .tooltip_text("New Folder")
        .build();
    sidebar_header.pack_end(&new_folder_btn);

    let sidebar_list = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::Single)
        .css_classes(["navigation-sidebar"])
        .build();
    for (label, icon) in [
        ("All Notes", "document-edit-symbolic"),
        ("Pinned", "view-pin-symbolic"),
        ("Checklists", "checkbox-checked-symbolic"),
        ("Trash", "user-trash-symbolic"),
    ] {
        let row = adw::ActionRow::builder()
            .title(label)
            .title_lines(1)
            .build();
        row.add_prefix(&gtk4::Image::from_icon_name(icon));
        sidebar_list.append(&row);
    }
    if let Some(first) = sidebar_list.row_at_index(0) {
        sidebar_list.select_row(Some(&first));
    }

    let folders_label = gtk4::Label::builder()
        .label("FOLDERS")
        .xalign(0.0)
        .css_classes(["sidebar-section-label"])
        .build();
    let folders_list = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::Single)
        .css_classes(["navigation-sidebar"])
        .build();

    let tags_label = gtk4::Label::builder()
        .label("TAGS")
        .xalign(0.0)
        .css_classes(["sidebar-section-label"])
        .build();
    let tags_list = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::Single)
        .css_classes(["navigation-sidebar"])
        .build();

    let sidebar_scroll_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    sidebar_scroll_box.append(&sidebar_list);
    sidebar_scroll_box.append(&folders_label);
    sidebar_scroll_box.append(&folders_list);
    sidebar_scroll_box.append(&tags_label);
    sidebar_scroll_box.append(&tags_list);

    let sidebar_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&sidebar_scroll_box)
        .build();

    let sidebar_toolbar = adw::ToolbarView::new();
    sidebar_toolbar.add_top_bar(&sidebar_header);
    sidebar_toolbar.set_content(Some(&sidebar_scroll));
    let sidebar_page = adw::NavigationPage::builder()
        .title("Quick Notes")
        .child(&sidebar_toolbar)
        .build();

    // --- Middle Column (Note List) ---
    let list_header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let sidebar_toggle_btn = gtk4::Button::builder()
        .icon_name("sidebar-show-symbolic")
        .tooltip_text("Toggle Navigation Sidebar (F9)")
        .build();
    let new_note_btn = gtk4::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("New Note (Ctrl+N)")
        .css_classes(["suggested-action"])
        .build();
    let theme_btn = gtk4::Button::builder()
        .icon_name(if adw::StyleManager::default().is_dark() {
            "weather-clear-symbolic"
        } else {
            "weather-clear-night-symbolic"
        })
        .tooltip_text("Toggle Light / Dark Theme")
        .build();
    let prefs_btn = gtk4::Button::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text("Preferences & Backups")
        .build();

    let export_pop_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .build();
    let export_pop = gtk4::Popover::builder().child(&export_pop_box).build();
    let export_md_btn = gtk4::Button::builder()
        .label("Export Note (.md)")
        .tooltip_text("Export current note as a Markdown (.md) file")
        .css_classes(["flat"])
        .build();
    let export_txt_btn = gtk4::Button::builder()
        .label("Export Note (.txt)")
        .tooltip_text("Export current note as a plain text (.txt) file")
        .css_classes(["flat"])
        .build();
    let export_pdf_btn = gtk4::Button::builder()
        .label("Export Note (.pdf)")
        .tooltip_text("Download current note as a PDF (.pdf) file")
        .css_classes(["flat"])
        .build();
    let export_zip_btn = gtk4::Button::builder()
        .label("Export All Notes (.zip)")
        .tooltip_text("Export all unlocked notes as a ZIP archive")
        .css_classes(["flat"])
        .build();
    let import_btn = gtk4::Button::builder()
        .label("Import (.md / .txt)")
        .tooltip_text("Import a Markdown or text file as a new note")
        .css_classes(["flat"])
        .build();
    for b in [
        &export_md_btn,
        &export_txt_btn,
        &export_pdf_btn,
        &export_zip_btn,
        &import_btn,
    ] {
        export_pop_box.append(b);
    }
    let export_menu_btn = gtk4::MenuButton::builder()
        .icon_name("document-send-symbolic")
        .tooltip_text("Export / Import")
        .popover(&export_pop)
        .build();

    let empty_trash_btn = gtk4::Button::builder()
        .label("Empty")
        .tooltip_text("Empty Trash")
        .css_classes(["destructive-action"])
        .visible(false)
        .build();
    list_header.pack_start(&sidebar_toggle_btn);
    list_header.pack_start(&new_note_btn);
    list_header.pack_end(&prefs_btn);
    list_header.pack_end(&export_menu_btn);
    list_header.pack_end(&theme_btn);
    list_header.pack_end(&empty_trash_btn);

    let search_entry = gtk4::SearchEntry::builder()
        .placeholder_text("Search all notes… (Ctrl+Shift+F)")
        .margin_start(10)
        .margin_end(10)
        .margin_top(6)
        .margin_bottom(6)
        .build();

    let notes_list = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::Single)
        .css_classes(["navigation-sidebar"])
        .build();
    let notes_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&notes_list)
        .build();

    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    list_box.append(&search_entry);
    list_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    list_box.append(&notes_scroll);

    let list_pane_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    list_pane_wrap.set_width_request(280);
    list_pane_wrap.append(&list_header);
    list_pane_wrap.append(&list_box);

    // --- Right Pane (Editor) ---
    let editor_header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .build();
    let pin_btn = gtk4::ToggleButton::builder()
        .icon_name("view-pin-symbolic")
        .tooltip_text("Pin Note")
        .build();
    let add_tag_btn = gtk4::Button::builder()
        .icon_name("tag-symbolic")
        .tooltip_text("Add Tag to Note")
        .build();
    let move_folder_pop_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .build();
    let move_folder_pop = gtk4::Popover::builder()
        .child(&move_folder_pop_box)
        .build();
    let move_folder_btn = gtk4::MenuButton::builder()
        .icon_name("folder-drag-accept-symbolic")
        .tooltip_text("Move Note to Folder")
        .popover(&move_folder_pop)
        .build();
    let history_btn = gtk4::Button::builder()
        .icon_name("document-open-recent-symbolic")
        .tooltip_text("Note Version History (Preview, Compare & Restore)")
        .build();
    let appearance_btn = gtk4::MenuButton::builder()
        .icon_name("color-select-symbolic")
        .tooltip_text("Note Appearance (Color, Font, Spacing)")
        .build();
    let popout_btn = gtk4::Button::builder()
        .icon_name("window-new-symbolic")
        .tooltip_text("Pop Out as Sticky")
        .build();
    let lock_btn = gtk4::ToggleButton::builder()
        .icon_name("changes-prevent-symbolic")
        .tooltip_text("Lock / Make Private (System Password)")
        .build();
    let trash_btn = gtk4::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Move to Trash")
        .build();
    let restore_btn = gtk4::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Restore from Trash")
        .visible(false)
        .build();
    let delete_perm_btn = gtk4::Button::builder()
        .icon_name("edit-delete-symbolic")
        .tooltip_text("Delete Permanently")
        .css_classes(["destructive-action"])
        .visible(false)
        .build();
    editor_header.pack_start(&pin_btn);
    editor_header.pack_start(&lock_btn);
    editor_header.pack_start(&move_folder_btn);
    editor_header.pack_start(&history_btn);
    editor_header.pack_start(&add_tag_btn);
    editor_header.pack_start(&appearance_btn);
    editor_header.pack_start(&popout_btn);
    editor_header.pack_end(&trash_btn);
    editor_header.pack_end(&delete_perm_btn);
    editor_header.pack_end(&restore_btn);

    let title_entry = gtk4::Entry::builder()
        .placeholder_text("Note title…")
        .css_classes(["note-title-entry"])
        .margin_start(14)
        .margin_end(14)
        .margin_top(10)
        .build();

    let tags_wrap = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .margin_start(16)
        .margin_end(16)
        .margin_bottom(6)
        .build();

    let tag_table = create_tag_table();
    let buffer = gtk4::TextBuffer::new(Some(&tag_table));
    buffer.set_enable_undo(true);
    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .vexpand(true)
        .hexpand(true)
        .css_classes(["note-editor-view"])
        .build();

    let editor_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .child(&text_view)
        .build();

    let save_status = gtk4::Button::builder().css_classes(["flat"]).build();
    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    footer.append(&save_status);
    let stats_label = gtk4::Label::builder()
        .label("0 words • 0 chars • 1 min read")
        .xalign(1.0)
        .css_classes(["editor-stats-bar"])
        .build();

    let on_replace_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let find_bar = build_find_bar(&text_view, {
        let slot = on_replace_slot.clone();
        Rc::new(move || {
            if let Some(cb) = slot.borrow().as_ref() {
                cb();
            }
        })
    });

    let editor_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    editor_vbox.append(&title_entry);
    editor_vbox.append(&tags_wrap);
    editor_vbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    editor_vbox.append(&find_bar.revealer);
    let move_overlay = crate::block_move::wrap(&editor_scroll);
    editor_vbox.append(&move_overlay);
    stats_label.set_hexpand(true);
    footer.append(&stats_label);
    editor_vbox.append(&footer);

    let empty_status = adw::StatusPage::builder()
        .icon_name("document-edit-symbolic")
        .title("No Note Selected")
        .description("Select a note, press Ctrl+N to create one, or Ctrl+Shift+F to search all notes.")
        .build();

    let unlock_note_btn = gtk4::Button::builder()
        .label("Unlock with System Password")
        .css_classes(["suggested-action", "pill"])
        .halign(gtk4::Align::Center)
        .build();
    let locked_status = adw::StatusPage::builder()
        .icon_name("changes-prevent-symbolic")
        .title("Private Note Locked")
        .description("Authenticate with your Linux system password to view or edit this note.")
        .child(&unlock_note_btn)
        .build();

    let editor_stack = gtk4::Stack::new();
    editor_stack.add_named(&empty_status, Some("empty"));
    editor_stack.add_named(&locked_status, Some("locked"));
    editor_stack.add_named(&editor_vbox, Some("editor"));
    editor_stack.set_visible_child_name("empty");

    let editor_toolbar = adw::ToolbarView::new();
    editor_toolbar.add_top_bar(&editor_header);
    editor_toolbar.set_content(Some(&editor_stack));

    // Combine Middle List + Right Editor in a Paned inside the SplitView content page
    let content_paned = gtk4::Paned::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .start_child(&list_pane_wrap)
        .end_child(&editor_toolbar)
        .shrink_start_child(false)
        .shrink_end_child(false)
        .position(300)
        .build();

    let content_page = adw::NavigationPage::builder()
        .title("Notes")
        .child(&content_paned)
        .build();

    let split_view = adw::OverlaySplitView::builder()
        .sidebar(&sidebar_page)
        .content(&content_page)
        .min_sidebar_width(210.0)
        .max_sidebar_width(280.0)
        .show_sidebar(true)
        .collapsed(false)
        .build();

    let toast_overlay = adw::ToastOverlay::new();
    toast_overlay.set_child(Some(&split_view));
    window.set_content(Some(&toast_overlay));
    {
        let sv = split_view.clone();
        sidebar_toggle_btn.connect_clicked(move |_| {
            sv.set_show_sidebar(!sv.shows_sidebar());
        });
    }
    {
        let sv = split_view.clone();
        let f9_ctrl = gtk4::EventControllerKey::new();
        f9_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::F9 {
                sv.set_show_sidebar(!sv.shows_sidebar());
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(f9_ctrl);
    }

    let hub_source_id = bus.next_source_id();
    let shortcuts = Rc::new(RefCell::new(load_shortcut_config(&db)));
    let undo_stack = Rc::new(RefCell::new(DocUndoStack::default()));
    let state = Rc::new(RefCell::new(HubState {
        app: app.clone(),
        db,
        bus: bus.clone(),
        sticky_mgr,
        app_id,
        hotkey_status,
        shortcuts: shortcuts.clone(),
        undo_stack: undo_stack.clone(),
        is_quitting,
        hub_source_id,
        filter: NoteFilter::All,
        selected_note_id: None,
        selected_note_style: NoteStyle::default(),
        unlocked_notes: HashSet::new(),
        unlocked_folders: HashSet::new(),
        is_loading_note: false,
        is_refreshing_list: false,
        list_generation: 0,
        restore_epoch: 0,
        cards: HashMap::new(),
        is_refreshing_folders: false,
    }));

    let widgets = HubWidgets {
        window: window.clone(),
        toast_overlay: toast_overlay.clone(),
        sidebar_list,
        folders_list,
        tags_list,
        new_folder_btn,
        new_note_btn,
        prefs_btn,
        export_pop,
        export_md_btn,
        export_txt_btn,
        export_pdf_btn,
        export_zip_btn,
        import_btn,
        search_entry,
        notes_list,
        empty_trash_btn,
        editor_stack,
        editor_vbox: editor_vbox.clone(),
        title_entry,
        text_view: text_view.clone(),
        save_status,
        stats_label,
        pin_btn,
        lock_btn,
        move_folder_btn,
        move_folder_pop_box,
        move_folder_pop,
        history_btn,
        appearance_btn: appearance_btn.clone(),
        add_tag_btn,
        popout_btn,
        unlock_note_btn,
        trash_btn,
        restore_btn,
        delete_perm_btn,
        find_bar,
        tags_wrap,
        theme_btn,
    };

    // Formatting toolbar & editor shortcuts
    let on_checklist_toggled: Rc<dyn Fn()> = {
        let s = state.clone();
        let wc = widgets.clone();
        Rc::new(move || {
            schedule_debounced_save(&s, &wc);
        })
    };
    let on_restore_meta: Rc<dyn Fn(&UndoEntry)> = {
        let s = state.clone();
        let wc = widgets.clone();
        Rc::new(move |entry: &UndoEntry| {
            let prev_loading = s.borrow().is_loading_note;
            s.borrow_mut().is_loading_note = true;
            if wc.title_entry.text() != entry.title {
                wc.title_entry.set_text(&entry.title);
            }
            let (note_id, style_changed, db, bus, src_id) = {
                let mut st = s.borrow_mut();
                let changed = st.selected_note_style != entry.style;
                if changed {
                    st.selected_note_style = entry.style.clone();
                }
                (
                    st.selected_note_id,
                    changed,
                    st.db.clone(),
                    st.bus.clone(),
                    st.hub_source_id,
                )
            };
            if style_changed && let Some(id) = note_id {
                apply_note_style(id, &entry.style, &wc.editor_vbox, &wc.text_view);
                let _ = db.update_note_style(id, entry.style.clone());
                bus.publish(SyncEvent::NoteStyleUpdated {
                    note_id: id,
                    style: entry.style.clone(),
                    source_id: src_id,
                });
                refresh_notes_list(&s, &wc);
            }
            s.borrow_mut().is_loading_note = prev_loading;
        })
    };
    *on_replace_slot.borrow_mut() = Some(on_checklist_toggled.clone());
    let fmt_bar = build_formatting_bar(
        &text_view,
        on_checklist_toggled.clone(),
        undo_stack.clone(),
        Some(on_restore_meta.clone()),
    );
    editor_vbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    editor_vbox.append(&fmt_bar);
    crate::block_move::install(
        &move_overlay,
        &text_view,
        undo_stack.clone(),
        on_checklist_toggled.clone(),
        {
            let state = state.clone();
            let title = widgets.title_entry.downgrade();
            Rc::new(move || {
                let s = state.try_borrow().ok()?;
                if s.is_loading_note {
                    return None;
                }
                Some((
                    s.selected_note_id?,
                    title.upgrade()?.text().to_string(),
                    s.selected_note_style.clone(),
                ))
            })
        },
        shortcuts.clone(),
    );
    attach_editor_shortcuts(&text_view, on_checklist_toggled.clone(), shortcuts.clone());
    attach_undo_redo_shortcuts(
        &editor_vbox,
        &text_view,
        on_checklist_toggled,
        shortcuts,
        undo_stack.clone(),
        Some(on_restore_meta),
    );
    attach_link_click_handler(&text_view);

    // Note Appearance Popover
    {
        let s_get = state.clone();
        let s_set = state.clone();
        let wc = widgets.clone();
        let popover = build_appearance_popover(
            &window,
            Rc::new(move || s_get.borrow().selected_note_style.clone()),
            Rc::new(move |new_style| {
                let (db, note_id, bus, src_id, undo_rc) = {
                    let st = s_set.borrow();
                    if is_selected_note_locked_ref(&st) {
                        return;
                    }
                    drop(st);
                    let mut st = s_set.borrow_mut();
                    st.selected_note_style = new_style.clone();
                    (
                        st.db.clone(),
                        st.selected_note_id,
                        st.bus.clone(),
                        st.hub_source_id,
                        st.undo_stack.clone(),
                    )
                };
                if let Some(id) = note_id {
                    let title = wc.title_entry.text().to_string();
                    let buf = wc.text_view.buffer();
                    let doc = extract_rich_doc(&buf);
                    let cursor_offset = cursor_char_offset(&buf);
                    undo_rc.borrow_mut().push_full(
                        title,
                        doc,
                        new_style.clone(),
                        cursor_offset,
                    );
                    undo_rc.borrow().notify();
                    apply_note_style(id, &new_style, &wc.editor_vbox, &wc.text_view);
                    let _ = db.update_note_style(id, new_style.clone());
                    bus.publish(SyncEvent::NoteStyleUpdated {
                        note_id: id,
                        style: new_style,
                        source_id: src_id,
                    });
                    refresh_notes_list(&s_set, &wc);
                }
            }),
        );
        appearance_btn.set_popover(Some(&popover));
    }

    wire_signals(&state, &widgets);
    refresh_folders(&state, &widgets);
    refresh_tags(&state, &widgets);
    refresh_notes_list(&state, &widgets);
    set_editor_header_for_state(&widgets, false, false);

    (state, widgets)
}

fn wire_signals(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    // Smart views selection
    {
        let state = state.clone();
        let wc = w.clone();
        w.sidebar_list.connect_row_selected(move |_, row| {
            let Some(row) = row else { return };
            wc.folders_list.unselect_all();
            wc.tags_list.unselect_all();
            let filter = match row.index() {
                0 => NoteFilter::All,
                1 => NoteFilter::Pinned,
                2 => NoteFilter::Checklists,
                _ => NoteFilter::Trash,
            };
            switch_section_filter(&state, &wc, filter);
        });
    }

    // Folder selection (with folder-level lock gate)
    {
        let state = state.clone();
        let wc = w.clone();
        w.folders_list.connect_row_selected(move |_, row| {
            if state.borrow().is_refreshing_folders {
                return;
            }
            let Some(row) = row else { return };
            wc.sidebar_list.unselect_all();
            wc.tags_list.unselect_all();
            if let Ok(folder_id) = row.widget_name().parse::<i64>() {
                flush_dirty_now(&state);
                let is_locked_folder = {
                    let s = state.borrow();
                    let folder_locked = s
                        .db
                        .list_folders()
                        .unwrap_or_default()
                        .into_iter()
                        .find(|f| f.id == folder_id)
                        .is_some_and(|f| f.is_locked);
                    folder_locked && !s.unlocked_folders.contains(&folder_id)
                };
                if is_locked_folder {
                    let state_auth = state.clone();
                    let wc_auth = wc.clone();
                    verify_system_password_async(move |res| {
                        if res.is_ok() {
                            state_auth.borrow_mut().unlocked_folders.insert(folder_id);
                            wc_auth.sidebar_list.unselect_all();
                            wc_auth.tags_list.unselect_all();
                            switch_section_filter(&state_auth, &wc_auth, NoteFilter::Folder(folder_id));
                            refresh_folders(&state_auth, &wc_auth);
                        } else {
                            wc_auth.folders_list.unselect_all();
                        }
                    });
                    return;
                }
                switch_section_filter(&state, &wc, NoteFilter::Folder(folder_id));
            }
        });
    }

    // Tag selection
    {
        let state = state.clone();
        let wc = w.clone();
        w.tags_list.connect_row_selected(move |_, row| {
            let Some(row) = row else { return };
            wc.sidebar_list.unselect_all();
            wc.folders_list.unselect_all();
            if let Ok(tag_id) = row.widget_name().parse::<i64>() {
                switch_section_filter(&state, &wc, NoteFilter::Tag(tag_id));
            }
        });
    }

    // Folder creation
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.new_folder_btn.connect_clicked(move |_| {
            let state = state.clone();
            let wc = wc.clone();
            let existing_names: Vec<String> = {
                let db = state.borrow().db.clone();
                let mut names: Vec<String> = db
                    .list_folders()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|f| f.name)
                    .collect();
                for tf in db.list_trashed_folders().unwrap_or_default() {
                    names.push(tf.name);
                }
                names
            };
            show_new_folder_dialog(&win, existing_names, move |name| {
                let db = state.borrow().db.clone();
                if db.create_folder(name, None).is_ok() {
                    refresh_folders(&state, &wc);
                }
            });
        });
    }

    // Search entry (live FTS5)
    {
        let state = state.clone();
        let wc = w.clone();
        w.search_entry.connect_search_changed(move |_| {
            refresh_notes_list(&state, &wc);
        });
    }

    // New Note button
    {
        let state = state.clone();
        let wc = w.clone();
        w.new_note_btn.connect_clicked(move |_| {
            create_and_select_note(&state, &wc);
        });
    }

    // Note selection in list
    {
        let state = state.clone();
        let wc = w.clone();
        w.notes_list.connect_row_selected(move |_, row| {
            if state.borrow().is_refreshing_list {
                return;
            }
            flush_dirty_now(&state);
            let Some(row) = row else {
                state.borrow_mut().selected_note_id = None;
                wc.editor_stack.set_visible_child_name("empty");
                return;
            };
            let note_id = row.widget_name().parse::<i64>().ok();
            if let Some(id) = note_id {
                load_note_into_editor(&state, &wc, id);
            }
        });
    }

    // Title & body debounced autosave (400 ms)
    {
        let state = state.clone();
        let wc = w.clone();
        w.title_entry.connect_changed(move |_| {
            schedule_debounced_save(&state, &wc);
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        w.text_view.buffer().connect_changed(move |_| {
            schedule_debounced_save(&state, &wc);
        });
    }

    // Pin toggle
    {
        let state = state.clone();
        let wc = w.clone();
        w.pin_btn.connect_toggled(move |btn| {
            let (db, note_id, is_loading, bus, src_id) = {
                let s = state.borrow();
                (
                    s.db.clone(),
                    s.selected_note_id,
                    s.is_loading_note,
                    s.bus.clone(),
                    s.hub_source_id,
                )
            };
            if is_loading || is_selected_note_locked(&state) {
                return;
            }
            if let Some(id) = note_id {
                let pinned = btn.is_active();
                let _ = db.set_note_pinned(id, pinned);
                bus.publish(SyncEvent::NotePinned {
                    note_id: id,
                    is_pinned: pinned,
                    source_id: src_id,
                });
                refresh_notes_list(&state, &wc);
            }
        });
    }

    // Note Lock / Unlock toggle (system password protected)
    {
        let state = state.clone();
        let wc = w.clone();
        w.lock_btn.connect_toggled(move |btn| {
            let (db, note_id, is_loading, bus) = {
                let s = state.borrow();
                (s.db.clone(), s.selected_note_id, s.is_loading_note, s.bus.clone())
            };
            if is_loading || is_selected_note_locked(&state) {
                return;
            }
            let Some(id) = note_id else { return };
            let want_locked = btn.is_active();
            if want_locked {
                if !bus.flush(id) || db.set_note_locked(id, true).is_err() {
                    state.borrow_mut().is_loading_note = true;
                    btn.set_active(false);
                    state.borrow_mut().is_loading_note = false;
                    show_operation_error(
                        &wc.window,
                        "Could not lock note",
                        "Check storage and retry saving.",
                    );
                    return;
                }
                state.borrow_mut().unlocked_notes.remove(&id);
                clear_note_rows(&state, &wc);
                bus.publish(SyncEvent::NoteLocked { note_id: id });
                load_note_into_editor(&state, &wc, id);
                refresh_notes_list(&state, &wc);
            } else {
                let state_auth = state.clone();
                let wc_auth = wc.clone();
                verify_system_password_async(move |res| {
                    if res.is_ok() {
                        let _ = state_auth.borrow().db.set_note_locked(id, false);
                        state_auth.borrow_mut().unlocked_notes.remove(&id);
                        load_note_into_editor(&state_auth, &wc_auth, id);
                        refresh_notes_list(&state_auth, &wc_auth);
                    } else {
                        state_auth.borrow_mut().is_loading_note = true;
                        wc_auth.lock_btn.set_active(true);
                        state_auth.borrow_mut().is_loading_note = false;
                    }
                });
            }
        });
    }

    // Unlock Private Note button on the locked StatusPage
    {
        let state = state.clone();
        let wc = w.clone();
        w.unlock_note_btn.connect_clicked(move |_| {
            let Some(note_id) = state.borrow().selected_note_id else {
                return;
            };
            let state_auth = state.clone();
            let wc_auth = wc.clone();
            verify_system_password_async(move |res| {
                if res.is_ok() {
                    let db = state_auth.borrow().db.clone();
                    if let Ok(Some(note)) = db.get_note(note_id)
                        && let Some(fid) = note.folder_id {
                            state_auth.borrow_mut().unlocked_folders.insert(fid);
                        }
                    state_auth.borrow_mut().unlocked_notes.insert(note_id);
                    refresh_folders(&state_auth, &wc_auth);
                    refresh_notes_list(&state_auth, &wc_auth);
                    load_note_into_editor(&state_auth, &wc_auth, note_id);
                }
            });
        });
    }

    // Pop Out as Sticky
    {
        let state = state.clone();
        w.popout_btn.connect_clicked(move |_| {
            if is_selected_note_locked(&state) {
                return;
            }
            let (app, db, bus, manager, selected) = {
                let s = state.borrow();
                (
                    s.app.clone(),
                    s.db.clone(),
                    s.bus.clone(),
                    s.sticky_mgr.clone(),
                    s.selected_note_id,
                )
            };
            if let Some(note_id) = selected {
                manager.open_note(&app, &db, &bus, note_id);
            }
        });
    }

    // Trash / Restore / Delete Permanently / Empty Trash
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.trash_btn.connect_clicked(move |_| {
            if is_selected_note_locked(&state) {
                return;
            }
            let note_id = state.borrow().selected_note_id;
            if let Some(id) = note_id {
                let title = wc.title_entry.text().to_string();
                let st_c = state.clone();
                let wc_c = wc.clone();
                show_delete_note_dialog(&win, &title, false, move || {
                    let (db, bus) = {
                        let s = st_c.borrow();
                        (s.db.clone(), s.bus.clone())
                    };
                    if !bus.flush(id) || db.set_note_trashed(id, true).is_err() {
                        show_operation_error(
                            &wc_c.window,
                            "Could not move note to Trash",
                            "Check storage and retry saving.",
                        );
                        return;
                    }
                    bus.publish(SyncEvent::NoteTrashed { note_id: id });
                    st_c.borrow_mut().selected_note_id = None;
                    wc_c.editor_stack.set_visible_child_name("empty");
                    refresh_notes_list(&st_c, &wc_c);
                    refresh_tags(&st_c, &wc_c);

                    let toast = adw::Toast::builder()
                        .title("Moved to Trash")
                        .button_label("Undo")
                        .timeout(5)
                        .build();
                    let st_u = st_c.clone();
                    let wc_u = wc_c.clone();
                    toast.connect_button_clicked(move |_| {
                        let db_u = st_u.borrow().db.clone();
                        if db_u.set_note_trashed(id, false).is_ok() {
                            refresh_notes_list(&st_u, &wc_u);
                            refresh_tags(&st_u, &wc_u);
                            load_note_into_editor(&st_u, &wc_u, id);
                        }
                    });
                    wc_c.toast_overlay.add_toast(toast);
                });
            }
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        w.restore_btn.connect_clicked(move |_| {
            if is_selected_note_locked(&state) {
                return;
            }
            let (db, note_id) = {
                let s = state.borrow();
                (s.db.clone(), s.selected_note_id)
            };
            if let Some(id) = note_id {
                if let Err(e) = db.set_note_trashed(id, false) {
                    show_operation_error(&wc.window, "Restore failed", &e.to_string());
                    return;
                }
                state.borrow_mut().selected_note_id = None;
                wc.editor_stack.set_visible_child_name("empty");
                refresh_notes_list(&state, &wc);
                refresh_tags(&state, &wc);
            }
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.delete_perm_btn.connect_clicked(move |_| {
            if is_selected_note_locked(&state) {
                return;
            }
            let note_id = state.borrow().selected_note_id;
            if let Some(id) = note_id {
                let title = wc.title_entry.text().to_string();
                let st_c = state.clone();
                let wc_c = wc.clone();
                show_delete_note_dialog(&win, &title, true, move || {
                    let db = st_c.borrow().db.clone();
                    if let Err(e) = db.delete_note_permanently(id) {
                        show_operation_error(&wc_c.window, "Delete failed", &e.to_string());
                        return;
                    }
                    st_c.borrow_mut().selected_note_id = None;
                    wc_c.editor_stack.set_visible_child_name("empty");
                    refresh_notes_list(&st_c, &wc_c);
                    refresh_tags(&st_c, &wc_c);
                });
            }
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.empty_trash_btn.connect_clicked(move |_| {
            let state = state.clone();
            let wc = wc.clone();
            show_empty_trash_dialog(&win, move || {
                let has_locked_trashed = {
                    let s = state.borrow();
                    let folders = list_all_folders(&s.db);
                    let trashed_folder_locked = s
                        .db
                        .list_trashed_folders()
                        .map(|tf| {
                            tf.iter()
                                .any(|f| f.is_locked && !s.unlocked_folders.contains(&f.id))
                        })
                        .unwrap_or(true);
                    let trashed_note_locked = s
                        .db
                        .list_notes(NoteFilter::Trash)
                        .map(|trashed| {
                            trashed
                                .iter()
                                .any(|n| is_note_effectively_locked_ref(&s, n, &folders))
                        })
                        .unwrap_or(true);
                    trashed_folder_locked || trashed_note_locked
                };
                let perform_empty = |state: Rc<RefCell<HubState>>, wc: HubWidgets| {
                    let db = state.borrow().db.clone();
                    let _ = db.empty_trash();
                    state.borrow_mut().selected_note_id = None;
                    wc.editor_stack.set_visible_child_name("empty");
                    refresh_folders(&state, &wc);
                    refresh_notes_list(&state, &wc);
                    refresh_tags(&state, &wc);
                };
                if has_locked_trashed {
                    let state_auth = state.clone();
                    let wc_auth = wc.clone();
                    verify_system_password_async(move |res| {
                        if res.is_ok() {
                            perform_empty(state_auth, wc_auth);
                        }
                    });
                } else {
                    perform_empty(state.clone(), wc.clone());
                }
            });
        });
    }

    // Add tag
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.add_tag_btn.connect_clicked(move |_| {
            if is_selected_note_locked(&state) {
                return;
            }
            let Some(note_id) = state.borrow().selected_note_id else {
                return;
            };
            let state = state.clone();
            let wc = wc.clone();
            show_add_tag_dialog(&win, move |tag_name| {
                let db = state.borrow().db.clone();
                if db.add_tag_to_note(note_id, tag_name).is_ok() {
                    refresh_tags(&state, &wc);
                    refresh_note_tags(&state, &wc, note_id);
                }
            });
        });
    }

    // Note Version History dialog & Commit Version (Ctrl+S)
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.history_btn.connect_clicked(move |_| {
            if is_selected_note_locked(&state) {
                return;
            }
            let (db, note_id) = {
                let s = state.borrow();
                (s.db.clone(), s.selected_note_id)
            };
            let Some(note_id) = note_id else { return };
            let locked = db
                .get_note(note_id)
                .ok()
                .flatten()
                .is_some_and(|n| n.is_locked);
            let win_gtk: gtk4::Window = win.clone().upcast();
            let s_res = state.clone();
            let w_res = wc.clone();
            show_note_history_dialog(
                &win_gtk,
                db,
                note_id,
                locked,
                restore_hooks(
                    &state,
                    &wc,
                    Rc::new(move || {
                        refresh_notes_list(&s_res, &w_res);
                        load_note_into_editor(&s_res, &w_res, note_id);
                    }),
                ),
            );
        });
    }

    // Move Note to Folder popover
    {
        let state = state.clone();
        let wc = w.clone();
        w.move_folder_pop.connect_visible_notify(move |pop| {
            if !pop.is_visible() {
                return;
            }
            while let Some(child) = wc.move_folder_pop_box.first_child() {
                wc.move_folder_pop_box.remove(&child);
            }
            if is_selected_note_locked(&state) {
                return;
            }
            let (db, note_id, unlocked_folders) = {
                let s = state.borrow();
                (s.db.clone(), s.selected_note_id, s.unlocked_folders.clone())
            };
            let Some(note_id) = note_id else { return };
            let Ok(Some(note)) = db.get_note(note_id) else {
                return;
            };
            let folders = db.list_folders().unwrap_or_default();
            let current_fid = note.folder_id;
            let source_locked = current_fid.is_some_and(|cfid| {
                folders.iter().any(|f| f.id == cfid && f.is_locked)
                    && !unlocked_folders.contains(&cfid)
            });

            let mut targets: Vec<(Option<i64>, String, bool)> = vec![(
                None,
                if current_fid.is_none() {
                    "✓ All Notes (Unfiled)".to_string()
                } else {
                    "All Notes (Unfiled)".to_string()
                },
                false,
            )];
            for f in &folders {
                let check = if current_fid == Some(f.id) { "✓ " } else { "" };
                let lock = if f.is_locked { "🔒 " } else { "" };
                let target_locked = f.is_locked && !unlocked_folders.contains(&f.id);
                targets.push((
                    Some(f.id),
                    format!("{check}{lock}{}", f.name),
                    target_locked,
                ));
            }

            for (target_fid, label, target_locked) in targets {
                let btn = gtk4::Button::builder()
                    .label(&label)
                    .halign(gtk4::Align::Fill)
                    .tooltip_text("Move note to this location")
                    .css_classes(["flat"])
                    .build();
                let st_c = state.clone();
                let wc_c = wc.clone();
                let pop_c = pop.clone();
                let needs_auth = source_locked || target_locked;
                btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    let do_move = move |st_m: Rc<RefCell<HubState>>, wc_m: HubWidgets| {
                        let db_m = st_m.borrow().db.clone();
                        if db_m.set_note_folder(note_id, target_fid).is_ok() {
                            if let Some(tfid) = target_fid
                                && target_locked {
                                    st_m.borrow_mut().unlocked_folders.insert(tfid);
                                }
                            refresh_folders(&st_m, &wc_m);
                            refresh_notes_list(&st_m, &wc_m);
                        }
                    };
                    if needs_auth {
                        let st_a = st_c.clone();
                        let wc_a = wc_c.clone();
                        verify_system_password_async(move |res| {
                            if res.is_ok() {
                                do_move(st_a, wc_a);
                            }
                        });
                    } else {
                        do_move(st_c.clone(), wc_c.clone());
                    }
                });
                wc.move_folder_pop_box.append(&btn);
            }
        });
    }

    // Theme toggle (single-click Light <-> Dark) & Preferences
    {
        let state = state.clone();
        w.theme_btn.connect_clicked(move |btn| {
            let mgr = adw::StyleManager::default();
            let (next_scheme, next_theme, next_icon) = if mgr.is_dark() {
                (
                    adw::ColorScheme::ForceLight,
                    AppTheme::Light,
                    "weather-clear-night-symbolic",
                )
            } else {
                (
                    adw::ColorScheme::ForceDark,
                    AppTheme::Dark,
                    "weather-clear-symbolic",
                )
            };
            mgr.set_color_scheme(next_scheme);
            btn.set_icon_name(next_icon);
            let db = state.borrow().db.clone();
            let _ = db.set_setting(
                "app_theme",
                serde_json::to_string(&next_theme).unwrap_or_default(),
            );
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        w.prefs_btn.connect_clicked(move |_| {
            let (db, app_id, hk, sc) = {
                let s = state.borrow();
                (s.db.clone(), s.app_id, s.hotkey_status.clone(), s.shortcuts.clone())
            };
            let s_res = state.clone();
            let w_res = wc.clone();
            let win_gtk: gtk4::Window = win.clone().upcast();
            show_preferences_dialog(
                &win_gtk,
                db,
                app_id,
                &hk,
                sc,
                restore_hooks(
                    &state,
                    &wc,
                    Rc::new(move || {
                        {
                            let mut s = s_res.borrow_mut();
                            s.selected_note_id = None;
                            s.unlocked_notes.clear();
                            s.unlocked_folders.clear();
                        }
                        w_res.editor_stack.set_visible_child_name("empty");
                        refresh_folders(&s_res, &w_res);
                        refresh_tags(&s_res, &w_res);
                        refresh_notes_list(&s_res, &w_res);
                    }),
                ),
            );
        });
    }

    // Export a committed snapshot, never an older copy behind a pending save.
    for (button, extension) in [
        (&w.export_md_btn, "md"),
        (&w.export_txt_btn, "txt"),
        (&w.export_pdf_btn, "pdf"),
    ] {
        let state = state.clone();
        let wc = w.clone();
        button.connect_clicked(move |_| {
            wc.export_pop.popdown();
            let Some(id) = state.borrow().selected_note_id else {
                wc.toast_overlay
                    .add_toast(adw::Toast::new("Select a note to export."));
                return;
            };
            if !flush_dirty_now(&state) {
                return;
            }
            let db = state.borrow().db.clone();
            let Ok(Some(note)) = db.get_note(id) else {
                show_operation_error(
                    &wc.window,
                    "Export failed",
                    "Could not read the selected note.",
                );
                return;
            };
            let (Ok(mut folders), Ok(trash)) = (db.list_folders(), db.list_trashed_folders())
            else {
                show_operation_error(
                    &wc.window,
                    "Export failed",
                    "Could not verify folder locks.",
                );
                return;
            };
            folders.extend(trash);
            if is_note_effectively_locked_ref(&state.borrow(), &note, &folders) {
                wc.toast_overlay
                    .add_toast(adw::Toast::new("Unlock the note before exporting."));
                return;
            }
            let doc = RichDoc::from_json(&note.body_json)
                .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
            let name = if extension == "pdf" && !note.title.is_empty() {
                &note.title
            } else {
                "note"
            };
            export_file(&wc.window, &format!("{name}.{extension}"), move |path| {
                let text = match extension {
                    "pdf" => return export_note_to_pdf(&note.title, &doc, path),
                    "md" => rich_doc_to_markdown(&note.title, &doc),
                    _ => rich_doc_to_plain_text(&note.title, &doc),
                };
                std::fs::write(path, text).map_err(|e| e.to_string())
            });
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        w.export_zip_btn.connect_clicked(move |_| {
            wc.export_pop.popdown();
            let (db, bus, unlocked) = {
                let s = state.borrow();
                (s.db.clone(), s.bus.clone(), s.unlocked_folders.clone())
            };
            if !bus.flush_all() {
                show_operation_error(
                    &wc.window,
                    "Export paused",
                    "Retry saving outstanding edits first.",
                );
                return;
            }
            let (Ok(notes), Ok(mut folders), Ok(trash)) = (
                db.list_notes(NoteFilter::All),
                db.list_folders(),
                db.list_trashed_folders(),
            ) else {
                show_operation_error(
                    &wc.window,
                    "Export failed",
                    "Could not read notes or verify folder locks.",
                );
                return;
            };
            folders.extend(trash);
            for folder in &mut folders {
                if unlocked.contains(&folder.id) {
                    folder.is_locked = false;
                }
            }
            export_file(&wc.window, "quicknotes-export.zip", move |path| {
                export_notes_to_zip(path, &notes, &folders)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        w.import_btn.connect_clicked(move |_| {
            wc.export_pop.popdown();
            let dialog = gtk4::FileDialog::builder()
                .title("Import Markdown or Text Note")
                .build();
            let state = state.clone();
            let widgets = wc.clone();
            let epoch = state.borrow().restore_epoch;
            dialog.open(
                Some(&wc.window),
                None::<&gtk4::gio::Cancellable>,
                move |res| {
                    let Some(path) = local_path(&widgets.window, res) else {
                        return;
                    };
                    glib::spawn_future_local(async move {
                        let result = gtk4::gio::spawn_blocking(move || read_import(&path)).await;
                        if state.borrow().restore_epoch != epoch {
                            show_operation_error(
                                &widgets.window,
                                "Import cancelled",
                                "The database changed. Choose the file again.",
                            );
                            return;
                        }
                        let db = state.borrow().db.clone();
                        let result = result
                            .unwrap_or_else(|_| Err("Could not read the file.".into()))
                            .and_then(|input| db.create_note(input).map_err(|e| e.to_string()));
                        match result {
                            Ok(note) => {
                                refresh_notes_list(&state, &widgets);
                                load_note_into_editor(&state, &widgets, note.id);
                            }
                            Err(e) => show_operation_error(&widgets.window, "Import failed", &e),
                        }
                    });
                },
            );
        });
    }

    // Keyboard shortcuts (New Note, Search)
    {
        let state = state.clone();
        let wc = w.clone();
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let cfg = state.borrow().shortcuts.borrow().clone();
            if matches_shortcut(key, mods, &cfg.new_note) {
                create_and_select_note(&state, &wc);
                return glib::Propagation::Stop;
            }
            if matches_shortcut(key, mods, &cfg.search) {
                wc.search_entry.grab_focus();
                return glib::Propagation::Stop;
            }
            if matches_shortcut(key, mods, &cfg.find_in_note) {
                wc.find_bar.open();
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::h | gdk::Key::H)
            {
                wc.find_bar.open();
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK)
                && !mods.contains(gdk::ModifierType::SHIFT_MASK)
                && matches!(key, gdk::Key::s | gdk::Key::S)
            {
                if state.borrow().selected_note_id.is_some()
                    && !is_selected_note_locked(&state)
                    && flush_dirty_now(&state)
                {
                    wc.toast_overlay.add_toast(adw::Toast::new("Saved"));
                }
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK)
                && mods.contains(gdk::ModifierType::SHIFT_MASK)
                && matches!(key, gdk::Key::m | gdk::Key::M)
            {
                if !is_selected_note_locked(&state) && wc.text_view.is_editable() {
                    let s_cb = state.clone();
                    let w_cb = wc.clone();
                    crate::formatting_bar::show_markdown_section_dialog(
                        &wc.text_view,
                        Rc::new(move || {
                            schedule_debounced_save(&s_cb, &w_cb);
                        }),
                    );
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        w.window.add_controller(key_ctrl);
    }

    {
        let state = state.clone();
        w.save_status.connect_clicked(move |_| {
            flush_dirty_now(&state);
        });
    }

    // Real-time SyncBus listener (updates from detached Sticky Windows)
    {
        let state = state.clone();
        let wc = w.clone();
        let bus = state.borrow().bus.clone();
        let hub_src = state.borrow().hub_source_id;
        bus.subscribe(move |ev| match ev {
            SyncEvent::SaveStatus { note_id, status } => {
                if state.borrow().selected_note_id == Some(*note_id) {
                    show_save_status(&wc.save_status, status);
                }
                if let SaveStatus::Failed(_) = status {
                    let retry = state.borrow().bus.clone();
                    let id = *note_id;
                    let toast = adw::Toast::builder()
                        .title("Save failed. Your edits are still in memory.")
                        .button_label("Retry")
                        .build();
                    toast.connect_button_clicked(move |_| {
                        retry.flush(id);
                    });
                    wc.toast_overlay.add_toast(toast);
                }
                if matches!(status, SaveStatus::Saved) {
                    refresh_notes_list(&state, &wc);
                }
            }
            SyncEvent::NoteContentUpdated {
                movement,
                note_id,
                title,
                doc,
                source_id,
            } if *source_id != hub_src => {
                let is_selected = state.borrow().selected_note_id == Some(*note_id);
                if is_selected {
                    state.borrow_mut().is_loading_note = true;
                    if wc.title_entry.text().as_str() != title.as_str() {
                        wc.title_entry.set_text(title);
                    }
                    let s_cb = state.clone();
                    let w_cb = wc.clone();
                    let undo = state.borrow().undo_stack.clone();
                    let style = state.borrow().selected_note_style.clone();
                    undo.borrow_mut().push_full(
                        title.clone(),
                        doc.clone(),
                        style,
                        cursor_char_offset(&wc.text_view.buffer()),
                    );
                    undo.borrow().notify();
                    crate::rich_codec::sync_rich_doc(
                        &wc.text_view,
                        doc,
                        *movement,
                        Rc::new(move || schedule_debounced_save(&s_cb, &w_cb)),
                    );
                    wc.find_bar.refresh();
                    update_editor_stats_doc(&wc.stats_label, doc);
                    state.borrow_mut().is_loading_note = false;
                }
            }
            SyncEvent::NoteStyleUpdated {
                note_id,
                style,
                source_id,
            } if *source_id != hub_src => {
                if state.borrow().selected_note_id == Some(*note_id) {
                    state.borrow_mut().selected_note_style = style.clone();
                    apply_note_style(*note_id, style, &wc.editor_vbox, &wc.text_view);
                }
                refresh_notes_list(&state, &wc);
            }
            SyncEvent::NotePinned {
                note_id,
                is_pinned,
                source_id,
            } if *source_id != hub_src => {
                if state.borrow().selected_note_id == Some(*note_id) {
                    state.borrow_mut().is_loading_note = true;
                    wc.pin_btn.set_active(*is_pinned);
                    state.borrow_mut().is_loading_note = false;
                }
                refresh_notes_list(&state, &wc);
            }
            SyncEvent::FocusNoteInHub { note_id } => {
                load_note_into_editor(&state, &wc, *note_id);
                wc.window.present();
            }
            _ => {}
        });
    }

    // Close-to-tray + clean shutdown flush
    {
        let state = state.clone();
        w.window.connect_close_request(move |win| {
            let bus = state.borrow().bus.clone();
            if !bus.flush_all() {
                return glib::Propagation::Stop;
            }
            let (db, is_quitting) = {
                let s = state.borrow();
                (s.db.clone(), *s.is_quitting.borrow())
            };
            let close_to_tray = db
                .get_setting("close_to_tray")
                .ok()
                .flatten()
                .as_deref()
                != Some("false");
            if !is_quitting && close_to_tray {
                win.set_visible(false);
                return glib::Propagation::Stop;
            }
            let _ = db.backup_interval_if_dirty(BackupPolicy::default());
            glib::Propagation::Proceed
        });
    }
}

fn local_path(
    win: &adw::ApplicationWindow,
    result: Result<gtk4::gio::File, glib::Error>,
) -> Option<std::path::PathBuf> {
    match result {
        Ok(file) => file.path().or_else(|| {
            show_operation_error(
                win,
                "Local file required",
                "Choose a file on this computer.",
            );
            None
        }),
        Err(e)
            if e.matches(gtk4::DialogError::Dismissed)
                || e.matches(gtk4::DialogError::Cancelled) =>
        {
            None
        }
        Err(e) => {
            show_operation_error(win, "File selection failed", &e.to_string());
            None
        }
    }
}

fn export_file(
    win: &adw::ApplicationWindow,
    name: &str,
    write: impl FnOnce(&std::path::Path) -> Result<(), String> + 'static,
) {
    let parent = win.clone();
    let dialog = gtk4::FileDialog::builder()
        .title("Export Notes")
        .initial_name(name)
        .build();
    dialog.save(Some(win), None::<&gtk4::gio::Cancellable>, move |result| {
        if let Some(path) = local_path(&parent, result)
            && let Err(e) = write(&path)
        {
            show_operation_error(
                &parent,
                "Export failed",
                &format!("{e}\nChoose a writable location and try again."),
            );
        }
    });
}

fn read_import(path: &std::path::Path) -> Result<NewNote, String> {
    use std::io::Read;
    const MAX_BYTES: u64 = 10 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Choose a file of 10 MiB or less.".into());
    }
    let raw = std::str::from_utf8(&bytes).map_err(|_| "Save the file as UTF-8 and try again.")?;
    let (mut title, doc) = markdown_to_rich_doc(raw);
    if title.is_empty() {
        title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Imported Note")
            .into();
    }
    Ok(NewNote {
        title,
        doc,
        ..Default::default()
    })
}

fn create_and_select_note(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    flush_dirty_now(state);
    let (db, folder_id) = {
        let s = state.borrow();
        let f = match s.filter {
            NoteFilter::Folder(id) => Some(id),
            _ => None,
        };
        (s.db.clone(), f)
    };
    if let Ok(note) = db.create_note(NewNote {
        folder_id,
        ..Default::default()
    }) {
        if matches!(state.borrow().filter, NoteFilter::Trash) {
            state.borrow_mut().filter = NoteFilter::All;
        }
        refresh_notes_list(state, w);
        load_note_into_editor(state, w, note.id);
        w.title_entry.grab_focus();
    }
}

fn load_note_into_editor(state: &Rc<RefCell<HubState>>, w: &HubWidgets, note_id: i64) {
    let db = state.borrow().db.clone();
    let Ok(Some(note)) = db.get_note(note_id) else {
        return;
    };

    {
        let mut s = state.borrow_mut();
        s.is_loading_note = true;
        s.selected_note_id = Some(note.id);
        s.selected_note_style = note.style.clone();
    }

    let is_folder_locked = note.folder_id.is_some_and(|fid| {
        let folder_locked = db.is_folder_locked(fid).unwrap_or(true);
        folder_locked && !state.borrow().unlocked_folders.contains(&fid)
    });
    let is_note_locked = note.is_locked && !state.borrow().unlocked_notes.contains(&note.id);
    let effectively_locked = is_note_locked || is_folder_locked;

    let in_trash = note.is_trashed && matches!(state.borrow().filter, NoteFilter::Trash);
    set_editor_header_for_state(w, true, in_trash);
    w.lock_btn.set_active(note.is_locked);
    w.pin_btn.set_active(note.is_pinned);
    w.popout_btn.set_sensitive(!effectively_locked && !note.is_trashed);
    w.pin_btn.set_sensitive(!effectively_locked);
    w.move_folder_btn.set_sensitive(!effectively_locked && !note.is_trashed);
    w.history_btn.set_sensitive(!effectively_locked);
    w.add_tag_btn.set_sensitive(!effectively_locked);
    w.appearance_btn.set_sensitive(!effectively_locked);
    w.trash_btn.set_sensitive(!effectively_locked);
    w.restore_btn.set_sensitive(!effectively_locked);
    w.delete_perm_btn.set_sensitive(!effectively_locked);

    w.text_view
        .set_editable(!effectively_locked && !note.is_trashed);
    if effectively_locked {
        w.title_entry.set_text("");
        w.text_view.buffer().set_text("");
        w.editor_stack.set_visible_child_name("locked");
        state.borrow_mut().is_loading_note = false;
        return;
    }

    let draft = state.borrow().bus.draft(note_id);
    let (title, doc, status) = draft.unwrap_or_else(|| {
        let doc = RichDoc::from_json(&note.body_json)
            .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
        (note.title.clone(), doc, SaveStatus::Saved)
    });
    show_save_status(&w.save_status, &status);
    w.title_entry.set_text(&title);
    state
        .borrow()
        .undo_stack
        .borrow_mut()
        .reset_full(title, doc.clone(), note.style.clone());
    state.borrow().undo_stack.borrow().notify();
    let s_cb = state.clone();
    let w_cb = w.clone();
    load_rich_doc(
        &w.text_view,
        &doc,
        Rc::new(move || {
            schedule_debounced_save(&s_cb, &w_cb);
        }),
    );
    apply_note_style(note.id, &note.style, &w.editor_vbox, &w.text_view);

    w.pin_btn.set_active(note.is_pinned);
    w.stats_label.set_visible(true);
    update_editor_stats_doc(&w.stats_label, &doc);
    w.title_entry.set_editable(!in_trash);

    w.editor_stack.set_visible_child_name("editor");

    refresh_note_tags(state, w, note.id);
    w.find_bar.refresh();

    state.borrow_mut().is_loading_note = false;
}

fn update_editor_stats_doc(lbl: &gtk4::Label, doc: &RichDoc) {
    let mut words = 0usize;
    let mut chars = doc.blocks.len().saturating_sub(1); // '\n' separators between blocks
    for block in &doc.blocks {
        words += block.text.split_whitespace().count();
        chars += block.text.chars().count();
    }
    let mins = (words / 200).max(1);
    lbl.set_text(&format!("{words} words • {chars} chars • {mins} min read"));
}

fn schedule_debounced_save(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    let (is_loading, note_id) = {
        let s = state.borrow();
        (
            s.is_loading_note || s.undo_stack.borrow().rendering,
            s.selected_note_id,
        )
    };
    if is_loading {
        return;
    }
    let Some(note_id) = note_id else {
        return;
    };

    let title = w.title_entry.text().to_string();
    let buf = w.text_view.buffer();
    let doc = extract_rich_doc(&buf);
    update_editor_stats_doc(&w.stats_label, &doc);

    let cursor_offset = cursor_char_offset(&buf);
    let (bus, src, undo_rc) = {
        let s = state.borrow();
        let style = s.selected_note_style.clone();
        s.undo_stack
            .borrow_mut()
            .push_full(title.clone(), doc.clone(), style, cursor_offset);
        (s.bus.clone(), s.hub_source_id, s.undo_stack.clone())
    };
    undo_rc.borrow().notify();
    let movement = undo_rc.borrow_mut().movement.take();
    bus.edit_with_move(note_id, title, doc, src, movement);
    if movement.is_some() || undo_rc.borrow().restoring {
        w.find_bar.refresh();
    }
}

fn flush_dirty_now(state: &Rc<RefCell<HubState>>) -> bool {
    let (bus, selected) = {
        let s = state.borrow();
        (s.bus.clone(), s.selected_note_id)
    };
    selected.is_none_or(|id| bus.flush(id))
}

fn restore_hooks(
    state: &Rc<RefCell<HubState>>,
    w: &HubWidgets,
    completed: Rc<dyn Fn()>,
) -> crate::history_ui::RestoreHooks {
    let s = state.borrow();
    let bus = s.bus.clone();
    let stickies = s.sticky_mgr.clone();
    let state = state.clone();
    let widgets = w.clone();
    crate::history_ui::RestoreHooks {
        parent: w.window.clone().upcast(),
        prepare: Rc::new(move || {
            if !bus.flush_all() || !stickies.close_all() {
                return false;
            }
            clear_note_rows(&state, &widgets);
            state.borrow_mut().restore_epoch += 1;
            refresh_notes_list(&state, &widgets);
            clear_editor_to_empty(&state, &widgets);
            true
        }),
        completed,
    }
}

fn refresh_notes_list(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    let (db, filter, notes, folders, generation) = {
        let mut s = state.borrow_mut();
        s.list_generation += 1;
        (
            s.db.clone(),
            s.filter,
            s.unlocked_notes.iter().copied().collect(),
            s.unlocked_folders.iter().copied().collect(),
            s.list_generation,
        )
    };
    let query = w.search_entry.text().to_string();
    let state = state.clone();
    let w = w.clone();
    glib::spawn_future_local(async move {
        if state.borrow().list_generation != generation {
            return;
        }
        let result = gtk4::gio::spawn_blocking(move || {
            let items = db.note_summaries(filter, query.clone(), notes, folders)?;
            let trash_folders = if filter == NoteFilter::Trash && query.trim().is_empty() {
                db.list_trashed_folders()?
            } else {
                Vec::new()
            };
            Ok::<_, notes_db::DbError>((items, trash_folders))
        })
        .await;
        // A later search, lock, restore, or navigation supersedes this result.
        if state.borrow().list_generation != generation {
            return;
        }
        match result {
            Ok(Ok((items, folders))) => apply_note_rows(&state, &w, items, folders),
            _ => {
                clear_note_rows(&state, &w);
                w.toast_overlay
                    .add_toast(adw::Toast::new("Could not load notes. Try again."));
            }
        }
    });
}

fn clear_note_rows(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    state.borrow_mut().is_refreshing_list = true;
    state.borrow_mut().cards.clear();
    w.notes_list.remove_all();
    state.borrow_mut().is_refreshing_list = false;
}

fn apply_note_rows(
    state: &Rc<RefCell<HubState>>,
    w: &HubWidgets,
    items: Vec<NoteRowItem>,
    folders: Vec<notes_core::Folder>,
) {
    let (selected, mut previous) = {
        let mut s = state.borrow_mut();
        s.is_refreshing_list = true;
        (s.selected_note_id, std::mem::take(&mut s.cards))
    };
    let list = &w.notes_list;
    // Folder rows are only present in Trash and have no numeric note ID.
    while let Some(row) = list.row_at_index(0) {
        if row.widget_name().parse::<i64>().is_ok() {
            break;
        }
        list.remove(&row);
    }
    for (i, folder) in folders.iter().enumerate() {
        list.insert(&build_trashed_folder_row(state, w, folder), i as i32);
    }
    let visible: HashSet<_> = items.iter().map(|item| item.id).collect();
    previous.retain(|id, (_, row)| {
        if visible.contains(id) {
            return true;
        }
        list.remove(row);
        false
    });
    let mut cards = HashMap::with_capacity(items.len());
    for (i, mut item) in items.into_iter().enumerate() {
        if item.is_locked_effective {
            item.title = "Private Note".into();
            item.preview = "🔒 Locked — authenticate to view".into();
        }
        let row = match previous.remove(&item.id) {
            Some((old, row)) if old == item => row,
            other => {
                if let Some((_, old)) = other {
                    list.remove(&old);
                }
                build_note_card_row(state, w, &item)
            }
        };
        let index = (folders.len() + i) as i32;
        if row.index() != index {
            if row.parent().is_some() {
                list.remove(&row);
            }
            list.insert(&row, index);
        }
        if selected == Some(item.id) && !row.is_selected() {
            list.select_row(Some(&row));
        }
        cards.insert(item.id, (item, row));
    }
    debug_assert!(previous.is_empty());
    let missing = selected.is_some_and(|id| !cards.contains_key(&id));
    {
        let mut s = state.borrow_mut();
        s.cards = cards;
        s.is_refreshing_list = false;
    }
    if missing {
        clear_editor_to_empty(state, w);
    }
}

fn set_editor_header_for_state(w: &HubWidgets, has_note: bool, in_trash: bool) {
    let show_note_actions = has_note && !in_trash;
    w.pin_btn.set_visible(show_note_actions);
    w.lock_btn.set_visible(show_note_actions);
    w.move_folder_btn.set_visible(show_note_actions);
    w.history_btn.set_visible(show_note_actions);
    w.add_tag_btn.set_visible(show_note_actions);
    w.appearance_btn.set_visible(show_note_actions);
    w.popout_btn.set_visible(show_note_actions);
    w.trash_btn.set_visible(show_note_actions);
    w.restore_btn.set_visible(has_note && in_trash);
    w.delete_perm_btn.set_visible(has_note && in_trash);
}

fn clear_editor_to_empty(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    {
        let mut s = state.borrow_mut();
        s.is_loading_note = true;
        s.selected_note_id = None;
    }
    set_editor_header_for_state(w, false, false);
    w.title_entry.set_text("");
    w.text_view.buffer().set_text("");
    w.editor_stack.set_visible_child_name("empty");
    state.borrow_mut().is_loading_note = false;
}

fn switch_section_filter(state: &Rc<RefCell<HubState>>, w: &HubWidgets, filter: NoteFilter) {
    flush_dirty_now(state);
    let (relocked_folders, db, bus) = {
        let mut s = state.borrow_mut();
        s.filter = filter;
        s.selected_note_id = None;
        let keep_fid = match filter {
            NoteFilter::Folder(fid) => Some(fid),
            _ => None,
        };
        let relocked: Vec<i64> = s
            .unlocked_folders
            .iter()
            .copied()
            .filter(|fid| Some(*fid) != keep_fid)
            .collect();
        for fid in &relocked {
            s.unlocked_folders.remove(fid);
        }
        (relocked, s.db.clone(), s.bus.clone())
    };
    if !relocked_folders.is_empty() {
        for fid in relocked_folders {
            for n in db.list_notes(NoteFilter::Folder(fid)).unwrap_or_default() {
                state.borrow_mut().unlocked_notes.remove(&n.id);
                bus.publish(SyncEvent::NoteLocked { note_id: n.id });
            }
        }
        refresh_folders(state, w);
    }
    clear_note_rows(state, w);
    w.empty_trash_btn
        .set_visible(matches!(filter, NoteFilter::Trash));
    refresh_notes_list(state, w);
    w.notes_list.unselect_all();
    clear_editor_to_empty(state, w);
}

fn build_note_card_row(
    state: &Rc<RefCell<HubState>>,
    w: &HubWidgets,
    item: &NoteRowItem,
) -> gtk4::ListBoxRow {
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    hbox.add_css_class("note-card");

    let accent = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    accent.add_css_class("note-accent-bar");
    if let Some(hex) = &item.bg_color
        && gdk::RGBA::parse(hex).is_ok()
    {
        if let Some(suffix) = crate::appearance::preset_class_for_bg(hex) {
            accent.add_css_class(&format!("note-accent-preset-{suffix}"));
        } else {
            let cls = format!("note-accent-{}", item.id);
            accent.add_css_class(&cls);
            let rule = format!(".{cls} {{ background-color: {hex}; }}\n");
            thread_local! {
                static SHARED_CARD_PROVIDER: RefCell<(
                    Option<gtk4::CssProvider>,
                    std::collections::HashMap<String, String>,
                )> = RefCell::new((None, std::collections::HashMap::new()));
            }
            SHARED_CARD_PROVIDER.with(|cell| {
                let mut guard = cell.borrow_mut();
                if guard.1.insert(cls, rule.clone()).as_deref() == Some(rule.as_str()) {
                    return;
                }
                let combined: String = guard.1.values().map(String::as_str).collect();
                let provider = guard.0.get_or_insert_with(|| {
                    let p = gtk4::CssProvider::new();
                    if let Some(display) = gdk::Display::default() {
                        gtk4::style_context_add_provider_for_display(
                            &display,
                            &p,
                            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
                        );
                    }
                    p
                });
                provider.load_from_string(&combined);
            });
        }
    }
    hbox.append(&accent);

    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    vbox.set_hexpand(true);

    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let title_text = if item.title.trim().is_empty() {
        "Untitled Note"
    } else {
        &item.title
    };
    let title_lbl = gtk4::Label::builder()
        .label(title_text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    top.append(&title_lbl);

    if item.is_locked_effective {
        let lock_icon = gtk4::Image::from_icon_name("changes-prevent-symbolic");
        lock_icon.set_pixel_size(14);
        top.append(&lock_icon);
    }

    let pin_card_btn = gtk4::Button::builder()
        .icon_name("view-pin-symbolic")
        .tooltip_text(if item.is_pinned {
            "Unpin Note"
        } else {
            "Pin Note to Top"
        })
        .css_classes(if item.is_pinned {
            &["flat", "accent"][..]
        } else {
            &["flat", "dim-label"][..]
        })
        .build();
    {
        let state_p = state.clone();
        let w_p = w.clone();
        let nid = item.id;
        let next_pinned = !item.is_pinned;
        pin_card_btn.set_sensitive(!item.is_locked_effective);
        let locked_card = item.is_locked_effective;
        pin_card_btn.connect_clicked(move |_| {
            if locked_card {
                return;
            }
            let (db, bus, src_id) = {
                let s = state_p.borrow();
                (s.db.clone(), s.bus.clone(), s.hub_source_id)
            };
            let _ = db.set_note_pinned(nid, next_pinned);
            bus.publish(SyncEvent::NotePinned {
                note_id: nid,
                is_pinned: next_pinned,
                source_id: src_id,
            });
            if state_p.borrow().selected_note_id == Some(nid) {
                state_p.borrow_mut().is_loading_note = true;
                w_p.pin_btn.set_active(next_pinned);
                state_p.borrow_mut().is_loading_note = false;
            }
            refresh_notes_list(&state_p, &w_p);
        });
    }
    top.append(&pin_card_btn);

    if item.is_trashed && matches!(state.borrow().filter, NoteFilter::Trash) {
        let restore_card_btn = gtk4::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Restore Note from Trash")
            .css_classes(["flat"])
            .build();
        {
            let state_r = state.clone();
            let w_r = w.clone();
            let nid = item.id;
            restore_card_btn.set_sensitive(!item.is_locked_effective);
            let locked_card = item.is_locked_effective;
            restore_card_btn.connect_clicked(move |_| {
                if locked_card {
                    return;
                }
                let db = state_r.borrow().db.clone();
                if let Err(e) = db.set_note_trashed(nid, false) {
                    show_operation_error(&w_r.window, "Restore failed", &e.to_string());
                } else {
                    if state_r.borrow().selected_note_id == Some(nid) {
                        clear_editor_to_empty(&state_r, &w_r);
                    }
                    refresh_notes_list(&state_r, &w_r);
                    refresh_tags(&state_r, &w_r);
                }
            });
        }
        top.append(&restore_card_btn);
    }

    let trash_card_btn = gtk4::Button::builder()
        .icon_name(if item.is_trashed {
            "edit-delete-symbolic"
        } else {
            "user-trash-symbolic"
        })
        .tooltip_text(if item.is_trashed {
            "Delete Note Permanently"
        } else {
            "Move Note to Trash"
        })
        .css_classes(if item.is_trashed {
            &["flat", "destructive-action"][..]
        } else {
            &["flat", "dim-label"][..]
        })
        .build();
    {
        let state_t = state.clone();
        let w_t = w.clone();
        let nid = item.id;
        let title_t = item.title.clone();
        let is_perm = item.is_trashed;
        trash_card_btn.set_sensitive(!item.is_locked_effective);
        let locked_card = item.is_locked_effective;
        trash_card_btn.connect_clicked(move |_| {
            if locked_card {
                return;
            }
            let win = w_t.window.clone();
            let st_c = state_t.clone();
            let w_c = w_t.clone();
            show_delete_note_dialog(&win, &title_t, is_perm, move || {
                let (db, bus) = {
                    let s = st_c.borrow();
                    (s.db.clone(), s.bus.clone())
                };
                if !bus.flush(nid) {
                    return;
                }
                let result = if is_perm {
                    db.delete_note_permanently(nid)
                } else {
                    db.set_note_trashed(nid, true)
                };
                if let Err(e) = result {
                    show_operation_error(&w_c.window, "Delete failed", &e.to_string());
                    return;
                }
                bus.publish(SyncEvent::NoteTrashed { note_id: nid });
                if st_c.borrow().selected_note_id == Some(nid) {
                    clear_editor_to_empty(&st_c, &w_c);
                }
                refresh_notes_list(&st_c, &w_c);
                refresh_tags(&st_c, &w_c);
            });
        });
    }
    top.append(&trash_card_btn);
    vbox.append(&top);

    let preview_lbl = gtk4::Label::builder()
        .label(item.preview.trim())
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["dim-label", "caption"])
        .build();
    vbox.append(&preview_lbl);

    let ts = Local
        .timestamp_opt(item.updated_at, 0)
        .single()
        .map(|dt| dt.format("%b %d, %H:%M").to_string())
        .unwrap_or_default();
    let date_lbl = gtk4::Label::builder()
        .label(&ts)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    vbox.append(&date_lbl);

    hbox.append(&vbox);

    
    gtk4::ListBoxRow::builder()
        .child(&hbox)
        .name(item.id.to_string())
        .build()
}

fn build_trashed_folder_row(
    state: &Rc<RefCell<HubState>>,
    w: &HubWidgets,
    folder: &notes_core::Folder,
) -> gtk4::ListBoxRow {
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hbox.add_css_class("note-card");

    let icon = gtk4::Image::from_icon_name(if folder.is_locked {
        "changes-prevent-symbolic"
    } else {
        "folder-symbolic"
    });
    hbox.append(&icon);

    let lbl = gtk4::Label::builder()
        .label(format!("Folder: {}", folder.name))
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    hbox.append(&lbl);

    let restore_btn = gtk4::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Restore Folder & Notes from Trash")
        .css_classes(["flat"])
        .build();
    {
        let state_r = state.clone();
        let w_r = w.clone();
        let fid = folder.id;
        let is_locked = folder.is_locked;
        restore_btn.connect_clicked(move |_| {
            let any_locked_note = state_r
                .borrow()
                .db
                .list_notes(NoteFilter::Trash)
                .unwrap_or_default()
                .into_iter()
                .any(|n| n.folder_id == Some(fid) && n.is_locked);
            fn perform_restore(st: Rc<RefCell<HubState>>, w_in: HubWidgets, fid: i64) {
                let db = st.borrow().db.clone();
                if let Err(e) = db.set_folder_trashed(fid, false) {
                    show_operation_error(&w_in.window, "Restore failed", &e.to_string());
                } else {
                    refresh_folders(&st, &w_in);
                    refresh_tags(&st, &w_in);
                    refresh_notes_list(&st, &w_in);
                }
            }
            if is_locked || any_locked_note {
                let st_a = state_r.clone();
                let w_a = w_r.clone();
                let win_err = w_r.window.clone();
                verify_system_password_async(move |res| {
                    if res.is_ok() {
                        perform_restore(st_a, w_a, fid);
                    } else {
                        show_auth_cancelled_dialog(&win_err);
                    }
                });
            } else {
                perform_restore(state_r.clone(), w_r.clone(), fid);
            }
        });
    }
    hbox.append(&restore_btn);

    let del_btn = gtk4::Button::builder()
        .icon_name("edit-delete-symbolic")
        .tooltip_text("Delete Folder & Notes Permanently")
        .css_classes(["flat", "destructive-action"])
        .build();
    {
        let state_d = state.clone();
        let w_d = w.clone();
        let fid = folder.id;
        let fname = folder.name.clone();
        let is_locked = folder.is_locked;
        del_btn.connect_clicked(move |_| {
            let win = w_d.window.clone();
            let st_c = state_d.clone();
            let w_c = w_d.clone();
            let any_locked_note = st_c
                .borrow()
                .db
                .list_notes(NoteFilter::Trash)
                .unwrap_or_default()
                .into_iter()
                .any(|n| n.folder_id == Some(fid) && n.is_locked);
            let needs_auth = is_locked || any_locked_note;
            show_delete_note_dialog(&win, &format!("Folder: {fname}"), true, move || {
                if needs_auth {
                    let st_a = st_c.clone();
                    let w_a = w_c.clone();
                    let win_err = w_c.window.clone();
                    verify_system_password_async(move |res| {
                        if res.is_ok() {
                            let db = st_a.borrow().db.clone();
                            let _ = db.delete_folder(fid);
                            refresh_folders(&st_a, &w_a);
                            refresh_tags(&st_a, &w_a);
                            refresh_notes_list(&st_a, &w_a);
                        } else {
                            show_auth_cancelled_dialog(&win_err);
                        }
                    });
                } else {
                    let db = st_c.borrow().db.clone();
                    let _ = db.delete_folder(fid);
                    refresh_folders(&st_c, &w_c);
                    refresh_tags(&st_c, &w_c);
                    refresh_notes_list(&st_c, &w_c);
                refresh_tags(&st_c, &w_c);
                }
            });
        });
    }
    hbox.append(&del_btn);

    gtk4::ListBoxRow::builder()
        .child(&hbox)
        .selectable(false)
        .build()
}

fn refresh_folders(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    state.borrow_mut().is_refreshing_folders = true;
    while let Some(child) = w.folders_list.first_child() {
        w.folders_list.remove(&child);
    }
    let (db, unlocked_folders, active_folder_id) = {
        let s = state.borrow();
        let active_fid = match s.filter {
            NoteFilter::Folder(fid) => Some(fid),
            _ => None,
        };
        (s.db.clone(), s.unlocked_folders.clone(), active_fid)
    };
    let mut selected_row: Option<gtk4::ListBoxRow> = None;
    for folder in db.list_folders().unwrap_or_default() {
        let is_session_unlocked = unlocked_folders.contains(&folder.id);
        let row = adw::ActionRow::builder()
            .title(&folder.name)
            .title_lines(1)
            .use_markup(false)
            .name(folder.id.to_string())
            .build();
        let prefix_icon = if folder.is_locked && !is_session_unlocked {
            "changes-prevent-symbolic"
        } else if folder.is_locked {
            "changes-allow-symbolic"
        } else {
            "folder-symbolic"
        };
        row.add_prefix(&gtk4::Image::from_icon_name(prefix_icon));

        let lock_folder_btn = gtk4::Button::builder()
            .icon_name(if folder.is_locked {
                "changes-prevent-symbolic"
            } else {
                "changes-allow-symbolic"
            })
            .tooltip_text(if folder.is_locked {
                "Unlock Folder (Remove System Password Lock)"
            } else {
                "Lock Folder with System Password"
            })
            .css_classes(["flat"])
            .valign(gtk4::Align::Center)
            .build();
        {
            let state_f = state.clone();
            let w_f = w.clone();
            let fid = folder.id;
            let currently_locked = folder.is_locked;
            lock_folder_btn.connect_clicked(move |_| {
                if !currently_locked {
                    let db = state_f.borrow().db.clone();
                    let bus = state_f.borrow().bus.clone();
                    if !bus.flush_all() || db.set_folder_locked(fid, true).is_err() {
                        show_operation_error(
                            &w_f.window,
                            "Could not lock folder",
                            "Check storage and retry saving.",
                        );
                        return;
                    }
                    state_f.borrow_mut().unlocked_folders.remove(&fid);
                    clear_note_rows(&state_f, &w_f);
                    if let Ok(notes) = db.list_notes(NoteFilter::Folder(fid)) {
                        let bus = state_f.borrow().bus.clone();
                        for n in notes {
                            bus.publish(SyncEvent::NoteLocked { note_id: n.id });
                        }
                    }
                    let selected = state_f.borrow().selected_note_id;
                    if let Some(sel) = selected {
                        load_note_into_editor(&state_f, &w_f, sel);
                    }
                    refresh_folders(&state_f, &w_f);
                    refresh_notes_list(&state_f, &w_f);
                } else {
                    let state_auth = state_f.clone();
                    let w_auth = w_f.clone();
                    verify_system_password_async(move |res| {
                        if res.is_ok() {
                            let db = state_auth.borrow().db.clone();
                            let _ = db.set_folder_locked(fid, false);
                            state_auth.borrow_mut().unlocked_folders.remove(&fid);
                            w_auth.sidebar_list.unselect_all();
                            w_auth.tags_list.unselect_all();
                            switch_section_filter(&state_auth, &w_auth, NoteFilter::Folder(fid));
                            refresh_folders(&state_auth, &w_auth);
                        }
                    });
                }
            });
        }
        row.add_suffix(&lock_folder_btn);

        let delete_folder_btn = gtk4::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete Folder")
            .css_classes(["flat"])
            .valign(gtk4::Align::Center)
            .build();
        {
            let state_d = state.clone();
            let w_d = w.clone();
            let fid = folder.id;
            let fname = folder.name.clone();
            let is_locked = folder.is_locked;
            delete_folder_btn.connect_clicked(move |_| {
                let state_c = state_d.clone();
                let w_c = w_d.clone();
                let win = w_d.window.clone();
                let (has_protected, folder_note_ids) = {
                    let db = state_d.borrow().db.clone();
                    let notes = db.list_notes(NoteFilter::Folder(fid)).unwrap_or_default();
                    let any_locked_note = notes.iter().any(|n| n.is_locked);
                    let ids: Vec<i64> = notes.into_iter().map(|n| n.id).collect();
                    (is_locked || any_locked_note, ids)
                };

                let perform_trash_folder =
                    move |state_x: Rc<RefCell<HubState>>, w_x: HubWidgets| {
                        let (db, bus, was_viewing_deleted, current_sel) = {
                            let s = state_x.borrow();
                            let viewing = matches!(s.filter, NoteFilter::Folder(id) if id == fid);
                            (s.db.clone(), s.bus.clone(), viewing, s.selected_note_id)
                        };
                        if !bus.flush_all() {
                            show_operation_error(
                                &w_x.window,
                                "Could not move folder to Trash",
                                "Retry saving pending edits first.",
                            );
                            return;
                        }
                        if let Err(e) = db.set_folder_trashed(fid, true) {
                            show_operation_error(
                                &w_x.window,
                                "Could not move folder to Trash",
                                &e.to_string(),
                            );
                        } else {
                            state_x.borrow_mut().unlocked_folders.remove(&fid);
                            for nid in &folder_note_ids {
                                state_x.borrow_mut().unlocked_notes.remove(nid);
                                bus.publish(SyncEvent::NoteTrashed { note_id: *nid });
                            }
                            if current_sel.is_some_and(|sel| folder_note_ids.contains(&sel)) {
                                clear_editor_to_empty(&state_x, &w_x);
                            }
                            refresh_folders(&state_x, &w_x);
                            refresh_tags(&state_x, &w_x);
                            if was_viewing_deleted {
                                if let Some(first) = w_x.sidebar_list.row_at_index(0) {
                                    w_x.sidebar_list.select_row(Some(&first));
                                } else {
                                    switch_section_filter(&state_x, &w_x, NoteFilter::All);
                                }
                            } else {
                                refresh_notes_list(&state_x, &w_x);
                            }
                        }
                    };

                show_delete_folder_dialog(&win, &fname, has_protected, move || {
                    if has_protected {
                        let s_auth = state_c.clone();
                        let w_auth = w_c.clone();
                        let win_err = w_c.window.clone();
                        let do_trash = perform_trash_folder.clone();
                        verify_system_password_async(move |res| {
                            if res.is_ok() {
                                do_trash(s_auth, w_auth);
                            } else {
                                show_auth_cancelled_dialog(&win_err);
                            }
                        });
                    } else {
                        perform_trash_folder(state_c.clone(), w_c.clone());
                    }
                });
            });
        }
        row.add_suffix(&delete_folder_btn);
        w.folders_list.append(&row);
        if active_folder_id == Some(folder.id) {
            selected_row = Some(row.upcast::<gtk4::ListBoxRow>());
        }
    }
    if let Some(r) = selected_row {
        w.folders_list.select_row(Some(&r));
    }
    state.borrow_mut().is_refreshing_folders = false;
}

fn refresh_tags(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    while let Some(child) = w.tags_list.first_child() {
        w.tags_list.remove(&child);
    }
    let db = state.borrow().db.clone();
    for tag in db.list_tags().unwrap_or_default() {
        let row = adw::ActionRow::builder()
            .title(format!("#{}", tag.name))
            .title_lines(1)
            .use_markup(false)
            .name(tag.id.to_string())
            .build();
        let count_lbl = gtk4::Label::builder()
            .label(tag.note_count.to_string())
            .css_classes(["dim-label", "caption"])
            .valign(gtk4::Align::Center)
            .tooltip_text(format!("{} note(s) with this tag", tag.note_count))
            .build();
        row.add_suffix(&count_lbl);

        if tag.note_count == 0 {
            let del_btn = gtk4::Button::builder()
                .icon_name("user-trash-symbolic")
                .css_classes(["flat", "circular", "destructive-action"])
                .valign(gtk4::Align::Center)
                .tooltip_text("Delete unused tag")
                .build();
            let st_c = state.clone();
            let w_c = w.clone();
            let tag_id = tag.id;
            del_btn.connect_clicked(move |_| {
                let db = st_c.borrow().db.clone();
                if db.delete_tag(tag_id).is_ok() {
                    let was_active = st_c.borrow().filter == NoteFilter::Tag(tag_id);
                    if was_active {
                        switch_section_filter(&st_c, &w_c, NoteFilter::All);
                    }
                    refresh_tags(&st_c, &w_c);
                }
            });
            row.add_suffix(&del_btn);
        }

        w.tags_list.append(&row);
    }
}

fn refresh_note_tags(state: &Rc<RefCell<HubState>>, w: &HubWidgets, note_id: i64) {
    while let Some(child) = w.tags_wrap.first_child() {
        w.tags_wrap.remove(&child);
    }
    let db = state.borrow().db.clone();
    for tag in db.list_tags_for_note(note_id).unwrap_or_default() {
        let pill = gtk4::Label::builder()
            .label(format!("#{}", tag.name))
            .css_classes(["tag-pill"])
            .build();
        w.tags_wrap.append(&pill);
    }
}

fn is_note_effectively_locked_ref(
    state: &HubState,
    note: &notes_core::Note,
    folders: &[notes_core::Folder],
) -> bool {
    let note_locked = note.is_locked && !state.unlocked_notes.contains(&note.id);
    let folder_locked = note.folder_id.is_some_and(|fid| {
        folders.iter().any(|f| f.id == fid && f.is_locked)
            && !state.unlocked_folders.contains(&fid)
    });
    note_locked || folder_locked
}

fn list_all_folders(db: &DbHandle) -> Vec<notes_core::Folder> {
    let mut folders = db.list_folders().unwrap_or_default();
    folders.extend(db.list_trashed_folders().unwrap_or_default());
    folders
}

fn is_selected_note_locked_ref(state: &HubState) -> bool {
    let Some(note_id) = state.selected_note_id else {
        return false;
    };
    let Ok(Some(note)) = state.db.get_note(note_id) else {
        return false;
    };
    let folders = list_all_folders(&state.db);
    is_note_effectively_locked_ref(state, &note, &folders)
}

fn is_selected_note_locked(state: &Rc<RefCell<HubState>>) -> bool {
    is_selected_note_locked_ref(&state.borrow())
}

#[test]
fn import_rejects_non_utf8_and_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.md");
    std::fs::write(&path, [0xff]).unwrap();
    assert!(read_import(&path).unwrap_err().contains("UTF-8"));
    std::fs::File::create(&path)
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    assert!(read_import(&path).unwrap_err().contains("10 MiB"));
    std::fs::write(&path, "# My title\n\nHello").unwrap();
    assert_eq!(read_import(&path).unwrap().title, "My title");
}

#[test]
#[ignore = "Run separately with a GTK display (e.g. GDK_BACKEND=broadway)"]
fn hub_lock_sync_and_restore() {
    use std::time::{Duration, Instant};
    fn find_button(widget: &gtk4::Widget, tooltip: &str) -> Option<gtk4::Button> {
        if widget.tooltip_text().as_deref() == Some(tooltip) {
            return widget.clone().downcast().ok();
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            if let Some(btn) = find_button(&w, tooltip) {
                return Some(btn);
            }
            child = w.next_sibling();
        }
        None
    }

    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.github.quicknotes.RegressionTest")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let actor =
        notes_db::DbActor::spawn(dir.path().join("notes.db"), dir.path().join("backups")).unwrap();
    let db = actor.handle();
    let fid = db.create_folder("Projects", None).unwrap().id;
    for i in 0..250 {
        db.create_note(NewNote {
            title: format!("Background note {i}"),
            doc: RichDoc::from_plain_text(&"x".repeat(4096)),
            ..Default::default()
        })
        .unwrap();
    }
    let id = db
        .create_note(NewNote {
            title: "original".into(),
            folder_id: Some(fid),
            doc: RichDoc::from_plain_text("a界bcd"),
            ..Default::default()
        })
        .unwrap()
        .id;
    let backup = db
        .backup_interval_now(BackupPolicy::default())
        .unwrap()
        .unwrap();
    let bus = SyncBus::new(db.clone());
    let stickies = StickyManager::new();
    let (state, w) = build_hub_widgets(
        &app,
        db.clone(),
        bus.clone(),
        stickies.clone(),
        "io.github.quicknotes.RegressionTest",
        Rc::new(RefCell::new(HotkeyStatus::PendingConsent)),
        Rc::new(RefCell::new(false)),
    );
    let context = glib::MainContext::default();
    let until = Instant::now() + Duration::from_secs(5);
    while w.notes_list.row_at_index(0).is_none() {
        assert!(Instant::now() < until);
        context.iteration(false);
    }
    assert_eq!(state.borrow().cards.len(), 251);
    let row = w.notes_list.row_at_index(0).unwrap();
    assert!(state.borrow().selected_note_id.is_none());
    w.notes_list.select_row(Some(&row));
    assert_eq!(state.borrow().selected_note_id, Some(id));
    refresh_notes_list(&state, &w);
    context.block_on(glib::timeout_future(Duration::from_millis(100)));
    assert_eq!(w.notes_list.selected_row(), Some(row.clone()));
    w.search_entry.set_text("Background");
    refresh_notes_list(&state, &w);
    w.search_entry.set_text("original");
    refresh_notes_list(&state, &w);
    let until = Instant::now() + Duration::from_secs(5);
    while state.borrow().cards.len() != 1 {
        assert!(Instant::now() < until);
        context.iteration(false);
    }
    assert_eq!(
        w.notes_list.selected_row().unwrap().widget_name(),
        id.to_string()
    );
    w.search_entry.set_text("");
    refresh_notes_list(&state, &w);
    let buf = w.text_view.buffer();
    // Exercise both real save callbacks and remote selection mapping.
    w.window.present();
    context.block_on(glib::timeout_future(Duration::from_millis(150)));
    bus.edit(
        id,
        "original".into(),
        RichDoc::from_plain_text("a界bcd\nsecond"),
        999,
    );
    stickies.open_note(&app, &db, &bus, id);
    context.block_on(glib::timeout_future(Duration::from_millis(100)));
    fn editor_in(widget: &gtk4::Widget) -> Option<gtk4::TextView> {
        if let Some(v) = widget.downcast_ref::<gtk4::TextView>() {
            return Some(v.clone());
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            if let Some(v) = editor_in(&w) {
                return Some(v);
            }
            child = w.next_sibling();
        }
        None
    }
    let sticky = app
        .windows()
        .into_iter()
        .find(|win| win.is::<adw::Window>() && !win.is::<adw::ApplicationWindow>())
        .unwrap();
    let sv = editor_in(sticky.upcast_ref()).unwrap();
    let count = Rc::new(std::cell::Cell::new(0));
    let seen = count.clone();
    let sub = bus.subscribe(move |event| {
        if matches!(event, SyncEvent::NoteContentUpdated { .. }) {
            seen.set(seen.get() + 1)
        }
    });
    buf.place_cursor(&buf.iter_at_offset(2));
    sv.buffer().place_cursor(&sv.buffer().start_iter());
    sv.grab_focus();
    assert!(crate::block_move::key(
        &sv,
        gtk4::gdk::Key::Down,
        gtk4::gdk::ModifierType::ALT_MASK
    ));
    assert_eq!(count.get(), 1);
    assert_eq!(cursor_char_offset(&buf), 9);
    assert_eq!(extract_rich_doc(&buf).to_plain_text(), "second\na界bcd");
    sticky.close();
    assert_eq!(
        db.get_note(id).unwrap().unwrap().plain_text,
        "second\na界bcd"
    );
    w.window.present();
    w.text_view.grab_focus();
    context.block_on(glib::timeout_future(Duration::from_millis(100)));
    assert!(crate::block_move::key(
        &w.text_view,
        gtk4::gdk::Key::Up,
        gtk4::gdk::ModifierType::ALT_MASK
    ));
    assert_eq!(count.get(), 2);
    assert_eq!(extract_rich_doc(&buf).to_plain_text(), "a界bcd\nsecond");
    bus.unsubscribe(sub);
    buf.select_range(&buf.iter_at_offset(4), &buf.iter_at_offset(1));
    bus.edit(id, "remote".into(), RichDoc::from_plain_text("a界b"), 999);
    assert_eq!(cursor_char_offset(&buf), 3);
    assert_eq!(buf.iter_at_mark(&buf.selection_bound()).offset(), 1);
    assert!(bus.flush(id));
    let lock = find_button(
        w.folders_list.upcast_ref(),
        "Lock Folder with System Password",
    )
    .unwrap();
    lock.emit_clicked();
    assert_eq!(
        w.editor_stack.visible_child_name().as_deref(),
        Some("locked")
    );
    assert!(db.list_folders().unwrap()[0].is_locked);
    db.set_folder_locked(fid, false).unwrap();
    load_note_into_editor(&state, &w, id);
    w.title_entry.set_text("before popout");
    w.popout_btn.emit_clicked();
    assert!(db.get_note(id).unwrap().unwrap().is_sticky_open);
    w.title_entry.set_text("pending");
    let hooks = restore_hooks(&state, &w, Rc::new(|| {}));
    assert!(hooks.run(|| db.restore_from_backup(backup)));
    context.block_on(glib::timeout_future(Duration::from_millis(550)));
    assert_eq!(db.get_note(id).unwrap().unwrap().title, "original");
    assert!(state.borrow().selected_note_id.is_none());
    assert_eq!(
        w.editor_stack.visible_child_name().as_deref(),
        Some("empty")
    );
}
