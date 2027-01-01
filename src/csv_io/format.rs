//! 区切り文字と改行コードの判定、およびその表示名。

/// 改行コード。保存時は読み込み時と同じものを使う。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Crlf,
    Lf,
}

impl LineEnding {
    /// 画面表示用の名前。
    pub fn label(self) -> &'static str {
        match self {
            Self::Crlf => "CRLF",
            Self::Lf => "LF",
        }
    }
}

/// 区切り文字の画面表示用の名前。
pub fn delimiter_label(d: u8) -> &'static str {
    match d {
        b',' => "カンマ",
        b'\t' => "タブ",
        b';' => "セミコロン",
        b'|' => "パイプ",
        _ => "?",
    }
}

/// [`scan`] の結果。
pub(super) struct Scan {
    /// 引用符の外にある最初の改行の種類。なければ Windows 標準の CRLF とする。
    pub(super) line_ending: LineEnding,
    /// 空行の数。`csv` クレートは空行を読み飛ばすため、表には残らない。
    pub(super) blank_lines: usize,
    /// 引用符が閉じられないままファイルが終わっていれば true。
    pub(super) unclosed_quote: bool,
}

/// `csv` クレートの解析結果からは分からない書式を、同じ引用符・改行の規則で走査して調べる。
pub(super) fn scan(text: &str, delimiter: u8) -> Scan {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        RecordStart,
        FieldStart,
        Unquoted,
        Quoted,
        /// 引用符内で `"` を読んだ直後（閉じ引用符か `""` の前半）。
        QuoteInQuoted,
    }
    let bytes = text.as_bytes();
    let mut state = State::RecordStart;
    let mut line_ending = None;
    let mut blank_lines = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        state = match (state, b) {
            (State::Quoted, b'"') => State::QuoteInQuoted,
            (State::Quoted, _) | (State::QuoteInQuoted, b'"') => State::Quoted,
            (_, b'\r' | b'\n') => {
                if b == b'\n' {
                    line_ending.get_or_insert(LineEnding::Lf);
                } else if bytes.get(i) == Some(&b'\n') {
                    i += 1;
                    line_ending.get_or_insert(LineEnding::Crlf);
                }
                if state == State::RecordStart {
                    blank_lines += 1;
                }
                State::RecordStart
            }
            _ if b == delimiter => State::FieldStart,
            (State::RecordStart | State::FieldStart, b'"') => State::Quoted,
            _ => State::Unquoted,
        };
    }
    Scan {
        line_ending: line_ending.unwrap_or(LineEnding::Crlf),
        blank_lines,
        unclosed_quote: state == State::Quoted,
    }
}

/// 自動判定の候補であり、画面で手動指定できる区切り文字（カンマ・タブ・セミコロン・パイプ）。
pub const DELIMITERS: [u8; 4] = *b",\t;|";

/// 区切り文字を推定する。候補（[`DELIMITERS`]）ごとに先頭部分を試しに解析し、
/// 列数が2以上で最もそろっている候補を選ぶ。どれも当てはまらなければカンマ。
///
/// 順位付けは (同じ列数の行の数, 引用符の混入がない, その列数) の大きい順。
/// フィールドに `"` が混ざるのは引用符で囲まれたフィールドを誤って分割した兆候だが、
/// 正しくエスケープされた `""` でも起こるため、列数のそろい方より優先はしない（同点時の判定にだけ使う）。
/// 判定を誤る入力に備えて、画面から区切り文字を手動指定して読み込み直せる。
pub(super) fn detect_delimiter(text: &str) -> u8 {
    const CANDIDATES: [u8; 4] = DELIMITERS;
    // 判定に使う先頭部分のバイト数と最大レコード数。
    const SAMPLE_BYTES: usize = 64 * 1024;
    const SAMPLE_RECORDS: usize = 50;

    let (sample, truncated) = if text.len() > SAMPLE_BYTES {
        let mut end = SAMPLE_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        (&text[..end], true)
    } else {
        (text, false)
    };

    let mut best: Option<(u8, (usize, bool, usize))> = None;
    for &d in &CANDIDATES {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(d)
            .has_headers(false)
            .flexible(true)
            .from_reader(sample.as_bytes());
        // 各レコードの (列数, 引用符が混入したフィールドがあるか)
        let mut records: Vec<(usize, bool)> = Vec::new();
        let mut reached_end = true;
        for rec in reader.records() {
            if records.len() == SAMPLE_RECORDS {
                reached_end = false;
                break;
            }
            let Ok(rec) = rec else { break };
            records.push((rec.len(), rec.iter().any(|f| f.contains('"'))));
        }
        // サンプルを途中で切った場合、最後のレコードは途切れている可能性があるので除く。
        if truncated && reached_end && records.len() > 1 {
            records.pop();
        }

        let mut freq = std::collections::HashMap::new();
        for &(len, _) in &records {
            *freq.entry(len).or_insert(0usize) += 1;
        }
        let Some((&mode, &consistent)) = freq.iter().max_by_key(|&(&len, &n)| (n, len)) else {
            continue;
        };
        if mode < 2 {
            continue;
        }
        let clean = !records.iter().any(|&(_, stray)| stray);
        let key = (consistent, clean, mode);
        if best.is_none_or(|(_, k)| key > k) {
            best = Some((d, key));
        }
    }
    best.map_or(b',', |(d, _)| d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv_io::parse::parse;

    #[test]
    fn scan_ignores_line_breaks_inside_quotes() {
        let s = scan("\"a\nb\",c\r\n\"x\n\ny \"\"q\"\"\",2\r\n", b',');
        assert_eq!((s.line_ending, s.blank_lines, s.unclosed_quote), (LineEnding::Crlf, 0, false));
        assert_eq!(scan("a,b", b',').line_ending, LineEnding::Crlf);
    }

    #[test]
    fn scan_finds_blank_lines_and_unclosed_quotes() {
        assert_eq!(scan("\nv\n1\n\n3\n", b',').blank_lines, 2);
        assert_eq!(scan("v\r\n\r\n3\r\n", b',').blank_lines, 1);
        assert!(scan("a,b\n\"1,2\n3,4\n", b',').unclosed_quote);
        assert!(!scan("a,b\"\n1,2\n", b',').unclosed_quote, "途中の引用符はただの文字");
    }

    #[test]
    fn detects_tab_over_comma_in_values() {
        let text = "name\tnote\nA\tx, y, z\nB\tw\n";
        assert_eq!(detect_delimiter(text), b'\t');
    }

    #[test]
    fn ignores_delimiters_inside_quotes() {
        let text = "ID;\"A,B,C\"\n1;\"10,20,30\"\n2;\"40,50,60\"\n";
        assert_eq!(detect_delimiter(text), b';');
        assert_eq!(parse(text, b';').unwrap().table.col_count(), 2);

        let multiline = "a;b\n\"x\ny,z\";2\n\"p\nq,r\";3\n";
        assert_eq!(detect_delimiter(multiline), b';');
    }

    #[test]
    fn escaped_quotes_do_not_override_column_consistency() {
        let text = "ID,Description\n1,\"Monitor 24\"\";Black;LCD\"\n2,\"Monitor 27\"\";White;LCD\"\n";
        assert_eq!(detect_delimiter(text), b',');
        let t = parse(text, b',').unwrap().table;
        assert_eq!(t.col_count(), 2);
        assert_eq!(t.rows[0][1], "Monitor 24\";Black;LCD");
    }
}
