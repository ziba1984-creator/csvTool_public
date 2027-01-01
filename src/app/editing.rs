//! 表の編集操作。すべて [`Document::push`] 経由で行い、元に戻せるようにする。
//!
//! 編集中のセルの値は、保存・元に戻す・行操作などの前に必ず
//! [`CsvApp::commit_editing`] で確定させる（確定前の値が失われないようにするため）。

use super::CsvApp;
use crate::document::{Document, Edit};

impl CsvApp {
    /// セル (r, c) の編集を開始する。別のセルを編集中なら先に確定する。
    pub(super) fn begin_edit(&mut self, r: usize, c: usize) {
        self.commit_editing();
        if let Some(cell) = self.doc.as_ref().and_then(|d| d.table.rows.get(r)).and_then(|row| row.get(c)) {
            self.editing = Some((r, c, cell.clone()));
            self.selected_row = Some(r);
            self.selected_col = c;
        }
    }

    /// 編集中のセルの値を確定し、変更があれば履歴に積む。編集中でなければ何もしない。
    pub(super) fn commit_editing(&mut self) {
        let Some((r, c, value)) = self.editing.take() else { return };
        let Some(doc) = &mut self.doc else { return };
        let Some(cell) = doc.table.rows.get(r).and_then(|row| row.get(c)) else { return };
        if *cell != value {
            let old = cell.clone();
            self.selected_row = doc.push(Edit::SetCell { row: r, col: c, old, new: value });
        }
    }

    /// 編集中のセルの変更を破棄して編集を終える。
    pub(super) fn cancel_editing(&mut self) {
        self.editing = None;
    }

    /// 直前の編集を元に戻す。
    pub(super) fn undo(&mut self) {
        self.commit_editing();
        if let Some(sel) = self.doc.as_mut().and_then(Document::undo) {
            self.selected_row = sel;
        }
    }

    /// 元に戻した編集をやり直す。
    pub(super) fn redo(&mut self) {
        self.commit_editing();
        if let Some(sel) = self.doc.as_mut().and_then(Document::redo) {
            self.selected_row = sel;
        }
    }

    /// 選択行の直後（未選択なら末尾）に空行を追加する。
    /// 空行は絞り込みに一致せず見えなくなるため、絞り込みは解除する。
    /// 選択行が古く範囲外を指していても、挿入位置は行数で丸める。
    /// 列のない表（空ファイル）では、保存できない行を作らないよう追加しない。
    pub(super) fn add_row(&mut self) {
        self.commit_editing();
        let Some(doc) = &mut self.doc else { return };
        if doc.table.col_count() == 0 {
            self.status = "列のない表には行を追加できません".into();
            return;
        }
        let len = doc.table.rows.len();
        let at = self.selected_row.map_or(len, |r| (r + 1).min(len));
        let row = vec![String::new(); doc.table.col_count()];
        self.selected_row = doc.push(Edit::InsertRow { at, row });
        if !self.filter.is_empty() {
            self.filter.clear();
            self.status = "追加した行を表示するため、フィルタを解除しました".into();
        }
    }

    /// 選択行を削除する。絞り込みで非表示になっている行は削除しない。
    pub(super) fn delete_row(&mut self) {
        self.commit_editing();
        let Some(at) = self.visible_selected_row_fresh() else {
            self.selected_row = None;
            return;
        };
        self.selected_row = None;
        let Some(doc) = &mut self.doc else { return };
        if at < doc.table.rows.len() {
            let row = doc.table.rows[at].clone();
            self.selected_row = doc.push(Edit::DeleteRow { at, row });
        }
    }
}
