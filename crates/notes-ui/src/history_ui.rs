use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use chrono::{Local, TimeZone};
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::{FolderRevision, NoteRevision};
use notes_db::DbHandle;
use notes_desktop::auth::verify_system_password_async;

/// Prompts for an optional commit message and creates a manual `note_revisions` commit.
pub fn show_commit_note_dialog(
    parent: &gtk4::Window,
    db: DbHandle,
    note_id: i64,
    on_committed: Rc<dyn Fn()>,
) {
    let dlg = adw::AlertDialog::builder()
        .heading("Commit Note Version")
        .body("Save a named checkpoint in this note's version history.")
        .build();
    let entry = gtk4::Entry::builder()
        .placeholder_text("Commit message (optional, e.g. Finished draft)")
        .activates_default(true)
        .margin_top(6)
        .build();
    dlg.set_extra_child(Some(&entry));
    dlg.add_response("cancel", "Cancel");
    dlg.add_response("commit", "Commit Version");
    dlg.set_response_appearance("commit", adw::ResponseAppearance::Suggested);
    dlg.set_default_response(Some("commit"));
    dlg.set_close_response("cancel");

    let e_clone = entry.clone();
    dlg.connect_response(None, move |_, resp| {
        if resp == "commit" {
            let raw = e_clone.text().trim().to_string();
            let msg = if raw.is_empty() {
                "Manual commit".to_string()
            } else {
                raw
            };
            if db.create_note_revision(note_id, &msg, true).is_ok() {
                on_committed();
            }
        }
    });
    dlg.present(Some(parent));
}

/// Presents the Git-like Version History dialog for a specific note:
/// manual commits, timestamped history, preview, diff compare, and non-destructive restore.
pub fn show_note_history_dialog(
    parent: &gtk4::Window,
    db: DbHandle,
    note_id: i64,
    is_locked: bool,
    on_restored: Rc<dyn Fn()>,
) {
    let dialog = adw::Dialog::builder()
        .title("Note Version History")
        .content_width(640)
        .content_height(520)
        .build();

    let header = adw::HeaderBar::new();
    let snap_btn = gtk4::Button::builder()
        .label("Commit Version")
        .tooltip_text("Create a named manual commit in version history (Ctrl+S)")
        .css_classes(["suggested-action"])
        .build();
    let prune_btn = gtk4::Button::builder()
        .label("Prune Auto")
        .tooltip_text("Delete all auto-saved checkpoints (preserves manual commits)")
        .build();
    header.pack_start(&snap_btn);
    header.pack_end(&prune_btn);

    let list_box = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(16)
        .build();

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&list_box)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar));

    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_list: Rc<dyn Fn()> = {
        let lb = list_box.clone();
        let db_c = db.clone();
        let win = parent.clone();
        let on_res = on_restored.clone();
        let dlg = dialog.clone();
        let slot = refresh_slot.clone();
        Rc::new(move || {
            while let Some(child) = lb.first_child() {
                lb.remove(&child);
            }
            let current_note = db_c.get_note(note_id).ok().flatten();
            let revisions = db_c.list_note_revisions(note_id).unwrap_or_default();
            if revisions.is_empty() {
                let empty = adw::ActionRow::builder()
                    .title("No version history yet")
                    .subtitle("Automatic backups are recorded when you edit, or click Save Snapshot.")
                    .build();
                lb.append(&empty);
                return;
            }

            for rev in revisions {
                let row = build_note_revision_row(
                    &win,
                    &db_c,
                    &rev,
                    current_note.as_ref().map(|n| (n.title.as_str(), n.plain_text.as_str())),
                    is_locked,
                    on_res.clone(),
                    {
                        let slot_c = slot.clone();
                        Rc::new(move || {
                            if let Some(f) = slot_c.borrow().as_ref() {
                                f();
                            }
                        })
                    },
                    dlg.clone(),
                );
                lb.append(&row);
            }
        })
    };

    *refresh_slot.borrow_mut() = Some(refresh_list.clone());
    refresh_list();

    {
        let win_s = parent.clone();
        let db_s = db.clone();
        let rf = refresh_list.clone();
        snap_btn.connect_clicked(move |_| {
            let rf_c = rf.clone();
            show_commit_note_dialog(&win_s, db_s.clone(), note_id, Rc::new(move || rf_c()));
        });
    }
    {
        let db_p = db.clone();
        let rf = refresh_list.clone();
        prune_btn.connect_clicked(move |_| {
            let _ = db_p.prune_auto_note_revisions(note_id);
            rf();
        });
    }

    dialog.present(Some(parent));
}

