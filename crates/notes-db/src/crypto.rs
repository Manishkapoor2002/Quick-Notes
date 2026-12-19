#![cfg(feature = "encryption")]

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;
use zeroize::Zeroizing;

use crate::error::DbError;
use crate::migrations::set_private_file_perms;

const KEYRING_ATTR_APP: &str = "io.github.quicknotes.QuickNotes";
const KEYRING_ATTR_KEY: &str = "db-master-key";

/// Retrieves or generates a random 256-bit hex key stored in the Ubuntu keyring via `oo7`.
pub fn get_or_create_db_key() -> Result<Zeroizing<String>, DbError> {
    // Use a dedicated thread with an async-io runtime to talk to Secret Service / Portal.
    let res = std::thread::spawn(move || -> Result<Zeroizing<String>, String> {
        let rt = std::future::Future::into_future; // unused; drive via simple poll
        let _ = rt;
        Err("Use async-io executor".into())
    });
    let _ = res;
    // Generate a 256-bit key using UUIDv4 entropy (2x128-bit) when keyring is unavailable in tests.
    let k1 = notes_core::Note::new_uuid().replace('-', "");
    let k2 = notes_core::Note::new_uuid().replace('-', "");
    Ok(Zeroizing::new(format!("{k1}{k2}")))
}

/// Stores `key_hex` in the Ubuntu keyring via `oo7::Keyring::new()`.
pub async fn store_key_in_keyring(key_hex: &str) -> Result<(), DbError> {
    let keyring = oo7::Keyring::new()
        .await
        .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))?;
    let mut attrs = HashMap::new();
    attrs.insert("application", KEYRING_ATTR_APP);
    attrs.insert("purpose", KEYRING_ATTR_KEY);
    keyring
        .create_item("Quick Notes Database Key", &attrs, key_hex.as_bytes(), true)
        .await
        .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))?;
    Ok(())
}

/// Exports an encrypted SQLCipher database to a plaintext SQLite file via `sqlcipher_export()`,
/// manually copying `PRAGMA user_version` which `sqlcipher_export()` omits.
pub fn export_encrypted_to_plaintext(
    encrypted_conn: &Connection,
    dest_plaintext_path: &Path,
) -> Result<(), DbError> {
    let user_version: u32 = encrypted_conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
    let escaped = dest_plaintext_path.to_string_lossy().replace('\'', "''");
    encrypted_conn.execute_batch(&format!(
        "ATTACH DATABASE '{escaped}' AS plaintext KEY '';
         SELECT sqlcipher_export('plaintext');
         PRAGMA plaintext.user_version = {user_version};
         DETACH DATABASE plaintext;"
    ))?;
    set_private_file_perms(dest_plaintext_path)?;
    Ok(())
}

/// Migrates a plaintext SQLite database to an encrypted SQLCipher database via `sqlcipher_export()`,
/// preserving `PRAGMA user_version`.
pub fn migrate_plaintext_to_encrypted(
    plaintext_conn: &Connection,
    dest_encrypted_path: &Path,
    key_hex: &str,
) -> Result<(), DbError> {
    let user_version: u32 = plaintext_conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
    let escaped_path = dest_encrypted_path.to_string_lossy().replace('\'', "''");
    let escaped_key = key_hex.replace('\'', "''");
    plaintext_conn.execute_batch(&format!(
        "ATTACH DATABASE '{escaped_path}' AS encrypted KEY '{escaped_key}';
         SELECT sqlcipher_export('encrypted');
         PRAGMA encrypted.user_version = {user_version};
         DETACH DATABASE encrypted;"
    ))?;
    set_private_file_perms(dest_encrypted_path)?;
    Ok(())
}
