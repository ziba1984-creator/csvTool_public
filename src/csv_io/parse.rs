//! CSV テキストと [`Table`] の相互変換。解析・書き出しは `csv` クレートに任せる。

use super::table::NORMALIZE_LIMIT_BYTES;
use super::{LineEnding, Table};

/// CSV テキストを表に変換する。1行目を見出しとし、列数のばらつきは [`Table::normalize`] で揃える。
/// 引用符内の区切り文字や改行も正しく扱う。
/// 列揃えの推定追加メモリが [`NORMALIZE_LIMIT_BYTES`] を超える場合はエラーにする。
/// エラーは画面表示用の日本語メッセージで返す。
pub(super) fn parse(text: &str, delimiter: u8) -> Result<Table, String> {
    let syntax = |e: csv::Error| format!("CSV解析失敗: {e}");
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut records = reader.records();
    let headers = match records.next() {
        Some(r) => r.map_err(syntax)?.iter().map(str::to_owned).collect(),
        None => Vec::new(),
    };
    let mut rows = Vec::new();
    for r in records {
        rows.push(r.map_err(syntax)?.iter().map(str::to_owned).collect());
    }
    let mut table = Table { headers, rows };
    table.normalize(NORMALIZE_LIMIT_BYTES)?;
    Ok(table)
}

/// 表を CSV テキストに変換する。必要なフィールドだけ引用符で囲む。
pub(super) fn serialize(table: &Table, delimiter: u8, line_ending: LineEnding) -> Result<String, String> {
    let terminator = match line_ending {
        LineEnding::Crlf => csv::Terminator::CRLF,
        LineEnding::Lf => csv::Terminator::Any(b'\n'),
    };
    let mut writer = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .terminator(terminator)
        .from_writer(Vec::new());
    writer.write_record(&table.headers).map_err(|e| e.to_string())?;
    for row in &table.rows {
        writer.write_record(row).map_err(|e| e.to_string())?;
    }
    let bytes = writer.into_inner().map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv_io::format::detect_line_ending;

    #[test]
    fn parses_quoted_fields_and_pads_ragged_rows() {
        let t = parse("x,y,z\n\"a,1\",\"multi\nline\"\n", b',').unwrap();
        assert_eq!(t.rows[0], vec!["a,1", "multi\nline", ""]);
        let out = serialize(&t, b',', LineEnding::Crlf).unwrap();
        assert_eq!(parse(&out, b',').unwrap().rows, t.rows);
    }

    #[test]
    fn preserves_lf_line_endings() {
        let text = "a,b\n1,2\n";
        assert_eq!(detect_line_ending(text), LineEnding::Lf);
        let t = parse(text, b',').unwrap();
        assert_eq!(serialize(&t, b',', LineEnding::Lf).unwrap(), text);
    }
}