fn build_note_revision_row(
    parent: &gtk4::Window,
    db: &DbHandle,
    rev: &NoteRevision,
    current_state: Option<(&str, &str)>,
    is_locked: bool,
    on_restored: Rc<dyn Fn()>,
    on_deleted: Rc<dyn Fn()>,
    parent_dlg: adw::Dialog,
) -> adw::ActionRow {
    let ts = Local
        .timestamp_opt(rev.created_at, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default();
    let kind = if rev.is_manual { "Commit" } else { "Auto" };
    let title = format!("v#{} • {}", rev.id, rev.change_summary);
    let subtitle = format!("{ts} • {kind} • Title: \"{}\"", rev.title);

    let row = adw::ActionRow::builder()
        .title(&title)
        .subtitle(&subtitle)
        .use_markup(false)
        .build();

    let preview_btn = gtk4::Button::builder()
        .label("Preview")
        .tooltip_text("Preview this version before restoring")
        .valign(gtk4::Align::Center)
        .build();
    {
        let win = parent.clone();
        let r_title = rev.title.clone();
        let r_text = rev.plain_text.clone();
        let rev_id = rev.id;
        preview_btn.connect_clicked(move |_| {
            show_text_viewer_dialog(
                &win,
                &format!("Preview v#{rev_id}: {r_title}"),
                &r_text,
            );
        });
    }

    let diff_btn = gtk4::Button::builder()
        .label("Compare")
        .tooltip_text("Compare this version against the current note")
        .valign(gtk4::Align::Center)
        .build();
    {
        let win = parent.clone();
        let rev_title = rev.title.clone();
        let rev_text = rev.plain_text.clone();
        let cur_title = current_state.map(|(t, _)| t.to_string()).unwrap_or_default();
        let cur_text = current_state.map(|(_, b)| b.to_string()).unwrap_or_default();
        let rev_id = rev.id;
        diff_btn.connect_clicked(move |_| {
            let diff = compute_line_diff(&rev_title, &rev_text, &cur_title, &cur_text);
            show_text_viewer_dialog(&win, &format!("Compare v#{rev_id} vs Current"), &diff);
        });
    }

    let restore_btn = gtk4::Button::builder()
        .label("Restore")
        .tooltip_text("Restore this version (newer versions are preserved)")
        .css_classes(["suggested-action"])
        .valign(gtk4::Align::Center)
        .build();
    {
        let db_r = db.clone();
        let rid = rev.id;
        let on_res = on_restored.clone();
        let dlg_c = parent_dlg.clone();
        restore_btn.connect_clicked(move |_| {
            let db_exec = db_r.clone();
            let on_res2 = on_res.clone();
            let dlg2 = dlg_c.clone();
            let do_restore = move || {
                if db_exec.restore_note_revision(rid).is_ok() {
                    on_res2();
                    dlg2.close();
                }
            };
            if is_locked {
                verify_system_password_async(move |res| {
                    if res.is_ok() {
                        do_restore();
                    }
                });
            } else {
                do_restore();
            }
        });
    }

    let del_rev_btn = gtk4::Button::builder()
        .icon_name("edit-delete-symbolic")
        .tooltip_text("Delete this revision")
        .css_classes(["flat"])
        .valign(gtk4::Align::Center)
        .build();
    {
        let db_del = db.clone();
        let rid = rev.id;
        del_rev_btn.connect_clicked(move |_| {
            let _ = db_del.delete_note_revision(rid);
            on_deleted();
        });
    }

    row.add_suffix(&preview_btn);
    row.add_suffix(&diff_btn);
    row.add_suffix(&restore_btn);
    row.add_suffix(&del_rev_btn);
    row
}

/// Presents the Folder Version History dialog in Settings.
pub fn show_folder_history_dialog(
    parent: &gtk4::Window,
    db: DbHandle,
    has_locked_items: bool,
    on_restored: Rc<dyn Fn()>,
) {
    let dialog = adw::Dialog::builder()
        .title("Folder Backup & Version History")
        .content_width(600)
        .content_height(480)
        .build();

    let header = adw::HeaderBar::new();
    let snap_all_btn = gtk4::Button::builder()
        .label("Snapshot All Folders")
        .tooltip_text("Create a manual backup snapshot of every folder")
        .css_classes(["suggested-action"])
        .build();
    header.pack_start(&snap_all_btn);

    let list_box = gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(16)
        .build();

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&list_box)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar));

    let refresh_list: Rc<dyn Fn()> = {
        let lb = list_box.clone();
        let db_c = db.clone();
        let on_res = on_restored.clone();
        let dlg = dialog.clone();
        Rc::new(move || {
            while let Some(child) = lb.first_child() {
                lb.remove(&child);
            }
            let revisions: Vec<FolderRevision> =
                db_c.list_folder_revisions(None).unwrap_or_default();
            if revisions.is_empty() {
                let empty = adw::ActionRow::builder()
                    .title("No folder snapshots yet")
                    .subtitle("Snapshots are created automatically on folder changes or manually above.")
                    .build();
                lb.append(&empty);
                return;
            }
            for rev in revisions {
                let ts = Local
                    .timestamp_opt(rev.created_at, 0)
                    .single()
                    .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default();
                let kind = if rev.is_manual { "Manual" } else { "Auto" };
                let row = adw::ActionRow::builder()
                    .title(&format!("Folder \"{}\" (v#{})", rev.name, rev.id))
                    .subtitle(&format!("{ts} • {kind} • {}", rev.change_summary))
                    .use_markup(false)
                    .build();
                let restore_btn = gtk4::Button::builder()
                    .label("Restore")
                    .tooltip_text("Restore this folder version (newer versions preserved)")
                    .css_classes(["suggested-action"])
                    .valign(gtk4::Align::Center)
                    .build();
                let db_r = db_c.clone();
                let rid = rev.id;
                let on_res2 = on_res.clone();
                let dlg2 = dlg.clone();
                restore_btn.connect_clicked(move |_| {
                    let db_exec = db_r.clone();
                    let on_res3 = on_res2.clone();
                    let dlg3 = dlg2.clone();
                    let do_restore = move || {
                        if db_exec.restore_folder_revision(rid).is_ok() {
                            on_res3();
                            dlg3.close();
                        }
                    };
                    if has_locked_items {
                        verify_system_password_async(move |res| {
                            if res.is_ok() {
                                do_restore();
                            }
                        });
                    } else {
                        do_restore();
                    }
                });
                row.add_suffix(&restore_btn);
                lb.append(&row);
            }
        })
    };

    refresh_list();

    {
        let db_s = db.clone();
        let rf = refresh_list.clone();
        snap_all_btn.connect_clicked(move |_| {
            for f in db_s.list_folders().unwrap_or_default() {
                let _ = db_s.create_folder_revision(f.id, "Manual folder snapshot", true);
            }
            rf();
        });
    }

    dialog.present(Some(parent));
}

