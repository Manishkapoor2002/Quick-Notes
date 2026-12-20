use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use chrono::{Local, TimeZone};
use gtk4::prelude::*;
use libadwaita as adw;
use notes_core::{BackupPolicy, NoteFilter};
use notes_db::{BackupTier, DbHandle, inspect_backup_summary};
use notes_desktop::auth::verify_system_password_async;

use crate::history_ui::{show_folder_history_dialog, show_note_history_dialog};

pub fn db_has_locked_items(db: &DbHandle) -> bool {
    let Ok(folders) = db.list_folders() else {
        return true;
    };
    let Ok(trashed_folders) = db.list_trashed_folders() else {
        return true;
    };
    if folders
        .into_iter()
        .chain(trashed_folders)
        .any(|f| f.is_locked)
    {
        return true;
    }
    let Ok(notes) = db.list_notes(NoteFilter::All) else {
        return true;
    };
    if notes.into_iter().any(|n| n.is_locked) {
        return true;
    }
    let Ok(trashed_notes) = db.list_notes(NoteFilter::Trash) else {
        return true;
    };
    trashed_notes.into_iter().any(|n| n.is_locked)
}

/// Loads `BackupPolicy` from `app_settings`, falling back to defaults.
pub fn load_backup_policy(db: &DbHandle) -> BackupPolicy {
    db.get_setting("backup_policy")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<BackupPolicy>(&s).ok())
        .unwrap_or_default()
}

/// Persists `BackupPolicy` into `app_settings`.
pub fn save_backup_policy(db: &DbHandle, policy: &BackupPolicy) {
    if let Ok(json) = serde_json::to_string(policy) {
        let _ = db.set_setting("backup_policy", json);
    }
}

