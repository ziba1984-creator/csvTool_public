//! 表の描画と、絞り込み・並べ替え結果のキャッシュ。
//!
//! 表示する行は「元の行番号のリスト」（[`ViewCache::rows`]）で持ち、表データ本体はコピーしない。
//! 行数が多くても、egui_extras の `TableBuilder` が画面に見えている行だけを描画する。

use super::CsvApp;
use crate::data;
use eframe::egui;
use egui_extras::{Column, TableBuilder};

/// 表示行リストのキャッシュキー（文書の世代番号, 絞り込み文字列, 並べ替え）。
/// どれか1つでも変われば作り直す。
pub(super) type ViewKey = (u64, String, Option<(usize, bool)>);

/// 絞り込み・並べ替え後の表示行（元の行番号）のキャッシュ。
pub(super) struct ViewCache {
    pub(super) key: ViewKey,
    pub(super) rows: Vec<usize>,
    /// 直近に確認した（選択行, 表示に含まれるか）。`rows` を作り直すとキャッシュごと消える。
    /// 再描画のたびに `rows` 全体を検索しないためのもの。
    pub(super) selection_check: Option<(usize, bool)>,
}

impl CsvApp {
    /// 現在の絞り込み・並べ替え条件に合わせて `view_cache` を最新にする。
    /// 条件が前回と同じなら何もしない。
    /// 作り直したときは、選択行が表示から外れていれば選択を解除する（見えない行を誤って削除しないため）。
    pub(super) fn ensure_view(&mut self) {
        let Some(doc) = &self.doc else { return };
        let key = (doc.generation, self.filter.clone(), self.sort);
        if self.view_cache.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        let mut rows = data::filter_rows(&doc.table, &self.filter);
        if let Some((col, asc)) = self.sort {
            data::sort_rows(&doc.table, &mut rows, col, asc);
        }
        if self.selected_row.is_some_and(|r| !rows.contains(&r)) {
            self.selected_row = None;
        }
        self.view_cache = Some(ViewCache { key, rows, selection_check: None });
    }

    /// 選択行があり、かつ現在の表示（絞り込み後）に含まれていれば、その行番号を返す。
    /// 判定結果は表示キャッシュに記録し、選択か表示が変わるまで再利用する（毎フレームの呼び出し用）。
    pub(super) fn visible_selected_row(&mut self) -> Option<usize> {
        self.ensure_view();
        let r = self.selected_row?;
        let view = self.view_cache.as_mut()?;
        let visible = match view.selection_check {
            Some((checked, visible)) if checked == r => visible,
            _ => {
                let visible = view.rows.contains(&r);
                view.selection_check = Some((r, visible));
                visible
            }
        };
        visible.then_some(r)
    }

    /// [`Self::visible_selected_row`] と同じ判定を、記録を使わずに行う（削除など取り返しのつかない操作の直前用）。
    pub(super) fn visible_selected_row_fresh(&mut self) -> Option<usize> {
        self.ensure_view();
        let r = self.selected_row?;
        self.view_cache.as_ref().is_some_and(|v| v.rows.contains(&r)).then_some(r)
    }

    /// 表を描画する。
    ///
    /// - 見出しクリック: 昇順 → 降順 → 解除 の順に並べ替えを切り替える
    /// - 行番号クリック: 行を選択 ／ セルクリック: 行と列を選択
    /// - セルのダブルクリック: 編集開始。Enter・フォーカス移動で確定、Esc で取り消し
    ///
    /// 描画中は `self` を借用しているため、操作は一旦ローカル変数に記録し、描画後にまとめて反映する。
    pub(super) fn table_view(&mut self, ui: &mut egui::Ui) {
        self.ensure_view();
        // 描画の間だけ取り出し（複製はしない）、最後に戻す。
        let Some(view) = self.view_cache.take() else { return };
        let Some(doc) = self.doc.as_ref() else { return };
        let rows = &view.rows;
        let ncols = doc.table.col_count();
        let row_height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let mut commit = false;
        let mut cancel = false;
        let mut start_edit: Option<(usize, usize)> = None;
        let mut new_sort = None;
        let mut new_selection = None;

        egui::ScrollArea::horizontal().show(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::auto().at_least(50.0))
                .columns(Column::initial(120.0).at_least(40.0).clip(true), ncols)
                .header(row_height, |mut header| {
                    header.col(|ui| {
                        ui.strong("#");
                    });
                    for (c, title) in doc.table.headers.iter().enumerate() {
                        header.col(|ui| {
                            let arrow = match self.sort {
                                Some((sc, true)) if sc == c => " ▲",
                                Some((sc, false)) if sc == c => " ▼",
                                _ => "",
                            };
                            let label = format!("{title}{arrow}");
                            if ui
                                .add(egui::Label::new(egui::RichText::new(label).strong()).sense(egui::Sense::click()))
                                .on_hover_text("クリックでソート")
                                .clicked()
                            {
                                new_sort = Some(match self.sort {
                                    Some((sc, true)) if sc == c => Some((c, false)),
                                    Some((sc, false)) if sc == c => None,
                                    _ => Some((c, true)),
                                });
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(row_height, rows.len(), |mut row| {
                        let r = rows[row.index()];
                        row.set_selected(self.selected_row == Some(r));
                        row.col(|ui| {
                            if ui.add(egui::Label::new((r + 1).to_string()).sense(egui::Sense::click())).clicked() {
                                new_selection = Some((r, None));
                            }
                        });
                        // normalize 済みなので、どの行も列数は見出しと同じ。
                        for (c, cell) in doc.table.rows[r].iter().enumerate() {
                            row.col(|ui| match &mut self.editing {
                                Some((er, ec, buf)) if *er == r && *ec == c => {
                                    let resp = ui.add(egui::TextEdit::singleline(buf).desired_width(f32::INFINITY));
                                    if !resp.has_focus() && !resp.lost_focus() {
                                        resp.request_focus();
                                    }
                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                        cancel = true;
                                    } else if resp.lost_focus() {
                                        commit = true;
                                    }
                                }
                                _ => {
                                    let color = ui.visuals().widgets.inactive.text_color();
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(cell.as_str()).color(color))
                                            .truncate()
                                            .selectable(false),
                                    );
                                    // 空セルはラベルの幅が 0 になりクリックできないため、セル全体でクリックを受ける。
                                    let resp = ui.interact(
                                        ui.max_rect(),
                                        ui.scope_id().with(("cell", r, c)),
                                        egui::Sense::click(),
                                    );
                                    if resp.clicked() {
                                        new_selection = Some((r, Some(c)));
                                    }
                                    if resp.double_clicked() {
                                        start_edit = Some((r, c));
                                    }
                                }
                            });
                        }
                    });
                });
        });
        self.view_cache = Some(view);

        if cancel {
            self.cancel_editing();
        } else if commit {
            self.commit_editing();
        }
        if let Some((r, c)) = new_selection {
            self.selected_row = Some(r);
            if let Some(c) = c {
                self.selected_col = c;
            }
        }
        if let Some((r, c)) = start_edit {
            self.begin_edit(r, c);
        }
        if let Some(s) = new_sort {
            self.sort = s;
        }
    }
}
