use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread;

use notes_core::{
    BackupPolicy, Block, BlockType, Mark, NewNote, NoteFilter, NoteStyle, RichDoc, Span,
};
use notes_db::{DbActor, verify_backup_file};
use tempfile::TempDir;

fn spawn_test_actor() -> (TempDir, DbActor) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("data").join("notes.db");
    let backup_dir = dir.path().join("backups");
    let actor = DbActor::spawn(&db_path, &backup_dir).unwrap();
    (dir, actor)
}

#[test]
fn crud_folders_tags_and_permissions() {
    let (dir, actor) = spawn_test_actor();
    let handle = actor.handle();

    // Check 0700 dir and 0600 db file permissions
    let data_dir_mode = fs::metadata(dir.path().join("data"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let db_file_mode = fs::metadata(dir.path().join("data/notes.db"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(data_dir_mode, 0o700);
    assert_eq!(db_file_mode, 0o600);

    // Folders
    let work = handle.create_folder("Work", Some("#3584e4".into())).unwrap();
    assert_eq!(handle.list_folders().unwrap().len(), 1);

    // Create note with checklist & UTF-8
    let doc = RichDoc {
        version: 1,
        blocks: vec![
            Block::paragraph("Rust 🚀 notes"),
            Block::checklist("Ship Phase 1", true),
        ],
    };
    let note = handle
        .create_note(NewNote {
            folder_id: Some(work.id),
            title: "Project Plan".into(),
            doc,
            style: NoteStyle {
                bg_color: Some("#FEF08A".into()),
                line_height: Some(1.4),
                ..Default::default()
            },
            is_pinned: true,
            ..Default::default()
        })
        .unwrap();

    // Tags
    let tag = handle.add_tag_to_note(note.id, "rust").unwrap();
    assert_eq!(handle.list_tags_for_note(note.id).unwrap().len(), 1);
    assert_eq!(handle.list_tags().unwrap()[0].note_count, 1);
    assert!(handle.delete_tag(tag.id).is_err());
    assert_eq!(handle.list_notes(NoteFilter::Tag(tag.id)).unwrap().len(), 1);
    assert_eq!(handle.list_notes(NoteFilter::Pinned).unwrap().len(), 1);
    assert_eq!(handle.list_notes(NoteFilter::Checklists).unwrap().len(), 1);
    assert_eq!(handle.list_notes(NoteFilter::Folder(work.id)).unwrap().len(), 1);

    // Trash & restore
    handle.set_note_trashed(note.id, true).unwrap();
    assert_eq!(handle.list_notes(NoteFilter::All).unwrap().len(), 0);
    assert_eq!(handle.list_notes(NoteFilter::Trash).unwrap().len(), 1);
    assert_eq!(handle.list_tags().unwrap()[0].note_count, 0);

    handle.set_note_trashed(note.id, false).unwrap();
    assert_eq!(handle.list_notes(NoteFilter::All).unwrap().len(), 1);
    assert_eq!(handle.list_tags().unwrap()[0].note_count, 1);

    // Permanent delete & tag cleanup
    assert!(handle.delete_note_permanently(note.id).is_err());
    handle.set_note_trashed(note.id, true).unwrap();
    handle.delete_note_permanently(note.id).unwrap();
    assert!(handle.get_note(note.id).unwrap().is_none());
    assert_eq!(handle.list_tags().unwrap()[0].note_count, 0);
    handle.delete_tag(tag.id).unwrap();
    assert!(handle.list_tags().unwrap().is_empty());
}

#[test]
fn fts5_edge_cases_and_bm25_ranking() {
    let (_dir, actor) = spawn_test_actor();
    let handle = actor.handle();

    let n1 = handle
        .create_note(NewNote {
            title: "Body mention".into(),
            doc: RichDoc::from_plain_text("Learning C++ and Rust today. Don't stop!"),
            ..Default::default()
        })
        .unwrap();

    let n2 = handle
        .create_note(NewNote {
            title: "C++ Guide".into(),
            doc: RichDoc::from_plain_text("Compiler notes and नमस्ते 世界 🚀"),
            ..Default::default()
        })
        .unwrap();

    // Edge-case punctuation must never throw FTS5 syntax errors
    let cpp_hits = handle.search_notes("C++", false, 20).unwrap();
    assert_eq!(cpp_hits.len(), 2);
    // Title match (weight 5.0) should outrank body-only match (weight 1.0)
    assert_eq!(cpp_hits[0].note_id, n2.id);
    assert_eq!(cpp_hits[1].note_id, n1.id);

    assert_eq!(handle.search_notes("don't", false, 20).unwrap().len(), 1);
    assert!(handle.search_notes("\"unclosed", false, 20).is_ok());
    assert!(handle.search_notes("   ", false, 20).unwrap().is_empty());
    assert_eq!(handle.search_notes("नमस्ते", false, 20).unwrap().len(), 1);
    assert_eq!(handle.search_notes("世界", false, 20).unwrap().len(), 1);
}

#[test]
fn dirty_aware_backups_gfs_pruning_and_concurrent_stress() {
    let (dir, actor) = spawn_test_actor();
    let handle = actor.handle();
    let policy = BackupPolicy {
        keep_interval: 2,
        keep_daily: 1,
        keep_weekly: 1,
        compress_daily_gzip: true,
        ..Default::default()
    };

    // Clean at startup -> dirty-aware interval backup skips
    assert!(handle.backup_interval_if_dirty(policy.clone()).unwrap().is_none());

    // Mutate -> backup runs
    handle
        .create_note(NewNote {
            title: "Note 1".into(),
            doc: RichDoc::from_plain_text("Initial content"),
            ..Default::default()
        })
        .unwrap();
    let b1 = handle.backup_interval_if_dirty(policy.clone()).unwrap();
    assert!(b1.is_some());
    assert!(verify_backup_file(b1.as_ref().unwrap(), Some(1)).is_ok());

    // No new writes -> skips again
    assert!(handle.backup_interval_if_dirty(policy.clone()).unwrap().is_none());

    // Concurrent readers/writers + backups
    let mut workers = Vec::new();
    for i in 0..4 {
        let h = handle.clone();
        let p = policy.clone();
        workers.push(thread::spawn(move || {
            for j in 0..10 {
                let note = h
                    .create_note(NewNote {
                        title: format!("Worker {i}-{j}"),
                        doc: RichDoc::from_plain_text("Concurrent WAL write"),
                        ..Default::default()
                    })
                    .unwrap();
                let _ = h.search_notes("Concurrent", false, 10).unwrap();
                if j % 5 == 0 {
                    let _ = h.backup_interval_now(p.clone()).unwrap();
                }
                let _ = h.get_note(note.id).unwrap();
            }
        }));
    }
    for w in workers {
        w.join().unwrap();
    }

    // Daily VACUUM INTO + gzip + GFS pruning
    let daily_gz = handle.backup_daily(policy.clone()).unwrap();
    assert!(daily_gz.exists());
    assert!(daily_gz.to_string_lossy().ends_with(".db.gz"));

    let backups = handle.list_backups(None).unwrap();
    let interval_count = backups
        .iter()
        .filter(|b| b.tier == notes_db::BackupTier::Interval)
        .count();
    let daily_count = backups
        .iter()
        .filter(|b| b.tier == notes_db::BackupTier::Daily)
        .count();
    assert!(interval_count <= policy.keep_interval);
    assert!(daily_count <= policy.keep_daily);
    assert!(dir.path().join("backups").exists());
}

#[test]
fn wal_dirty_restore_recovers_exact_state_and_fts() {
    let (dir, actor) = spawn_test_actor();
    let handle = actor.handle();
    let policy = BackupPolicy::default();

    let n1 = handle
        .create_note(NewNote {
            title: "Golden Note".into(),
            doc: RichDoc {
                version: 1,
                blocks: vec![Block {
                    block_type: BlockType::Paragraph,
                    level: None,
                    checked: None,
                    indent: 0,
                    text: "Important backup target".into(),
                    spans: vec![Span {
                        start: 0,
                        end: 9,
                        marks: vec![Mark::Bold],
                        fg: None,
                        bg: None,
                        link: None,
                    }],
                    ..Default::default()
                }],
            },
            ..Default::default()
        })
        .unwrap();

    // Take verified backup at known-good state
    let backup_path = handle.backup_interval_now(policy).unwrap().unwrap();

    // Mutate heavily in WAL mode *after* backup (uncheckpointed WAL writes)
    handle
        .update_note_content(
            n1.id,
            "Corrupted Title",
            RichDoc::from_plain_text("Accidental overwrite"),
        )
        .unwrap();
    handle
        .create_note(NewNote {
            title: "Post-backup Note".into(),
            doc: RichDoc::from_plain_text("Should disappear after restore"),
            ..Default::default()
        })
        .unwrap();

    // Execute 5-step WAL-safe restore
    let safety_dir = handle.restore_from_backup(&backup_path).unwrap();
    assert!(safety_dir.exists());
    assert!(safety_dir.join("notes.db").exists());

    // Verify exact restored state & FTS5 recall
    let all = handle.list_notes(NoteFilter::All).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].title, "Golden Note");
    assert_eq!(all[0].plain_text, "Important backup target");

    let hits = handle.search_notes("Important", false, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].note_id, n1.id);

    // Post-backup note must NOT appear in FTS5
    assert!(handle.search_notes("disappear", false, 10).unwrap().is_empty());

    // Clean shutdown
    drop(handle);
    actor.shutdown().unwrap();
    assert!(dir.path().join("data/notes.db").exists());
}

#[test]
fn private_notes_and_folders_lock_mask_search_and_block_stickies() {
    let (_dir, actor) = spawn_test_actor();
    let handle = actor.handle();

    let secret_folder = handle.create_folder("Secret", None).unwrap();
    let n_folder = handle
        .create_note(NewNote {
            folder_id: Some(secret_folder.id),
            title: "Bank Info".into(),
            doc: RichDoc::from_plain_text("Account number 12345"),
            is_sticky_open: true,
            ..Default::default()
        })
        .unwrap();

    let n_individual = handle
        .create_note(NewNote {
            title: "Diary".into(),
            doc: RichDoc::from_plain_text("Personal thoughts"),
            is_sticky_open: true,
            ..Default::default()
        })
        .unwrap();

    assert_eq!(handle.list_open_sticky_notes().unwrap().len(), 2);

    // Lock folder & individual note
    handle.set_folder_locked(secret_folder.id, true).unwrap();
    handle.set_note_locked(n_individual.id, true).unwrap();

    // Locked notes & folders must not reopen as stickies
    assert_eq!(handle.list_open_sticky_notes().unwrap().len(), 0);
    assert!(handle.get_note(n_individual.id).unwrap().unwrap().is_locked);
    assert!(handle.list_folders().unwrap()[0].is_locked);

    // Unauthenticated search must exclude locked notes and locked-folder notes completely (no oracle)
    let hits = handle.search_notes("Account", false, 10).unwrap();
    assert!(hits.is_empty());

    // Session-unlocked folder reveals only that folder's matching note
    let session_hits = handle
        .search_notes_for_session("Account", false, vec![], vec![secret_folder.id], 10)
        .unwrap();
    assert_eq!(session_hits.len(), 1);
    assert_eq!(session_hits[0].note_id, n_folder.id);
    assert_eq!(session_hits[0].title, "Bank Info");

    // Unlock folder -> search reveals title & snippet again
    handle.set_folder_locked(secret_folder.id, false).unwrap();
    let hits2 = handle.search_notes("Account", false, 10).unwrap();
    assert_eq!(hits2[0].title, "Bank Info");
}

#[test]
fn trash_search_filters_before_limit_and_delete_rechecks_state() {
    let (_dir, actor) = spawn_test_actor();
    let db = actor.handle();
    let make = || {
        db.create_note(NewNote {
            title: "needle".into(),
            ..Default::default()
        })
        .unwrap()
    };
    let trashed = make();
    db.set_note_trashed(trashed.id, true).unwrap();
    let active = make();
    assert_eq!(
        db.search_notes("needle", true, 1).unwrap()[0].note_id,
        trashed.id
    );
    assert_eq!(
        db.search_notes("needle", false, 1).unwrap()[0].note_id,
        active.id
    );
    db.set_note_trashed(trashed.id, false).unwrap();
    assert!(db.search_notes("needle", true, 10).unwrap().is_empty());
    assert!(db.delete_note_permanently(trashed.id).is_err());
    assert!(db.get_note(trashed.id).unwrap().is_some());
}

#[test]
fn rejected_save_rolls_back_revision_and_retry_commits_both() {
    use notes_db::repo;
    let dir = TempDir::new().unwrap();
    let db = notes_db::open_configured_connection(&dir.path().join("notes.db")).unwrap();
    let note = repo::create_note(&db, &NewNote::default()).unwrap();
    let save =
        |title| repo::update_note_content(&db, note.id, title, &RichDoc::from_plain_text(title));
    save("original").unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE UPDATE ON notes
        BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
    )
    .unwrap();
    assert!(save("changed").is_err());
    let check = |expected: &str| {
        assert_eq!(
            repo::get_note(&db, note.id).unwrap().unwrap().title,
            expected
        );
        assert_eq!(
            repo::list_note_revisions(&db, note.id).unwrap()[0].title,
            expected
        );
    };
    check("original");
    db.execute_batch("DROP TRIGGER reject").unwrap();
    save("changed").unwrap();
    check("changed");
}

