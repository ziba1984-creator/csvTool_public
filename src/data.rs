//! 表データの加工（UI に依存しない純粋な処理）。
//!
//! 数値の解釈、絞り込み、並べ替え、グラフ用系列の作成と間引きを行う。
//! 行は「元の行番号（`usize`）のリスト」で扱い、表データ本体はコピーしない。

use crate::csv_io::Table;
use egui_plot::PlotPoint;
use std::cmp::Ordering;

/// グラフの1系列（Y 軸の1列分）。
pub struct Series {
    /// 凡例に表示する名前（列の見出し）。
    pub name: String,
    /// 描画する点（間引き後）。
    pub points: Vec<PlotPoint>,
    /// 間引き前の点数（数値に変換できた行の数）。`points.len()` より大きければ間引き済み。
    pub source_len: usize,
}

/// セルの文字列を数値として解釈する。前後の空白は無視する。
/// 3桁区切りのカンマ（"1,234.5"）は正しい形式のときだけ受け付け、
/// "1,23" や小数点としてのカンマのような紛らわしい形式は誤読せずに `None` を返す。
/// NaN・無限大も `None`。
pub fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty()
        || !t
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E' | b','))
    {
        return None;
    }
    let value: f64 = if t.contains(',') {
        if !has_valid_grouping(t) {
            return None;
        }
        t.replace(',', "").parse().ok()?
    } else {
        t.parse().ok()?
    };
    value.is_finite().then_some(value)
}

/// カンマを含む数値文字列が、正しい3桁区切りか判定する（先頭グループは1〜3桁、以降は3桁ずつ）。
fn has_valid_grouping(t: &str) -> bool {
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if frac.is_some_and(|f| !digits(f)) {
        return false;
    }
    let mut groups = int.split(',');
    let first = groups.next().unwrap_or("");
    digits(first) && first.len() <= 3 && groups.all(|g| g.len() == 3 && digits(g))
}

/// `hay` が `needle_lower`（小文字化済み）を大文字小文字を区別せずに含むか判定する。
/// 検索語が ASCII のみなら、文字列を小文字化せずバイト単位で比較して高速化する。
fn contains_ci(hay: &str, needle_lower: &str) -> bool {
    if needle_lower.is_ascii() {
        // ASCII のバイトは UTF-8 の多バイト文字の途中には現れないため、バイト単位の検索でも正確。
        let n = needle_lower.as_bytes();
        hay.len() >= n.len() && hay.as_bytes().windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
    } else {
        hay.to_lowercase().contains(needle_lower)
    }
}

/// いずれかのセルに `needle` を含む行の番号を、元の順序で返す（大文字小文字は区別しない）。
/// `needle` が空なら全行。
pub fn filter_rows(table: &Table, needle: &str) -> Vec<usize> {
    let needle = needle.to_lowercase();
    if needle.is_empty() {
        return (0..table.rows.len()).collect();
    }
    (0..table.rows.len())
        .filter(|&i| table.rows[i].iter().any(|c| contains_ci(c, &needle)))
        .collect()
}

/// `rows`（行番号のリスト）を `col` 列の値で並べ替える。値が同じ行は元の順序を保つ（安定ソート）。
/// 数値として解釈できるセルは数値順で文字列より前、文字列同士は文字コード順。
pub fn sort_rows(table: &Table, rows: &mut [usize], col: usize, ascending: bool) {
    let keys: Vec<Option<f64>> = rows.iter().map(|&r| parse_num(&table.rows[r][col])).collect();
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| {
        let o = match (keys[a], keys[b]) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => table.rows[rows[a]][col].cmp(&table.rows[rows[b]][col]),
        };
        if ascending { o } else { o.reverse() }
    });
    let sorted: Vec<usize> = order.iter().map(|&i| rows[i]).collect();
    rows.copy_from_slice(&sorted);
}

/// 列が数値列かを判定する（先頭 100 行のうち、空でないセルがすべて数値なら true）。
/// グラフの Y 軸の初期値を選ぶのに使う。
pub fn column_is_numeric(t: &Table, col: usize) -> bool {
    let mut seen = false;
    for r in t.rows.iter().take(100) {
        if r[col].trim().is_empty() {
            continue;
        }
        if parse_num(&r[col]).is_none() {
            return false;
        }
        seen = true;
    }
    seen
}

