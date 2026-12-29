use chrono::Utc;
use notes_core::{
    Folder, FolderRevision, NewNote, Note, NoteFilter, NoteRevision, NoteStyle, RichDoc, SearchHit,
    Tag, sanitize_fts5_query,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::DbError;

fn now_unix_secs() -> i64 {
    Utc::now().timestamp()
}

fn note_preview(plain_text: &str) -> String {
    let first_line = plain_text.split('\n').next().unwrap_or_default();
    match first_line.char_indices().nth(240) {
        Some((byte_end, _)) => first_line[..byte_end].to_owned(),
        None => first_line.to_owned(),
    }
}

fn json_has_checklist(body_json: &str) -> bool {
    // Fast pre-check avoids JSON parse for the common non-checklist case.
    body_json.contains("\"checklist\"")
        && RichDoc::from_json(body_json)
            .map(|doc| doc.has_checklist())
            .unwrap_or(false)
}

fn map_note_row(row: &Row<'_>) -> rusqlite::Result<Note> {
    Ok(Note {
        id: row.get(0)?,
        uuid: row.get(1)?,
        folder_id: row.get(2)?,
        title: row.get(3)?,
        body_json: row.get(4)?,
        plain_text: row.get(5)?,
        style: NoteStyle {
            bg_color: row.get(6)?,
            fg_color: row.get(7)?,
            font_family: row.get(8)?,
            font_size_pt: row.get(9)?,
            line_height: row.get(10)?,
            pixels_above_lines: row.get(11)?,
            pixels_below_lines: row.get(12)?,
        },
        is_pinned: row.get::<_, i64>(13)? != 0,
        is_sticky_open: row.get::<_, i64>(14)? != 0,
        sticky_width: row.get(15)?,
        sticky_height: row.get(16)?,
        is_trashed: row.get::<_, i64>(17)? != 0,
        is_locked: row.get::<_, i64>(18)? != 0,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
    })
}

const NOTE_SELECT_COLS: &str = "
    id, uuid, folder_id, title, body_json, plain_text,
    bg_color, fg_color, font_family, font_size_pt, line_height,
    pixels_above_lines, pixels_below_lines,
    is_pinned, is_sticky_open, sticky_width, sticky_height,
    is_trashed, is_locked, created_at, updated_at
";

pub fn create_note(conn: &Connection, input: &NewNote) -> Result<Note, DbError> {
    let body_json = input.doc.to_json()?;
    let plain_text = input.doc.to_plain_text();
    let has_checklist = i64::from(input.doc.has_checklist());
    let preview = note_preview(&plain_text);
    let uuid = Note::new_uuid();
    let now = now_unix_secs();

    let mut stmt = conn.prepare_cached(
        "INSERT INTO notes (
            uuid, folder_id, title, body_json, plain_text, has_checklist, preview,
            bg_color, fg_color, font_family, font_size_pt, line_height,
            pixels_above_lines, pixels_below_lines,
            is_pinned, is_sticky_open, sticky_width, sticky_height,
            is_trashed, is_locked, created_at, updated_at
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11, ?12,
            ?13, ?14,
            ?15, ?16, ?17, ?18,
            0, ?19, ?20, ?20
        )",
    )?;
    stmt.execute(params![
        uuid,
        input.folder_id,
        input.title,
        body_json,
        plain_text,
        has_checklist,
        preview,
        input.style.bg_color,
        input.style.fg_color,
        input.style.font_family,
        input.style.font_size_pt,
        input.style.line_height,
        input.style.pixels_above_lines,
        input.style.pixels_below_lines,
        i64::from(input.is_pinned),
        i64::from(input.is_sticky_open),
        input.sticky_width,
        input.sticky_height,
        i64::from(input.is_locked),
        now,
    ])?;

    let id = conn.last_insert_rowid();
    Ok(Note {
        id,
        uuid,
        folder_id: input.folder_id,
        title: input.title.clone(),
        body_json,
        plain_text,
        style: input.style.clone(),
        is_pinned: input.is_pinned,
        is_sticky_open: input.is_sticky_open,
        sticky_width: input.sticky_width,
        sticky_height: input.sticky_height,
        is_trashed: false,
        is_locked: input.is_locked,
        created_at: now,
        updated_at: now,
    })
}

pub fn get_note(conn: &Connection, note_id: i64) -> Result<Option<Note>, DbError> {
    let mut stmt = conn.prepare_cached(&format!("SELECT {NOTE_SELECT_COLS} FROM notes WHERE id = ?1"))?;
    stmt.query_row([note_id], map_note_row)
        .optional()
        .map_err(DbError::from)
}

pub fn is_folder_locked(conn: &Connection, folder_id: i64) -> Result<bool, DbError> {
    let mut stmt = conn.prepare_cached("SELECT is_locked FROM folders WHERE id = ?1")?;
    let locked: Option<i64> = stmt.query_row([folder_id], |r| r.get(0)).optional()?;
    Ok(locked.unwrap_or(0) != 0)
}

