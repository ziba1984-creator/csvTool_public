//! モーダルダイアログ（未保存の確認、元の内容が失われる上書きの確認、読み込みエラー、メッセージ）。
//!
//! ダイアログ表示中は `CsvApp::dialog` が `Some` になり、ショートカットや読み込み完了処理は保留される。

use super::CsvApp;
use super::file_ops::{DocState, LoadPurpose};
use crate::csv_io;
use crate::document::Document;
use eframe::egui;
use std::path::PathBuf;

/// 未保存確認の後で実行する操作。
pub(super) enum PendingAction {
    /// 読み込み済みの別文書に切り替える。
    Replace(Box<Document>),
    /// 開いている文書を、区切り文字 `delimiter`（`None` は自動判定）で読み直す。
    /// 読み直すのは実行時点の文書の保存先なので、別名で保存した場合は保存先を読む。
    Reload { delimiter: Option<u8> },
    /// 区切り文字を変えて読み直した結果 `doc` に切り替える（読み込み中に文書が編集された場合の確認用）。
    /// 「保存」を選んだ場合は、保存後の内容を `delimiter` で読み直す。
    Reparsed { doc: Box<Document>, delimiter: Option<u8> },
    /// アプリを終了する。
    Close,
}

/// 表示中のダイアログの種類と、選択後に必要な情報。
pub(super) enum Dialog {
    /// 未保存の変更がある状態で `PendingAction` を行おうとした。
    Unsaved(PendingAction),
    /// 読み込み時に内容が変わった文書を元ファイル `target` に上書きしようとした。
    /// `reasons` は変わった内容の説明、`then` は保存成功後に実行する操作。
    LossyOverwrite { target: PathBuf, reasons: Vec<String>, then: Option<PendingAction> },
    /// `path` の読み込みに失敗した。`reparse` なら開いている文書の再解析だった。
    /// `retry` なら区切り文字を指定して再試行するボタンを出す。
    LoadFailed { path: PathBuf, message: String, reparse: bool, retry: bool },
    /// OK ボタンだけのお知らせ（エラーや警告）。
    Message { title: String, body: String },
}

/// ダイアログのボタン選択。ダイアログごとに意味が異なる（[`CsvApp::resolve_dialog`] 参照）。
pub(super) enum Choice {
    /// 未保存確認: 保存 ／ 上書き確認: 上書き保存
    Save,
    /// 未保存確認: 保存しない ／ 上書き確認: 名前を付けて保存
    Discard,
    /// 読み込みエラー: この区切り文字で再試行
    Retry(u8),
    /// キャンセル、OK、閉じる、または Esc・枠外クリックで閉じた
    Cancel,
}

impl CsvApp {
    /// ダイアログがあれば描画し、ボタンが押されたら対応する処理を行う。
    /// 何も選ばれていなければダイアログを次のフレームまで保持する。
    pub(super) fn show_dialog(&mut self) {
        let Some(dialog) = self.dialog.take() else { return };
        let name = self.doc.as_ref().map_or_else(String::new, Document::display_name);
        let mut choice = None;
        let resp = egui::Modal::new(egui::Id::unique("csvtool-dialog")).show(&self.ctx, |ui| {
            ui.set_max_width(460.0);
            choice = dialog_contents(ui, &dialog, &name);
        });
        if choice.is_none() && resp.should_close() {
            choice = Some(Choice::Cancel);
        }
        match choice {
            Some(choice) => self.resolve_dialog(dialog, choice),
            None => self.dialog = Some(dialog),
        }
    }

