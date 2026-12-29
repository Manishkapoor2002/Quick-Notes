use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use notes_core::BackupPolicy;
use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};

use crate::error::DbError;
use crate::migrations::{CURRENT_SCHEMA_VERSION, ensure_private_dir, set_private_file_perms};

/// Backup tier classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupTier {
    Interval,
    Daily,
    Weekly,
}

/// Metadata for an existing verified backup file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub tier: BackupTier,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified_unix: i64,
}

/// Generates a unique destination path inside `dir` so rapid consecutive backups never collide.
fn unique_partial_path(dir: &Path, prefix: &str, timestamp: &str) -> PathBuf {
    let base = dir.join(format!("{prefix}-{timestamp}.db.partial"));
    if !base.exists() && !dir.join(format!("{prefix}-{timestamp}.db")).exists() {
        return base;
    }
    let mut seq = 1u32;
    loop {
        let candidate = dir.join(format!("{prefix}-{timestamp}-{seq}.db.partial"));
        let final_candidate = dir.join(format!("{prefix}-{timestamp}-{seq}.db"));
        if !candidate.exists() && !final_candidate.exists() {
            return candidate;
        }
        seq += 1;
    }
}

/// Opens a backup SQLite file read-only and verifies integrity, foreign keys,
/// schema `user_version`, and optionally that `COUNT(*) FROM notes` matches `expected_note_count`.
pub fn verify_backup_file(
    path: &Path,
    expected_note_count: Option<i64>,
) -> Result<u32, DbError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    #[cfg(feature = "encryption")]
    {
        crate::crypto::apply_db_key(&conn)?;
    }

    let integrity: String = conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0))?;
    if integrity.to_lowercase() != "ok" {
        return Err(DbError::IntegrityCheckFailed(integrity));
    }

    let mut fk_stmt = conn.prepare("PRAGMA foreign_key_check;")?;
    let fk_violations = fk_stmt.query_map([], |_| Ok(()))?.count();
    if fk_violations > 0 {
        return Err(DbError::ForeignKeyCheckFailed(fk_violations));
    }

    let user_version: u32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
    if user_version == 0 || user_version > CURRENT_SCHEMA_VERSION {
        return Err(DbError::UnsupportedSchemaVersion(user_version));
    }

    if let Some(expected) = expected_note_count {
        let actual: i64 = conn.query_row("SELECT COUNT(*) FROM notes;", [], |r| r.get(0))?;
        if actual != expected {
            return Err(DbError::RowCountMismatch { expected, actual });
        }
    }

    Ok(user_version)
}

/// Reads a read-only summary `(note_count, folder_count, note_titles_with_lock_flag)`
/// from an uncompressed `.db` backup file. Locked notes/folders have their titles masked.
pub fn inspect_backup_summary(path: &Path) -> Result<(i64, i64, Vec<(String, bool)>), DbError> {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".gz"))
    {
        return Err(DbError::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "Compressed backup preview not supported inline",
        )));
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    #[cfg(feature = "encryption")]
    {
        crate::crypto::apply_db_key(&conn)?;
    }

    let note_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM notes WHERE is_trashed = 0;", [], |r| r.get(0))?;
    let folder_count: i64 = conn.query_row("SELECT COUNT(*) FROM folders;", [], |r| r.get(0))?;

    let mut stmt = conn.prepare(
        "SELECT
            CASE WHEN n.is_locked = 1 OR EXISTS(SELECT 1 FROM folders f WHERE f.id = n.folder_id AND f.is_locked = 1)
                 THEN 'Private Note (Locked)'
                 WHEN TRIM(n.title) = '' THEN 'Untitled Note'
                 ELSE n.title END,
            (n.is_locked = 1 OR EXISTS(SELECT 1 FROM folders f WHERE f.id = n.folder_id AND f.is_locked = 1)) AS eff_locked
         FROM notes n
         WHERE n.is_trashed = 0
         ORDER BY n.updated_at DESC
         LIMIT 50",
    )?;
    let titles = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0)))?
        .collect::<Result<Vec<_>, _>>()?;

    Ok((note_count, folder_count, titles))
}