/// Builds the **Backups & Safety** `PreferencesPage` inside `AdwPreferencesDialog`.
pub fn build_backups_preferences_page(
    parent_win: &gtk4::Window,
    db: DbHandle,
    on_restored: Rc<dyn Fn()>,
) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("Backups & Safety")
        .icon_name("document-save-symbolic")
        .build();

    let policy = Rc::new(RefCell::new(load_backup_policy(&db)));

    // --- Automated Backup Policy Group ---
    let policy_group = adw::PreferencesGroup::builder()
        .title("Automated Hot Backups")
        .description("Dirty-aware SQLite Online Backups + daily VACUUM INTO compaction")
        .build();

    let enabled_row = adw::SwitchRow::builder()
        .title("Enable Automated Backups")
        .active(policy.borrow().auto_backup_enabled)
        .build();
    {
        let p = policy.clone();
        let db_c = db.clone();
        enabled_row.connect_active_notify(move |r| {
            p.borrow_mut().auto_backup_enabled = r.is_active();
            save_backup_policy(&db_c, &p.borrow());
        });
    }
    policy_group.add(&enabled_row);

    let interval_row = adw::SpinRow::with_range(5.0, 240.0, 5.0);
    interval_row.set_title("Interval (minutes)");
    interval_row.set_value(f64::from(policy.borrow().interval_minutes));
    {
        let p = policy.clone();
        let db_c = db.clone();
        interval_row.connect_value_notify(move |r| {
            p.borrow_mut().interval_minutes = r.value() as u32;
            save_backup_policy(&db_c, &p.borrow());
        });
    }
    policy_group.add(&interval_row);

    let keep_int_row = adw::SpinRow::with_range(1.0, 48.0, 1.0);
    keep_int_row.set_title("Keep Interval Snapshots");
    keep_int_row.set_value(policy.borrow().keep_interval as f64);
    {
        let p = policy.clone();
        let db_c = db.clone();
        keep_int_row.connect_value_notify(move |r| {
            p.borrow_mut().keep_interval = r.value() as usize;
            save_backup_policy(&db_c, &p.borrow());
        });
    }
    policy_group.add(&keep_int_row);

    let keep_daily_row = adw::SpinRow::with_range(1.0, 30.0, 1.0);
    keep_daily_row.set_title("Keep Daily Snapshots");
    keep_daily_row.set_value(policy.borrow().keep_daily as f64);
    {
        let p = policy.clone();
        let db_c = db.clone();
        keep_daily_row.connect_value_notify(move |r| {
            p.borrow_mut().keep_daily = r.value() as usize;
            save_backup_policy(&db_c, &p.borrow());
        });
    }
    policy_group.add(&keep_daily_row);

    // Custom Backup Folder via native FileDialog portal
    let dir_subtitle = policy
        .borrow()
        .backup_dir
        .clone()
        .unwrap_or_else(|| "Default ($XDG_DATA_HOME/quicknotes/backups)".to_string());
    let dir_row = adw::ActionRow::builder()
        .title("Backup Directory")
        .subtitle(&dir_subtitle)
        .use_markup(false)
        .build();
    let choose_dir_btn = gtk4::Button::builder()
        .label("Choose…")
        .valign(gtk4::Align::Center)
        .build();
    dir_row.add_suffix(&choose_dir_btn);
    {
        let win = parent_win.clone();
        let p = policy.clone();
        let db_c = db.clone();
        let dir_row_c = dir_row.clone();
        choose_dir_btn.connect_clicked(move |_| {
            let win_d = win.clone();
            let p2 = p.clone();
            let db2 = db_c.clone();
            let row2 = dir_row_c.clone();
            let open_picker = move || {
                let dialog = gtk4::FileDialog::builder()
                    .title("Select Backup Directory")
                    .build();
                let p3 = p2.clone();
                let db3 = db2.clone();
                let row3 = row2.clone();
                dialog.select_folder(Some(&win_d), None::<&gtk4::gio::Cancellable>, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let s = path.to_string_lossy().to_string();
                            row3.set_subtitle(&s);
                            p3.borrow_mut().backup_dir = Some(s);
                            save_backup_policy(&db3, &p3.borrow());
                        }
                    }
                });
            };
            if db_has_locked_items(&db_c) {
                verify_system_password_async(move |res| {
                    if res.is_ok() {
                        open_picker();
                    }
                });
            } else {
                open_picker();
            }
        });
    }
    policy_group.add(&dir_row);

    page.add(&policy_group);

    // --- Backup History & One-Click Restore Group ---
    let history_group = adw::PreferencesGroup::builder()
        .title("Verified Backup History")
        .description("Every snapshot is verified with integrity_check and foreign_key_check")
        .build();

    let backup_now_btn = gtk4::Button::builder()
        .label("Backup Now")
        .css_classes(["suggested-action"])
        .valign(gtk4::Align::Center)
        .build();
    history_group.set_header_suffix(Some(&backup_now_btn));

    let rows_holder: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::new(RefCell::new(Vec::new()));
    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let refresh_history: Rc<dyn Fn()> = {
        let history_group = history_group.clone();
        let rows_holder = rows_holder.clone();
        let db = db.clone();
        let policy = policy.clone();
        let parent_win = parent_win.clone();
        let on_restored = on_restored.clone();
        let slot_c = refresh_slot.clone();

        Rc::new(move || {
            for old in rows_holder.borrow_mut().drain(..) {
                history_group.remove(&old);
            }
            let custom_dir = policy.borrow().backup_dir.as_ref().map(PathBuf::from);
            let entries = db.list_backups(custom_dir).unwrap_or_default();

            if entries.is_empty() {
                let empty_row = adw::ActionRow::builder()
                    .title("No backups yet")
                    .subtitle("Click \"Backup Now\" to create your first verified snapshot.")
                    .build();
                history_group.add(&empty_row);
                rows_holder.borrow_mut().push(empty_row);
                return;
            }

            for entry in entries {
                let tier_lbl = match entry.tier {
                    BackupTier::Interval => "Interval",
                    BackupTier::Daily => "Daily",
                    BackupTier::Weekly => "Weekly",
                };
                let name = entry
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("backup.db");
                let size_kb = (entry.size_bytes as f64) / 1024.0;
                let local_ts = Local
                    .timestamp_opt(entry.modified_unix, 0)
                    .single()
                    .map(|dt| dt.format("%b %d, %Y %I:%M %p").to_string())
                    .unwrap_or_else(|| name.to_string());
                let summary_opt = inspect_backup_summary(&entry.path).ok();
                let counts_str = match &summary_opt {
                    Some((nc, fc, _)) => format!(" • {nc} notes • {fc} folders"),
                    None => String::new(),
                };
                let row = adw::ActionRow::builder()
                    .title(&format!("{local_ts} — {name}"))
                    .subtitle(&format!("{tier_lbl} • {size_kb:.1} KiB{counts_str} • Verified"))
                    .use_markup(false)
                    .build();

                if let Some((nc, fc, titles)) = summary_opt {
                    let preview_btn = gtk4::Button::builder()
                        .label("Preview")
                        .tooltip_text("View notes stored inside this backup")
                        .valign(gtk4::Align::Center)
                        .build();
                    let win_p = parent_win.clone();
                    let title_p = format!("Backup Preview ({local_ts})");
                    preview_btn.connect_clicked(move |_| {
                        let mut body = format!("{nc} active notes across {fc} folders:\n\n");
                        for (t, locked) in &titles {
                            if *locked {
                                body.push_str(&format!("• 🔒 {t}\n"));
                            } else {
                                body.push_str(&format!("• {t}\n"));
                            }
                        }
                        let dlg = adw::AlertDialog::builder()
                            .heading(&title_p)
                            .body(&body)
                            .build();
                        dlg.add_response("close", "Close");
                        dlg.set_default_response(Some("close"));
                        dlg.set_close_response("close");
                        dlg.present(Some(&win_p));
                    });
                    row.add_suffix(&preview_btn);
                }

                let restore_btn = gtk4::Button::builder()
                    .label("Restore")
                    .valign(gtk4::Align::Center)
                    .build();
                let db_r = db.clone();
                let win_r = parent_win.clone();
                let path_r = entry.path.clone();
                let on_res = on_restored.clone();
                restore_btn.connect_clicked(move |_| {
                    let confirm = adw::AlertDialog::builder()
                        .heading("Restore Backup?")
                        .body("Your current database (including WAL) will be safely archived to pre-restore-* before restoring this snapshot.")
                        .build();
                    confirm.add_response("cancel", "Cancel");
                    confirm.add_response("restore", "Restore");
                    confirm.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
                    confirm.set_default_response(Some("cancel"));

                    let db_exec = db_r.clone();
                    let p_exec = path_r.clone();
                    let on_res2 = on_res.clone();
                    confirm.connect_response(None, move |_, resp| {
                        if resp == "restore" {
                            let db_auth = db_exec.clone();
                            let p_auth = p_exec.clone();
                            let on_res_auth = on_res2.clone();
                            verify_system_password_async(move |res| {
                                if res.is_ok() && db_auth.restore_from_backup(&p_auth).is_ok() {
                                    on_res_auth();
                                }
                            });
                        }
                    });
                    confirm.present(Some(&win_r));
                });
                row.add_suffix(&restore_btn);

                let del_btn = gtk4::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text("Delete this backup file to free disk space")
                    .css_classes(["flat", "destructive-action"])
                    .valign(gtk4::Align::Center)
                    .build();
                {
                    let db_d = db.clone();
                    let win_d = parent_win.clone();
                    let path_d = entry.path.clone();
                    let name_d = name.to_string();
                    let slot_d = slot_c.clone();
                    del_btn.connect_clicked(move |_| {
                        let confirm = adw::AlertDialog::builder()
                            .heading(format!("Delete Backup \"{name_d}\"?"))
                            .body("This backup file will be permanently removed from disk to free space.")
                            .build();
                        confirm.add_response("cancel", "Cancel");
                        confirm.add_response("delete", "Delete Backup");
                        confirm.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
                        confirm.set_default_response(Some("cancel"));
                        confirm.set_close_response("cancel");

                        let db_exec = db_d.clone();
                        let p_exec = path_d.clone();
                        let slot_exec = slot_d.clone();
                        confirm.connect_response(None, move |_, resp| {
                            if resp == "delete" {
                                let p_del = p_exec.clone();
                                let slot_r = slot_exec.clone();
                                let do_delete = move || {
                                    if std::fs::remove_file(&p_del).is_ok() {
                                        if let Some(rf) = slot_r.borrow().as_ref() {
                                            rf();
                                        }
                                    }
                                };
                                if db_has_locked_items(&db_exec) {
                                    verify_system_password_async(move |res| {
                                        if res.is_ok() {
                                            do_delete();
                                        }
                                    });
                                } else {
                                    do_delete();
                                }
                            }
                        });
                        confirm.present(Some(&win_d));
                    });
                }
                row.add_suffix(&del_btn);

                history_group.add(&row);
                rows_holder.borrow_mut().push(row);
            }
        })
    };

    *refresh_slot.borrow_mut() = Some(refresh_history.clone());
    refresh_history();

    {
        let db_b = db.clone();
        let p_b = policy.clone();
        let ref_b = refresh_history.clone();
        backup_now_btn.connect_clicked(move |_| {
            let db_exec = db_b.clone();
            let p_exec = p_b.clone();
            let ref_exec = ref_b.clone();
            let run_backup = move || {
                let pol = p_exec.borrow().clone();
                let _ = db_exec.backup_interval_now(pol);
                ref_exec();
            };
            if db_has_locked_items(&db_b) {
                verify_system_password_async(move |res| {
                    if res.is_ok() {
                        run_backup();
                    }
                });
            } else {
                run_backup();
            }
        });
    }

    page.add(&history_group);

    // --- Git-like Folder Version History Group ---
    let versions_group = adw::PreferencesGroup::builder()
        .title("Folder & Note Version History")
        .description("Automatic snapshots on edits, manual snapshots, diff compare, and non-destructive restore")
        .build();
    let folder_hist_row = adw::ActionRow::builder()
        .title("Folder Version History")
        .subtitle("Create manual folder snapshots or restore previous folder versions")
        .build();
    let open_folder_hist_btn = gtk4::Button::builder()
        .label("Manage…")
        .tooltip_text("View and restore folder version history")
        .valign(gtk4::Align::Center)
        .build();
    {
        let win_fh = parent_win.clone();
        let db_fh = db.clone();
        let on_res_fh = on_restored.clone();
        open_folder_hist_btn.connect_clicked(move |_| {
            let locked = db_has_locked_items(&db_fh);
            show_folder_history_dialog(&win_fh, db_fh.clone(), locked, on_res_fh.clone());
        });
    }
    folder_hist_row.add_suffix(&open_folder_hist_btn);
    versions_group.add(&folder_hist_row);

    let note_hist_row = adw::ActionRow::builder()
        .title("Note Version History")
        .subtitle("Browse, preview, compare diffs, or restore previous versions of any note")
        .build();
    let open_note_hist_btn = gtk4::Button::builder()
        .label("Browse Notes…")
        .tooltip_text("Choose a note to view its version history")
        .valign(gtk4::Align::Center)
        .build();
    {
        let win_nh = parent_win.clone();
        let db_nh = db.clone();
        let on_res_nh = on_restored.clone();
        open_note_hist_btn.connect_clicked(move |_| {
            let locked_folders: std::collections::HashSet<i64> = db_nh
                .list_folders()
                .unwrap_or_default()
                .into_iter()
                .chain(db_nh.list_trashed_folders().unwrap_or_default())
                .filter(|f| f.is_locked)
                .map(|f| f.id)
                .collect();
            let notes = db_nh.list_notes(NoteFilter::All).unwrap_or_default();
            let unlocked_notes: Vec<_> = notes
                .into_iter()
                .filter(|n| {
                    !n.is_locked && !n.folder_id.is_some_and(|fid| locked_folders.contains(&fid))
                })
                .collect();
            let dlg = adw::Dialog::builder()
                .title("Select Note for Version History")
                .content_width(440)
                .content_height(380)
                .build();
            let lb = gtk4::ListBox::builder()
                .selection_mode(gtk4::SelectionMode::None)
                .css_classes(["boxed-list"])
                .margin_start(16)
                .margin_end(16)
                .margin_top(12)
                .margin_bottom(12)
                .build();
            for n in unlocked_notes {
                let t = if n.title.trim().is_empty() {
                    "Untitled Note"
                } else {
                    n.title.trim()
                };
                let r = adw::ActionRow::builder()
                    .title(t)
                    .use_markup(false)
                    .activatable(true)
                    .build();
                let win_c = win_nh.clone();
                let db_c = db_nh.clone();
                let on_res_c = on_res_nh.clone();
                let dlg_c = dlg.clone();
                let nid = n.id;
                r.connect_activated(move |_| {
                    dlg_c.close();
                    show_note_history_dialog(&win_c, db_c.clone(), nid, false, on_res_c.clone());
                });
                lb.append(&r);
            }
            let scroll = gtk4::ScrolledWindow::builder().vexpand(true).child(&lb).build();
            let tb = adw::ToolbarView::new();
            tb.add_top_bar(&adw::HeaderBar::new());
            tb.set_content(Some(&scroll));
            dlg.set_child(Some(&tb));
            dlg.present(Some(&win_nh));
        });
    }
    note_hist_row.add_suffix(&open_note_hist_btn);
    versions_group.add(&note_hist_row);

    page.add(&versions_group);

    page
}
