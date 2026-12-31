//! 画面下部のステータスバー。

use super::CsvApp;
use crate::csv_io;
use eframe::egui;

impl CsvApp {
    /// ステータスバーを描画する。表示内容（左から）:
    /// 読み込み中スピナー、行数×列数・文字コード・区切り文字・改行コード（毎フレーム最新値を表示）、
    /// 直近のメッセージ、絞り込み後の表示行数、不正バイト置換の警告。
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.loading.is_some() {
                ui.spinner();
            }
            if let Some(d) = &self.doc {
                ui.label(format!(
                    "{} 行 × {} 列 / {} / 区切り {}（{}） / 改行 {}",
                    d.table.rows.len(),
                    d.table.col_count(),
                    d.encoding.label(),
                    csv_io::delimiter_label(d.delimiter),
                    if d.delimiter_manual { "指定" } else { "自動判定" },
                    d.line_ending.label()
                ));
                ui.separator();
            }
            ui.label(&self.status);
            if self.doc.is_some() {
                self.ensure_view();
                let n = self.view_cache.as_ref().map_or(0, |v| v.rows.len());
                ui.separator();
                ui.label(format!("表示 {n} 行"));
            }
            if self.doc.as_ref().is_some_and(|d| d.lossy) {
                ui.separator();
                ui.colored_label(ui.visuals().warn_fg_color, "⚠ 不正なバイトを置換して表示中");
            }
        });
    }
}