#[test]
fn folder_trash_tracks_origin_and_rolls_back_partial_failure() {
    use notes_db::repo;
    let dir = TempDir::new().unwrap();
    let db = notes_db::open_configured_connection(&dir.path().join("notes.db")).unwrap();
    let folder = repo::create_folder(&db, "Mixed", None).unwrap().id;
    let make = || {
        repo::create_note(
            &db,
            &NewNote {
                folder_id: Some(folder),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    };
    let active = make();
    let individual = make();
    repo::set_note_trashed(&db, individual, true).unwrap();
    let trash = |flag| repo::set_folder_trashed(&db, folder, flag);
    let reject = || {
        db.execute_batch(
            "CREATE TRIGGER reject BEFORE UPDATE ON notes
        BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
        )
        .unwrap()
    };
    let allow = || db.execute_batch("DROP TRIGGER reject").unwrap();
    reject();
    assert!(trash(true).is_err());
    assert_eq!(repo::list_folders(&db).unwrap().len(), 1);
    allow();
    trash(true).unwrap();
    reject();
    assert!(trash(false).is_err());
    assert_eq!(repo::list_trashed_folders(&db).unwrap().len(), 1);
    allow();
    trash(false).unwrap();
    assert!(!repo::get_note(&db, active).unwrap().unwrap().is_trashed);
    assert!(repo::get_note(&db, individual).unwrap().unwrap().is_trashed);
}

#[test]
fn list_summaries_match_filters_limit_preview_and_mask_locks() {
    let (_dir, actor) = spawn_test_actor();
    let db = actor.handle();
    let fid = db.create_folder("Projects", None).unwrap().id;
    let note = db
        .create_note(NewNote {
            folder_id: Some(fid),
            title: "needle".into(),
            doc: RichDoc {
                version: 1,
                blocks: vec![Block::checklist("界".repeat(500), false)],
            },
            is_pinned: true,
            ..Default::default()
        })
        .unwrap();
    db.create_note(NewNote {
        doc: RichDoc::from_plain_text("checklist"),
        ..Default::default()
    })
    .unwrap();
    for filter in [
        NoteFilter::Pinned,
        NoteFilter::Checklists,
        NoteFilter::Folder(fid),
    ] {
        let rows = db
            .note_summaries(filter, String::new(), vec![], vec![])
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, note.id);
        assert_eq!(rows[0].preview.chars().count(), 240);
    }
    db.set_folder_locked(fid, true).unwrap();
    let rows = db
        .note_summaries(NoteFilter::Pinned, String::new(), vec![], vec![])
        .unwrap();
    assert!(rows[0].is_locked_effective && rows[0].title.is_empty() && rows[0].preview.is_empty());
    let search = |folders| {
        db.note_summaries(NoteFilter::All, "needle".into(), vec![], folders)
            .unwrap()
    };
    assert!(search(vec![]).is_empty());
    assert_eq!(search(vec![fid])[0].id, note.id);
    db.set_note_locked(note.id, true).unwrap();
    assert!(search(vec![fid]).is_empty());
}

#[test]
fn v4_migration_preserves_unknown_trash_origin() {
    use notes_db::{migrations::migrations, repo};
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("old.db");
    let mut v4 = rusqlite::Connection::open(&path).unwrap();
    migrations().to_version(&mut v4, 4).unwrap();
    let folder = repo::create_folder(&v4, "Legacy", None).unwrap();
    let legacy_doc = RichDoc {
        version: 1,
        blocks: vec![Block::checklist("Legacy todo", false)],
    };
    let legacy_json = legacy_doc.to_json().unwrap();
    let legacy_plain = legacy_doc.to_plain_text();
    v4.execute(
        "INSERT INTO notes (uuid, folder_id, title, body_json, plain_text, created_at, updated_at)
         VALUES ('legacy-uuid-1', ?1, 'Legacy note', ?2, ?3, 1, 1)",
        rusqlite::params![folder.id, legacy_json, legacy_plain],
    )
    .unwrap();
    let note_id = v4.last_insert_rowid();
    v4.execute_batch("UPDATE folders SET is_trashed=1; UPDATE notes SET is_trashed=1;")
        .unwrap();
    drop(v4);
    let db = notes_db::open_configured_connection(&path).unwrap();
    repo::set_folder_trashed(&db, folder.id, false).unwrap();
    let migrated = repo::get_note(&db, note_id).unwrap().unwrap();
    assert!(migrated.is_trashed);
    assert_eq!(migrated.title, "Legacy note");
    repo::set_note_trashed(&db, note_id, false).unwrap();
    assert_eq!(repo::list_notes(&db, NoteFilter::All).unwrap().len(), 1);
    assert_eq!(repo::list_notes(&db, NoteFilter::Checklists).unwrap().len(), 1);
}

#[test]
fn failed_backup_install_reopens_original_database() {
    use notes_db::{backup::replace_database_files_wal_safe, repo};
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("notes.db");
    let db = notes_db::open_configured_connection(&path).unwrap();
    let note = repo::create_note(
        &db,
        &NewNote {
            title: "original".into(),
            ..Default::default()
        },
    )
    .unwrap();
    drop(db);
    assert!(replace_database_files_wal_safe(&path, &dir.path().join("missing.db")).is_err());
    let reopened = notes_db::open_configured_connection(&path).unwrap();
    assert_eq!(
        repo::get_note(&reopened, note.id).unwrap().unwrap().title,
        note.title
    );
}

#[test]
fn moved_blocks_survive_revision_backup_search_and_reopen() {
    let (dir, actor) = spawn_test_actor();
    let db = actor.handle();
    let original = RichDoc::from_plain_text("alpha\nbeta\ngamma");
    let id = db
        .create_note(NewNote {
            doc: original.clone(),
            ..Default::default()
        })
        .unwrap()
        .id;
    let mut moved = original.clone();
    moved.move_block(2, 0);
    db.update_note_content(id, "order", moved.clone()).unwrap();
    let revision = db.create_note_revision(id, "moved", true).unwrap();
    db.update_note_content(id, "order", original).unwrap();
    let restored = db.restore_note_revision(revision.id).unwrap();
    assert_eq!(RichDoc::from_json(&restored.body_json).unwrap(), moved);
    let backup = db
        .backup_interval_now(BackupPolicy::default())
        .unwrap()
        .unwrap();
    db.update_note_content(id, "order", RichDoc::from_plain_text("overwritten"))
        .unwrap();
    db.restore_from_backup(backup).unwrap();
    actor.shutdown().unwrap();
    let reopened =
        DbActor::spawn(dir.path().join("data/notes.db"), dir.path().join("backups")).unwrap();
    let db = reopened.handle();
    let note = db.get_note(id).unwrap().unwrap();
    assert_eq!(note.plain_text, "gamma\nalpha\nbeta");
    assert_eq!(RichDoc::from_json(&note.body_json).unwrap(), moved);
    assert_eq!(db.search_notes("gamma", false, 10).unwrap()[0].note_id, id);
    assert!(
        db.search_notes("overwritten", false, 10)
            .unwrap()
            .is_empty()
    );
}