/// 点数が `max_points` を超える場合に間引く。点列を区間に分け、各区間の最小値と最大値の点を
/// 元の順序で残すため、突出した値（スパイク）が間引きで消えない。
pub fn decimate_min_max(points: Vec<PlotPoint>, max_points: usize) -> Vec<PlotPoint> {
    if points.len() <= max_points || max_points < 2 {
        return points;
    }
    let buckets = max_points / 2;
    let size = points.len().div_ceil(buckets);
    let mut out = Vec::with_capacity(buckets * 2);
    for chunk in points.chunks(size) {
        let (mut lo, mut hi) = (0, 0);
        for (i, p) in chunk.iter().enumerate() {
            if p.y < chunk[lo].y {
                lo = i;
            }
            if p.y > chunk[hi].y {
                hi = i;
            }
        }
        if lo == hi {
            out.push(chunk[lo]);
        } else {
            out.push(chunk[lo.min(hi)]);
            out.push(chunk[lo.max(hi)]);
        }
    }
    out
}

/// グラフ用の系列を Y 列ごとに作る。数値に変換できないセルを含む行は飛ばす。
///
/// - `rows`: 使う行とその順序。`None` ならファイルの全行をファイルの順序で使う
/// - `x_col`: X 軸の列。`None` なら `rows` の中での 1 始まりの位置を X とする
/// - `max_points`: 1系列あたりの最大点数（超えたら [`decimate_min_max`] で間引く）
pub fn build_series(
    t: &Table,
    rows: Option<&[usize]>,
    x_col: Option<usize>,
    y_cols: &[usize],
    max_points: usize,
) -> Vec<Series> {
    let len = rows.map_or(t.rows.len(), <[usize]>::len);
    let row_at = |i: usize| rows.map_or(i, |r| r[i]);
    y_cols
        .iter()
        .map(|&yc| {
            let points: Vec<PlotPoint> = (0..len)
                .filter_map(|i| {
                    let r = &t.rows[row_at(i)];
                    let x = match x_col {
                        Some(xc) => parse_num(&r[xc])?,
                        None => (i + 1) as f64,
                    };
                    Some(PlotPoint::new(x, parse_num(&r[yc])?))
                })
                .collect();
            let source_len = points.len();
            Series {
                name: t.headers[yc].clone(),
                points: decimate_min_max(points, max_points),
                source_len,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numbers_strictly() {
        assert_eq!(parse_num(" 12.5 "), Some(12.5));
        assert_eq!(parse_num("-3e2"), Some(-300.0));
        assert_eq!(parse_num("1,000"), Some(1000.0));
        assert_eq!(parse_num("-1,234,567.25"), Some(-1_234_567.25));
        for bad in ["1,23", "12,5", "1,2,3", "1,0000", ",100", "1,000.", "nan", "inf", "abc", ""] {
            assert_eq!(parse_num(bad), None, "{bad}");
        }
    }

    #[test]
    fn sorts_numbers_before_text_and_is_stable() {
        let t = Table {
            headers: vec!["v".into()],
            rows: ["10", "b", "9", "a", "1,000", "9"].iter().map(|s| vec![s.to_string()]).collect(),
        };
        let mut rows: Vec<usize> = (0..6).collect();
        sort_rows(&t, &mut rows, 0, true);
        assert_eq!(rows, vec![2, 5, 0, 4, 3, 1]);
    }

    #[test]
    fn filter_is_case_insensitive_for_ascii_and_japanese() {
        let t = Table {
            headers: vec!["a".into()],
            rows: vec![vec!["Tokyo 東京".into()], vec!["osaka".into()]],
        };
        assert_eq!(filter_rows(&t, "TOKYO"), vec![0]);
        assert_eq!(filter_rows(&t, "東京"), vec![0]);
        assert_eq!(filter_rows(&t, ""), vec![0, 1]);
    }

    #[test]
    fn decimation_keeps_spikes_and_respects_limit() {
        let mut pts: Vec<PlotPoint> =
            (0..1_000_000).map(|i| PlotPoint::new(i as f64, (i % 7) as f64)).collect();
        pts[123_457].y = 1000.0;
        pts[777_779].y = -1000.0;
        let out = decimate_min_max(pts, 20_000);
        assert!(out.len() <= 20_000);
        assert!(out.iter().any(|p| p.y == 1000.0 && p.x == 123_457.0));
        assert!(out.iter().any(|p| p.y == -1000.0 && p.x == 777_779.0));
        assert!(out.windows(2).all(|w| w[0].x <= w[1].x));
    }
}
