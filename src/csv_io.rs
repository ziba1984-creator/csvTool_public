//! CSV ファイルの入出力。文字コード判定、区切り文字・改行コード判定、解析、安全な保存を担当する。
//!
//! | ファイル | 担当 |
//! |---|---|
//! | `table.rs`    | 表データ [`Table`] |
//! | `encoding.rs` | 文字コードの判定・変換（UTF-8 / UTF-8 BOM / Shift_JIS） |
//! | `format.rs`   | 区切り文字・改行コードの判定と表示名 |
//! | `parse.rs`    | CSV テキスト ⇔ [`Table`] の変換 |
//! | `save.rs`     | 一時ファイル経由の安全な保存 |
//!
//! 外部（`app` や `document`）からは、このファイルで `pub use` しているものだけを使う。

mod encoding;
mod format;
mod parse;
mod save;
mod table;

pub use encoding::TextEncoding;
pub use format::{LineEnding, delimiter_label};
pub use save::save;
pub use table::Table;

use std::path::Path;

/// ファイルを読み込んだ結果。保存時に同じ形式で書き戻すため、判定した形式も保持する。
pub struct Loaded {
    pub table: Table,
    pub encoding: TextEncoding,
    pub delimiter: u8,
    pub line_ending: LineEnding,
    /// 不正なバイト列を置換文字（U+FFFD）に置き換えて読み込んだ場合は true。
    pub lossy: bool,
}

/// ファイルを読み込み、文字コード・区切り文字・改行コードを自動判定して表に変換する。
/// 別スレッドから呼ばれる。エラーは画面表示用の日本語メッセージで返す。
pub fn load(path: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("読み込み失敗: {e}"))?;
    let encoding::Decoded { text, encoding, lossy } = encoding::decode(&bytes);
    // 大きなファイルでメモリを二重に持たないよう、元のバイト列はすぐ解放する。
    drop(bytes);
    let delimiter = format::detect_delimiter(&text);
    let line_ending = format::detect_line_ending(&text);
    let table = parse::parse(&text, delimiter).map_err(|e| format!("CSV解析失敗: {e}"))?;
    Ok(Loaded { table, encoding, delimiter, line_ending, lossy })
}

/// テスト用の補助関数。
#[cfg(test)]
pub(crate) mod test_util {
    use super::Table;
    use std::path::PathBuf;

    /// テストごとに空の一時ディレクトリを作る。`tag` でテスト同士の衝突を避ける。
    pub fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("csvtool-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 文字列の2次元配列から表を作る。1行目が見出し。
    pub fn table(rows: &[&[&str]]) -> Table {
        let mut it = rows.iter().map(|r| r.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        Table { headers: it.next().unwrap(), rows: it.collect() }
    }
}
