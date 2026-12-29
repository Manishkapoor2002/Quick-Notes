use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use notes_core::{
    BackupPolicy, Folder, FolderRevision, NewNote, Note, NoteFilter, NoteRevision, NoteStyle,
    RichDoc, SearchHit, Tag,
};
use rusqlite::Connection;

use crate::backup::{
    BackupEntry, list_backups, prune_gfs, replace_database_files_wal_safe, run_daily_snapshot,
    run_interval_backup, rollback_database_files_from_safety_dir, verify_restore_candidate,
};
use crate::error::DbError;
use crate::migrations::open_configured_connection;
use crate::repo;

type Reply<T> = Sender<Result<T, DbError>>;

enum DbCommand {
    CreateNote {
        input: NewNote,
        reply: Reply<Note>,
    },
    GetNote {
        note_id: i64,
        reply: Reply<Option<Note>>,
    },
    UpdateNoteContent {
        note_id: i64,
        title: String,
        doc: RichDoc,
        reply: Reply<()>,
    },
    UpdateNoteStyle {
        note_id: i64,
        style: NoteStyle,
        reply: Reply<()>,
    },
    SetNoteFolder {
        note_id: i64,
        folder_id: Option<i64>,
        reply: Reply<()>,
    },
    SetNotePinned {
        note_id: i64,
        pinned: bool,
        reply: Reply<()>,
    },
    SetNoteStickyState {
        note_id: i64,
        is_sticky_open: bool,
        sticky_width: i32,
        sticky_height: i32,
        reply: Reply<()>,
    },
    SetNoteTrashed {
        note_id: i64,
        trashed: bool,
        reply: Reply<()>,
    },
    SetNoteLocked {
        note_id: i64,
        locked: bool,
        reply: Reply<()>,
    },
    SetFolderLocked {
        folder_id: i64,
        locked: bool,
        reply: Reply<()>,
    },
    IsFolderLocked {
        folder_id: i64,
        reply: Reply<bool>,
    },
    DeleteNotePermanently {
        note_id: i64,
        reply: Reply<()>,
    },
    EmptyTrash {
        reply: Reply<usize>,
    },
    ListNotes {
        filter: NoteFilter,
        reply: Reply<Vec<Note>>,
    },
    Summaries {
        filter: NoteFilter,
        query: String,
        notes: Vec<i64>,
        folders: Vec<i64>,
        reply: Reply<Vec<repo::NoteSummary>>,
    },
    ListOpenStickyNotes {
        reply: Reply<Vec<Note>>,
    },
    SearchNotes {
        query: String,
        trash_only: bool,
        unlocked_notes: Vec<i64>,
        unlocked_folders: Vec<i64>,
        limit: usize,
        reply: Reply<Vec<SearchHit>>,
    },
    CreateFolder {
        name: String,
        color_hex: Option<String>,
        reply: Reply<Folder>,
    },
    RenameFolder {
        folder_id: i64,
        new_name: String,
        reply: Reply<()>,
    },
    DeleteFolder {
        folder_id: i64,
        reply: Reply<()>,
    },
    SetFolderTrashed {
        folder_id: i64,
        trashed: bool,
        reply: Reply<()>,
    },
    ListFolders {
        reply: Reply<Vec<Folder>>,
    },
    ListTrashedFolders {
        reply: Reply<Vec<Folder>>,
    },
    AddTagToNote {
        note_id: i64,
        tag_name: String,
        reply: Reply<Tag>,
    },
    RemoveTagFromNote {
        note_id: i64,
        tag_id: i64,
        reply: Reply<()>,
    },
    ListTags {
        reply: Reply<Vec<Tag>>,
    },
    DeleteTag {
        tag_id: i64,
        reply: Reply<()>,
    },
    ListTagsForNote {
        note_id: i64,
        reply: Reply<Vec<Tag>>,
    },
    GetSetting {
        key: String,
        reply: Reply<Option<String>>,
    },
    SetSetting {
        key: String,
        value: String,
        reply: Reply<()>,
    },
    BackupInterval {
        only_if_dirty: bool,
        policy: BackupPolicy,
        reply: Reply<Option<PathBuf>>,
    },
    BackupDaily {
        policy: BackupPolicy,
        reply: Reply<PathBuf>,
    },
    ListBackups {
        backup_dir: Option<PathBuf>,
        reply: Reply<Vec<BackupEntry>>,
    },
    RestoreFromBackup {
        backup_path: PathBuf,
        reply: Reply<PathBuf>,
    },
    WriteGeneration {
        reply: Reply<u64>,
    },
    CreateNoteRevision {
        note_id: i64,
        summary: String,
        is_manual: bool,
        reply: Reply<NoteRevision>,
    },
    ListNoteRevisions {
        note_id: i64,
        reply: Reply<Vec<NoteRevision>>,
    },
    RestoreNoteRevision {
        revision_id: i64,
        reply: Reply<Note>,
    },
    DeleteNoteRevision {
        revision_id: i64,
        reply: Reply<()>,
    },
    PruneAutoNoteRevisions {
        note_id: i64,
        reply: Reply<usize>,
    },
    CreateFolderRevision {
        folder_id: i64,
        summary: String,
        is_manual: bool,
        reply: Reply<FolderRevision>,
    },
    ListFolderRevisions {
        folder_id: Option<i64>,
        reply: Reply<Vec<FolderRevision>>,
    },
    RestoreFolderRevision {
        revision_id: i64,
        reply: Reply<Folder>,
    },
    Shutdown {
        reply: Reply<()>,
    },
}