pub fn update_note_content(
    conn: &Connection,
    note_id: i64,
    title: &str,
    doc: &RichDoc,
) -> Result<(), DbError> {
    let body_json = doc.to_json()?;
    let plain_text = doc.to_plain_text();
    let has_checklist = i64::from(doc.has_checklist());
    let preview = note_preview(&plain_text);
    let now = now_unix_secs();

    let tx = conn.unchecked_transaction()?;
    let conn = &tx;
    // Compare metadata and byte length before pulling a large historical body_json blob.
    let latest: Option<(i64, String, i64, i64, i64)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT id, title, octet_length(body_json), is_manual, created_at
             FROM note_revisions WHERE note_id = ?1 ORDER BY created_at DESC, id DESC LIMIT 1",
        )?;
        stmt.query_row([note_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?
    };
    let unchanged = match &latest {
        Some((rev_id, lt, lb_len, _, _))
            if lt == title && *lb_len == body_json.len() as i64 =>
        {
            let mut stmt =
                conn.prepare_cached("SELECT body_json FROM note_revisions WHERE id = ?1")?;
            let lb: String = stmt.query_row([rev_id], |r| r.get(0))?;
            lb == body_json
        }
        _ => false,
    };
    match latest {
        None => {
            let mut stmt = conn.prepare_cached(
                "INSERT INTO note_revisions (note_id, title, body_json, plain_text, change_summary, is_manual, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'Initial version', 0, ?5)",
            )?;
            stmt.execute(params![note_id, title, body_json, plain_text, now])?;
        }
        Some((rev_id, _, _, is_manual, created_at)) if !unchanged => {
            if is_manual == 0 && now.saturating_sub(created_at) < 300 {
                let mut stmt = conn.prepare_cached(
                    "UPDATE note_revisions
                     SET title = ?1, body_json = ?2, plain_text = ?3, change_summary = 'Auto-saved checkpoint', created_at = ?4
                     WHERE id = ?5",
                )?;
                stmt.execute(params![title, body_json, plain_text, now, rev_id])?;
            } else {
                let mut stmt = conn.prepare_cached(
                    "INSERT INTO note_revisions (note_id, title, body_json, plain_text, change_summary, is_manual, created_at)
                     VALUES (?1, ?2, ?3, ?4, 'Auto-saved checkpoint', 0, ?5)",
                )?;
                stmt.execute(params![note_id, title, body_json, plain_text, now])?;
            }
        }
        Some(_) => {}
    }

    // Avoid firing the FTS5 trigger (AFTER UPDATE OF title, plain_text) on formatting-only saves.
    let current_text: Option<(String, i64, String)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT title, octet_length(plain_text), preview FROM notes WHERE id = ?1",
        )?;
        stmt.query_row([note_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?
    };
    let Some((cur_title, cur_pt_len, cur_preview)) = current_text else {
        return Err(DbError::NotFound(note_id));
    };
    let text_unchanged = cur_title == title
        && cur_pt_len == plain_text.len() as i64
        && cur_preview == preview
        && {
            let mut stmt = conn.prepare_cached("SELECT plain_text FROM notes WHERE id = ?1")?;
            let cur_pt: String = stmt.query_row([note_id], |r| r.get(0))?;
            cur_pt == plain_text
        };

    if text_unchanged {
        let mut stmt = conn.prepare_cached(
            "UPDATE notes SET body_json = ?1, has_checklist = ?2, updated_at = ?3 WHERE id = ?4",
        )?;
        if stmt.execute(params![body_json, has_checklist, now, note_id])? != 1 {
            return Err(DbError::NotFound(note_id));
        }
    } else {
        let mut stmt = conn.prepare_cached(
            "UPDATE notes SET title = ?1, body_json = ?2, plain_text = ?3, has_checklist = ?4, preview = ?5, updated_at = ?6 WHERE id = ?7",
        )?;
        if stmt.execute(params![
            title,
            body_json,
            plain_text,
            has_checklist,
            preview,
            now,
            note_id
        ])? != 1
        {
            return Err(DbError::NotFound(note_id));
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn update_note_style(
    conn: &Connection,
    note_id: i64,
    style: &NoteStyle,
) -> Result<(), DbError> {
    let now = now_unix_secs();
    conn.execute(
        "UPDATE notes SET
            bg_color = ?1,
            fg_color = ?2,
            font_family = ?3,
            font_size_pt = ?4,
            line_height = ?5,
            pixels_above_lines = ?6,
            pixels_below_lines = ?7,
            updated_at = ?8
         WHERE id = ?9",
        params![
            style.bg_color,
            style.fg_color,
            style.font_family,
            style.font_size_pt,
            style.line_height,
            style.pixels_above_lines,
            style.pixels_below_lines,
            now,
            note_id,
        ],
    )?;
    Ok(())
}

pub fn set_note_folder(
    conn: &Connection,
    note_id: i64,
    folder_id: Option<i64>,
) -> Result<(), DbError> {
    let now = now_unix_secs();
    conn.execute(
        "UPDATE notes SET folder_id = ?1, updated_at = ?2 WHERE id = ?3",
        params![folder_id, now, note_id],
    )?;
    Ok(())
}

pub fn set_note_pinned(conn: &Connection, note_id: i64, pinned: bool) -> Result<(), DbError> {
    let now = now_unix_secs();
    conn.execute(
        "UPDATE notes SET is_pinned = ?1, updated_at = ?2 WHERE id = ?3",
        params![i64::from(pinned), now, note_id],
    )?;
    Ok(())
}

pub fn set_note_sticky_state(
    conn: &Connection,
    note_id: i64,
    is_sticky_open: bool,
    sticky_width: i32,
    sticky_height: i32,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE notes SET is_sticky_open = ?1, sticky_width = ?2, sticky_height = ?3 WHERE id = ?4",
        params![
            i64::from(is_sticky_open),
            sticky_width,
            sticky_height,
            note_id
        ],
    )?;
    Ok(())
}

pub fn set_note_trashed(conn: &Connection, note_id: i64, trashed: bool) -> Result<(), DbError> {
    let now = now_unix_secs();
    conn.execute(
        "UPDATE notes SET is_trashed = ?1, trashed_by_folder = NULL,
         folder_id = CASE WHEN ?1 = 0 AND folder_id IN (SELECT id FROM folders WHERE is_trashed = 1)
                          THEN NULL ELSE folder_id END,
         is_sticky_open = CASE WHEN ?1 = 1 THEN 0 ELSE is_sticky_open END, updated_at = ?2 WHERE id = ?3",
        params![i64::from(trashed), now, note_id],
    )?;
    Ok(())
}

pub fn delete_note_permanently(conn: &Connection, note_id: i64) -> Result<(), DbError> {
    if conn.execute(
        "DELETE FROM notes WHERE id = ?1 AND is_trashed = 1",
        [note_id],
    )? == 0
    {
        return Err(DbError::NotFound(note_id));
    }
    Ok(())
}

pub fn empty_trash(conn: &Connection) -> Result<usize, DbError> {
    let tx = conn.unchecked_transaction()?;
    let count = tx.execute("DELETE FROM notes WHERE is_trashed = 1", [])?;
    tx.execute("DELETE FROM folders WHERE is_trashed = 1", [])?;
    tx.commit()?;
    Ok(count)
}

pub fn list_notes(conn: &Connection, filter: NoteFilter) -> Result<Vec<Note>, DbError> {
    let notes = match filter {
        NoteFilter::All => {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {NOTE_SELECT_COLS} FROM notes WHERE is_trashed = 0 ORDER BY is_pinned DESC, updated_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([], map_note_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        NoteFilter::Pinned => {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {NOTE_SELECT_COLS} FROM notes WHERE is_trashed = 0 AND is_pinned = 1 ORDER BY updated_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([], map_note_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        NoteFilter::Checklists => {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {NOTE_SELECT_COLS} FROM notes WHERE is_trashed = 0 AND has_checklist = 1 ORDER BY is_pinned DESC, updated_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([], map_note_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        NoteFilter::Trash => {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {NOTE_SELECT_COLS} FROM notes WHERE is_trashed = 1 ORDER BY updated_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([], map_note_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        NoteFilter::Folder(folder_id) => {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {NOTE_SELECT_COLS} FROM notes WHERE is_trashed = 0 AND folder_id = ?1 ORDER BY is_pinned DESC, updated_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([folder_id], map_note_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        NoteFilter::Tag(tag_id) => {
            let mut stmt = conn.prepare_cached(
                "SELECT n.id, n.uuid, n.folder_id, n.title, n.body_json, n.plain_text,
                        n.bg_color, n.fg_color, n.font_family, n.font_size_pt, n.line_height,
                        n.pixels_above_lines, n.pixels_below_lines,
                        n.is_pinned, n.is_sticky_open, n.sticky_width, n.sticky_height,
                        n.is_trashed, n.is_locked, n.created_at, n.updated_at
                 FROM notes n
                 INNER JOIN note_tags nt ON nt.note_id = n.id
                 WHERE n.is_trashed = 0 AND nt.tag_id = ?1
                 ORDER BY n.is_pinned DESC, n.updated_at DESC, n.id DESC",
            )?;
            let rows = stmt.query_map([tag_id], map_note_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
    };

    Ok(notes)
}

pub fn list_open_sticky_notes(conn: &Connection) -> Result<Vec<Note>, DbError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {NOTE_SELECT_COLS} FROM notes
         WHERE is_trashed = 0 AND is_sticky_open = 1 AND is_locked = 0
           AND (folder_id IS NULL OR folder_id NOT IN (SELECT id FROM folders WHERE is_locked = 1))
         ORDER BY id ASC"
    ))?;
    let rows = stmt.query_map([], map_note_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn set_note_locked(conn: &Connection, note_id: i64, locked: bool) -> Result<(), DbError> {
    let now = now_unix_secs();
    conn.execute(
        "UPDATE notes SET is_locked = ?1, is_sticky_open = CASE WHEN ?1 = 1 THEN 0 ELSE is_sticky_open END, updated_at = ?2 WHERE id = ?3",
        params![i64::from(locked), now, note_id],
    )?;
    Ok(())
}

pub fn set_folder_locked(conn: &Connection, folder_id: i64, locked: bool) -> Result<(), DbError> {
    conn.execute(
        "UPDATE folders SET is_locked = ?1 WHERE id = ?2",
        params![i64::from(locked), folder_id],
    )?;
    if locked {
        conn.execute(
            "UPDATE notes SET is_sticky_open = 0 WHERE folder_id = ?1",
            [folder_id],
        )?;
    }
    Ok(())
}

pub fn search_notes(
    conn: &Connection,
    raw_query: &str,
    trash_only: bool,
    unlocked_notes: &[i64],
    unlocked_folders: &[i64],
    limit: usize,
) -> Result<Vec<SearchHit>, DbError> {
    let Some(fts_query) = sanitize_fts5_query(raw_query) else {
        return Ok(Vec::new());
    };

    let mut bind_params: Vec<rusqlite::types::Value> = vec![fts_query.into()];

    let note_lock_clause = if unlocked_notes.is_empty() {
        "n.is_locked = 0".to_string()
    } else {
        let mut placeholders = Vec::with_capacity(unlocked_notes.len());
        for &id in unlocked_notes {
            bind_params.push(id.into());
            placeholders.push(format!("?{}", bind_params.len()));
        }
        format!("(n.is_locked = 0 OR n.id IN ({}))", placeholders.join(", "))
    };

    let folder_lock_clause = if unlocked_folders.is_empty() {
        "NOT EXISTS (SELECT 1 FROM folders f WHERE f.id = n.folder_id AND f.is_locked = 1)"
            .to_string()
    } else {
        let mut placeholders = Vec::with_capacity(unlocked_folders.len());
        for &id in unlocked_folders {
            bind_params.push(id.into());
            placeholders.push(format!("?{}", bind_params.len()));
        }
        format!(
            "(NOT EXISTS (SELECT 1 FROM folders f WHERE f.id = n.folder_id AND f.is_locked = 1) OR n.folder_id IN ({}))",
            placeholders.join(", ")
        )
    };

    bind_params.push((limit as i64).into());
    let limit_param = bind_params.len();
    let trashed_clause = if trash_only {
        " AND n.is_trashed = 1"
    } else {
        " AND n.is_trashed = 0"
    };

    let sql = format!(
        "SELECT n.id,
                n.title,
                snippet(notes_fts, 1, '<b>', '</b>', '…', 16),
                bm25(notes_fts, 5.0, 1.0) AS rank,
                n.is_pinned, n.bg_color, n.updated_at
         FROM notes_fts
         INNER JOIN notes n ON n.id = notes_fts.rowid
         WHERE notes_fts MATCH ?1{trashed_clause}
           AND {note_lock_clause}
           AND {folder_lock_clause}
         ORDER BY rank ASC, n.updated_at DESC
         LIMIT ?{limit_param}"
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(bind_params), |row| {
        Ok(SearchHit {
            note_id: row.get(0)?,
            title: row.get(1)?,
            snippet: row.get(2)?,
            rank: row.get(3)?,
            is_pinned: row.get::<_, i64>(4)? != 0,
            bg_color: row.get(5)?,
            updated_at: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn create_folder(
    conn: &Connection,
    name: &str,
    color_hex: Option<&str>,
) -> Result<Folder, DbError> {
    let trimmed = name.trim();
    let existing: Vec<String> = {
        let mut stmt = conn.prepare("SELECT name FROM folders")?;
        stmt.query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut final_name = trimmed.to_string();
    if existing.iter().any(|e| e.eq_ignore_ascii_case(&final_name)) {
        let mut idx = 1usize;
        loop {
            let candidate = format!("{trimmed} ({idx})");
            if !existing.iter().any(|e| e.eq_ignore_ascii_case(&candidate)) {
                final_name = candidate;
                break;
            }
            idx += 1;
        }
    }

    let now = now_unix_secs();
    conn.execute(
        "INSERT INTO folders (name, color_hex, sort_order, created_at) VALUES (?1, ?2, 0, ?3)",
        params![final_name, color_hex, now],
    )?;
    let id = conn.last_insert_rowid();
    Ok(Folder {
        id,
        name: final_name,
        color_hex: color_hex.map(str::to_string),
        sort_order: 0,
        is_locked: false,
        is_trashed: false,
        created_at: now,
    })
}

pub fn rename_folder(conn: &Connection, folder_id: i64, new_name: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE folders SET name = ?1 WHERE id = ?2",
        params![new_name, folder_id],
    )?;
    Ok(())
}

pub fn set_folder_trashed(conn: &Connection, folder_id: i64, trashed: bool) -> Result<(), DbError> {
    let tx = conn.unchecked_transaction()?;
    if trashed {
        create_folder_revision(
            &tx,
            folder_id,
            "Auto-backup before moving folder to Trash",
            false,
        )?;
    }
    if tx.execute(
        "UPDATE folders SET is_trashed = ?1 WHERE id = ?2",
        params![i64::from(trashed), folder_id],
    )? != 1
    {
        return Err(DbError::NotFound(folder_id));
    }
    let sql = if trashed {
        "UPDATE notes SET is_trashed = 1, trashed_by_folder = ?1, is_sticky_open = 0, updated_at = ?2
         WHERE folder_id = ?1 AND is_trashed = 0"
    } else {
        "UPDATE notes SET is_trashed = 0, trashed_by_folder = NULL, updated_at = ?2
         WHERE folder_id = ?1 AND trashed_by_folder = ?1"
    };
    tx.execute(sql, params![folder_id, now_unix_secs()])?;
    tx.commit()?;
    Ok(())
}

pub fn delete_folder(conn: &Connection, folder_id: i64) -> Result<(), DbError> {
    let tx = conn.unchecked_transaction()?;
    create_folder_revision(&tx, folder_id, "Auto-backup before folder delete", false)?;
    tx.execute("DELETE FROM notes WHERE folder_id = ?1", [folder_id])?;
    tx.execute("DELETE FROM folders WHERE id = ?1", [folder_id])?;
    tx.commit()?;
    Ok(())
}

pub fn list_folders(conn: &Connection) -> Result<Vec<Folder>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, name, color_hex, sort_order, is_locked, is_trashed, created_at FROM folders WHERE is_trashed = 0 ORDER BY sort_order ASC, name ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Folder {
            id: row.get(0)?,
            name: row.get(1)?,
            color_hex: row.get(2)?,
            sort_order: row.get(3)?,
            is_locked: row.get::<_, i64>(4)? != 0,
            is_trashed: row.get::<_, i64>(5)? != 0,
            created_at: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn list_trashed_folders(conn: &Connection) -> Result<Vec<Folder>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, name, color_hex, sort_order, is_locked, is_trashed, created_at FROM folders WHERE is_trashed = 1 ORDER BY name ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Folder {
            id: row.get(0)?,
            name: row.get(1)?,
            color_hex: row.get(2)?,
            sort_order: row.get(3)?,
            is_locked: row.get::<_, i64>(4)? != 0,
            is_trashed: row.get::<_, i64>(5)? != 0,
            created_at: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_or_create_tag(conn: &Connection, name: &str) -> Result<Tag, DbError> {
    conn.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [name])?;
    let id: i64 = conn.query_row("SELECT id FROM tags WHERE name = ?1", [name], |r| r.get(0))?;
    Ok(Tag {
        id,
        name: name.to_string(),
        note_count: 0,
    })
}

pub fn add_tag_to_note(conn: &Connection, note_id: i64, tag_name: &str) -> Result<Tag, DbError> {
    let tag = get_or_create_tag(conn, tag_name)?;
    conn.execute(
        "INSERT OR IGNORE INTO note_tags (note_id, tag_id) VALUES (?1, ?2)",
        params![note_id, tag.id],
    )?;
    Ok(tag)
}

pub fn remove_tag_from_note(
    conn: &Connection,
    note_id: i64,
    tag_id: i64,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM note_tags WHERE note_id = ?1 AND tag_id = ?2",
        params![note_id, tag_id],
    )?;
    Ok(())
}

pub fn list_tags(conn: &Connection) -> Result<Vec<Tag>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.id, t.name, COUNT(CASE WHEN n.is_trashed = 0 THEN 1 END) AS note_count
         FROM tags t
         LEFT JOIN note_tags nt ON nt.tag_id = t.id
         LEFT JOIN notes n ON n.id = nt.note_id
         GROUP BY t.id, t.name
         ORDER BY t.name ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Tag {
            id: row.get(0)?,
            name: row.get(1)?,
            note_count: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn delete_tag(conn: &Connection, tag_id: i64) -> Result<(), DbError> {
    let active_count: i64 = conn.query_row(
        "SELECT COUNT(*)
         FROM note_tags nt
         INNER JOIN notes n ON n.id = nt.note_id
         WHERE nt.tag_id = ?1 AND n.is_trashed = 0",
        [tag_id],
        |r| r.get(0),
    )?;
    if active_count > 0 {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
            Some(format!(
                "Cannot delete tag while {active_count} note(s) are still associated with it"
            )),
        )
        .into());
    }
    conn.execute("DELETE FROM tags WHERE id = ?1", [tag_id])?;
    Ok(())
}

pub fn list_tags_for_note(conn: &Connection, note_id: i64) -> Result<Vec<Tag>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.id, t.name FROM tags t
         INNER JOIN note_tags nt ON nt.tag_id = t.id
         WHERE nt.note_id = ?1
         ORDER BY t.name ASC",
    )?;
    let rows = stmt.query_map([note_id], |row| {
        Ok(Tag {
            id: row.get(0)?,
            name: row.get(1)?,
            note_count: 0,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>, DbError> {
    let mut stmt = conn.prepare_cached("SELECT value FROM app_settings WHERE key = ?1")?;
    stmt.query_row([key], |r| r.get(0))
        .optional()
        .map_err(DbError::from)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), DbError> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )?;
    stmt.execute(params![key, value])?;
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FolderSnapshotPayload {
    name: String,
    color_hex: Option<String>,
    is_locked: bool,
    note_ids: Vec<i64>,
}

pub fn create_note_revision(
    conn: &Connection,
    note_id: i64,
    summary: &str,
    is_manual: bool,
) -> Result<NoteRevision, DbError> {
    let note = get_note(conn, note_id)?.ok_or(DbError::NotFound(note_id))?;
    let now = now_unix_secs();
    conn.execute(
        "INSERT INTO note_revisions (note_id, title, body_json, plain_text, change_summary, is_manual, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            note.id,
            note.title,
            note.body_json,
            note.plain_text,
            summary,
            i64::from(is_manual),
            now
        ],
    )?;
    let rev_id = conn.last_insert_rowid();
    Ok(NoteRevision {
        id: rev_id,
        note_id: note.id,
        title: note.title,
        body_json: note.body_json,
        plain_text: note.plain_text,
        change_summary: summary.to_string(),
        is_manual,
        created_at: now,
    })
}

pub fn list_note_revisions(conn: &Connection, note_id: i64) -> Result<Vec<NoteRevision>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, note_id, title, body_json, plain_text, change_summary, is_manual, created_at
         FROM note_revisions
         WHERE note_id = ?1
         ORDER BY created_at DESC, id DESC
         LIMIT 100",
    )?;
    let rows = stmt.query_map([note_id], |r| {
        Ok(NoteRevision {
            id: r.get(0)?,
            note_id: r.get(1)?,
            title: r.get(2)?,
            body_json: r.get(3)?,
            plain_text: r.get(4)?,
            change_summary: r.get(5)?,
            is_manual: r.get::<_, i64>(6)? != 0,
            created_at: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn delete_note_revision(conn: &Connection, revision_id: i64) -> Result<(), DbError> {
    conn.execute("DELETE FROM note_revisions WHERE id = ?1", [revision_id])?;
    Ok(())
}

pub fn prune_auto_note_revisions(conn: &Connection, note_id: i64) -> Result<usize, DbError> {
    let count = conn.execute(
        "DELETE FROM note_revisions WHERE note_id = ?1 AND is_manual = 0",
        [note_id],
    )?;
    Ok(count)
}

pub fn restore_note_revision(conn: &Connection, revision_id: i64) -> Result<Note, DbError> {
    let rev: NoteRevision = conn
        .query_row(
            "SELECT id, note_id, title, body_json, plain_text, change_summary, is_manual, created_at
             FROM note_revisions WHERE id = ?1",
            [revision_id],
            |r| {
                Ok(NoteRevision {
                    id: r.get(0)?,
                    note_id: r.get(1)?,
                    title: r.get(2)?,
                    body_json: r.get(3)?,
                    plain_text: r.get(4)?,
                    change_summary: r.get(5)?,
                    is_manual: r.get::<_, i64>(6)? != 0,
                    created_at: r.get(7)?,
                })
            },
        )
        .optional()?
        .ok_or(DbError::NotFound(revision_id))?;

    // Preserve current state non-destructively before restoring
    let _ = create_note_revision(conn, rev.note_id, "Auto-backup before restore", false);

    let now = now_unix_secs();
    let has_checklist = i64::from(json_has_checklist(&rev.body_json));
    let preview = note_preview(&rev.plain_text);
    conn.execute(
        "UPDATE notes SET title = ?1, body_json = ?2, plain_text = ?3, has_checklist = ?4, preview = ?5, updated_at = ?6 WHERE id = ?7",
        params![
            rev.title,
            rev.body_json,
            rev.plain_text,
            has_checklist,
            preview,
            now,
            rev.note_id
        ],
    )?;
    let _ = create_note_revision(
        conn,
        rev.note_id,
        &format!("Restored from version #{revision_id}"),
        true,
    );
    get_note(conn, rev.note_id)?.ok_or(DbError::NotFound(rev.note_id))
}

pub fn create_folder_revision(
    conn: &Connection,
    folder_id: i64,
    summary: &str,
    is_manual: bool,
) -> Result<FolderRevision, DbError> {
    let folder: Folder = conn
        .query_row(
            "SELECT id, name, color_hex, sort_order, is_locked, created_at FROM folders WHERE id = ?1",
            [folder_id],
            |r| {
                Ok(Folder {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color_hex: r.get(2)?,
                    sort_order: r.get(3)?,
                    is_locked: r.get::<_, i64>(4)? != 0,
                    is_trashed: false,
                    created_at: r.get(5)?,
                })
            },
        )
        .optional()?
        .ok_or(DbError::NotFound(folder_id))?;

    let mut stmt = conn.prepare("SELECT id FROM notes WHERE folder_id = ?1")?;
    let note_ids: Vec<i64> = stmt
        .query_map([folder_id], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;

    let payload = FolderSnapshotPayload {
        name: folder.name.clone(),
        color_hex: folder.color_hex,
        is_locked: folder.is_locked,
        note_ids,
    };
    let snapshot_json = serde_json::to_string(&payload)
        .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))?;
    let now = now_unix_secs();

    conn.execute(
        "INSERT INTO folder_revisions (folder_id, name, snapshot_json, change_summary, is_manual, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            folder.id,
            folder.name,
            snapshot_json,
            summary,
            i64::from(is_manual),
            now
        ],
    )?;
    let rev_id = conn.last_insert_rowid();
    Ok(FolderRevision {
        id: rev_id,
        folder_id: folder.id,
        name: folder.name,
        snapshot_json,
        change_summary: summary.to_string(),
        is_manual,
        created_at: now,
    })
}

pub fn list_folder_revisions(
    conn: &Connection,
    folder_id: Option<i64>,
) -> Result<Vec<FolderRevision>, DbError> {
    let mut out = Vec::new();
    if let Some(fid) = folder_id {
        let mut stmt = conn.prepare(
            "SELECT id, folder_id, name, snapshot_json, change_summary, is_manual, created_at
             FROM folder_revisions WHERE folder_id = ?1 ORDER BY created_at DESC, id DESC LIMIT 100",
        )?;
        let rows = stmt.query_map([fid], |r| {
            Ok(FolderRevision {
                id: r.get(0)?,
                folder_id: r.get(1)?,
                name: r.get(2)?,
                snapshot_json: r.get(3)?,
                change_summary: r.get(4)?,
                is_manual: r.get::<_, i64>(5)? != 0,
                created_at: r.get(6)?,
            })
        })?;
        out.extend(rows.collect::<Result<Vec<_>, _>>()?);
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, folder_id, name, snapshot_json, change_summary, is_manual, created_at
             FROM folder_revisions ORDER BY created_at DESC, id DESC LIMIT 100",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(FolderRevision {
                id: r.get(0)?,
                folder_id: r.get(1)?,
                name: r.get(2)?,
                snapshot_json: r.get(3)?,
                change_summary: r.get(4)?,
                is_manual: r.get::<_, i64>(5)? != 0,
                created_at: r.get(6)?,
            })
        })?;
        out.extend(rows.collect::<Result<Vec<_>, _>>()?);
    }
    Ok(out)
}

pub fn restore_folder_revision(conn: &Connection, revision_id: i64) -> Result<Folder, DbError> {
    let rev: FolderRevision = conn
        .query_row(
            "SELECT id, folder_id, name, snapshot_json, change_summary, is_manual, created_at
             FROM folder_revisions WHERE id = ?1",
            [revision_id],
            |r| {
                Ok(FolderRevision {
                    id: r.get(0)?,
                    folder_id: r.get(1)?,
                    name: r.get(2)?,
                    snapshot_json: r.get(3)?,
                    change_summary: r.get(4)?,
                    is_manual: r.get::<_, i64>(5)? != 0,
                    created_at: r.get(6)?,
                })
            },
        )
        .optional()?
        .ok_or(DbError::NotFound(revision_id))?;

    let payload: FolderSnapshotPayload = serde_json::from_str(&rev.snapshot_json)
        .map_err(|e| DbError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;

    let existing_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM folders WHERE id = ?1",
            [rev.folder_id],
            |r| r.get(0),
        )
        .optional()?;

    let target_fid = if let Some(fid) = existing_id {
        let _ = create_folder_revision(conn, fid, "Auto-backup before folder restore", false);
        conn.execute(
            "UPDATE folders SET name = ?1, color_hex = ?2, is_locked = ?3 WHERE id = ?4",
            params![payload.name, payload.color_hex, i64::from(payload.is_locked), fid],
        )?;
        fid
    } else {
        let now = now_unix_secs();
        conn.execute(
            "INSERT INTO folders (name, color_hex, sort_order, is_locked, created_at) VALUES (?1, ?2, 0, ?3, ?4)",
            params![payload.name, payload.color_hex, i64::from(payload.is_locked), now],
        )?;
        conn.last_insert_rowid()
    };

    for nid in payload.note_ids {
        let _ = conn.execute(
            "UPDATE notes SET folder_id = ?1 WHERE id = ?2",
            params![target_fid, nid],
        );
    }

    let _ = create_folder_revision(
        conn,
        target_fid,
        &format!("Restored from version #{revision_id}"),
        true,
    );

    conn.query_row(
        "SELECT id, name, color_hex, sort_order, is_locked, created_at FROM folders WHERE id = ?1",
        [target_fid],
        |r| {
            Ok(Folder {
                id: r.get(0)?,
                name: r.get(1)?,
                color_hex: r.get(2)?,
                sort_order: r.get(3)?,
                is_locked: r.get::<_, i64>(4)? != 0,
                is_trashed: false,
                created_at: r.get(5)?,
            })
        },
    )
    .map_err(DbError::from)
}

/// Bounded card data. Never send a full RichDoc across the UI channel for a list.
#[derive(Debug, PartialEq, Eq)]
pub struct NoteSummary {
    pub id: i64,
    pub title: String,
    pub preview: String,
    pub updated_at: i64,
    pub is_pinned: bool,
    pub is_locked_effective: bool,
    pub is_trashed: bool,
    pub bg_color: Option<String>,
}

pub fn note_summaries(
    conn: &Connection,
    filter: NoteFilter,
    query: &str,
    unlocked_notes: &[i64],
    unlocked_folders: &[i64],
) -> Result<Vec<NoteSummary>, DbError> {
    let trash = filter == NoteFilter::Trash;
    if !query.trim().is_empty() {
        // FTS already excludes inaccessible notes, including locked folders.
        return Ok(
            search_notes(conn, query, trash, unlocked_notes, unlocked_folders, 100)?
                .into_iter()
                .map(|hit| NoteSummary {
                    id: hit.note_id,
                    title: hit.title,
                    preview: hit.snippet,
                    updated_at: hit.updated_at,
                    is_pinned: hit.is_pinned,
                    is_locked_effective: false,
                    is_trashed: trash,
                    bg_color: hit.bg_color,
                })
                .collect(),
        );
    }
    let (join_sql, predicate, param) = match filter {
        NoteFilter::All | NoteFilter::Trash => ("", "1", None),
        NoteFilter::Pinned => ("", "n.is_pinned = 1", None),
        NoteFilter::Folder(id) => ("", "n.folder_id = ?2", Some(id)),
        NoteFilter::Tag(id) => (
            "INNER JOIN note_tags nt ON nt.note_id = n.id AND nt.tag_id = ?2",
            "1",
            Some(id),
        ),
        NoteFilter::Checklists => ("", "n.has_checklist = 1", None),
    };
    let unlocked_notes_set: Option<std::collections::HashSet<i64>> = if unlocked_notes.len() > 8 {
        Some(unlocked_notes.iter().copied().collect())
    } else {
        None
    };
    let unlocked_folders_set: Option<std::collections::HashSet<i64>> =
        if unlocked_folders.len() > 8 {
            Some(unlocked_folders.iter().copied().collect())
        } else {
            None
        };
    let order = if trash { "" } else { "n.is_pinned DESC," };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT n.id, n.title, n.preview, n.updated_at, n.is_pinned,
                n.is_locked, n.folder_id, coalesce(f.is_locked, 0), n.bg_color
         FROM notes n
         {join_sql}
         LEFT JOIN folders f ON n.folder_id = f.id
         WHERE n.is_trashed = ?1 AND {predicate}
         ORDER BY {order} n.updated_at DESC, n.id DESC"
    ))?;
    let args = std::iter::once(i64::from(trash)).chain(param);
    let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
        let id: i64 = r.get(0)?;
        let note_unlocked = unlocked_notes_set
            .as_ref()
            .map_or_else(|| unlocked_notes.contains(&id), |s| s.contains(&id));
        let folder_id: Option<i64> = r.get(6)?;
        let folder_unlocked = match folder_id {
            Some(fid) => unlocked_folders_set
                .as_ref()
                .map_or_else(|| unlocked_folders.contains(&fid), |s| s.contains(&fid)),
            None => false,
        };
        let locked = (r.get::<_, bool>(5)? && !note_unlocked)
            || (r.get::<_, bool>(7)? && !folder_unlocked);
        Ok(NoteSummary {
            id,
            title: if locked { String::new() } else { r.get(1)? },
            preview: if locked { String::new() } else { r.get(2)? },
            updated_at: r.get(3)?,
            is_pinned: r.get(4)?,
            is_locked_effective: locked,
            is_trashed: trash,
            bg_color: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
