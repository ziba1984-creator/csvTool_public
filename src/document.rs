//! 開いている CSV 文書の状態と編集履歴（元に戻す／やり直し）を管理する。
//!
//! GUI（egui）には依存しない。画面側は [`Document::push`] で編集を適用し、
//! [`Document::undo`] / [`Document::redo`] で履歴を移動する。
//! 未保存かどうかは「保存時点の履歴の深さ」と比較して判定する。

use crate::csv_io::{self, LineEnding, LoadChanges, Table, TextEncoding};
use std::collections::VecDeque;
use std::path::PathBuf;

/// 元に戻す履歴に保持する最大件数。
pub const MAX_UNDO_ENTRIES: usize = 1_000;
/// 元に戻す履歴が使うメモリの概算上限（バイト）。超えると古い履歴から捨てる。
pub const MAX_UNDO_BYTES: usize = 256 * 1024 * 1024;

/// 1回分の編集操作。逆方向に適用すると元に戻せるよう、変更前の値も保持する。
pub enum Edit {
    /// セルの値を `old` から `new` に変更する。
    SetCell { row: usize, col: usize, old: String, new: String },
    /// `at` の位置に行を挿入する。
    InsertRow { at: usize, row: Vec<String> },
    /// `at` の位置の行（内容は `row`）を削除する。
    DeleteRow { at: usize, row: Vec<String> },
}

impl Edit {
    /// 履歴のメモリ上限判定に使う、この編集のおおよそのサイズ（バイト）。
    fn approx_bytes(&self) -> usize {
        let cells = |row: &Vec<String>| row.iter().map(|c| c.len() + 24).sum::<usize>();
        64 + match self {
            Edit::SetCell { old, new, .. } => old.len() + new.len(),
            Edit::InsertRow { row, .. } | Edit::DeleteRow { row, .. } => cells(row),
        }
    }
}

/// 開いている CSV ファイル1つ分の内容・書式・編集履歴。
pub struct Document {
    /// 保存先のパス。`None` は未保存の新規文書。
    pub path: Option<PathBuf>,
    pub table: Table,
    /// 保存時に使う文字コード（画面で変更できる）。
    pub encoding: TextEncoding,
    /// 読み込み・保存に使う区切り文字。
    pub delimiter: u8,
    /// 区切り文字を手動指定して読み込んだか（表示用）。
    pub delimiter_manual: bool,
    pub line_ending: LineEnding,
    /// 読み込み時に不正なバイト列を置換文字へ変換したか。保存すると false に戻る。
    pub lossy: bool,
    /// 読み込み時に元のファイルから変わった内容。保存すると「変化なし」に戻る。
    pub changes: LoadChanges,
    /// 内容が変わるたびに増える番号。表示やグラフのキャッシュ更新判定に使う。
    pub generation: u64,
    /// ディスク上のファイルの文字コード（未保存判定と、読み直すときの解釈に使う）。
    saved_encoding: TextEncoding,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    /// `undo` 内の編集の概算合計サイズ。
    undo_bytes: usize,
    /// ディスク上のファイルと一致する履歴の深さ。履歴が捨てられて戻れなくなったら `None`。
    saved_depth: Option<usize>,
}

impl Document {
    /// 読み込み結果から、未編集・保存済み状態の文書を作る。
    pub fn from_loaded(path: PathBuf, l: csv_io::Loaded) -> Self {
        Self {
            path: Some(path),
            table: l.table,
            encoding: l.encoding,
            saved_encoding: l.encoding,
            delimiter: l.delimiter,
            delimiter_manual: l.delimiter_manual,
            line_ending: l.line_ending,
            lossy: l.lossy,
            changes: l.changes,
            undo: VecDeque::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            saved_depth: Some(0),
            generation: 0,
        }
    }

    /// 保存後に内容または保存文字コードが変わっていれば true。
    pub fn is_dirty(&self) -> bool {
        self.saved_depth != Some(self.undo.len()) || self.encoding != self.saved_encoding
    }

    /// 現在の状態を「保存済み」として記録する。保存成功後に呼ぶ。
    pub fn mark_saved(&mut self) {
        self.saved_depth = Some(self.undo.len());
        self.saved_encoding = self.encoding;
        self.lossy = false;
        self.changes = LoadChanges::default();
    }

    /// ディスク上のファイルの文字コード。画面で選んだだけの未保存の変更は含まない。
    pub fn saved_encoding(&self) -> TextEncoding {
        self.saved_encoding
    }

    /// 元に戻せる編集があるか。
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// やり直せる編集があるか。
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 編集を表に適用する。`forward` が false なら逆向き（元に戻す）に適用する。
    /// 戻り値は適用後に選択すべき行（行削除後などは `None`）。
    fn apply(&mut self, edit: &Edit, forward: bool) -> Option<usize> {
        self.generation += 1;
        match (edit, forward) {
            (Edit::SetCell { row, col, new, .. }, true) => {
                self.table.rows[*row][*col] = new.clone();
                Some(*row)
            }
            (Edit::SetCell { row, col, old, .. }, false) => {
                self.table.rows[*row][*col] = old.clone();
                Some(*row)
            }
            (Edit::InsertRow { at, row }, true) | (Edit::DeleteRow { at, row }, false) => {
                self.table.rows.insert(*at, row.clone());
                Some(*at)
            }
            (Edit::InsertRow { at, .. }, false) | (Edit::DeleteRow { at, .. }, true) => {
                self.table.rows.remove(*at);
                None
            }
        }
    }