/// Tier 1: Hot online backup using `rusqlite::backup::Backup` (100 pages/step).
pub fn run_interval_backup(conn: &Connection, backup_root: &Path) -> Result<PathBuf, DbError> {
    let interval_dir = backup_root.join("interval");
    ensure_private_dir(&interval_dir)?;

    let ts = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let partial_path = unique_partial_path(&interval_dir, "quicknotes", &ts);
    let final_path = partial_path.with_extension(""); // strips .partial -> .db

    let live_count: i64 = conn.query_row("SELECT COUNT(*) FROM notes;", [], |r| r.get(0))?;

    {
        let mut dst = Connection::open(&partial_path)?;
        #[cfg(feature = "encryption")]
        {
            crate::crypto::apply_db_key(&dst)?;
        }
        let backup = Backup::new(conn, &mut dst)?;
        backup.run_to_completion(100, Duration::from_millis(5), None)?;
    }

    if let Err(err) = verify_backup_file(&partial_path, Some(live_count)) {
        let _ = fs::remove_file(&partial_path);
        return Err(err);
    }

    set_private_file_perms(&partial_path)?;
    fs::rename(&partial_path, &final_path)?;
    set_private_file_perms(&final_path)?;

    Ok(final_path)
}

/// Tier 2: Compacted `VACUUM INTO` daily snapshot + optional gzip + WAL truncate checkpoint.
pub fn run_daily_snapshot(
    conn: &Connection,
    backup_root: &Path,
    compress_gzip: bool,
) -> Result<PathBuf, DbError> {
    let daily_dir = backup_root.join("daily");
    ensure_private_dir(&daily_dir)?;

    let ts = Utc::now().format("%Y%m%d").to_string();
    let partial_path = unique_partial_path(&daily_dir, "quicknotes", &ts);
    let db_final_path = partial_path.with_extension("");

    let live_count: i64 = conn.query_row("SELECT COUNT(*) FROM notes;", [], |r| r.get(0))?;

    #[cfg(feature = "encryption")]
    {
        let mut dst = Connection::open(&partial_path)?;
        crate::crypto::apply_db_key(&dst)?;
        {
            let backup = Backup::new(conn, &mut dst)?;
            backup.run_to_completion(100, Duration::from_millis(5), None)?;
        }
        let uv: u32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
        dst.pragma_update(None, "user_version", uv)?;
    }
    #[cfg(not(feature = "encryption"))]
    conn.execute("VACUUM INTO ?1", [partial_path.to_string_lossy().as_ref()])?;

    if let Err(err) = verify_backup_file(&partial_path, Some(live_count)) {
        let _ = fs::remove_file(&partial_path);
        return Err(err);
    }

    set_private_file_perms(&partial_path)?;
    fs::rename(&partial_path, &db_final_path)?;
    set_private_file_perms(&db_final_path)?;

    let result_path = if compress_gzip {
        let gz_partial = daily_dir.join(format!(
            "{}.gz.partial",
            db_final_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        ));
        let gz_final = daily_dir.join(format!(
            "{}.gz",
            db_final_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        ));

        let mut src = File::open(&db_final_path)?;
        let dst = File::create(&gz_partial)?;
        let mut encoder = GzEncoder::new(dst, Compression::default());
        io::copy(&mut src, &mut encoder)?;
        encoder.finish()?;
        set_private_file_perms(&gz_partial)?;
        fs::rename(&gz_partial, &gz_final)?;
        set_private_file_perms(&gz_final)?;
        fs::remove_file(&db_final_path)?;
        gz_final
    } else {
        db_final_path
    };

    // Keep WAL bounded during idle snapshot window.
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");

    Ok(result_path)
}