/// Cloneable, thread-safe handle to the single-writer SQLite DB Actor.
#[derive(Clone)]
pub struct DbHandle {
    tx: Sender<DbCommand>,
}

/// Owns the DB Actor background thread and joins it on drop/shutdown.
pub struct DbActor {
    handle: DbHandle,
    join: Option<JoinHandle<()>>,
}

impl DbActor {
    /// Spawns the single-writer DB Actor thread for `db_path` and `default_backup_dir`.
    pub fn spawn(
        db_path: impl Into<PathBuf>,
        default_backup_dir: impl Into<PathBuf>,
    ) -> Result<Self, DbError> {
        let db_path = db_path.into();
        let default_backup_dir = default_backup_dir.into();
        let (tx, rx) = mpsc::channel::<DbCommand>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), DbError>>(1);

        let join = thread::Builder::new()
            .name("notes-db-actor".into())
            .spawn(move || {
                let conn = match open_configured_connection(&db_path) {
                    Ok(c) => {
                        let _ = init_tx.send(Ok(()));
                        c
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };
                run_actor_loop(conn, db_path, default_backup_dir, rx);
            })?;

        init_rx.recv().map_err(|_| DbError::ActorStopped)??;

        Ok(Self {
            handle: DbHandle { tx },
            join: Some(join),
        })
    }

    pub fn handle(&self) -> DbHandle {
        self.handle.clone()
    }

    pub fn shutdown(mut self) -> Result<(), DbError> {
        let res = self.handle.shutdown();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        res
    }
}

impl Drop for DbActor {
    fn drop(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = self.handle.shutdown();
            let _ = join.join();
        }
    }
}

fn resolve_backup_root(policy_dir: Option<&str>, default_dir: &Path) -> PathBuf {
    policy_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| default_dir.to_path_buf())
}

