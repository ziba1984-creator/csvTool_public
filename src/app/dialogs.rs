//! モーダルダイアログ（未保存の確認、不正バイトを含むファイルの上書き確認、メッセージ）。
//!
//! ダイアログ表示中は `CsvApp::dialog` が `Some` になり、ショートカットや読み込み完了処理は保留される。

use super::CsvApp;
use crate::document::Document;
use eframe::egui;
use std::path::PathBuf;

/// 未保存確認の後で実行する操作。
pub(super) enum PendingAction {
    /// 読み込み済みの別文書に切り替える。
    Replace(Box<Document>),
    /// 区切り文字を `delimiter`（`None` は自動判定）にして `path` を読み込み直す。
    /// 保存を選んだ場合は保存後の内容を読み込む。
    Reload { path: PathBuf, delimiter: Option<u8> },
    /// アプリを終了する。
    Close,
}

/// 表示中のダイアログの種類と、選択後に必要な情報。
pub(super) enum Dialog {
    /// 未保存の変更がある状態で `PendingAction` を行おうとした。
    Unsaved(PendingAction),
    /// 不正バイトを置換した文書を元ファイル `target` に上書きしようとした。
    /// `then` は保存成功後に実行する操作。
    LossyOverwrite { target: PathBuf, then: Option<PendingAction> },
    /// OK ボタンだけのお知らせ（エラーや警告）。
    Message { title: String, body: String },
}

/// ダイアログのボタン選択。ダイアログごとに意味が異なる（[`CsvApp::show_dialog`] 参照）。
enum Choice {
    /// 未保存確認: 保存 ／ 上書き確認: 上書き保存
    Save,
    /// 未保存確認: 保存しない ／ 上書き確認: 名前を付けて保存
    Discard,
    /// キャンセル、OK、または Esc・枠外クリックで閉じた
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
        let Some(choice) = choice else {
            self.dialog = Some(dialog);
            return;
        };
        match (dialog, choice) {
            (Dialog::Unsaved(a), Choice::Save) => self.request_save(false, Some(a)),
            // 変更を捨てて読み込み直す。完了時に再び未保存確認が出ないようにする。
            (Dialog::Unsaved(PendingAction::Reload { path, delimiter }), Choice::Discard) => {
                self.start_load_with(path, delimiter, true)
            }
            (Dialog::Unsaved(a), Choice::Discard) => self.perform(a),
            (Dialog::Unsaved(_), Choice::Cancel) => self.status = "操作をキャンセルしました".into(),
            (Dialog::LossyOverwrite { target, then }, Choice::Save) => self.save_to(target, then),
            (Dialog::LossyOverwrite { then, .. }, Choice::Discard) => self.save_as_keeping_path(then),
            (Dialog::LossyOverwrite { .. }, Choice::Cancel) | (Dialog::Message { .. }, _) => {}
        }
    }

    /// 「名前を付けて保存」を行う。キャンセル・失敗時は元の保存先パスを残す。
    fn save_as_keeping_path(&mut self, then: Option<PendingAction>) {
        let Some(doc) = &mut self.doc else { return };
        // パスを外すと request_save が保存先を尋ねる経路に入る。
        let original = doc.path.take();
        self.request_save(true, then);
        if let Some(doc) = &mut self.doc
            && doc.path.is_none()
        {
            doc.path = original;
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
                PendingAction::Close => "終了する前に",
            };
            ui.label(format!("{what}「{name}」への変更を保存しますか？"));
            ui.add_space(8.0);
            three_buttons(ui, "保存", "保存しない")
        }
        Dialog::LossyOverwrite { .. } => {
            ui.heading("元ファイルを上書きしますか？");
            ui.label("読み込み時に不正なバイト列を置換文字（�）へ変換しています。上書きすると元のバイト列は失われます。別名で保存することもできます。");
            ui.add_space(8.0);
            three_buttons(ui, "上書き保存", "名前を付けて保存")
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
