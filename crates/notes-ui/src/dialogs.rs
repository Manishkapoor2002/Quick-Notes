use gtk4::prelude::*;
use libadwaita as adw;
use adw::prelude::*;

/// Returns `raw` if not in `existing` (case-insensitive), otherwise `"raw (1)"`, `"raw (2)"`, etc.
pub fn suggest_unique_folder_name(raw: &str, existing: &[String]) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !existing
            .iter()
            .any(|e| e.eq_ignore_ascii_case(trimmed))
    {
        return trimmed.to_string();
    }
    let mut idx = 1usize;
    loop {
        let candidate = format!("{trimmed} ({idx})");
        if !existing
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
        idx += 1;
    }
}

/// Prompts the user for a new folder name with live duplicate feedback and unique name suggestion.
pub fn show_new_folder_dialog(
    parent: &impl IsA<gtk4::Widget>,
    existing_names: Vec<String>,
    on_create: impl Fn(String) + 'static,
) {
    let dialog = adw::AlertDialog::builder()
        .heading("New Folder")
        .body("Enter a name for the new folder.")
        .build();

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .build();

    let entry = gtk4::Entry::builder()
        .placeholder_text("Folder name")
        .activates_default(true)
        .build();
    let status_lbl = gtk4::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption"])
        .build();
    vbox.append(&entry);
    vbox.append(&status_lbl);
    dialog.set_extra_child(Some(&vbox));

    {
        let existing_c = existing_names.clone();
        let lbl_c = status_lbl.clone();
        entry.connect_changed(move |e| {
            let raw = e.text().trim().to_string();
            if raw.is_empty() {
                lbl_c.set_text("");
                lbl_c.remove_css_class("warning");
                lbl_c.remove_css_class("success");
                return;
            }
            if existing_c.iter().any(|n| n.eq_ignore_ascii_case(&raw)) {
                let suggested = suggest_unique_folder_name(&raw, &existing_c);
                lbl_c.set_text(&format!(
                    "\"{raw}\" already exists. Suggested: \"{suggested}\" (will be used on Create)."
                ));
                lbl_c.remove_css_class("success");
                lbl_c.add_css_class("warning");
            } else {
                lbl_c.set_text("✓ Folder name is available");
                lbl_c.remove_css_class("warning");
                lbl_c.add_css_class("success");
            }
        });
    }

    dialog.add_response("cancel", "Cancel");
    dialog.add_response("create", "Create");
    dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("create"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "create" {
            let name = entry.text().trim().to_string();
            if !name.is_empty() {
                let unique = suggest_unique_folder_name(&name, &existing_names);
                on_create(unique);
            }
        }
    });

    dialog.present(Some(parent));
}

/// Prompts the user for a tag name to attach to the current note.
pub fn show_add_tag_dialog(
    parent: &impl IsA<gtk4::Widget>,
    on_add: impl Fn(String) + 'static,
) {
    let dialog = adw::AlertDialog::builder()
        .heading("Add Tag")
        .body("Enter a tag name for this note.")
        .build();

    let entry = gtk4::Entry::builder()
        .placeholder_text("e.g. work, ideas, linux")
        .activates_default(true)
        .build();
    dialog.set_extra_child(Some(&entry));

    dialog.add_response("cancel", "Cancel");
    dialog.add_response("add", "Add");
    dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("add"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "add" {
            let name = entry.text().trim().to_string();
            if !name.is_empty() {
                on_add(name);
            }
        }
    });

    dialog.present(Some(parent));
}

/// Confirms emptying all trashed notes permanently.
pub fn show_empty_trash_dialog(
    parent: &impl IsA<gtk4::Widget>,
    on_confirm: impl Fn() + 'static,
) {
    let dialog = adw::AlertDialog::builder()
        .heading("Empty Trash?")
        .body("All notes in the Trash will be permanently deleted. This cannot be undone.")
        .build();

    dialog.add_response("cancel", "Cancel");
    dialog.add_response("empty", "Empty Trash");
    dialog.set_response_appearance("empty", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "empty" {
            on_confirm();
        }
    });

    dialog.present(Some(parent));
}

/// Confirms moving a folder (and its notes) to Trash, warning if it contains protected notes.
pub fn show_delete_folder_dialog(
    parent: &impl IsA<gtk4::Widget>,
    folder_name: &str,
    has_protected_notes: bool,
    on_confirm: impl Fn() + 'static,
) {
    let body = if has_protected_notes {
        "Warning: This folder is locked or contains password-protected notes. Moving it to Trash will also affect those protected notes. You will be asked for your system password to confirm."
    } else {
        "This folder and all notes inside it will be moved to Trash. You can restore them later from Trash."
    };
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Move Folder \"{folder_name}\" to Trash?"))
        .body(body)
        .build();

    dialog.add_response("cancel", "Cancel");
    dialog.add_response("delete", "Move to Trash");
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "delete" {
            on_confirm();
        }
    });

    dialog.present(Some(parent));
}

