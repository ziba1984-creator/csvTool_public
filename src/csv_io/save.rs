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
/// Unix では、置き換える元のファイルの所有者・グループとパーミッションを引き継ぐ
/// （引き継げない場合は保存を中止する）。
/// 一時ファイル自体を作れなかった場合（同名ファイルがある等）は、他人のファイルを消さないよう削除しない。
fn write_atomic_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    write_atomic_to(path, &temp_path_for(path)?, write)
}

/// [`write_atomic_with`] の本体。一時ファイルのパスを外から指定できるようにしてテストしやすくしている。
fn write_atomic_to(path: &Path, tmp: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(tmp)?;
    let result = (|| {
        // 内容を書く前に設定し、他のユーザーに一時的にでも読まれないようにする。
        #[cfg(unix)]
        if let Ok(meta) = std::fs::metadata(path) {
            copy_owner(&file, &meta)?;
            file.set_permissions(meta.permissions())?;
        }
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

/// 一時ファイルの所有者・グループを元のファイルに合わせる。
/// 合わせられない場合（権限不足など）は、アクセスできる人が変わらないよう保存を中止する。
/// chown は setuid/setgid ビットを消すことがあるため、パーミッションより先に行う。
#[cfg(unix)]
fn copy_owner(file: &File, original: &std::fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let current = file.metadata()?;
    let uid = (current.uid() != original.uid()).then(|| original.uid());
    let gid = (current.gid() != original.gid()).then(|| original.gid());
    if uid.is_none() && gid.is_none() {
        return Ok(());
    }
    std::os::unix::fs::fchown(file, uid, gid).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "元のファイルの所有者・グループ（uid {} / gid {}）を引き継げません: {e}",
                original.uid(),
                original.gid()
            ),
        )
    })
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

    #[cfg(unix)]
    #[test]
    fn overwrite_keeps_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("perm");
        let path = dir.join("data.csv");
        std::fs::write(&path, b"original").unwrap();
        for mode in [0o600, 0o664] {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            write_atomic(&path, b"new").unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, mode);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 元のファイルのグループ（補助グループ）を上書き後も引き継ぐ。補助グループがない環境では確認を省く。
    #[cfg(unix)]
    #[test]
    fn overwrite_keeps_group() {
        use std::os::unix::fs::MetadataExt;
        let dir = temp_dir("group");
        let path = dir.join("data.csv");
        std::fs::write(&path, b"original").unwrap();
        let own = std::fs::metadata(&path).unwrap().gid();
        let groups = std::process::Command::new("id").arg("-G").output().unwrap().stdout;
        let other = String::from_utf8_lossy(&groups)
            .split_whitespace()
            .filter_map(|g| g.parse::<u32>().ok())
            .find(|&g| g != own);
        if let Some(gid) = other {
            std::os::unix::fs::chown(&path, None, Some(gid)).unwrap();
            write_atomic(&path, b"new").unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().gid(), gid);
            assert_eq!(std::fs::read(&path).unwrap(), b"new");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 所有者を引き継げない場合（root 所有のファイルを一般ユーザーが保存）はエラーにする。
    #[cfg(unix)]
    #[test]
    fn unchangeable_owner_is_an_error() {
        use std::os::unix::fs::MetadataExt;
        let root = std::fs::metadata("/").unwrap();
        let dir = temp_dir("owner");
        let file = File::create(dir.join("tmp")).unwrap();
        let me = file.metadata().unwrap();
        if me.uid() != 0 && (root.uid(), root.gid()) != (me.uid(), me.gid()) {
            let err = copy_owner(&file, &root).unwrap_err();
            assert!(err.to_string().contains("引き継げません"), "{err}");
        }
        drop(file);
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