fn show_text_viewer_dialog(parent: &gtk4::Window, title: &str, body: &str) {
    let dlg = adw::AlertDialog::builder()
        .heading(title)
        .build();
    let tv = gtk4::TextView::builder()
        .editable(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .monospace(true)
        .build();
    tv.buffer().set_text(body);
    let scroll = gtk4::ScrolledWindow::builder()
        .min_content_width(480)
        .min_content_height(300)
        .child(&tv)
        .build();
    dlg.set_extra_child(Some(&scroll));
    dlg.add_response("close", "Close");
    dlg.set_default_response(Some("close"));
    dlg.set_close_response("close");
    dlg.present(Some(parent));
}

fn compute_line_diff(
    old_title: &str,
    old_text: &str,
    new_title: &str,
    new_text: &str,
) -> String {
    let mut out = String::new();
    if old_title != new_title {
        out.push_str(&format!("- Title: {old_title}\n+ Title: {new_title}\n\n"));
    } else {
        out.push_str(&format!("  Title: {new_title}\n\n"));
    }

    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();
    let max_len = old_lines.len().max(new_lines.len());
    let mut has_diff = false;
    for i in 0..max_len {
        match (old_lines.get(i), new_lines.get(i)) {
            (Some(a), Some(b)) if a == b => out.push_str(&format!("  {a}\n")),
            (Some(a), Some(b)) => {
                has_diff = true;
                out.push_str(&format!("- {a}\n+ {b}\n"));
            }
            (Some(a), None) => {
                has_diff = true;
                out.push_str(&format!("- {a}\n"));
            }
            (None, Some(b)) => {
                has_diff = true;
                out.push_str(&format!("+ {b}\n"));
            }
            (None, None) => {}
        }
    }
    if !has_diff && old_title == new_title {
        out.push_str("\n(No differences from current version.)");
    }
    out
}
