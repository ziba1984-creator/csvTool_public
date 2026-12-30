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
    pub fn normalize(&mut self) {
        let width = self
            .rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(self.headers.len());
        while self.headers.len() < width {
            self.headers.push(format!("列{}", self.headers.len() + 1));
        }
        for row in &mut self.rows {
            row.resize(width, String::new());
        }
    }
}
