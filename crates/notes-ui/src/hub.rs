use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use chrono::{Local, TimeZone};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::{
    AppTheme, BackupPolicy, NewNote, Note, NoteFilter, NoteStyle, RichDoc, ShortcutConfig,
    export_notes_to_zip, markdown_body_to_rich_doc, markdown_to_rich_doc, rich_doc_to_markdown,
    rich_doc_to_plain_text,
};
use notes_db::DbHandle;
use notes_desktop::auth::verify_system_password_async;
use notes_desktop::shortcuts::HotkeyStatus;

use crate::appearance::{apply_note_style, build_appearance_popover, show_preferences_dialog};
use crate::dialogs::{
    show_add_tag_dialog, show_auth_cancelled_dialog, show_delete_folder_dialog,
    show_delete_note_dialog, show_empty_trash_dialog, show_new_folder_dialog,
};
use crate::find_bar::{FindBar, build_find_bar};
use crate::formatting_bar::{
    attach_editor_shortcuts, attach_undo_redo_shortcuts, build_formatting_bar, load_shortcut_config,
    matches_shortcut,
};
use crate::history_ui::show_note_history_dialog;
use crate::pdf_export::export_note_to_pdf;
use crate::rich_codec::{
    DocUndoStack, UndoEntry, apply_markdown_syntax_highlighting, attach_link_click_handler,
    create_tag_table, cursor_char_offset, extract_rich_doc, load_rich_doc,
};
use crate::sticky::StickyManager;
use crate::sync_bus::{SyncBus, SyncEvent};

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorMode {
    Rich,
    MarkdownRaw,
    MarkdownSplit,
}