/// Informs the user that password verification failed and nothing was deleted.
pub fn show_auth_cancelled_dialog(parent: &impl IsA<gtk4::Widget>) {
    let dialog = adw::AlertDialog::builder()
        .heading("Verification Cancelled or Failed")
        .body("Password verification did not succeed. Nothing was deleted or modified.")
        .build();
    dialog.add_response("ok", "OK");
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("ok");
    dialog.present(Some(parent));
}

/// Prompts the user to insert or apply a hyperlink (`http://`, `https://`, `mailto:`).
pub fn show_insert_link_dialog(
    parent: &impl IsA<gtk4::Widget>,
    has_selection: bool,
    on_insert: impl Fn(String, String) + 'static,
) {
    let dialog = adw::AlertDialog::builder()
        .heading("Insert Hyperlink")
        .body("Enter an http://, https://, or mailto: URL.")
        .build();

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .build();

    let label_entry = gtk4::Entry::builder()
        .placeholder_text("Link text (optional when text is selected)")
        .visible(!has_selection)
        .build();
    let url_entry = gtk4::Entry::builder()
        .placeholder_text("https://example.com")
        .activates_default(true)
        .build();
    vbox.append(&label_entry);
    vbox.append(&url_entry);

    dialog.set_extra_child(Some(&vbox));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("insert", "Insert Link");
    dialog.set_response_appearance("insert", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("insert"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "insert" {
            let url = url_entry.text().trim().to_string();
            let label = label_entry.text().trim().to_string();
            if !url.is_empty() {
                on_insert(label, url);
            }
        }
    });

    dialog.present(Some(parent));
}

/// Prompts the user for row and column counts when inserting a new table.
pub fn show_insert_table_dialog(
    parent: &impl IsA<gtk4::Widget>,
    on_insert: impl Fn(usize, usize) + 'static,
) {
    let dialog = adw::AlertDialog::builder()
        .heading("Insert Table")
        .body("Choose the number of rows and columns.")
        .build();

    let grid = gtk4::Grid::builder()
        .row_spacing(8)
        .column_spacing(12)
        .build();
    let rows_spin = gtk4::SpinButton::with_range(1.0, 20.0, 1.0);
    rows_spin.set_value(3.0);
    let cols_spin = gtk4::SpinButton::with_range(1.0, 10.0, 1.0);
    cols_spin.set_value(3.0);

    grid.attach(&gtk4::Label::new(Some("Rows:")), 0, 0, 1, 1);
    grid.attach(&rows_spin, 1, 0, 1, 1);
    grid.attach(&gtk4::Label::new(Some("Columns:")), 0, 1, 1, 1);
    grid.attach(&cols_spin, 1, 1, 1, 1);

    dialog.set_extra_child(Some(&grid));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("insert", "Insert Table");
    dialog.set_response_appearance("insert", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("insert"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "insert" {
            on_insert(rows_spin.value() as usize, cols_spin.value() as usize);
        }
    });

    dialog.present(Some(parent));
}

/// Confirms moving a note to Trash or permanently deleting it.
pub fn show_delete_note_dialog(
    parent: &impl IsA<gtk4::Widget>,
    note_title: &str,
    is_permanent: bool,
    on_confirm: impl Fn() + 'static,
) {
    let display_title = if note_title.trim().is_empty() {
        "Untitled Note"
    } else {
        note_title.trim()
    };
    let (heading, body, action_label) = if is_permanent {
        (
            format!("Delete \"{display_title}\" Permanently?"),
            "This note will be permanently deleted and cannot be recovered from Trash.",
            "Delete Permanently",
        )
    } else {
        (
            format!("Move \"{display_title}\" to Trash?"),
            "You can restore this note later from the Trash section.",
            "Move to Trash",
        )
    };

    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();

    dialog.add_response("cancel", "Cancel");
    dialog.add_response("delete", action_label);
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "delete" {
            on_confirm();
        }
    });

    dialog.present(Some(parent));
}

pub fn show_operation_error(parent: &impl IsA<gtk4::Widget>, heading: &str, detail: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(detail)
        .body_use_markup(false)
        .build();
    dialog.add_response("close", "Close");
    dialog.present(Some(parent));
}
