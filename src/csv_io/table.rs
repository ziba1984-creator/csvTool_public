//! 表データ。

/// CSV 1ファイル分の表。1行目を見出し（`headers`）、残りをデータ行（`rows`）として持つ。
///
/// [`Table::normalize`] の後は、すべての行が見出しと同じ列数になることを保証する
/// （`rows[r][c]` を範囲チェックなしで参照できる）。
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    /// 列数（見出しの数）。
    pub fn col_count(&self) -> usize {
        self.headers.len()
    }

    /// 列数が行ごとに異なる CSV を、最も長い行に合わせて揃える。
    /// 足りない見出しは「列N」、足りないセルは空文字で埋める。
    ///
    /// 1行だけ極端に列が多い CSV などで補完量が膨大になるのを防ぐため、先に [`padding_bytes`] で
    /// 追加メモリを見積もり、`limit_bytes` を超える（または計算があふれる）場合は何も変えずにエラーを返す。
    /// 列数が揃った大きな表は補完量が 0 なので拒否しない。
    pub fn normalize(&mut self, limit_bytes: usize) -> Result<(), String> {
        let width = self.width();
        let estimate = padding_bytes(&self.headers, &self.rows, width);
        if estimate.is_none_or(|b| b > limit_bytes) {
            let amount = estimate.map_or_else(|| "計算不能（桁あふれ）".to_owned(), format_bytes);
            return Err(format!(
                "列数のばらつきが大きすぎるため読み込みを中止しました。\n\
                 行数: {}、最大列数: {}、列を揃えるための推定追加メモリ: {}（上限 {}）\n\
                 区切り文字の判定が誤っている可能性があります。",
                self.rows.len() + 1,
                width,
                amount,
                format_bytes(limit_bytes),
            ));
        }
        while self.headers.len() < width {
            self.headers.push(format!("列{}", self.headers.len() + 1));
        }
        for row in &mut self.rows {
            row.resize(width, String::new());
        }
        Ok(())
    }

    /// 最も長い行より列が少ない行の数（見出し行を含む）。[`Table::normalize`] で補完される。
    pub(super) fn short_line_count(&self) -> usize {
        let width = self.width();
        self.rows.iter().chain([&self.headers]).filter(|r| r.len() < width).count()
    }

    /// 見出し・全データ行のうち最大の列数。
    fn width(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0).max(self.headers.len())
    }
}

/// 列揃えで追加してよい推定メモリ量の既定の上限（1 GiB）。
pub const NORMALIZE_LIMIT_BYTES: usize = 1 << 30;

/// 列を `width` に揃えるときに追加で必要になるメモリの概算（バイト）。桁あふれした場合は `None`。
///
/// 補完するセル数（見出しを含む Σ(最大列数 − 各行の列数)）× `size_of::<String>()` に、
/// 見出し「列N」の文字列本体の概算を加えたもの。`Vec` の容量の再確保分などは含まないため、
/// 実際の使用量の上限を保証するものではない。
fn padding_bytes(headers: &[String], rows: &[Vec<String>], width: usize) -> Option<usize> {
    const HEADER_LABEL_BYTES: usize = 16;
    let cell = std::mem::size_of::<String>();
    let missing_headers = width - headers.len();
    let header_bytes = missing_headers.checked_mul(cell.checked_add(HEADER_LABEL_BYTES)?)?;
    rows.iter().try_fold(header_bytes, |acc, row| acc.checked_add((width - row.len()).checked_mul(cell)?))
}

/// バイト数を「1.5 MiB」のような読みやすい表記にする。
fn format_bytes(bytes: usize) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ragged(header_cols: usize, row_lens: &[usize]) -> Table {
        Table {
            headers: (0..header_cols).map(|i| format!("h{i}")).collect(),
            rows: row_lens.iter().map(|&n| vec![String::from("x"); n]).collect(),
        }
    }

    #[test]
    fn padding_estimate_counts_missing_cells_and_headers() {
        let t = ragged(2, &[3, 1, 3]);
        let cell = std::mem::size_of::<String>();
        // 見出し1つ（本体込み）＋データ行の不足セル 0+2+0。
        assert_eq!(padding_bytes(&t.headers, &t.rows, 3), Some(cell + 16 + 2 * cell));
    }

    #[test]
    fn normalize_rejects_at_limit_boundary_and_keeps_table() {
        let t = ragged(1, &[1, 1, 3]);
        let need = padding_bytes(&t.headers, &t.rows, 3).unwrap();

        let mut ok = t.clone();
        ok.normalize(need).unwrap();
        assert!(ok.rows.iter().all(|r| r.len() == 3));
        assert_eq!(ok.headers, ["h0", "列2", "列3"]);

        let mut ng = t.clone();
        let err = ng.normalize(need - 1).unwrap_err();
        assert!(err.contains("行数: 4") && err.contains("最大列数: 3"), "{err}");
        assert_eq!(ng.rows[0].len(), 1, "失敗時は表を変更しない");
    }

    #[test]
    fn single_extremely_wide_row_is_rejected() {
        let mut t = ragged(2, &[2; 100]);
        t.rows.push(vec![String::new(); 10_000]);
        assert!(t.normalize(64 * 1024).is_err());
    }

    #[test]
    fn uniform_table_is_accepted_even_with_zero_limit() {
        let mut t = ragged(5, &[5; 1000]);
        assert_eq!(padding_bytes(&t.headers, &t.rows, 5), Some(0));
        t.normalize(0).unwrap();
    }

    #[test]
    fn overflowing_estimate_is_none() {
        assert_eq!(padding_bytes(&[], &[], usize::MAX), None);
    }
}
