//! ファイルの読み込み・保存と、それに伴う文書の入れ替え。
//!
//! 読み込みは別スレッドで行い、結果は [`CsvApp::poll_load`] が毎フレーム確認する。
//! 保存は UI スレッドで同期的に行う。

use super::CsvApp;
use super::dialogs::{Dialog, PendingAction};
use crate::csv_io;
use crate::data;
use crate::document::Document;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

impl CsvApp {
    /// `path` の読み込みを別スレッドで開始する（区切り文字は自動判定）。完了すると再描画が要求される。
    pub(super) fn start_load(&mut self, path: PathBuf) {
        self.start_load_with(path, None, false);
    }

    /// `path` の読み込みを別スレッドで開始する。`delimiter` が `Some` なら区切り文字をそれに固定する。
    /// `discard_changes` が true なら、完了時に未保存確認をせず現在の文書を置き換える。
    pub(super) fn start_load_with(&mut self, path: PathBuf, delimiter: Option<u8>, discard_changes: bool) {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(csv_io::load(&p, delimiter));
            ctx.request_repaint();
        });
        self.status = format!("読み込み中: {}", path.display());
        self.loading = Some((path, rx));
        self.load_discards_changes = discard_changes;
    }

    /// 区切り文字を読み直しの対象にできるファイル（開いている文書、なければ直近に読み込みに失敗したファイル）。
    pub(super) fn reload_target(&self) -> Option<&PathBuf> {
        match &self.doc {
            Some(d) => d.path.as_ref(),
            None => self.failed_path.as_ref(),
        }
    }

    /// 区切り文字を `delimiter`（`None` は自動判定）にして、[`Self::reload_target`] を読み込み直す。
    /// 未保存の変更があれば先に確認し、保存した場合は保存後の内容を読み込み直す。
    pub(super) fn reload_with_delimiter(&mut self, delimiter: Option<u8>) {
        if self.dialog.is_some() || self.loading.is_some() {
            return;
        }
        self.commit_editing();
        let Some(path) = self.reload_target().cloned() else { return };
        if self.is_dirty() {
            self.dialog = Some(Dialog::Unsaved(PendingAction::Reload { path, delimiter }));
        } else {
            self.start_load_with(path, delimiter, false);
        }
    }

    /// 読み込みが終わっていれば結果を処理する。
    /// 未保存の確認は読み込み完了時に行うため、読み込み中に加えた編集も確認の対象になる。
    pub(super) fn poll_load(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let Some((path, rx)) = &self.loading else { return };
        let Ok(result) = rx.try_recv() else { return };
        let path = path.clone();
        self.loading = None;
        let discard = std::mem::take(&mut self.load_discards_changes);
        match result {
            Ok(l) => {
                let doc = Box::new(Document::from_loaded(path, l));
                self.commit_editing();
                if self.is_dirty() && !discard {
                    self.dialog = Some(Dialog::Unsaved(PendingAction::Replace(doc)));
                } else {
                    self.install(*doc);
                }
            }
            Err(e) => {
                self.status = e.clone();
                let body = if e.starts_with("読み込み失敗") {
                    e
                } else {
                    format!("{e}\n\nツールバーの「読込区切り」で区切り文字を指定して読み込み直せます。")
                };
                self.failed_path = Some(path);
                self.dialog = Some(Dialog::Message { title: "読み込みエラー".into(), body });
            }
        }
    }

    /// 文書を現在の文書として設定し、表示状態（絞り込み・選択・キャッシュ等）を初期化する。
    /// グラフの Y 軸には最初の数値列を自動で選ぶ。
    fn install(&mut self, doc: Document) {
        self.status = format!("読み込みました: {}", doc.display_name());
        if doc.lossy {
            self.dialog = Some(Dialog::Message {
                title: "文字コードの警告".into(),
                body: format!(
                    "このファイルには {} として不正なバイト列が含まれていたため、一部を置換文字（�）で表示しています。\n保存すると元のバイト列は失われます。",
                    doc.encoding.label()
                ),
            });
        }
        self.plot.x_col = None;
        self.plot.y_cols = (0..doc.table.col_count())
            .find(|&c| data::column_is_numeric(&doc.table, c))
            .into_iter()
            .collect();
        self.doc = Some(doc);
        self.failed_path = None;
        self.sort = None;
        self.filter.clear();
        self.selected_row = None;
        self.editing = None;
        self.view_cache = None;
        self.plot_cache = None;
    }

    /// 未保存確認の後に保留していた操作（別ファイルへの切り替え、終了）を実行する。
    pub(super) fn perform(&mut self, action: PendingAction) {
        match action {
            PendingAction::Replace(doc) => self.install(*doc),
            PendingAction::Reload { path, delimiter } => self.start_load_with(path, delimiter, false),
            PendingAction::Close => {
                self.allow_close = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// 「開く」ダイアログを表示し、選ばれたファイルの読み込みを開始する。
    pub(super) fn open_dialog(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        self.commit_editing();
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("CSV / TSV", &["csv", "tsv", "txt"])
            .add_filter("すべて", &["*"])
            .pick_file()
        {
            self.start_load(p);
        }
    }

    /// ウィンドウにドロップされたファイルがあれば読み込みを開始する（ダイアログ表示中は無視）。
    pub(super) fn handle_dropped_files(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let dropped = self.ctx.input(|i| {
            i.raw.dropped_files.iter().find_map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()))
        });
        if let Some(path) = dropped {
            self.start_load(path);
        }
    }

    /// 保存を要求する。`save_as` が true か保存先が未定なら保存先を尋ねる。
    /// 不正バイトを置換した文書を元ファイルへ上書きする場合は、先に確認ダイアログを出す。
    /// `then` は保存に成功した場合だけ実行する。
    pub(super) fn request_save(&mut self, save_as: bool, then: Option<PendingAction>) {
        self.commit_editing();
        let Some(doc) = &self.doc else { return };
        let target = match (&doc.path, save_as) {
            (Some(p), false) => p.clone(),
            _ => match rfd::FileDialog::new()
                .add_filter("CSV", &["csv", "tsv", "txt"])
                .set_file_name(doc.display_name())
                .save_file()
            {
                Some(p) => p,
                None => {
                    self.status = "保存をキャンセルしました".into();
                    return;
                }
            },
        };
        // 別名保存で原本を選び直した場合や、相対・絶対など表記が違う場合も原本への上書きとみなす。
        if doc.lossy && doc.path.as_deref().is_some_and(|p| same_file(p, &target)) {
            self.dialog = Some(Dialog::LossyOverwrite { target, then });
            return;
        }
        self.save_to(target, then);
    }

    /// 確認なしで `target` に保存する。成功したら保存済みとして記録し、`then` を実行する。
    /// 失敗したらエラーダイアログを出し、`then` は実行しない。
    ///
    /// 保存前に読み込んだ同じファイルの内容（`then` の切り替え先や、読み込み中の結果）は
    /// 保存によって古くなるため破棄し、保存した内容を表示し続ける。
    pub(super) fn save_to(&mut self, target: PathBuf, then: Option<PendingAction>) {
        let Some(doc) = &mut self.doc else { return };
        match csv_io::save(&target, &doc.table, doc.delimiter, doc.encoding, doc.line_ending) {
            Ok(()) => {
                self.status = format!("保存しました: {}", target.display());
                doc.mark_saved();
                if self.loading.as_ref().is_some_and(|(p, _)| same_file(p, &target)) {
                    self.loading = None;
                }
                let stale = matches!(&then, Some(PendingAction::Replace(new))
                    if new.path.as_deref().is_some_and(|p| same_file(p, &target)));
                if let Some(doc) = &mut self.doc {
                    doc.path = Some(target);
                }
                match then {
                    Some(_) if stale => {}
                    Some(a) => self.perform(a),
                    None => {}
                }
            }
            Err(e) => {
                self.status = e.clone();
                self.dialog = Some(Dialog::Message { title: "保存エラー".into(), body: e });
            }
        }
    }
}

/// 2つのパスが同じファイルを指すか判定する。Windows の大文字小文字や `..` などの表記の違いを
/// 吸収するため正規化して比べ、正規化できない場合はそのまま比べる。
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::same_file;

    #[test]
    fn same_file_ignores_path_spelling() {
        let dir = std::env::temp_dir().join(format!("csvtool-same-file-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file = dir.join("a.csv");
        std::fs::write(&file, "x\n").unwrap();
        let other = dir.join("b.csv");
        std::fs::write(&other, "y\n").unwrap();

        assert!(same_file(&file, &dir.join("sub").join("..").join("a.csv")));
        #[cfg(windows)]
        assert!(same_file(&file, &dir.join("A.CSV")));
        assert!(!same_file(&file, &other));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
