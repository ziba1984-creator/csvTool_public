//! CSV テキストと [`Table`] の相互変換。解析・書き出しは `csv` クレートに任せる。

use super::format::scan;
use super::table::NORMALIZE_LIMIT_BYTES;
use super::{LineEnding, Table};

/// 読み込み時に表へ反映できず、上書き保存すると元のファイルから変わってしまう内容。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadChanges {
    /// 読み飛ばした空行の数。
    pub blank_lines: usize,
    /// 列数を揃えるために列を補った行の数（見出し行を含む）。
    pub padded_lines: usize,
    /// 引用符が閉じられておらず、以降の内容がすべて1つのセルに入ったか。
    pub unclosed_quote: bool,
}

impl LoadChanges {
    /// 画面表示用の説明（変化1種類につき1つ）。変化がなければ空。
    pub fn describe(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.blank_lines > 0 {
            out.push(format!("空行 {} 行を読み飛ばしました", self.blank_lines));
        }
        if self.padded_lines > 0 {
            out.push(format!("列数の足りない {} 行に見出しや空のセルを補いました", self.padded_lines));
        }
        if self.unclosed_quote {
            out.push("閉じられていない引用符（\"）があり、以降の行が1つのセルにまとめられています".to_owned());
        }
        out
    }
}

/// [`parse`] の結果。
pub(super) struct Parsed {
    pub(super) table: Table,
    pub(super) line_ending: LineEnding,
    pub(super) changes: LoadChanges,
}

/// CSV テキストを表に変換する。1行目を見出しとし、列数のばらつきは [`Table::normalize`] で揃える。
/// 引用符内の区切り文字や改行も正しく扱う。
/// 列揃えの推定追加メモリが [`NORMALIZE_LIMIT_BYTES`] を超える場合はエラーにする。
/// エラーは画面表示用の日本語メッセージで返す。
pub(super) fn parse(text: &str, delimiter: u8) -> Result<Parsed, String> {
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
    let padded_lines = table.short_line_count();
    table.normalize(NORMALIZE_LIMIT_BYTES)?;
    let s = scan(text, delimiter);
    let changes = LoadChanges { blank_lines: s.blank_lines, padded_lines, unclosed_quote: s.unclosed_quote };
    Ok(Parsed { table, line_ending: s.line_ending, changes })
}

/// 表を CSV テキストに変換する。必要なフィールドだけ引用符で囲む。
/// 列も行もない表（空のファイル）は空のテキストにする。
/// 列がないのに行がある表は書き出すと行が消えるため、エラーにする。
pub(super) fn serialize(table: &Table, delimiter: u8, line_ending: LineEnding) -> Result<String, String> {
    if table.headers.is_empty() {
        if table.rows.is_empty() {
            return Ok(String::new());
        }
        return Err("列のない表に行があるため保存できません".to_owned());
    }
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

    #[test]
    fn parses_quoted_fields_and_pads_ragged_rows() {
        let t = parse("x,y,z\n\"a,1\",\"multi\nline\"\n", b',').unwrap();
        assert_eq!(t.changes, LoadChanges { padded_lines: 1, ..Default::default() });
        let t = t.table;
        assert_eq!(t.rows[0], vec!["a,1", "multi\nline", ""]);
        let out = serialize(&t, b',', LineEnding::Crlf).unwrap();
        assert_eq!(parse(&out, b',').unwrap().table.rows, t.rows);
    }

    #[test]
    fn preserves_lf_line_endings() {
        let text = "a,b\n1,2\n";
        let p = parse(text, b',').unwrap();
        assert_eq!(p.line_ending, LineEnding::Lf);
        assert_eq!(p.changes, LoadChanges::default());
        assert_eq!(serialize(&p.table, b',', p.line_ending).unwrap(), text);
    }

    #[test]
    fn empty_text_stays_empty() {
        let p = parse("", b',').unwrap();
        assert_eq!(serialize(&p.table, b',', p.line_ending).unwrap(), "");
    }

    #[test]
    fn rows_without_columns_are_not_silently_dropped() {
        let t = Table { headers: Vec::new(), rows: vec![Vec::new()] };
        assert!(serialize(&t, b',', LineEnding::Lf).is_err());
    }
}