fn collect_sorted_backups(dir: &Path, tier: BackupTier) -> Result<Vec<BackupEntry>, DbError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !(name.ends_with(".db") || name.ends_with(".db.gz")) {
            continue;
        }
        let meta = item.metadata()?;
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        entries.push(BackupEntry {
            tier,
            path,
            size_bytes: meta.len(),
            modified_unix,
        });
    }
    // Newest first (by modified time, then filename descending)
    entries.sort_by(|a, b| {
        b.modified_unix
            .cmp(&a.modified_unix)
            .then_with(|| b.path.cmp(&a.path))
    });
    Ok(entries)
}

/// Prunes older backups according to GFS retention counts.
pub fn prune_gfs(backup_root: &Path, policy: &BackupPolicy) -> Result<(), DbError> {
    let tiers = [
        (backup_root.join("interval"), BackupTier::Interval, policy.keep_interval),
        (backup_root.join("daily"), BackupTier::Daily, policy.keep_daily),
        (backup_root.join("weekly"), BackupTier::Weekly, policy.keep_weekly),
    ];

    for (dir, tier, keep) in tiers {
        let entries = collect_sorted_backups(&dir, tier)?;
        for stale in entries.into_iter().skip(keep) {
            let _ = fs::remove_file(stale.path);
        }
    }
    Ok(())
}

/// Lists all verified backup files across `interval`, `daily`, and `weekly`.
pub fn list_backups(backup_root: &Path) -> Result<Vec<BackupEntry>, DbError> {
    let mut all = Vec::new();
    all.extend(collect_sorted_backups(
        &backup_root.join("interval"),
        BackupTier::Interval,
    )?);
    all.extend(collect_sorted_backups(
        &backup_root.join("daily"),
        BackupTier::Daily,
    )?);
    all.extend(collect_sorted_backups(
        &backup_root.join("weekly"),
        BackupTier::Weekly,
    )?);
    all.sort_by(|a, b| {
        b.modified_unix
            .cmp(&a.modified_unix)
            .then_with(|| b.path.cmp(&a.path))
    });
    Ok(all)
}

const MAX_RESTORE_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB

/// Prepares a plain SQLite file from `backup_path` (decompressing `.db.gz` if needed)
/// into `scratch_dir` with a bounded size limit and verifies it read-only before touching
/// the live database.
pub fn verify_restore_candidate(
    backup_path: &Path,
    scratch_dir: &Path,
) -> Result<(PathBuf, Option<PathBuf>), DbError> {
    use std::io::Read;

    ensure_private_dir(scratch_dir)?;
    let is_gz = backup_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".gz"));

    let temp_db = scratch_dir.join(format!(
        "restore-candidate-{}.db",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));

    let copy_res: Result<(), DbError> = (|| {
        let src = File::open(backup_path)?;
        let mut dst = File::create(&temp_db)?;
        let copied = if is_gz {
            let mut decoder = GzDecoder::new(src).take(MAX_RESTORE_BYTES + 1);
            io::copy(&mut decoder, &mut dst)?
        } else {
            let mut reader = src.take(MAX_RESTORE_BYTES + 1);
            io::copy(&mut reader, &mut dst)?
        };
        if copied > MAX_RESTORE_BYTES {
            return Err(DbError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "backup exceeds maximum allowed size",
            )));
        }
        set_private_file_perms(&temp_db)?;
        verify_backup_file(&temp_db, None)?;
        Ok(())
    })();

    if let Err(err) = copy_res {
        let _ = fs::remove_file(&temp_db);
        return Err(err);
    }

    Ok((temp_db.clone(), Some(temp_db)))
}

