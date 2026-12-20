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
