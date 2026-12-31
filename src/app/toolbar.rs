//! 画面上部のツールバー（ファイル操作、元に戻す、行操作、保存文字コード、絞り込み、グラフ切替）。

use super::CsvApp;
use crate::csv_io::{self, TextEncoding};
use eframe::egui;

impl CsvApp {
    /// ツールバーを描画し、押されたボタンの処理を呼ぶ。
    /// 文書が開かれていない間は「開く」以外を無効化・非表示にする。
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("📂 開く").on_hover_text("Ctrl+O").clicked() {
                self.open_dialog();
            }
            let has_doc = self.doc.is_some();
            if ui.add_enabled(has_doc, egui::Button::new("💾 保存")).on_hover_text("Ctrl+S").clicked() {
                self.request_save(false, None);
            }
            if ui.add_enabled(has_doc, egui::Button::new("名前を付けて保存")).clicked() {
                self.request_save(true, None);
            }
            self.delimiter_combo(ui);
            let Some(doc) = &self.doc else { return };
            // セル編集中なら「元に戻す」で入力内容を取り消せるため、履歴が空でも有効にする。
            let (can_undo, can_redo) = (doc.can_undo() || self.editing.is_some(), doc.can_redo());
            ui.separator();
            if ui.add_enabled(can_undo, egui::Button::new("↶ 元に戻す")).on_hover_text("Ctrl+Z").clicked() {
                self.undo();
            }
            if ui.add_enabled(can_redo, egui::Button::new("↷ やり直し")).on_hover_text("Ctrl+Y").clicked() {
                self.redo();
            }
            ui.separator();
            if ui.button("＋ 行追加").clicked() {
                self.add_row();
            }
            let can_delete = self.visible_selected_row().is_some();
            if ui.add_enabled(can_delete, egui::Button::new("－ 行削除")).clicked() {
                self.delete_row();
            }
            ui.separator();
            // 保存時の文字コード。読み込み時に判定した値が初期値。
            if let Some(doc) = &mut self.doc {
                egui::ComboBox::from_id_salt("enc")
                    .selected_text(format!("保存: {}", doc.encoding.label()))
                    .show_ui(ui, |ui| {
                        for e in TextEncoding::ALL {
                            ui.selectable_value(&mut doc.encoding, e, e.label());
                        }
                    });
            }
            ui.separator();
            ui.label("🔍");
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("フィルタ").desired_width(160.0));
            ui.separator();
            ui.toggle_value(&mut self.show_plot, "📈 グラフ");
        });
    }

    /// 読み込み時の区切り文字を選ぶコンボボックス。選ぶとその区切り文字でファイルを読み込み直す。
    /// 開いている文書がなくても、直近に読み込みに失敗したファイルがあれば使える。
    /// 保存時も読み込んだ区切り文字を使う（保存時だけ区切り文字を変える機能ではない）。
    fn delimiter_combo(&mut self, ui: &mut egui::Ui) {
        let enabled = self.reload_target().is_some() && self.loading.is_none();
        let current = self.doc.as_ref().map(|d| (d.delimiter, d.delimiter_manual));
        let text = match current {
            Some((d, false)) => format!("読込区切り: 自動（{}）", csv_io::delimiter_label(d)),
            Some((d, true)) => format!("読込区切り: {}", csv_io::delimiter_label(d)),
            None => "読込区切り".to_owned(),
        };
        let mut picked: Option<Option<u8>> = None;
        ui.add_enabled_ui(enabled, |ui| {
            egui::ComboBox::from_id_salt("delimiter")
                .selected_text(text)
                .show_ui(ui, |ui| {
                    let auto = current.is_some_and(|(_, manual)| !manual);
                    if ui.selectable_label(auto, "自動判定").clicked() {
                        picked = Some(None);
                    }
                    for d in csv_io::DELIMITERS {
                        let selected = current == Some((d, true));
                        if ui.selectable_label(selected, csv_io::delimiter_label(d)).clicked() {
                            picked = Some(Some(d));
                        }
                    }
                })
                .response
                .on_hover_text("区切り文字を指定してファイルを読み込み直します（保存も同じ区切り文字で行います）");
        });
        if let Some(d) = picked {
            self.reload_with_delimiter(d);
        }
    }
}