    /// ダイアログ `dialog` で `choice` が選ばれたときの処理。
    pub(super) fn resolve_dialog(&mut self, dialog: Dialog, choice: Choice) {
        match (dialog, choice) {
            // 読み込み中に編集された再解析結果: 保存後の内容を同じ区切り文字で読み直す。
            (Dialog::Unsaved(PendingAction::Reparsed { delimiter, .. }), Choice::Save) => {
                self.request_save(false, Some(PendingAction::Reload { delimiter }))
            }
            (Dialog::Unsaved(a), Choice::Save) => self.request_save(false, Some(a)),
            // 変更を捨てて読み直す。この時点の状態を記録し、完了時までに変わっていなければ再確認しない。
            (Dialog::Unsaved(PendingAction::Reload { delimiter }), Choice::Discard) => {
                let consent = self.doc.as_ref().map(DocState::of);
                self.start_reparse(delimiter, consent)
            }
            (Dialog::Unsaved(a), Choice::Discard) => self.perform(a),
            (Dialog::Unsaved(_), _) => self.status = "操作をキャンセルしました".into(),
            (Dialog::LossyOverwrite { target, then, .. }, Choice::Save) => self.save_to(target, then),
            // 保存先を尋ねる。原本を選び直した場合は request_save が再びこの確認を出す。
            (Dialog::LossyOverwrite { then, .. }, Choice::Discard) => self.request_save(true, then),
            // 開いている文書の再解析なら再解析として（完了時に必要なら未保存確認）、
            // 別ファイルなら通常の「開く」として再試行する。
            (Dialog::LoadFailed { reparse: true, .. }, Choice::Retry(d)) => self.start_reparse(Some(d), None),
            (Dialog::LoadFailed { path, .. }, Choice::Retry(d)) => {
                self.spawn_load(path, Some(d), None, LoadPurpose::Open)
            }
            (Dialog::LossyOverwrite { .. } | Dialog::LoadFailed { .. } | Dialog::Message { .. }, _) => {}
        }
    }
}

/// ダイアログの中身を描画し、押されたボタンを返す。`name` は文書のファイル名。
fn dialog_contents(ui: &mut egui::Ui, dialog: &Dialog, name: &str) -> Option<Choice> {
    match dialog {
        Dialog::Unsaved(action) => {
            ui.heading("未保存の変更があります");
            let what = match action {
                PendingAction::Replace(_) => "別のファイルを開く前に",
                PendingAction::Reload { .. } => "区切り文字を変えて読み込み直す前に",
                PendingAction::Reparsed { .. } => "読み込み中に変更が加えられました。区切り文字を変えた内容に切り替える前に",
                PendingAction::Close => "終了する前に",
            };
            ui.label(format!("{what}「{name}」への変更を保存しますか？"));
            ui.add_space(8.0);
            three_buttons(ui, "保存", "保存しない")
        }
        Dialog::LossyOverwrite { reasons, .. } => {
            ui.heading("元ファイルを上書きしますか？");
            ui.label("読み込み時に、次のように内容が変わっています。");
            for reason in reasons {
                ui.label(format!("・{reason}"));
            }
            ui.label("上書きすると元の内容は失われます。別名で保存することもできます。");
            ui.add_space(8.0);
            three_buttons(ui, "上書き保存", "名前を付けて保存")
        }
        Dialog::LoadFailed { path, message, retry, .. } => {
            ui.heading("読み込みエラー");
            ui.label(message.as_str());
            ui.add_space(4.0);
            ui.label(format!("ファイル: {}", path.display()));
            ui.add_space(8.0);
            let mut choice = None;
            if *retry {
                ui.label("区切り文字を指定して、このファイルを読み込み直せます。");
                ui.horizontal(|ui| {
                    for d in csv_io::DELIMITERS {
                        if ui.button(format!("{}で再試行", csv_io::delimiter_label(d))).clicked() {
                            choice = Some(Choice::Retry(d));
                        }
                    }
                });
                ui.add_space(4.0);
            }
            if ui.button("閉じる").clicked() {
                choice = Some(Choice::Cancel);
            }
            choice
        }
        Dialog::Message { title, body } => {
            ui.heading(title.as_str());
            ui.label(body.as_str());
            ui.add_space(8.0);
            ui.button("OK").clicked().then_some(Choice::Cancel)
        }
    }
}

/// 「`save` / `discard` / キャンセル」の3ボタンを横に並べ、押されたものを返す。
fn three_buttons(ui: &mut egui::Ui, save: &str, discard: &str) -> Option<Choice> {
    let mut choice = None;
    ui.horizontal(|ui| {
        // 3つとも必ず描画する（else-if で途中を飛ばすとレイアウトがちらつくため）。
        if ui.button(save).clicked() {
            choice = Some(Choice::Save);
        }
        if ui.button(discard).clicked() {
            choice = Some(Choice::Discard);
        }
        if ui.button("キャンセル").clicked() {
            choice = Some(Choice::Cancel);
        }
    });
    choice
}
