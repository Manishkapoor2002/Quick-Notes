use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::{glib, prelude::*};
use notes_core::{NoteStyle, RichDoc};
use notes_db::{DbError, DbHandle};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

/// Events broadcast across the Main Hub and all open Sticky Windows on the GTK main thread.
#[derive(Debug, Clone)]
pub enum SyncEvent {
    SaveStatus {
        note_id: i64,
        status: SaveStatus,
    },
    NoteContentUpdated {
        note_id: i64,
        title: String,
        doc: RichDoc,
        source_id: u64,
    },
    NoteStyleUpdated {
        note_id: i64,
        style: NoteStyle,
        source_id: u64,
    },
    NotePinned {
        note_id: i64,
        is_pinned: bool,
        source_id: u64,
    },
    NoteLocked {
        note_id: i64,
    },
    NoteTrashed {
        note_id: i64,
    },
    FocusNoteInHub {
        note_id: i64,
    },
}

type Listener = Rc<dyn Fn(&SyncEvent)>;

/// Lightweight, single-threaded Relm4/GTK message bus for multi-window synchronization.
#[derive(Clone)]
pub struct SyncBus {
    db: DbHandle,
    inner: Rc<RefCell<SyncBusInner>>,
}

#[derive(Default)]
struct SyncBusInner {
    pending: HashMap<i64, PendingEdit>,
    next_id: u64,
    listeners: HashMap<u64, Listener>,
}

impl SyncBus {
    pub fn new(db: DbHandle) -> Self {
        Self {
            db,
            inner: Default::default(),
        }
    }

    pub fn next_source_id(&self) -> u64 {
        let mut inner = self.inner.borrow_mut();
        inner.next_id += 1;
        inner.next_id
    }

    pub fn subscribe(&self, listener: impl Fn(&SyncEvent) + 'static) -> u64 {
        let mut inner = self.inner.borrow_mut();
        inner.next_id += 1;
        let id = inner.next_id;
        inner.listeners.insert(id, Rc::new(listener));
        id
    }

    pub fn unsubscribe(&self, id: u64) {
        self.inner.borrow_mut().listeners.remove(&id);
    }

    pub fn publish(&self, event: SyncEvent) {
        // Snapshot listener Rc handles and drop the RefCell borrow before invoking callbacks
        // so listeners can safely subscribe/unsubscribe/publish re-entrantly.
        let callbacks: Vec<Listener> = self.inner.borrow().listeners.values().cloned().collect();
        for cb in callbacks {
            cb(&event);
        }
    }
}

#[derive(Debug, Clone)]
pub enum SaveStatus {
    Saving,
    Saved,
    Failed(String),
}

struct PendingEdit {
    title: String,
    doc: RichDoc,
    timer: Option<glib::SourceId>,
    reply: Option<Receiver<Result<(), DbError>>>,
    error: Option<String>,
}

impl Drop for PendingEdit {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

impl SyncBus {
    // Each note has exactly one timer or reply poller across all windows.
    // Replacing an edit cancels its callback. Already submitted writes are
    // FIFO on the same actor channel, so an older write can never arrive last.
    pub fn edit(&self, note_id: i64, title: String, doc: RichDoc, source_id: u64) {
        let bus = self.clone();
        let timer = glib::timeout_add_local_once(Duration::from_millis(400), move || {
            bus.begin_save(note_id);
        });
        self.inner.borrow_mut().pending.insert(
            note_id,
            PendingEdit {
                title: title.clone(),
                doc: doc.clone(),
                timer: Some(timer),
                reply: None,
                error: None,
            },
        );
        self.publish(SyncEvent::SaveStatus {
            note_id,
            status: SaveStatus::Saving,
        });
        self.publish(SyncEvent::NoteContentUpdated {
            note_id,
            title,
            doc,
            source_id,
        });
    }

    fn begin_save(&self, id: i64) {
        let mut inner = self.inner.borrow_mut();
        let edit = inner.pending.get_mut(&id).unwrap();
        edit.reply = Some(
            self.db
                .enqueue_content(id, edit.title.clone(), edit.doc.clone()),
        );
        let bus = self.clone();
        edit.timer = Some(glib::timeout_add_local(
            Duration::from_millis(20),
            move || {
                let mut inner = bus.inner.borrow_mut();
                let edit = inner.pending.get_mut(&id).unwrap();
                let result = match edit.reply.as_ref().unwrap().try_recv() {
                    Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => Err(DbError::ActorStopped),
                    Ok(result) => result,
                };
                edit.timer = None;
                drop(inner);
                bus.finish(id, result);
                glib::ControlFlow::Break
            },
        ));
    }

    fn finish(&self, note_id: i64, result: Result<(), DbError>) -> bool {
        let status = match result {
            Ok(()) => {
                self.inner.borrow_mut().pending.remove(&note_id);
                SaveStatus::Saved
            }
            Err(e) => {
                let mut inner = self.inner.borrow_mut();
                let edit = inner.pending.get_mut(&note_id).unwrap();
                edit.reply = None;
                edit.error = Some(e.to_string());
                SaveStatus::Failed(e.to_string())
            }
        };
        let ok = matches!(status, SaveStatus::Saved);
        self.publish(SyncEvent::SaveStatus { note_id, status });
        ok
    }

    pub fn flush(&self, id: i64) -> bool {
        let mut inner = self.inner.borrow_mut();
        let Some(edit) = inner.pending.get_mut(&id) else {
            return true;
        };
        if let Some(timer) = edit.timer.take() {
            timer.remove();
        }
        let result = match edit.reply.take() {
            Some(reply) => reply.recv().unwrap_or(Err(DbError::ActorStopped)),
            None => self
                .db
                .update_note_content(id, edit.title.clone(), edit.doc.clone()),
        };
        drop(inner);
        self.finish(id, result)
    }

    pub fn flush_all(&self) -> bool {
        let ids: Vec<_> = self.inner.borrow().pending.keys().copied().collect();
        ids.into_iter().all(|id| self.flush(id))
    }

    pub fn draft(&self, id: i64) -> Option<(String, RichDoc, SaveStatus)> {
        let inner = self.inner.borrow();
        let edit = inner.pending.get(&id)?;
        let status = edit
            .error
            .clone()
            .map_or(SaveStatus::Saving, SaveStatus::Failed);
        Some((edit.title.clone(), edit.doc.clone(), status))
    }
}

pub fn show_save_status(button: &gtk4::Button, status: &SaveStatus) {
    button.set_sensitive(matches!(status, SaveStatus::Failed(_)));
    button.set_tooltip_text(None);
    button.remove_css_class("error");
    match status {
        SaveStatus::Saving => button.set_label("Saving…"),
        SaveStatus::Saved => button.set_label("Saved"),
        SaveStatus::Failed(error) => {
            button.set_label("Save failed · Retry");
            button.set_tooltip_text(Some(error));
            button.add_css_class("error");
        }
    }
}

#[test]
fn latest_edit_survives_close_and_retry_but_never_replays_after_restore() {
    use notes_core::{BackupPolicy, NewNote};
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
    let wait =
        || glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(500)));

    edit("Hub", 1);
    edit("Sticky", 2);
    assert!(bus.flush(id));
    wait();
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
    wait();
    assert_eq!(db.get_note(id).unwrap().unwrap().title, "autosave");
    edit("before restore", 1);
    assert!(bus.flush_all());
    db.restore_from_backup(backup).unwrap();
    wait();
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
