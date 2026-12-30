//! グラフパネル（折れ線・散布図・棒グラフ）。
//!
//! 数値への変換と間引きは [`data::build_series`] が行い、結果は [`PlotCache`] に保持する。
//! 設定やデータが変わらない限り、毎フレームの再計算はしない。

use super::CsvApp;
use super::table::ViewKey;
use crate::data::{self, Series};
use eframe::egui;
use egui_plot::PlotPoints;

/// 1系列あたりの最大描画点数。これを超える系列は間引く（各区間の最小・最大は残す）。
const MAX_PLOT_POINTS: usize = 20_000;

/// グラフの種類。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PlotKind {
    Line,
    Scatter,
    Bar,
}

/// グラフパネルの設定。
pub(super) struct PlotSettings {
    /// X 軸に使う列。`None` なら行番号。
    pub(super) x_col: Option<usize>,
    /// Y 軸に使う列（複数可、選択した順）。
    pub(super) y_cols: Vec<usize>,
    pub(super) kind: PlotKind,
    /// true なら表の絞り込み・並び順に従って描画する。false ならファイル全体をファイルの順序で描画する。
    pub(super) follow_table: bool,
}

impl Default for PlotSettings {
    /// 初期設定: X 軸は行番号、Y 軸は未選択、折れ線、表との連動なし。
    fn default() -> Self {
        Self { x_col: None, y_cols: Vec::new(), kind: PlotKind::Line, follow_table: false }
    }
}

/// 描画用系列のキャッシュ。
pub(super) struct PlotCache {
    /// (文書の世代番号, X 列, Y 列, 連動中なら表示行のキー)。どれかが変われば作り直す。
    key: (u64, Option<usize>, Vec<usize>, Option<ViewKey>),
    series: Vec<Series>,
}

impl CsvApp {
    /// グラフパネルを描画する。上部に軸・種類の設定、下部にグラフ本体を表示する。
    pub(super) fn plot_panel(&mut self, ui: &mut egui::Ui) {
        if self.plot.follow_table {
            self.ensure_view();
        }
        let Some(doc) = self.doc.as_ref() else { return };
        let headers = &doc.table.headers;
        ui.heading("グラフ");
        egui::ComboBox::from_label("X軸")
            .selected_text(self.plot.x_col.map_or("行番号", |c| headers[c].as_str()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.plot.x_col, None, "行番号");
                for (i, h) in headers.iter().enumerate() {
                    ui.selectable_value(&mut self.plot.x_col, Some(i), h);
                }
            });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.plot.kind, PlotKind::Line, "折れ線");
            ui.selectable_value(&mut self.plot.kind, PlotKind::Scatter, "散布図");
            ui.selectable_value(&mut self.plot.kind, PlotKind::Bar, "棒");
        });
        ui.checkbox(&mut self.plot.follow_table, "表の絞り込み・並び順に連動");
        ui.label("Y軸（複数可）:");
        egui::ScrollArea::vertical().id_salt("ycols").max_height(150.0).show(ui, |ui| {
            for (i, h) in headers.iter().enumerate() {
                let mut on = self.plot.y_cols.contains(&i);
                if ui.checkbox(&mut on, h).changed() {
                    if on {
                        self.plot.y_cols.push(i);
                    } else {
                        self.plot.y_cols.retain(|&c| c != i);
                    }
                }
            }
        });

        let view = self.plot.follow_table.then_some(self.view_cache.as_ref()).flatten();
        let key = (doc.generation, self.plot.x_col, self.plot.y_cols.clone(), view.map(|v| v.key.clone()));
        if self.plot_cache.as_ref().is_none_or(|c| c.key != key) {
            let rows = view.map(|v| v.rows.as_slice());
            let series = data::build_series(&doc.table, rows, self.plot.x_col, &self.plot.y_cols, MAX_PLOT_POINTS);
            self.plot_cache = Some(PlotCache { key, series });
        }
        let Some(cache) = self.plot_cache.as_ref() else { return };

        let scope = match view {
            Some(v) => format!("表示中の {} 行を表の順序で描画", v.rows.len()),
            None => format!("全 {} 行をファイルの順序で描画", doc.table.rows.len()),
        };
        let thinned = cache.series.iter().any(|s| s.points.len() < s.source_len);
        ui.weak(if thinned {
            format!("{scope}（最大 {MAX_PLOT_POINTS} 点に間引き、各区間の最小・最大を保持）")
        } else {
            scope
        });
        ui.separator();

        let kind = self.plot.kind;
        egui_plot::Plot::new("plot").legend(egui_plot::Legend::default()).show(ui, |pui| {
            for s in &cache.series {
                // 点列は複製せずに借用で渡す。
                let pts = PlotPoints::Borrowed(&s.points);
                match kind {
                    PlotKind::Line => pui.line(egui_plot::Line::new(s.name.as_str(), pts)),
                    PlotKind::Scatter => pui.points(egui_plot::Points::new(s.name.as_str(), pts).radius(2.0)),
                    PlotKind::Bar => {
                        let bars = s.points.iter().map(|p| egui_plot::Bar::new(p.x, p.y)).collect();
                        pui.bar_chart(egui_plot::BarChart::new(s.name.as_str(), bars))
                    }
                }
            }
        });
    }
}
