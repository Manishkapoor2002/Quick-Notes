use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use notes_core::{NoteStyle, RichDoc};

/// Events broadcast across the Main Hub and all open Sticky Windows on the GTK main thread.
#[derive(Debug, Clone)]
pub enum SyncEvent {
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

type Listener = Box<dyn Fn(&SyncEvent)>;

/// Lightweight, single-threaded Relm4/GTK message bus for multi-window synchronization.
#[derive(Clone, Default)]
pub struct SyncBus {
    inner: Rc<RefCell<SyncBusInner>>,
}

#[derive(Default)]
struct SyncBusInner {
    next_id: u64,
    listeners: HashMap<u64, Listener>,
}

impl SyncBus {
    pub fn new() -> Self {
        Self::default()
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
        inner.listeners.insert(id, Box::new(listener));
        id
    }

    pub fn unsubscribe(&self, id: u64) {
        self.inner.borrow_mut().listeners.remove(&id);
    }

    pub fn publish(&self, event: SyncEvent) {
        // Clone keys first so listeners can safely unsubscribe during dispatch.
        let ids: Vec<u64> = self.inner.borrow().listeners.keys().copied().collect();
        for id in ids {
            let inner = self.inner.borrow();
            if let Some(cb) = inner.listeners.get(&id) {
                cb(&event);
            }
        }
    }
}
