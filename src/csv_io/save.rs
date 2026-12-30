//! 安全な保存。同じフォルダーの一時ファイルに書き込んでから置き換えるため、
//! 途中で失敗しても元のファイルは壊れない。

use super::encoding::{encode, find_unencodable};
use super::parse::serialize;
use super::{LineEnding, Table, TextEncoding};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// 表を指定の形式で `path` に保存する。エラーは画面表示用の日本語メッセージで返す。
///
/// 指定の文字コードで表現できない文字がある場合は、その位置（行・列）を示して保存を中止する。
pub fn save(
    path: &Path,
    table: &Table,
    delimiter: u8,
    encoding: TextEncoding,
    line_ending: LineEnding,
) -> Result<(), String> {
    let text = serialize(table, delimiter, line_ending)?;
    let bytes = encode(&text, encoding).map_err(|ch| {
        let place = match find_unencodable(table, encoding) {
            Some((None, c, _)) => format!("見出し「{}」", table.headers[c]),
            Some((Some(r), c, _)) => format!("{} 行目「{}」列", r + 1, table.headers[c]),
            None => "データ内".to_owned(),
        };
        format!(
            "{}で表現できない文字「{ch}」（U+{:04X}）が{place}にあるため保存を中止しました。保存文字コードをUTF-8に変更してください。",
            encoding.label(),
            ch as u32
        )
    })?;
    write_atomic(path, &bytes).map_err(|e| format!("保存失敗（元のファイルは変更されていません）: {e}"))
}

/// `bytes` を `path` に安全に書き込む（[`write_atomic_with`] の簡易版）。
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_with(path, |f| f.write_all(bytes))
}

/// 同じフォルダーの一時ファイルに `write` で書き込み、ディスクへ確実に書き出してから
/// `path` へ名前を変えて置き換える。失敗した場合は一時ファイルを削除し、元のファイルはそのまま残る。
/// 一時ファイル自体を作れなかった場合（同名ファイルがある等）は、他人のファイルを消さないよう削除しない。
fn write_atomic_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    write_atomic_to(path, &temp_path_for(path)?, write)
}

/// [`write_atomic_with`] の本体。一時ファイルのパスを外から指定できるようにしてテストしやすくしている。
fn write_atomic_to(path: &Path, tmp: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(tmp)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

/// `path` と同じフォルダーに置く一時ファイル名（`.元の名前.プロセスID-時刻.tmp`）を作る。
/// 同じフォルダーにすることで、置き換え（rename）が同一ドライブ内で行われる。
fn temp_path_for(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ファイル名がありません"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp_name = format!(".{}.{}-{nonce}.tmp", name.to_string_lossy(), std::process::id());
    Ok(match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv_io::test_util::{table, temp_dir};

    #[test]
    fn refuses_unencodable_shift_jis_and_keeps_file() {
        assert_eq!(encode("ok😀", TextEncoding::ShiftJis), Err('😀'));
        let dir = temp_dir("sjis");
        let path = dir.join("data.csv");
        std::fs::write(&path, b"original").unwrap();
        let t = table(&[&["名前"], &["東京"], &["笑顔😀"]]);
        let err = save(&path, &t, b',', TextEncoding::ShiftJis, LineEnding::Crlf).unwrap_err();
        assert!(err.contains("2 行目"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_write_keeps_original_and_cleans_temp() {
        let dir = temp_dir("atomic");
        let path = dir.join("data.csv");
        std::fs::write(&path, b"original bytes").unwrap();
        let err = write_atomic_with(&path, |f| {
            f.write_all(b"partial")?;
            Err(io::Error::other("disk full"))
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn colliding_temp_file_is_not_deleted() {
        let dir = temp_dir("collide");
        let path = dir.join("data.csv");
        let tmp = dir.join("taken.tmp");
        std::fs::write(&path, b"original").unwrap();
        std::fs::write(&tmp, b"someone else's").unwrap();
        assert!(write_atomic_to(&path, &tmp, |f| f.write_all(b"new")).is_err());
        assert_eq!(std::fs::read(&tmp).unwrap(), b"someone else's");
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_replace_keeps_original() {
        let dir = temp_dir("replace");
        let target = dir.join("locked");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("inner.txt"), b"keep").unwrap();
        assert!(write_atomic(&target, b"new").is_err());
        assert_eq!(std::fs::read(target.join("inner.txt")).unwrap(), b"keep");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
