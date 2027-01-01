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
pub use format::{DELIMITERS, LineEnding, delimiter_label};
pub use parse::LoadChanges;
pub use save::save;
pub use table::Table;

use std::path::Path;

/// ファイルを読み込んだ結果。保存時に同じ形式で書き戻すため、判定した形式も保持する。
pub struct Loaded {
    pub table: Table,
    pub encoding: TextEncoding,
    pub delimiter: u8,
    /// 区切り文字を手動指定して読み込んだ場合は true（自動判定なら false）。
    pub delimiter_manual: bool,
    pub line_ending: LineEnding,
    /// 不正なバイト列を置換文字（U+FFFD）に置き換えて読み込んだ場合は true。
    pub lossy: bool,
    /// 空行や列数のばらつきなど、読み込みで元のファイルから変わった内容。
    pub changes: LoadChanges,
}

/// ファイルを読み込み、文字コード・改行コードを自動判定して表に変換する。
/// 区切り文字は `delimiter` が `Some` ならそれを使い、`None` なら自動判定する。
/// `known_encoding` は、文字コードが分かっているファイルを読み直すときに渡す（`None` は自動判定）。
/// 別スレッドから呼ばれる。エラーは画面表示用の日本語メッセージで返す。
pub fn load(
    path: &Path,
    delimiter: Option<u8>,
    known_encoding: Option<TextEncoding>,
) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("読み込み失敗: {e}"))?;
    let encoding::Decoded { text, encoding, lossy } = encoding::decode(bytes, known_encoding);
    let delimiter_manual = delimiter.is_some();
    let delimiter = delimiter.unwrap_or_else(|| format::detect_delimiter(&text));
    let parse::Parsed { table, line_ending, changes } = parse::parse(&text, delimiter)?;
    Ok(Loaded { table, encoding, delimiter, delimiter_manual, line_ending, lossy, changes })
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
