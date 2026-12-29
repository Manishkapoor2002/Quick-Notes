use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::{glib, prelude::*};
use notes_core::{BlockMove, NoteStyle, RichDoc};
use notes_db::{DbError, DbHandle};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Events broadcast across the Main Hub and all open Sticky Windows on the GTK main thread.
#[derive(Debug, Clone)]
pub enum SyncEvent {
    SaveStatus {
        note_id: i64,
        status: SaveStatus,
    },
    NoteContentUpdated {
        movement: Option<BlockMove>,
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

struct InFlightSave {
    state: Mutex<Option<Result<(), DbError>>>,
    done: Condvar,
}

impl InFlightSave {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(None),
            done: Condvar::new(),
        })
    }

    fn complete(&self, res: Result<(), DbError>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(res);
        self.done.notify_all();
    }

    fn wait(&self) -> Result<(), DbError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while guard.is_none() {
            guard = self.done.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        match guard.as_ref().unwrap() {
            Ok(()) => Ok(()),
            Err(e) => Err(DbError::Io(std::io::Error::other(e.to_string()))),
        }
    }
}

struct PendingEdit {
    seq: u64,
    title: String,
    doc: RichDoc,
    timer: Option<glib::SourceId>,
    in_flight: Option<Arc<InFlightSave>>,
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
        self.edit_with_move(note_id, title, doc, source_id, None);
    }

    pub fn edit_with_move(
        &self,
        note_id: i64,
        title: String,
        doc: RichDoc,
        source_id: u64,
        movement: Option<BlockMove>,
    ) {
        let mut inner = self.inner.borrow_mut();
        inner.next_id += 1;
        let seq = inner.next_id;
        let bus = self.clone();
        let timer = glib::timeout_add_local_once(Duration::from_millis(400), move || {
            bus.begin_save(note_id, seq);
        });
        inner.pending.insert(
            note_id,
            PendingEdit {
                seq,
                title: title.clone(),
                doc: doc.clone(),
                timer: Some(timer),
                in_flight: None,
                error: None,
            },
        );
        drop(inner);
        self.publish(SyncEvent::SaveStatus {
            note_id,
            status: SaveStatus::Saving,
        });
        self.publish(SyncEvent::NoteContentUpdated {
            movement,
            note_id,
            title,
            doc,
            source_id,
        });
    }

    fn begin_save(&self, id: i64, seq: u64) {
        let mut inner = self.inner.borrow_mut();
        let Some(edit) = inner.pending.get_mut(&id) else {
            return;
        };
        if edit.seq != seq {
            return;
        }
        edit.timer = None;
        let slot = InFlightSave::new();
        edit.in_flight = Some(slot.clone());
        let rx = self
            .db
            .enqueue_content(id, edit.title.clone(), edit.doc.clone());
        let bus = self.clone();
        // Event-driven wakeup via GLib thread pool instead of a 20 ms polling timer.
        glib::spawn_future_local(async move {
            let res = gtk4::gio::spawn_blocking(move || {
                let result = rx.recv().unwrap_or(Err(DbError::ActorStopped));
                let completed = match &result {
                    Ok(()) => Ok(()),
                    Err(e) => Err(DbError::Io(std::io::Error::other(e.to_string()))),
                };
                slot.complete(completed);
                result
            })
            .await
            .unwrap_or(Err(DbError::ActorStopped));
            let still_current = bus
                .inner
                .borrow()
                .pending
                .get(&id)
                .is_some_and(|e| e.seq == seq);
            if still_current {
                bus.finish(id, res);
            }
        });
    }

    fn finish(&self, note_id: i64, result: Result<(), DbError>) -> bool {
        let status = match result {
            Ok(()) => {
                self.inner.borrow_mut().pending.remove(&note_id);
                SaveStatus::Saved
            }
            Err(e) => {
                let mut inner = self.inner.borrow_mut();
                let Some(edit) = inner.pending.get_mut(&note_id) else {
                    return false;
                };
                edit.in_flight = None;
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
        if !inner.pending.contains_key(&id) {
            return true;
        }
        // Invalidate any pending async completion callback from a prior seq.
        inner.next_id += 1;
        let next_seq = inner.next_id;
        let edit = inner.pending.get_mut(&id).unwrap();
        edit.seq = next_seq;
        if let Some(timer) = edit.timer.take() {
            timer.remove();
        }
        let result = match edit.in_flight.take() {
            Some(slot) => slot.wait(),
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