/// Rolls back `db_path` (and sidecars) from `safety_dir` if a restore fails after moving live files.
pub fn rollback_database_files_from_safety_dir(
    db_path: &Path,
    safety_dir: &Path,
) -> Result<(), DbError> {
    let data_dir = db_path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "db_path has no parent"))?;
    let db_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("notes.db");

    if !safety_dir.join(db_name).is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Missing archived database").into());
    }
    for suffix in ["", "-wal", "-shm", "-journal", ".restore.partial"] {
        let live = data_dir.join(format!("{db_name}{suffix}"));
        if live.exists() {
            fs::remove_file(&live)?;
        }
    }

    for suffix in ["", "-wal", "-shm", "-journal"] {
        let archived = safety_dir.join(format!("{db_name}{suffix}"));
        if archived.exists() {
            let live = data_dir.join(format!("{db_name}{suffix}"));
            fs::rename(&archived, &live)?;
        }
    }
    Ok(())
}

// Until every rename succeeds there is no replacement database to remove.
// Undo only completed moves, leaving the rest of the live files untouched.
fn archive_files(
    data: &Path,
    safety: &Path,
    name: &str,
    mut move_file: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), DbError> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let src = data.join(format!("{name}{suffix}"));
        let dst = safety.join(format!("{name}{suffix}"));
        match move_file(&src, &dst) {
            Ok(()) => moved.push((src, dst)),
            Err(e) if !suffix.is_empty() && e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                for (original, archived) in moved.into_iter().rev() {
                    fs::rename(archived, original)
                        .map_err(|err| DbError::RollbackFailed(safety.into(), err.to_string()))?;
                }
                return Err(e.into());
            }
        }
    }
    Ok(())
}

/// Executes Steps 3 & 4 of the WAL-Safe Restore Protocol (after the DB connection is closed):
/// moves `notes.db`, `-wal`, `-shm`, `-journal` into `pre-restore-<timestamp>/` and
/// atomically copies the verified backup into `db_path` with `0600` permissions.
pub fn replace_database_files_wal_safe(
    db_path: &Path,
    verified_backup_db: &Path,
) -> Result<PathBuf, DbError> {
    let data_dir = db_path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "db_path has no parent"))?;
    ensure_private_dir(data_dir)?;

    let ts = Utc::now().format("%Y%m%d-%H%M%S-%6f").to_string();
    let safety_dir = data_dir.join(format!("pre-restore-{ts}-{}", std::process::id()));
    ensure_private_dir(&safety_dir)?;

    let db_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("notes.db");

    archive_files(data_dir, &safety_dir, db_name, |src, dst| {
        fs::rename(src, dst)
    })?;

    let tmp_target = data_dir.join(format!("{db_name}.restore.partial"));
    let copy_res: Result<(), DbError> = (|| {
        fs::copy(verified_backup_db, &tmp_target)?;
        set_private_file_perms(&tmp_target)?;
        fs::rename(&tmp_target, db_path)?;
        set_private_file_perms(db_path)?;
        Ok(())
    })();
    if let Err(err) = copy_res {
        let _ = fs::remove_file(&tmp_target);
        rollback_database_files_from_safety_dir(db_path, &safety_dir)
            .map_err(|e| DbError::RollbackFailed(safety_dir, e.to_string()))?;
        return Err(err);
    }

    Ok(safety_dir)
}

#[test]
fn archive_failure_preserves_every_original_file() {
    for fail_at in 0..4 {
        let data = tempfile::tempdir().unwrap();
        let safety = tempfile::tempdir_in(data.path()).unwrap();
        let files = [
            "notes.db",
            "notes.db-wal",
            "notes.db-shm",
            "notes.db-journal",
        ];
        for file in files {
            fs::write(data.path().join(file), file).unwrap();
        }
        let result = archive_files(data.path(), safety.path(), "notes.db", |src, dst| {
            if src.ends_with(files[fail_at]) {
                Err(io::Error::other("simulated rename failure"))
            } else {
                fs::rename(src, dst)
            }
        });
        assert!(result.is_err());
        for file in files {
            assert_eq!(fs::read_to_string(data.path().join(file)).unwrap(), file);
        }
    }
}