    /// 履歴に積み、件数・メモリ上限を超えた分を古い順に捨てる。
    /// 捨てた分だけ保存時点の深さもずらし、届かなくなったら `None` にする。
    fn push_undo(&mut self, edit: Edit) {
        self.undo_bytes += edit.approx_bytes();
        self.undo.push_back(edit);
        while self.undo.len() > MAX_UNDO_ENTRIES || (self.undo_bytes > MAX_UNDO_BYTES && self.undo.len() > 1) {
            let Some(old) = self.undo.pop_front() else { break };
            self.undo_bytes -= old.approx_bytes();
            self.saved_depth = match self.saved_depth {
                Some(0) | None => None,
                Some(d) => Some(d - 1),
            };
        }
    }

    /// 新しい編集を適用して履歴に追加する（やり直し履歴は消える）。
    /// 戻り値は適用後に選択すべき行。
    pub fn push(&mut self, edit: Edit) -> Option<usize> {
        // 保存時点が「やり直し」側にあった場合、新しい編集でそこへは戻れなくなる。
        if self.saved_depth.is_some_and(|d| d > self.undo.len()) {
            self.saved_depth = None;
        }
        let sel = self.apply(&edit, true);
        self.redo.clear();
        self.push_undo(edit);
        sel
    }

    /// 直前の編集を取り消す。履歴が空なら `None`、それ以外は選択すべき行を返す。
    pub fn undo(&mut self) -> Option<Option<usize>> {
        let e = self.undo.pop_back()?;
        self.undo_bytes -= e.approx_bytes();
        let sel = self.apply(&e, false);
        self.redo.push(e);
        Some(sel)
    }

    /// 取り消した編集をやり直す。履歴が空なら `None`、それ以外は選択すべき行を返す。
    pub fn redo(&mut self) -> Option<Option<usize>> {
        let e = self.redo.pop()?;
        let sel = self.apply(&e, true);
        self.push_undo(e);
        Some(sel)
    }

    /// タイトルバーやダイアログに出すファイル名（パスが無ければ「無題」）。
    pub fn display_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or("無題".into(), |n| n.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2列×`rows` 行（1列目は行番号、2列目は空）のテスト用文書を作る。
    fn doc(rows: usize) -> Document {
        let table = Table {
            headers: vec!["a".into(), "b".into()],
            rows: (0..rows).map(|i| vec![i.to_string(), String::new()]).collect(),
        };
        let loaded = csv_io::Loaded {
            table,
            encoding: TextEncoding::Utf8,
            delimiter: b',',
            delimiter_manual: false,
            line_ending: LineEnding::Crlf,
            lossy: false,
            changes: LoadChanges::default(),
        };
        Document::from_loaded(PathBuf::from("t.csv"), loaded)
    }

    #[test]
    fn undo_of_append_then_append_again_does_not_panic() {
        let mut d = doc(10);
        let sel = d.push(Edit::InsertRow { at: 10, row: vec![String::new(); 2] });
        assert_eq!(sel, Some(10));
        assert_eq!(d.undo(), Some(None));
        assert_eq!(d.table.rows.len(), 10);
        // 画面側は挿入位置を行数で丸める。古い選択行 10 が範囲外を指してもパニックしないこと。
        let at = sel.map_or(10, |r| (r + 1).min(d.table.rows.len()));
        d.push(Edit::InsertRow { at, row: vec![String::new(); 2] });
        assert_eq!(d.table.rows.len(), 11);
    }

    #[test]
    fn delete_undo_redo_restore_the_same_rows() {
        for at in [0, 4, 9] {
            let mut d = doc(10);
            let row = d.table.rows[at].clone();
            assert_eq!(d.push(Edit::DeleteRow { at, row }), None);
            assert_eq!(d.undo(), Some(Some(at)));
            assert_eq!(d.table.rows[at][0], at.to_string());
            d.redo();
            assert_eq!(d.table.rows.len(), 9);
            assert!(d.table.rows.iter().all(|r| r[0] != at.to_string()));
        }
    }

    #[test]
    fn dirty_tracks_save_point_through_undo_redo() {
        let mut d = doc(3);
        assert!(!d.is_dirty());
        d.push(Edit::SetCell { row: 0, col: 1, old: String::new(), new: "x".into() });
        assert!(d.is_dirty());
        d.undo();
        assert!(!d.is_dirty());
        d.redo();
        assert!(d.is_dirty());
        d.mark_saved();
        d.undo();
        assert!(d.is_dirty());
        // 保存前の状態から別の編集をした場合、保存済みに見えてはいけない。
        d.push(Edit::SetCell { row: 1, col: 1, old: String::new(), new: "y".into() });
        assert!(d.is_dirty());
        d.undo();
        d.undo();
        assert!(d.is_dirty());

        let mut d = doc(1);
        d.encoding = TextEncoding::ShiftJis;
        assert!(d.is_dirty());
        d.encoding = TextEncoding::Utf8;
        assert!(!d.is_dirty());
    }

    #[test]
    fn undo_history_is_capped_and_remains_consistent() {
        let mut d = doc(1);
        for i in 0..(MAX_UNDO_ENTRIES + 50) {
            let old = d.table.rows[0][1].clone();
            d.push(Edit::SetCell { row: 0, col: 1, old, new: i.to_string() });
        }
        assert_eq!(d.undo.len(), MAX_UNDO_ENTRIES);
        assert!(d.is_dirty());
        while d.undo().is_some() {}
        assert_eq!(d.table.rows[0][1], 49.to_string());
        assert!(d.is_dirty());
        while d.redo().is_some() {}
        assert_eq!(d.table.rows[0][1], (MAX_UNDO_ENTRIES + 49).to_string());
    }
}
