//! キーボードショートカットと、ウィンドウを閉じる要求の処理。

use super::CsvApp;
use super::dialogs::{Dialog, PendingAction};
use eframe::egui;

impl CsvApp {
    /// ショートカットキーを処理する。ダイアログ表示中は何もしない。
    ///
    /// - Ctrl+O: 開く ／ Ctrl+S: 上書き保存（常に有効）
    /// - Ctrl+Z / Ctrl+Y: 元に戻す／やり直し（セル編集中やフィルタ欄など、文字入力欄に
    ///   フォーカスがある間は入力欄自身の元に戻すに任せるため無効）
    /// - F2 / Enter: 選択セルの編集開始（入力欄にフォーカスがないときだけ）
    pub(super) fn handle_shortcuts(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let ctx = self.ctx.clone();
        let (open, save) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
            )
        });
        let (undo, redo) = if self.editing.is_some() || ctx.text_edit_focused() {
            (false, false)
        } else {
            ctx.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z),
                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y),
                )
            })
        };
        if save {
            self.request_save(false, None);
        }
        if open {
            self.open_dialog();
        }
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if self.editing.is_none()
            && let Some(r) = self.selected_row
            && ctx.memory(|m| m.focused().is_none())
            && ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::F2)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            })
        {
            self.begin_edit(r, self.selected_col);
        }
    }

    /// ウィンドウの閉じる要求を処理する。未保存の変更があれば終了を取り消し、確認ダイアログを出す。
    /// 確認で「保存」「保存しない」が選ばれると `allow_close` が立ち、次の要求で終了する。
    pub(super) fn handle_close_request(&mut self) {
        if !self.ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        self.commit_editing();
        if self.is_dirty() {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !matches!(self.dialog, Some(Dialog::Unsaved(_))) {
                self.dialog = Some(Dialog::Unsaved(PendingAction::Close));
            }
        }
    }
}
