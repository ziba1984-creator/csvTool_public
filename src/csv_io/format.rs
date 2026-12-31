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

/// 最初の改行が CRLF か LF かで判定する。改行がなければ Windows 標準の CRLF とする。
pub(super) fn detect_line_ending(text: &str) -> LineEnding {
    match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => LineEnding::Crlf,
        Some(_) => LineEnding::Lf,
        None => LineEnding::Crlf,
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
    fn detects_tab_over_comma_in_values() {
        let text = "name\tnote\nA\tx, y, z\nB\tw\n";
        assert_eq!(detect_delimiter(text), b'\t');
    }

    #[test]
    fn ignores_delimiters_inside_quotes() {
        let text = "ID;\"A,B,C\"\n1;\"10,20,30\"\n2;\"40,50,60\"\n";
        assert_eq!(detect_delimiter(text), b';');
        assert_eq!(parse(text, b';').unwrap().col_count(), 2);

        let multiline = "a;b\n\"x\ny,z\";2\n\"p\nq,r\";3\n";
        assert_eq!(detect_delimiter(multiline), b';');
    }

    #[test]
    fn escaped_quotes_do_not_override_column_consistency() {
        let text = "ID,Description\n1,\"Monitor 24\"\";Black;LCD\"\n2,\"Monitor 27\"\";White;LCD\"\n";
        assert_eq!(detect_delimiter(text), b',');
        let t = parse(text, b',').unwrap();
        assert_eq!(t.col_count(), 2);
        assert_eq!(t.rows[0][1], "Monitor 24\";Black;LCD");
    }
}