fn run_actor_loop(
    conn: Connection,
    db_path: PathBuf,
    default_backup_dir: PathBuf,
    rx: Receiver<DbCommand>,
) {
    let mut conn = Some(conn);
    let mut write_generation: u64 = 0;
    let mut last_backup_generation: u64 = 0;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            DbCommand::CreateNote { input, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::create_note(c, &input).inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::GetNote { note_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::get_note(c, note_id),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::UpdateNoteContent {
                note_id,
                title,
                doc,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::update_note_content(c, note_id, &title, &doc)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::UpdateNoteStyle {
                note_id,
                style,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => {
                        repo::update_note_style(c, note_id, &style).inspect(|_| write_generation += 1)
                    }
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetNoteFolder {
                note_id,
                folder_id,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::set_note_folder(c, note_id, folder_id)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetNotePinned {
                note_id,
                pinned,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => {
                        repo::set_note_pinned(c, note_id, pinned).inspect(|_| write_generation += 1)
                    }
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetNoteStickyState {
                note_id,
                is_sticky_open,
                sticky_width,
                sticky_height,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::set_note_sticky_state(
                        c,
                        note_id,
                        is_sticky_open,
                        sticky_width,
                        sticky_height,
                    )
                    .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetNoteTrashed {
                note_id,
                trashed,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::set_note_trashed(c, note_id, trashed)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetNoteLocked {
                note_id,
                locked,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::set_note_locked(c, note_id, locked)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetFolderLocked {
                folder_id,
                locked,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::set_folder_locked(c, folder_id, locked)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::IsFolderLocked { folder_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::is_folder_locked(c, folder_id),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::DeleteNotePermanently { note_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::delete_note_permanently(c, note_id)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::EmptyTrash { reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::empty_trash(c).inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListNotes { filter, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_notes(c, filter),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::Summaries {
                filter,
                query,
                notes,
                folders,
                reply,
            } => {
                let result = conn
                    .as_ref()
                    .ok_or(DbError::ActorStopped)
                    .and_then(|c| repo::note_summaries(c, filter, &query, &notes, &folders));
                let _ = reply.send(result);
            }
            DbCommand::ListOpenStickyNotes { reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_open_sticky_notes(c),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SearchNotes {
                query,
                trash_only,
                unlocked_notes,
                unlocked_folders,
                limit,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::search_notes(
                        c,
                        &query,
                        trash_only,
                        &unlocked_notes,
                        &unlocked_folders,
                        limit,
                    ),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::CreateFolder {
                name,
                color_hex,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::create_folder(c, &name, color_hex.as_deref())
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::RenameFolder {
                folder_id,
                new_name,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => {
                        repo::rename_folder(c, folder_id, &new_name).inspect(|_| write_generation += 1)
                    }
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::DeleteFolder { folder_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::delete_folder(c, folder_id).inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetFolderTrashed {
                folder_id,
                trashed,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::set_folder_trashed(c, folder_id, trashed)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListFolders { reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_folders(c),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListTrashedFolders { reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_trashed_folders(c),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::AddTagToNote {
                note_id,
                tag_name,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => {
                        repo::add_tag_to_note(c, note_id, &tag_name).inspect(|_| write_generation += 1)
                    }
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::RemoveTagFromNote {
                note_id,
                tag_id,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::remove_tag_from_note(c, note_id, tag_id)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListTags { reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_tags(c),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::DeleteTag { tag_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::delete_tag(c, tag_id),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListTagsForNote { note_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_tags_for_note(c, note_id),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::GetSetting { key, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::get_setting(c, &key),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::SetSetting { key, value, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => {
                        repo::set_setting(c, &key, &value).inspect(|_| write_generation += 1)
                    }
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::BackupInterval {
                only_if_dirty,
                policy,
                reply,
            } => {
                if only_if_dirty && write_generation == last_backup_generation {
                    let _ = reply.send(Ok(None));
                    continue;
                }
                let root = resolve_backup_root(policy.backup_dir.as_deref(), &default_backup_dir);
                let res = match conn.as_ref() {
                    Some(c) => run_interval_backup(c, &root).and_then(|path| {
                        last_backup_generation = write_generation;
                        prune_gfs(&root, &policy)?;
                        Ok(Some(path))
                    }),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::BackupDaily { policy, reply } => {
                let root = resolve_backup_root(policy.backup_dir.as_deref(), &default_backup_dir);
                let res = match conn.as_ref() {
                    Some(c) => run_daily_snapshot(c, &root, policy.compress_daily_gzip).and_then(
                        |path| {
                            last_backup_generation = write_generation;
                            prune_gfs(&root, &policy)?;
                            Ok(path)
                        },
                    ),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListBackups { backup_dir, reply } => {
                let root = backup_dir.unwrap_or_else(|| default_backup_dir.clone());
                let _ = reply.send(list_backups(&root));
            }
            DbCommand::RestoreFromBackup { backup_path, reply } => {
                let res = perform_wal_safe_restore(&mut conn, &db_path, &default_backup_dir, &backup_path);
                if res.is_ok() {
                    write_generation += 1;
                    last_backup_generation = write_generation;
                }
                let _ = reply.send(res);
            }
            DbCommand::WriteGeneration { reply } => {
                let _ = reply.send(Ok(write_generation));
            }
            DbCommand::CreateNoteRevision {
                note_id,
                summary,
                is_manual,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::create_note_revision(c, note_id, &summary, is_manual)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListNoteRevisions { note_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_note_revisions(c, note_id),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::RestoreNoteRevision { revision_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::restore_note_revision(c, revision_id)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::DeleteNoteRevision { revision_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => {
                        repo::delete_note_revision(c, revision_id).inspect(|_| write_generation += 1)
                    }
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::PruneAutoNoteRevisions { note_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::prune_auto_note_revisions(c, note_id)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::CreateFolderRevision {
                folder_id,
                summary,
                is_manual,
                reply,
            } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::create_folder_revision(c, folder_id, &summary, is_manual)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::ListFolderRevisions { folder_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::list_folder_revisions(c, folder_id),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::RestoreFolderRevision { revision_id, reply } => {
                let res = match conn.as_ref() {
                    Some(c) => repo::restore_folder_revision(c, revision_id)
                        .inspect(|_| write_generation += 1),
                    None => Err(DbError::ActorStopped),
                };
                let _ = reply.send(res);
            }
            DbCommand::Shutdown { reply } => {
                if let Some(c) = conn.as_ref() {
                    let _ = c.execute_batch("PRAGMA optimize;");
                }
                drop(conn.take());
                let _ = reply.send(Ok(()));
                break;
            }
        }
    }
}

fn perform_wal_safe_restore(
    conn_slot: &mut Option<Connection>,
    db_path: &Path,
    default_backup_dir: &Path,
    backup_path: &Path,
) -> Result<PathBuf, DbError> {
    // Step 1: Verify backup read-only before closing live connection.
    let scratch = default_backup_dir.join(".restore-scratch");
    let (verified_db, temp_cleanup) = verify_restore_candidate(backup_path, &scratch)?;

    // Step 2: Close active rusqlite::Connection completely.
    drop(conn_slot.take());

    // Steps 3 & 4: Move live db + -wal + -shm + -journal aside, copy verified backup atomically.
    let safety_dir = replace_database_files_wal_safe(db_path, &verified_db);
    if let Some(tmp) = temp_cleanup {
        let _ = fs::remove_file(tmp);
    }
    let safety_dir = match safety_dir {
        Ok(dir) => dir,
        Err(err @ DbError::RollbackFailed(..)) => return Err(err),
        Err(err) => {
            if let Ok(reopened) = open_configured_connection(db_path) {
                *conn_slot = Some(reopened);
            }
            return Err(err);
        }
    };

    // Step 5: Reopen DB connection, run migrations + FTS5 integrity-check; rollback on failure.
    let reopen_res: Result<Connection, DbError> = (|| {
        let reopened = open_configured_connection(db_path)?;
        reopened.execute("INSERT INTO notes_fts(notes_fts) VALUES('integrity-check')", [])?;
        Ok(reopened)
    })();

    match reopen_res {
        Ok(reopened) => {
            *conn_slot = Some(reopened);
            Ok(safety_dir)
        }
        Err(err) => {
            rollback_database_files_from_safety_dir(db_path, &safety_dir)
                .map_err(|e| DbError::RollbackFailed(safety_dir, e.to_string()))?;
            if let Ok(restored_orig) = open_configured_connection(db_path) {
                *conn_slot = Some(restored_orig);
            }
            Err(err)
        }
    }
}

impl DbHandle {
    fn call<T>(&self, build: impl FnOnce(Reply<T>) -> DbCommand) -> Result<T, DbError> {
        let (tx, rx) = mpsc::channel();
        self.tx.send(build(tx)).map_err(|_| DbError::ActorStopped)?;
        rx.recv().map_err(|_| DbError::ActorStopped)?
    }

    pub fn create_note(&self, input: NewNote) -> Result<Note, DbError> {
        self.call(|reply| DbCommand::CreateNote { input, reply })
    }

    pub fn get_note(&self, note_id: i64) -> Result<Option<Note>, DbError> {
        self.call(|reply| DbCommand::GetNote { note_id, reply })
    }

    /// Queue from the UI thread in edit order, without waiting for SQLite.
    pub fn enqueue_content(
        &self,
        note_id: i64,
        title: String,
        doc: RichDoc,
    ) -> Receiver<Result<(), DbError>> {
        let (reply, rx) = mpsc::channel();
        // A disconnected receiver reports ActorStopped to the caller.
        let _ = self.tx.send(DbCommand::UpdateNoteContent {
            note_id,
            title,
            doc,
            reply,
        });
        rx
    }

    pub fn update_note_content(
        &self,
        note_id: i64,
        title: impl Into<String>,
        doc: RichDoc,
    ) -> Result<(), DbError> {
        let title = title.into();
        self.call(|reply| DbCommand::UpdateNoteContent {
            note_id,
            title,
            doc,
            reply,
        })
    }

    pub fn update_note_style(&self, note_id: i64, style: NoteStyle) -> Result<(), DbError> {
        self.call(|reply| DbCommand::UpdateNoteStyle {
            note_id,
            style,
            reply,
        })
    }

    pub fn set_note_folder(&self, note_id: i64, folder_id: Option<i64>) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetNoteFolder {
            note_id,
            folder_id,
            reply,
        })
    }

    pub fn set_note_pinned(&self, note_id: i64, pinned: bool) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetNotePinned {
            note_id,
            pinned,
            reply,
        })
    }

    pub fn set_note_sticky_state(
        &self,
        note_id: i64,
        is_sticky_open: bool,
        sticky_width: i32,
        sticky_height: i32,
    ) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetNoteStickyState {
            note_id,
            is_sticky_open,
            sticky_width,
            sticky_height,
            reply,
        })
    }

    pub fn set_note_trashed(&self, note_id: i64, trashed: bool) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetNoteTrashed {
            note_id,
            trashed,
            reply,
        })
    }

    pub fn set_note_locked(&self, note_id: i64, locked: bool) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetNoteLocked {
            note_id,
            locked,
            reply,
        })
    }

    pub fn set_folder_locked(&self, folder_id: i64, locked: bool) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetFolderLocked {
            folder_id,
            locked,
            reply,
        })
    }

    pub fn is_folder_locked(&self, folder_id: i64) -> Result<bool, DbError> {
        self.call(|reply| DbCommand::IsFolderLocked { folder_id, reply })
    }

    pub fn delete_note_permanently(&self, note_id: i64) -> Result<(), DbError> {
        self.call(|reply| DbCommand::DeleteNotePermanently { note_id, reply })
    }

    pub fn empty_trash(&self) -> Result<usize, DbError> {
        self.call(|reply| DbCommand::EmptyTrash { reply })
    }

    pub fn note_summaries(
        &self,
        filter: NoteFilter,
        query: String,
        notes: Vec<i64>,
        folders: Vec<i64>,
    ) -> Result<Vec<repo::NoteSummary>, DbError> {
        self.call(|reply| DbCommand::Summaries {
            filter,
            query,
            notes,
            folders,
            reply,
        })
    }

    pub fn list_notes(&self, filter: NoteFilter) -> Result<Vec<Note>, DbError> {
        self.call(|reply| DbCommand::ListNotes { filter, reply })
    }

    pub fn list_open_sticky_notes(&self) -> Result<Vec<Note>, DbError> {
        self.call(|reply| DbCommand::ListOpenStickyNotes { reply })
    }

    pub fn search_notes(
        &self,
        query: impl Into<String>,
        trash_only: bool,
        limit: usize,
    ) -> Result<Vec<SearchHit>, DbError> {
        self.search_notes_for_session(query, trash_only, Vec::new(), Vec::new(), limit)
    }

    pub fn search_notes_for_session(
        &self,
        query: impl Into<String>,
        trash_only: bool,
        unlocked_notes: Vec<i64>,
        unlocked_folders: Vec<i64>,
        limit: usize,
    ) -> Result<Vec<SearchHit>, DbError> {
        let query = query.into();
        self.call(|reply| DbCommand::SearchNotes {
            query,
            trash_only,
            unlocked_notes,
            unlocked_folders,
            limit,
            reply,
        })
    }

    pub fn create_folder(
        &self,
        name: impl Into<String>,
        color_hex: Option<String>,
    ) -> Result<Folder, DbError> {
        let name = name.into();
        self.call(|reply| DbCommand::CreateFolder {
            name,
            color_hex,
            reply,
        })
    }

    pub fn rename_folder(&self, folder_id: i64, new_name: impl Into<String>) -> Result<(), DbError> {
        let new_name = new_name.into();
        self.call(|reply| DbCommand::RenameFolder {
            folder_id,
            new_name,
            reply,
        })
    }

    pub fn delete_folder(&self, folder_id: i64) -> Result<(), DbError> {
        self.call(|reply| DbCommand::DeleteFolder { folder_id, reply })
    }

    pub fn set_folder_trashed(&self, folder_id: i64, trashed: bool) -> Result<(), DbError> {
        self.call(|reply| DbCommand::SetFolderTrashed {
            folder_id,
            trashed,
            reply,
        })
    }

    pub fn list_folders(&self) -> Result<Vec<Folder>, DbError> {
        self.call(|reply| DbCommand::ListFolders { reply })
    }

    pub fn list_trashed_folders(&self) -> Result<Vec<Folder>, DbError> {
        self.call(|reply| DbCommand::ListTrashedFolders { reply })
    }

    pub fn add_tag_to_note(&self, note_id: i64, tag_name: impl Into<String>) -> Result<Tag, DbError> {
        let tag_name = tag_name.into();
        self.call(|reply| DbCommand::AddTagToNote {
            note_id,
            tag_name,
            reply,
        })
    }

    pub fn remove_tag_from_note(&self, note_id: i64, tag_id: i64) -> Result<(), DbError> {
        self.call(|reply| DbCommand::RemoveTagFromNote {
            note_id,
            tag_id,
            reply,
        })
    }

    pub fn list_tags(&self) -> Result<Vec<Tag>, DbError> {
        self.call(|reply| DbCommand::ListTags { reply })
    }

    pub fn delete_tag(&self, tag_id: i64) -> Result<(), DbError> {
        self.call(|reply| DbCommand::DeleteTag { tag_id, reply })
    }

    pub fn list_tags_for_note(&self, note_id: i64) -> Result<Vec<Tag>, DbError> {
        self.call(|reply| DbCommand::ListTagsForNote { note_id, reply })
    }

    pub fn get_setting(&self, key: impl Into<String>) -> Result<Option<String>, DbError> {
        let key = key.into();
        self.call(|reply| DbCommand::GetSetting { key, reply })
    }

    pub fn set_setting(&self, key: impl Into<String>, value: impl Into<String>) -> Result<(), DbError> {
        let key = key.into();
        let value = value.into();
        self.call(|reply| DbCommand::SetSetting { key, value, reply })
    }

    pub fn backup_interval_if_dirty(&self, policy: BackupPolicy) -> Result<Option<PathBuf>, DbError> {
        self.call(|reply| DbCommand::BackupInterval {
            only_if_dirty: true,
            policy,
            reply,
        })
    }

    pub fn backup_interval_now(&self, policy: BackupPolicy) -> Result<Option<PathBuf>, DbError> {
        self.call(|reply| DbCommand::BackupInterval {
            only_if_dirty: false,
            policy,
            reply,
        })
    }

    pub fn backup_daily(&self, policy: BackupPolicy) -> Result<PathBuf, DbError> {
        self.call(|reply| DbCommand::BackupDaily { policy, reply })
    }

    pub fn list_backups(&self, backup_dir: Option<PathBuf>) -> Result<Vec<BackupEntry>, DbError> {
        self.call(|reply| DbCommand::ListBackups { backup_dir, reply })
    }

    pub fn restore_from_backup(&self, backup_path: impl Into<PathBuf>) -> Result<PathBuf, DbError> {
        let backup_path = backup_path.into();
        self.call(|reply| DbCommand::RestoreFromBackup { backup_path, reply })
    }

    pub fn write_generation(&self) -> Result<u64, DbError> {
        self.call(|reply| DbCommand::WriteGeneration { reply })
    }

    pub fn create_note_revision(
        &self,
        note_id: i64,
        summary: impl Into<String>,
        is_manual: bool,
    ) -> Result<NoteRevision, DbError> {
        let summary = summary.into();
        self.call(|reply| DbCommand::CreateNoteRevision {
            note_id,
            summary,
            is_manual,
            reply,
        })
    }

    pub fn list_note_revisions(&self, note_id: i64) -> Result<Vec<NoteRevision>, DbError> {
        self.call(|reply| DbCommand::ListNoteRevisions { note_id, reply })
    }

    pub fn restore_note_revision(&self, revision_id: i64) -> Result<Note, DbError> {
        self.call(|reply| DbCommand::RestoreNoteRevision { revision_id, reply })
    }

    pub fn delete_note_revision(&self, revision_id: i64) -> Result<(), DbError> {
        self.call(|reply| DbCommand::DeleteNoteRevision { revision_id, reply })
    }

    pub fn prune_auto_note_revisions(&self, note_id: i64) -> Result<usize, DbError> {
        self.call(|reply| DbCommand::PruneAutoNoteRevisions { note_id, reply })
    }

    pub fn create_folder_revision(
        &self,
        folder_id: i64,
        summary: impl Into<String>,
        is_manual: bool,
    ) -> Result<FolderRevision, DbError> {
        let summary = summary.into();
        self.call(|reply| DbCommand::CreateFolderRevision {
            folder_id,
            summary,
            is_manual,
            reply,
        })
    }

    pub fn list_folder_revisions(
        &self,
        folder_id: Option<i64>,
    ) -> Result<Vec<FolderRevision>, DbError> {
        self.call(|reply| DbCommand::ListFolderRevisions { folder_id, reply })
    }

    pub fn restore_folder_revision(&self, revision_id: i64) -> Result<Folder, DbError> {
        self.call(|reply| DbCommand::RestoreFolderRevision { revision_id, reply })
    }

    pub fn shutdown(&self) -> Result<(), DbError> {
        self.call(|reply| DbCommand::Shutdown { reply })
    }
}
