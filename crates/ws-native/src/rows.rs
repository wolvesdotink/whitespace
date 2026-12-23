//! The rows of a device's conversations: a file for each, as the client core
//! sealed it, in a folder for each device key beside the vault's files.
//!
//! A write of several rows is one step. It puts the new bytes beside the old
//! ones, then the list of what changes, whose rename is the moment the write
//! counts, and then moves the files. Whoever comes next carries out a list
//! that is still there.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use ws_ffi::ErrorCode;

use crate::{Result, failed, sync_folder, with_vault};

/// The list of a write that counts. No name of a row holds a tilde.
const LIST: &str = "~~list";

/// The row that says whether another write came in between.
const HEAD: &str = "head";

/// The folder of the rows of `device`, once an interrupted write is carried out.
fn folder(device: &str) -> Result<PathBuf> {
    if device.is_empty() || !device.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(ErrorCode::InvalidInput.into());
    }
    let vault = with_vault(|vault| Ok(vault.folder.clone()))?;
    let all = vault.join("messages");
    let folder = all.join(device);
    if !folder.exists() {
        fs::create_dir_all(&folder).map_err(failed)?;
        sync_folder(&all)?;
        sync_folder(&vault)?;
    }
    carry_out(&folder)?;
    Ok(folder)
}

fn there<T>(result: io::Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
    }
}

fn carry_out(folder: &Path) -> Result<()> {
    let list = folder.join(LIST);
    let Some(changes) = there(fs::read_to_string(&list))? else {
        return Ok(());
    };
    for line in changes.lines() {
        if let Some(name) = line.strip_prefix('-') {
            there(fs::remove_file(folder.join(name)))?;
        } else {
            there(fs::rename(
                folder.join(format!("~{line}")),
                folder.join(line),
            ))?;
        }
    }
    sync_folder(folder)?;
    fs::remove_file(list).map_err(failed)?;
    sync_folder(folder)
}

fn put(path: &Path, content: &[u8]) -> Result<()> {
    File::create(path)
        .and_then(|mut file| file.write_all(content).and_then(|()| file.sync_all()))
        .map_err(failed)
}

/// The names of all rows of `device`.
#[uniffi::export]
pub fn row_names(device: &str) -> Result<Vec<String>> {
    let entries = fs::read_dir(folder(device)?).map_err(failed)?;
    let names = entries.map(|entry| Ok(entry?.file_name().into_string().unwrap_or_default()));
    let names = names.collect::<io::Result<Vec<_>>>().map_err(failed)?;
    Ok(names
        .into_iter()
        .filter(|name| !name.starts_with('~'))
        .collect())
}

/// The row `name` of `device`, or `None` if there is none.
#[uniffi::export]
pub fn read_row(device: &str, name: &str) -> Result<Option<Vec<u8>>> {
    there(fs::read(folder(device)?.join(name)))
}

/// If the row `head` of `device` is still `expected`, writes `values` under `names`, each
/// at the same place, or deletes the row for `None`: all of it, also through a
/// crash. Else it changes nothing and returns `false`.
#[uniffi::export]
pub fn write_rows(
    device: &str,
    expected: Option<Vec<u8>>,
    names: Vec<String>,
    values: Vec<Option<Vec<u8>>>,
) -> Result<bool> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    if names
        .iter()
        .any(|name| name.starts_with('-') || !name.chars().all(plain))
    {
        return Err(ErrorCode::InvalidInput.into());
    }
    let folder = folder(device)?;
    if there(fs::read(folder.join(HEAD)))? != expected {
        return Ok(false);
    }
    let mut list = String::new();
    for (name, value) in names.iter().zip(values) {
        if let Some(value) = value {
            put(&folder.join(format!("~{name}")), &value)?;
        } else {
            list.push('-');
        }
        list.push_str(name);
        list.push('\n');
    }
    let next = folder.join("~~next");
    put(&next, list.as_bytes())?;
    sync_folder(&folder)?;
    fs::rename(next, folder.join(LIST)).map_err(failed)?;
    sync_folder(&folder)?;
    carry_out(&folder)?;
    Ok(true)
}

/// Deletes the rows of every device. All are gone with the renaming of their
/// folder, so an end in between leaves no part of them to open.
#[uniffi::export]
pub fn erase_rows() -> Result<()> {
    with_vault(|vault| {
        let gone = vault.folder.join("messages-erased");
        there(fs::remove_dir_all(&gone))?;
        there(fs::rename(vault.folder.join("messages"), &gone))?;
        sync_folder(&vault.folder)?;
        there(fs::remove_dir_all(gone))?;
        sync_folder(&vault.folder)
    })
}
