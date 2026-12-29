//! Keep this in a separate test binary. GTK initialization in the editor
//! tests holds the default GLib context on a different test thread.
use std::time::{Duration, Instant};

use gtk4::glib;
use notes_core::{BackupPolicy, NewNote, RichDoc};
use notes_ui::sync_bus::{SaveStatus, SyncBus};

#[test]
fn latest_edit_survives_close_and_retry_but_never_replays_after_restore() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.db");
    let actor = notes_db::DbActor::spawn(&path, dir.path().join("backups")).unwrap();
    let db = actor.handle();
    let id = db
        .create_note(NewNote {
            title: "snapshot".into(),
            ..Default::default()
        })
        .unwrap()
        .id;
    let backup = db
        .backup_interval_now(BackupPolicy::default())
        .unwrap()
        .unwrap();
    let bus = SyncBus::new(db.clone());
    let edit =
        |title: &str, source| bus.edit(id, title.into(), RichDoc::from_plain_text(title), source);
    let wait_past_debounce =
        || glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(500)));

    edit("Hub", 1);
    edit("Sticky", 2);
    assert!(bus.flush(id));
    wait_past_debounce();
    assert_eq!(db.get_note(id).unwrap().unwrap().title, "Sticky");

    let control = notes_db::open_configured_connection(&path).unwrap();
    control
        .execute_batch(
            "CREATE TRIGGER reject BEFORE UPDATE ON notes
        BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
        )
        .unwrap();
    edit("retry me", 1);
    assert!(!bus.flush_all());
    let (title, _, status) = bus.draft(id).unwrap();
    assert_eq!(title, "retry me");
    assert!(matches!(status, SaveStatus::Failed(_)));
    control.execute_batch("DROP TRIGGER reject").unwrap();
    drop(control);
    assert!(bus.flush(id));
    assert!(bus.draft(id).is_none());
    assert_eq!(db.get_note(id).unwrap().unwrap().title, "retry me");

    edit("autosave", 2);
    glib::MainContext::default().block_on(async {
        let deadline = Instant::now() + Duration::from_secs(5);
        while let Some((_, _, status)) = bus.draft(id) {
            assert!(
                matches!(status, SaveStatus::Saving),
                "save failed: {status:?}"
            );
            assert!(Instant::now() < deadline, "autosave did not finish");
            glib::timeout_future(Duration::from_millis(10)).await;
        }
    });
    assert_eq!(db.get_note(id).unwrap().unwrap().title, "autosave");
    edit("before restore", 1);
    assert!(bus.flush_all());
    db.restore_from_backup(backup).unwrap();
    wait_past_debounce();
    assert_eq!(db.get_note(id).unwrap().unwrap().title, "snapshot");
    actor.shutdown().unwrap();
    let reopened = notes_db::open_configured_connection(&path).unwrap();
    assert_eq!(
        notes_db::repo::get_note(&reopened, id)
            .unwrap()
            .unwrap()
            .title,
        "snapshot"
    );
}