struct NoteRowItem {
    id: i64,
    title: String,
    preview: String,
    updated_at: i64,
    is_pinned: bool,
    is_locked_effective: bool,
    is_trashed: bool,
    bg_color: Option<String>,
}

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
    is_refreshing_folders: bool,
    editor_mode: EditorMode,
    dirty_note: Option<(i64, String, RichDoc)>,
    debounce_source: Option<glib::SourceId>,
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
    preview_view: gtk4::TextView,
    preview_scroll: gtk4::ScrolledWindow,
    editor_split_paned: gtk4::Paned,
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
    mode_pill: gtk4::Box,
    rich_mode_btn: gtk4::ToggleButton,
    md_raw_btn: gtk4::ToggleButton,
    md_split_btn: gtk4::ToggleButton,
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
    let rich_mode_btn = gtk4::ToggleButton::builder()
        .label("Rich")
        .active(true)
        .tooltip_text("Rich Text WYSIWYG Mode")
        .build();
    let md_raw_btn = gtk4::ToggleButton::builder()
        .label("MD")
        .tooltip_text("Raw Markdown Mode (Ctrl+Shift+M)")
        .build();
    md_raw_btn.set_group(Some(&rich_mode_btn));
    let md_split_btn = gtk4::ToggleButton::builder()
        .label("Split")
        .tooltip_text("Side-by-Side Markdown + Live Preview")
        .build();
    md_split_btn.set_group(Some(&rich_mode_btn));

    let mode_pill = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .css_classes(["linked"])
        .build();
    mode_pill.append(&rich_mode_btn);
    mode_pill.append(&md_raw_btn);
    mode_pill.append(&md_split_btn);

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
    editor_header.pack_end(&mode_pill);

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

    let preview_tag_table = create_tag_table();
    let preview_buffer = gtk4::TextBuffer::new(Some(&preview_tag_table));
    let preview_view = gtk4::TextView::builder()
        .buffer(&preview_buffer)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .vexpand(true)
        .hexpand(true)
        .css_classes(["note-editor-view"])
        .build();
    attach_link_click_handler(&preview_view);
    let preview_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .visible(false)
        .child(&preview_view)
        .build();

    let editor_split_paned = gtk4::Paned::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .start_child(&editor_scroll)
        .end_child(&preview_scroll)
        .shrink_start_child(false)
        .shrink_end_child(false)
        .vexpand(true)
        .hexpand(true)
        .build();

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
    editor_vbox.append(&editor_split_paned);
    editor_vbox.append(&stats_label);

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
        is_refreshing_folders: false,
        editor_mode: EditorMode::Rich,
        dirty_note: None,
        debounce_source: None,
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
        preview_view,
        preview_scroll,
        editor_split_paned,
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
        mode_pill,
        rich_mode_btn,
        md_raw_btn,
        md_split_btn,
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
                let (db, note_id, bus, src_id, undo_rc, mode) = {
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
                        st.editor_mode,
                    )
                };
                if let Some(id) = note_id {
                    let title = wc.title_entry.text().to_string();
                    let buf = wc.text_view.buffer();
                    let doc = if matches!(mode, EditorMode::MarkdownRaw | EditorMode::MarkdownSplit) {
                        let raw = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
                        markdown_body_to_rich_doc(&raw)
                    } else {
                        extract_rich_doc(&buf)
                    };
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

    window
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
                flush_dirty_now(&state);
                let _ = db.set_note_locked(id, true);
                state.borrow_mut().unlocked_notes.remove(&id);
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
                    if let Ok(Some(note)) = db.get_note(note_id) {
                        if let Some(fid) = note.folder_id {
                            state_auth.borrow_mut().unlocked_folders.insert(fid);
                        }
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
            let s = state.borrow();
            if let Some(note_id) = s.selected_note_id {
                s.sticky_mgr.open_note(&s.app, &s.db, &s.bus, note_id);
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
                    flush_dirty_now(&st_c);
                    let _ = db.set_note_trashed(id, true);
                    bus.publish(SyncEvent::NoteTrashed { note_id: id });
                    st_c.borrow_mut().selected_note_id = None;
                    wc_c.editor_stack.set_visible_child_name("empty");
                    refresh_notes_list(&st_c, &wc_c);
                    refresh_tags(&st_c, &wc_c);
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
                let _ = db.set_note_trashed(id, false);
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
                    let _ = db.delete_note_permanently(id);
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
                Rc::new(move || {
                    refresh_notes_list(&s_res, &w_res);
                    load_note_into_editor(&s_res, &w_res, note_id);
                }),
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
                            if let Some(tfid) = target_fid {
                                if target_locked {
                                    st_m.borrow_mut().unlocked_folders.insert(tfid);
                                }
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
                Rc::new(move || {
                    {
                        let mut s = s_res.borrow_mut();
                        s.selected_note_id = None;
                        s.unlocked_notes.clear();
                        s.unlocked_folders.clear();
                        s.sticky_mgr.close_all();
                    }
                    w_res.editor_stack.set_visible_child_name("empty");
                    refresh_folders(&s_res, &w_res);
                    refresh_tags(&s_res, &w_res);
                    refresh_notes_list(&s_res, &w_res);
                }),
            );
        });
    }

    // Export / Import handlers
    {
        let state = state.clone();
        let win = w.window.clone();
        let pop = w.export_pop.clone();
        w.export_md_btn.connect_clicked(move |_| {
            pop.popdown();
            if is_selected_note_locked(&state) {
                return;
            }
            let Some(note_id) = state.borrow().selected_note_id else {
                return;
            };
            let Ok(Some(note)) = state.borrow().db.get_note(note_id) else {
                return;
            };
            let doc = RichDoc::from_json(&note.body_json)
                .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
            let content = rich_doc_to_markdown(&note.title, &doc);
            let dialog = gtk4::FileDialog::builder()
                .title("Export Note as Markdown")
                .initial_name("note.md")
                .build();
            dialog.save(Some(&win), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let _ = std::fs::write(path, content.as_bytes());
                    }
                }
            });
        });
    }
    {
        let state = state.clone();
        let win = w.window.clone();
        let pop = w.export_pop.clone();
        w.export_pdf_btn.connect_clicked(move |_| {
            pop.popdown();
            if is_selected_note_locked(&state) {
                return;
            }
            let Some(note_id) = state.borrow().selected_note_id else { return };
            let Ok(Some(note)) = state.borrow().db.get_note(note_id) else { return };
            let doc = RichDoc::from_json(&note.body_json)
                .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
            let title = note.title.clone();
            let dialog = gtk4::FileDialog::builder()
                .title("Download Note as PDF")
                .initial_name(format!(
                    "{}.pdf",
                    if note.title.is_empty() { "note" } else { &note.title }
                ))
                .build();
            dialog.save(Some(&win), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let _ = export_note_to_pdf(&title, &doc, &path);
                    }
                }
            });
        });
    }
    {
        let state = state.clone();
        let win = w.window.clone();
        let pop = w.export_pop.clone();
        w.export_txt_btn.connect_clicked(move |_| {
            pop.popdown();
            if is_selected_note_locked(&state) {
                return;
            }
            let Some(note_id) = state.borrow().selected_note_id else {
                return;
            };
            let Ok(Some(note)) = state.borrow().db.get_note(note_id) else {
                return;
            };
            let doc = RichDoc::from_json(&note.body_json)
                .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
            let content = rich_doc_to_plain_text(&note.title, &doc);
            let dialog = gtk4::FileDialog::builder()
                .title("Export Note as Plain Text")
                .initial_name("note.txt")
                .build();
            dialog.save(Some(&win), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let _ = std::fs::write(path, content.as_bytes());
                    }
                }
            });
        });
    }
    {
        let state = state.clone();
        let win = w.window.clone();
        let pop = w.export_pop.clone();
        w.export_pdf_btn.connect_clicked(move |_| {
            pop.popdown();
            if is_selected_note_locked(&state) {
                return;
            }
            let Some(note_id) = state.borrow().selected_note_id else { return };
            let Ok(Some(note)) = state.borrow().db.get_note(note_id) else { return };
            let doc = RichDoc::from_json(&note.body_json)
                .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
            let title = note.title.clone();
            let dialog = gtk4::FileDialog::builder()
                .title("Download Note as PDF")
                .initial_name(format!(
                    "{}.pdf",
                    if note.title.is_empty() { "note" } else { &note.title }
                ))
                .build();
            dialog.save(Some(&win), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let _ = export_note_to_pdf(&title, &doc, &path);
                    }
                }
            });
        });
    }
    {
        let state = state.clone();
        let win = w.window.clone();
        let pop = w.export_pop.clone();
        w.export_zip_btn.connect_clicked(move |_| {
            pop.popdown();
            let (db, unlocked_notes, unlocked_folders) = {
                let s = state.borrow();
                (
                    s.db.clone(),
                    s.unlocked_notes.clone(),
                    s.unlocked_folders.clone(),
                )
            };
            let locked_folders: HashSet<i64> = db
                .list_folders()
                .unwrap_or_default()
                .into_iter()
                .filter(|f| f.is_locked && !unlocked_folders.contains(&f.id))
                .map(|f| f.id)
                .collect();
            let notes: Vec<Note> = db
                .list_notes(NoteFilter::All)
                .unwrap_or_default()
                .into_iter()
                .filter(|n| {
                    !(n.is_locked && !unlocked_notes.contains(&n.id))
                        && !n.folder_id.is_some_and(|fid| locked_folders.contains(&fid))
                })
                .collect();
            // Pass only unlocked folders so export_notes_to_zip does not re-filter session-unlocked ones
            let folders: Vec<_> = db
                .list_folders()
                .unwrap_or_default()
                .into_iter()
                .map(|mut f| {
                    if unlocked_folders.contains(&f.id) {
                        f.is_locked = false;
                    }
                    f
                })
                .collect();
            let dialog = gtk4::FileDialog::builder()
                .title("Export All Notes (ZIP)")
                .initial_name("quicknotes-export.zip")
                .build();
            dialog.save(Some(&win), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let _ = export_notes_to_zip(&path, &notes, &folders);
                    }
                }
            });
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        let win = w.window.clone();
        let pop = w.export_pop.clone();
        w.import_btn.connect_clicked(move |_| {
            pop.popdown();
            let dialog = gtk4::FileDialog::builder()
                .title("Import Markdown or Text Note")
                .build();
            let state = state.clone();
            let wc = wc.clone();
            dialog.open(Some(&win), None::<&gtk4::gio::Cancellable>, move |res| {
                const MAX_IMPORT_BYTES: usize = 10 * 1024 * 1024; // 10 MiB
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let db = state.borrow().db.clone();
                        let (tx, rx) = std::sync::mpsc::sync_channel::<Option<i64>>(1);
                        std::thread::spawn(move || {
                            use std::io::Read;
                            let imported_id = (|| -> Option<i64> {
                                let file = std::fs::File::open(&path).ok()?;
                                let mut buf = Vec::new();
                                file.take((MAX_IMPORT_BYTES + 1) as u64)
                                    .read_to_end(&mut buf)
                                    .ok()?;
                                if buf.len() > MAX_IMPORT_BYTES {
                                    return None;
                                }
                                let raw = String::from_utf8(buf).ok()?;
                                let (parsed_title, doc) = markdown_to_rich_doc(&raw);
                                let title = if parsed_title.is_empty() {
                                    path.file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("Imported Note")
                                        .to_string()
                                } else {
                                    parsed_title
                                };
                                db.create_note(NewNote {
                                    title,
                                    doc,
                                    ..Default::default()
                                })
                                .ok()
                                .map(|n| n.id)
                            })();
                            let _ = tx.send(imported_id);
                        });
                        let s_ui = state.clone();
                        let w_ui = wc.clone();
                        glib::timeout_add_local(Duration::from_millis(20), move || {
                            match rx.try_recv() {
                                Ok(Some(note_id)) => {
                                    refresh_notes_list(&s_ui, &w_ui);
                                    load_note_into_editor(&s_ui, &w_ui, note_id);
                                    glib::ControlFlow::Break
                                }
                                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                    glib::ControlFlow::Break
                                }
                                Err(std::sync::mpsc::TryRecvError::Empty) => {
                                    glib::ControlFlow::Continue
                                }
                            }
                        });
                    }
                }
            });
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
                if !is_selected_note_locked(&state) {
                    flush_dirty_now(&state);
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

    // Markdown Rich / MD / Split mode toggles
    {
        let state = state.clone();
        let wc = w.clone();
        w.rich_mode_btn.connect_toggled(move |btn| {
            if !state.borrow().is_loading_note && btn.is_active() {
                switch_editor_mode(&state, &wc, EditorMode::Rich);
            }
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        w.md_raw_btn.connect_toggled(move |btn| {
            if !state.borrow().is_loading_note && btn.is_active() {
                switch_editor_mode(&state, &wc, EditorMode::MarkdownRaw);
            }
        });
    }
    {
        let state = state.clone();
        let wc = w.clone();
        w.md_split_btn.connect_toggled(move |btn| {
            if !state.borrow().is_loading_note && btn.is_active() {
                switch_editor_mode(&state, &wc, EditorMode::MarkdownSplit);
            }
        });
    }

    // Real-time SyncBus listener (updates from detached Sticky Windows)
    {
        let state = state.clone();
        let wc = w.clone();
        let bus = state.borrow().bus.clone();
        let hub_src = state.borrow().hub_source_id;
        bus.subscribe(move |ev| match ev {
            SyncEvent::NoteContentUpdated {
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
                    load_rich_doc(
                        &wc.text_view,
                        doc,
                        Rc::new(move || schedule_debounced_save(&s_cb, &w_cb)),
                    );
                    state.borrow_mut().is_loading_note = false;
                }
                refresh_notes_list(&state, &wc);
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
            flush_dirty_now(&state);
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
        let folder_locked = list_all_folders(&db)
            .into_iter()
            .find(|f| f.id == fid)
            .is_some_and(|f| f.is_locked);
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

    if effectively_locked {
        w.title_entry.set_text("");
        w.text_view.buffer().set_text("");
        w.editor_stack.set_visible_child_name("locked");
        state.borrow_mut().is_loading_note = false;
        return;
    }

    w.title_entry.set_text(&note.title);
    let doc = RichDoc::from_json(&note.body_json)
        .unwrap_or_else(|_| RichDoc::from_plain_text(&note.plain_text));
    state
        .borrow()
        .undo_stack
        .borrow_mut()
        .reset_full(note.title.clone(), doc.clone(), note.style.clone());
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
    w.rich_mode_btn.set_active(true);
    w.preview_scroll.set_visible(false);
    w.text_view.remove_css_class("md-raw-editor");
    state.borrow_mut().editor_mode = EditorMode::Rich;
    w.stats_label.set_visible(true);
    update_editor_stats(&w.stats_label, &doc.to_plain_text());
    w.title_entry.set_editable(!in_trash);
    w.text_view.set_editable(!in_trash);
    w.editor_stack.set_visible_child_name("editor");

    refresh_note_tags(state, w, note.id);
    w.find_bar.refresh();

    state.borrow_mut().is_loading_note = false;
}

fn switch_editor_mode(
    state: &Rc<RefCell<HubState>>,
    w: &HubWidgets,
    target_mode: EditorMode,
) {
    let (prev_mode, note_id) = {
        let s = state.borrow();
        (s.editor_mode, s.selected_note_id)
    };
    if prev_mode == target_mode || note_id.is_none() {
        return;
    }

    let title = w.title_entry.text().to_string();
    let buf = w.text_view.buffer();
    let current_doc = if matches!(prev_mode, EditorMode::MarkdownRaw | EditorMode::MarkdownSplit) {
        let raw = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
        markdown_body_to_rich_doc(&raw)
    } else {
        extract_rich_doc(&buf)
    };

    state.borrow_mut().is_loading_note = true;
    state.borrow_mut().editor_mode = target_mode;
    match target_mode {
        EditorMode::MarkdownRaw | EditorMode::MarkdownSplit => {
            let md = rich_doc_to_markdown(&title, &current_doc);
            let body_only = md
                .strip_prefix(&format!("# {title}\n\n"))
                .unwrap_or(&md)
                .to_string();
            let raw_doc = RichDoc::from_plain_text(&body_only);
            let s_cb = state.clone();
            let w_cb = w.clone();
            load_rich_doc(
                &w.text_view,
                &raw_doc,
                Rc::new(move || schedule_debounced_save(&s_cb, &w_cb)),
            );
            w.text_view.add_css_class("md-raw-editor");
            apply_markdown_syntax_highlighting(&w.text_view.buffer());
            w.text_view.set_editable(true);
            if target_mode == EditorMode::MarkdownSplit {
                load_rich_doc(&w.preview_view, &current_doc, Rc::new(|| {}));
                w.preview_scroll.set_visible(true);
                let width = w.editor_split_paned.width();
                if width > 200 {
                    w.editor_split_paned.set_position(width / 2);
                }
            } else {
                w.preview_scroll.set_visible(false);
            }
        }
        EditorMode::Rich => {
            w.text_view.remove_css_class("md-raw-editor");
            w.preview_scroll.set_visible(false);
            let s_cb = state.clone();
            let w_cb = w.clone();
            load_rich_doc(
                &w.text_view,
                &current_doc,
                Rc::new(move || schedule_debounced_save(&s_cb, &w_cb)),
            );
            w.text_view.set_editable(true);
        }
    }
    update_editor_stats(&w.stats_label, &current_doc.to_plain_text());
    w.find_bar.refresh();
    state.borrow_mut().is_loading_note = false;
}

fn update_editor_stats(lbl: &gtk4::Label, plain_text: &str) {
    let words = plain_text.split_whitespace().count();
    let chars = plain_text.chars().count();
    let mins = (words / 200).max(1);
    lbl.set_text(&format!("{words} words • {chars} chars • {mins} min read"));
}

fn schedule_debounced_save(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    let (is_loading, note_id, mode) = {
        let s = state.borrow();
        (s.is_loading_note, s.selected_note_id, s.editor_mode)
    };
    if is_loading {
        return;
    }
    let Some(note_id) = note_id else {
        return;
    };

    let title = w.title_entry.text().to_string();
    let buf = w.text_view.buffer();
    let doc = if matches!(mode, EditorMode::MarkdownRaw | EditorMode::MarkdownSplit) {
        let raw = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
        apply_markdown_syntax_highlighting(&buf);
        let parsed = markdown_body_to_rich_doc(&raw);
        if mode == EditorMode::MarkdownSplit {
            load_rich_doc(&w.preview_view, &parsed, Rc::new(|| {}));
        }
        parsed
    } else {
        extract_rich_doc(&buf)
    };
    update_editor_stats(&w.stats_label, &doc.to_plain_text());

    let cursor_offset = cursor_char_offset(&buf);
    let (bus, src, undo_rc) = {
        let mut s = state.borrow_mut();
        let style = s.selected_note_style.clone();
        s.undo_stack
            .borrow_mut()
            .push_full(title.clone(), doc.clone(), style, cursor_offset);
        s.dirty_note = Some((note_id, title.clone(), doc.clone()));
        let src = s.hub_source_id;
        if let Some(deb_src) = s.debounce_source.take() {
            deb_src.remove();
        }
        (s.bus.clone(), src, s.undo_stack.clone())
    };
    undo_rc.borrow().notify();
    bus.publish(SyncEvent::NoteContentUpdated {
        note_id,
        title,
        doc,
        source_id: src,
    });

    let state_clone = state.clone();
    let w_clone = w.clone();
    let source_id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
        state_clone.borrow_mut().debounce_source = None;
        let payload = state_clone.borrow_mut().dirty_note.take();
        if let Some((id, title, doc)) = payload {
            let db = state_clone.borrow().db.clone();
            let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<()>(1);
            std::thread::spawn(move || {
                let _ = db.update_note_content(id, title, doc);
                let _ = done_tx.send(());
            });
            let s_ui = state_clone.clone();
            let w_ui = w_clone.clone();
            glib::timeout_add_local(Duration::from_millis(20), move || {
                match done_rx.try_recv() {
                    Ok(()) => {
                        refresh_notes_list(&s_ui, &w_ui);
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        glib::ControlFlow::Continue
                    }
                }
            });
        }
    });
    state.borrow_mut().debounce_source = Some(source_id);
}

fn flush_dirty_now(state: &Rc<RefCell<HubState>>) {
    let (db, payload) = {
        let mut s = state.borrow_mut();
        if let Some(src) = s.debounce_source.take() {
            src.remove();
        }
        (s.db.clone(), s.dirty_note.take())
    };
    if let Some((id, title, doc)) = payload {
        let _ = db.update_note_content(id, title, doc);
    }
}

fn refresh_notes_list(state: &Rc<RefCell<HubState>>, w: &HubWidgets) {
    state.borrow_mut().is_refreshing_list = true;
    while let Some(child) = w.notes_list.first_child() {
        w.notes_list.remove(&child);
    }

    let (db, filter, selected_id, unlocked_notes, unlocked_folders) = {
        let s = state.borrow();
        (
            s.db.clone(),
            s.filter,
            s.selected_note_id,
            s.unlocked_notes.clone(),
            s.unlocked_folders.clone(),
        )
    };
    let locked_folder_ids: HashSet<i64> = list_all_folders(&db)
        .into_iter()
        .filter(|f| f.is_locked && !unlocked_folders.contains(&f.id))
        .map(|f| f.id)
        .collect();
    let mut note_folder_map: HashMap<i64, (bool, Option<i64>)> = db
        .list_notes(NoteFilter::All)
        .unwrap_or_default()
        .into_iter()
        .map(|n| (n.id, (n.is_locked, n.folder_id)))
        .collect();
    if matches!(filter, NoteFilter::Trash) {
        for n in db.list_notes(NoteFilter::Trash).unwrap_or_default() {
            note_folder_map.insert(n.id, (n.is_locked, n.folder_id));
        }
    }
    let query = w.search_entry.text().to_string();

    let items: Vec<NoteRowItem> = if !query.trim().is_empty() {
        let unlocked_notes_vec: Vec<i64> = unlocked_notes.iter().copied().collect();
        let unlocked_folders_vec: Vec<i64> = unlocked_folders.iter().copied().collect();
        db.search_notes_for_session(
            &query,
            matches!(filter, NoteFilter::Trash),
            unlocked_notes_vec,
            unlocked_folders_vec,
            100,
        )
            .unwrap_or_default()
            .into_iter()
            .map(|h| {
                let (nl, fid) = note_folder_map.get(&h.note_id).copied().unwrap_or((false, None));
                let eff_locked = (nl && !unlocked_notes.contains(&h.note_id))
                    || fid.is_some_and(|f| locked_folder_ids.contains(&f));
                NoteRowItem {
                    id: h.note_id,
                    title: if eff_locked { "Private Note".into() } else { h.title },
                    preview: if eff_locked {
                        "🔒 Locked — authenticate to view".into()
                    } else {
                        h.snippet
                    },
                    updated_at: h.updated_at,
                    is_pinned: h.is_pinned,
                    is_locked_effective: eff_locked,
                    is_trashed: matches!(filter, NoteFilter::Trash),
                    bg_color: h.bg_color,
                }
            })
            .collect()
    } else {
        db.list_notes(filter)
            .unwrap_or_default()
            .into_iter()
            .map(|n: Note| {
                let eff_locked = (n.is_locked && !unlocked_notes.contains(&n.id))
                    || n.folder_id.is_some_and(|f| locked_folder_ids.contains(&f));
                NoteRowItem {
                    id: n.id,
                    title: if eff_locked { "Private Note".into() } else { n.title },
                    preview: if eff_locked {
                        "🔒 Locked — authenticate to view".into()
                    } else {
                        n.plain_text.lines().next().unwrap_or("").to_string()
                    },
                    updated_at: n.updated_at,
                    is_pinned: n.is_pinned,
                    is_locked_effective: eff_locked,
                    is_trashed: n.is_trashed,
                    bg_color: n.style.bg_color,
                }
            })
            .collect()
    };

    if matches!(filter, NoteFilter::Trash) && query.trim().is_empty() {
        for tf in db.list_trashed_folders().unwrap_or_default() {
            let row = build_trashed_folder_row(state, w, &tf);
            w.notes_list.append(&row);
        }
    }

    let mut found_selected = false;
    for item in items {
        let row = build_note_card_row(state, w, &item);
        w.notes_list.append(&row);
        if selected_id == Some(item.id) {
            w.notes_list.select_row(Some(&row));
            found_selected = true;
        }
    }
    state.borrow_mut().is_refreshing_list = false;

    if selected_id.is_some() && !found_selected {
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
    w.mode_pill.set_visible(false);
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
    w.empty_trash_btn.set_visible(matches!(filter, NoteFilter::Trash));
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
    if let Some(hex) = &item.bg_color {
        if gdk::RGBA::parse(hex).is_ok() {
            let cls = format!("note-accent-{}", item.id);
            accent.add_css_class(&cls);
            let css = format!(".{cls} {{ background-color: {hex}; }}");
            thread_local! {
                static CARD_PROVIDERS: RefCell<std::collections::HashMap<String, gtk4::CssProvider>> =
                    RefCell::new(std::collections::HashMap::new());
            }
            CARD_PROVIDERS.with(|map| {
                let mut m = map.borrow_mut();
                if let Some(provider) = m.get(&cls) {
                    provider.load_from_string(&css);
                } else if let Some(display) = gdk::Display::default() {
                    let provider = gtk4::CssProvider::new();
                    provider.load_from_string(&css);
                    gtk4::style_context_add_provider_for_display(
                        &display,
                        &provider,
                        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
                    );
                    m.insert(cls, provider);
                }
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
                if db.set_note_trashed(nid, false).is_ok() {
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
                if is_perm {
                    let _ = db.delete_note_permanently(nid);
                } else {
                    let _ = db.set_note_trashed(nid, true);
                    bus.publish(SyncEvent::NoteTrashed { note_id: nid });
                }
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

    let row = gtk4::ListBoxRow::builder()
        .child(&hbox)
        .name(item.id.to_string())
        .build();
    row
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
                if db.set_folder_trashed(fid, false).is_ok() {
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
                    let _ = db.set_folder_locked(fid, true);
                    state_f.borrow_mut().unlocked_folders.remove(&fid);
                    if let Ok(notes) = db.list_notes(NoteFilter::Folder(fid)) {
                        let bus = state_f.borrow().bus.clone();
                        for n in notes {
                            bus.publish(SyncEvent::NoteLocked { note_id: n.id });
                        }
                    }
                    if let Some(sel) = state_f.borrow().selected_note_id {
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

                let perform_trash_folder = move |state_x: Rc<RefCell<HubState>>, w_x: HubWidgets| {
                    let (db, bus, was_viewing_deleted, current_sel) = {
                        let mut s = state_x.borrow_mut();
                        s.unlocked_folders.remove(&fid);
                        let viewing = matches!(s.filter, NoteFilter::Folder(id) if id == fid);
                        (s.db.clone(), s.bus.clone(), viewing, s.selected_note_id)
                    };
                    if db.set_folder_trashed(fid, true).is_ok() {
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
    let folder_locked = note.folder_id.map_or(false, |fid| {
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


