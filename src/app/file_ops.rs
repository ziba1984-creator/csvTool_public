//! ファイルの読み込み・保存と、それに伴う文書の入れ替え。
//!
//! 読み込みは別スレッドで行い、結果は [`CsvApp::poll_load`] が毎フレーム確認する。
//! 保存は UI スレッドで同期的に行う。
//!
//! 読み込みには2つの目的がある（[`LoadPurpose`]）。
//! - 別のファイルを開く: 完了時に未保存の変更があれば、置き換える前に確認する。
//! - 開いている文書を区切り文字を変えて読み直す（再解析）: 常に文書の現在の保存先から読む。

use super::CsvApp;
use super::dialogs::{Dialog, PendingAction};
use crate::csv_io::{self, TextEncoding};
use crate::data;
use crate::document::Document;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

/// 読み込みの目的。完了時の扱いが異なる。
pub(super) enum LoadPurpose {
    /// 別のファイルを開く（読み込みに失敗したファイルの再試行も含む）。
    Open,
    /// 開いている文書を、区切り文字 `delimiter`（`None` は自動判定）で読み直す。
    Reparse {
        delimiter: Option<u8>,
        /// 未保存確認で「保存しない」を選んだ時点の文書の状態。
        /// この読み込み要求に限り、完了時に状態が変わっていなければ確認なしで置き換える。
        discard_consent: Option<DocState>,
    },
}

/// 「変更を捨てる」同意が、文書のどの状態に対するものかを表す（変更世代と保存文字コード）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct DocState {
    generation: u64,
    encoding: TextEncoding,
}

impl DocState {
    pub(super) fn of(doc: &Document) -> Self {
        Self { generation: doc.generation, encoding: doc.encoding }
    }
}

/// 実行中の読み込み要求。
pub(super) struct LoadRequest {
    /// 読み込んでいるファイル。
    pub(super) path: PathBuf,
    pub(super) purpose: LoadPurpose,
    /// 読み込みスレッドから結果を受け取るチャネル。
    pub(super) rx: Receiver<Result<csv_io::Loaded, String>>,
}

/// 再解析の結果を受け取ったとき、置き換える前に未保存確認が必要か。
/// 未保存の変更があり、それが「保存しない」に同意した時点から変わっている（または同意がない）場合に確認する。
/// Undo などで保存済みの状態に戻っていれば確認しない。
fn reparse_needs_confirm(dirty: bool, consent: Option<DocState>, now: Option<DocState>) -> bool {
    dirty && (consent.is_none() || consent != now)
}

impl CsvApp {
    /// `path` を開く読み込みを別スレッドで開始する（区切り文字は自動判定）。完了すると再描画が要求される。
    pub(super) fn start_load(&mut self, path: PathBuf) {
        self.spawn_load(path, None, None, LoadPurpose::Open);
    }

    /// 開いている文書を、区切り文字 `delimiter`（`None` は自動判定）で文書の現在の保存先から読み直す。
    /// 文字コードは再判定せず、最後に読み込みまたは保存したときのものを使う。
    /// `discard_consent` は「保存しない」を選んだ時点の状態（[`LoadPurpose::Reparse`] 参照）。
    pub(super) fn start_reparse(&mut self, delimiter: Option<u8>, discard_consent: Option<DocState>) {
        let Some(doc) = &self.doc else { return };
        let encoding = doc.saved_encoding();
        let Some(path) = doc.path.clone() else { return };
        self.spawn_load(path, delimiter, Some(encoding), LoadPurpose::Reparse { delimiter, discard_consent });
    }

    /// 読み込みスレッドを起動し、`loading` に要求を記録する（実行中の要求があれば置き換える）。
    pub(super) fn spawn_load(
        &mut self,
        path: PathBuf,
        delimiter: Option<u8>,
        known_encoding: Option<TextEncoding>,
        purpose: LoadPurpose,
    ) {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(csv_io::load(&p, delimiter, known_encoding));
            ctx.request_repaint();
        });
        self.status = format!("読み込み中: {}", path.display());
        self.loading = Some(LoadRequest { path, purpose, rx });
    }

    /// ツールバーの「読込区切り」の対象（開いている文書、なければ直近に読み込みに失敗したファイル）。
    pub(super) fn reload_target(&self) -> Option<&PathBuf> {
        match &self.doc {
            Some(d) => d.path.as_ref(),
            None => self.failed_path.as_ref(),
        }
    }

    /// ツールバーの「読込区切り」で区切り文字 `delimiter`（`None` は自動判定）が選ばれたときの処理。
    /// 文書を開いていれば再解析する（未保存の変更があれば先に確認する）。
    /// 文書がなければ、直近に読み込みに失敗したファイルを指定の区切り文字で開き直す。
    pub(super) fn reload_with_delimiter(&mut self, delimiter: Option<u8>) {
        if self.dialog.is_some() || self.loading.is_some() {
            return;
        }
        self.commit_editing();
        if self.doc.is_none() {
            if let Some(path) = self.failed_path.clone() {
                self.spawn_load(path, delimiter, None, LoadPurpose::Open);
            }
            return;
        }
        if self.is_dirty() {
            self.dialog = Some(Dialog::Unsaved(PendingAction::Reload { delimiter }));
        } else {
            self.start_reparse(delimiter, None);
        }
    }

    /// 読み込みが終わっていれば結果を処理する。
    /// 未保存の確認は読み込み完了時に行うため、読み込み中に加えた編集も確認の対象になる。
    pub(super) fn poll_load(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let Some(req) = &self.loading else { return };
        let Ok(result) = req.rx.try_recv() else { return };
        let Some(LoadRequest { path, purpose, .. }) = self.loading.take() else { return };
        let loaded = match result {
            Ok(l) => l,
            Err(e) => {
                self.load_failed(path, e, matches!(purpose, LoadPurpose::Reparse { .. }));
                return;
            }
        };
        self.commit_editing();
        match purpose {
            LoadPurpose::Open => {
                let doc = Box::new(Document::from_loaded(path, loaded));
                if self.is_dirty() {
                    self.dialog = Some(Dialog::Unsaved(PendingAction::Replace(doc)));
                } else {
                    self.install(*doc);
                }
            }
            LoadPurpose::Reparse { delimiter, discard_consent } => {
                // 保存先が変わっていれば、この結果はもう現在の文書のものではない。
                let current = self.doc.as_ref().and_then(|d| d.path.as_deref());
                if !current.is_some_and(|p| same_file(p, &path)) {
                    self.status = "保存先が変わったため、区切り文字の変更を取りやめました".into();
                    return;
                }
                let doc = Box::new(Document::from_loaded(path, loaded));
                let now = self.doc.as_ref().map(DocState::of);
                if reparse_needs_confirm(self.is_dirty(), discard_consent, now) {
                    self.dialog = Some(Dialog::Unsaved(PendingAction::Reparsed { doc, delimiter }));
                } else {
                    self.install(*doc);
                }
            }
        }
    }

    /// 読み込みに失敗したときの処理。開いている文書はそのまま残す。
    /// 区切り文字の問題で失敗した可能性があれば、エラー画面から区切り文字を指定して再試行できるようにする。
    fn load_failed(&mut self, path: PathBuf, message: String, reparse: bool) {
        self.status = message.clone();
        if !reparse {
            self.failed_path = Some(path.clone());
        }
        let retry = !message.starts_with("読み込み失敗");
        self.dialog = Some(Dialog::LoadFailed { path, message, reparse, retry });
    }

    /// 文書を現在の文書として設定し、表示状態（絞り込み・選択・キャッシュ等）を初期化する。
    /// グラフの Y 軸には最初の数値列を自動で選ぶ。
    fn install(&mut self, doc: Document) {
        self.status = format!("読み込みました: {}", doc.display_name());
        let changes = doc.changes.describe();
        if !changes.is_empty() {
            self.status = format!("{}（{}）", self.status, changes.join("、"));
        }
        let mut warnings = Vec::new();
        if doc.lossy {
            warnings.push(format!(
                "このファイルには {} として不正なバイト列が含まれていたため、一部を置換文字（�）で表示しています。\n保存すると元のバイト列は失われます。",
                doc.encoding.label()
            ));
        }
        if doc.changes.unclosed_quote {
            warnings.push(
                "閉じられていない引用符（\"）があるため、それ以降の行が1つのセルにまとめられています。\n元のファイルを確認してください。"
                    .into(),
            );
        }
        if !warnings.is_empty() {
            self.dialog = Some(Dialog::Message { title: "読み込み時の警告".into(), body: warnings.join("\n\n") });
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

    /// 未保存確認の後に保留していた操作を実行する（「保存」なら保存成功後、「保存しない」なら直ちに）。
    pub(super) fn perform(&mut self, action: PendingAction) {
        match action {
            PendingAction::Replace(doc) | PendingAction::Reparsed { doc, .. } => self.install(*doc),
            PendingAction::Reload { delimiter } => self.start_reparse(delimiter, None),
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
    /// 読み込み時に内容が変わった文書（不正バイトの置換、空行の読み飛ばしなど）を元ファイルへ上書きする場合は、先に確認ダイアログを出す。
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
        let mut reasons = doc.changes.describe();
        if doc.lossy {
            reasons.insert(0, "不正なバイト列を置換文字（�）に変換しました".into());
        }
        if !reasons.is_empty() && doc.path.as_deref().is_some_and(|p| same_file(p, &target)) {
            self.dialog = Some(Dialog::LossyOverwrite { target, reasons, then });
            return;
        }
        self.save_to(target, then);
    }

    /// 確認なしで `target` に保存する。成功したら保存済みとして記録し、`then` を実行する。
    /// 失敗したらエラーダイアログを出し、`then` は実行しない。
    ///
    /// 保存前に読み込んだ同じファイルの内容（`then` の切り替え先や、読み込み中の結果）は
    /// 保存によって古くなるため破棄し、保存した内容を表示し続ける。
    /// 区切り文字を変える再解析の途中だった場合は、保存後の内容・保存先から読み直す
    /// （`then` がある場合はそちらを優先する）。
    pub(super) fn save_to(&mut self, target: PathBuf, then: Option<PendingAction>) {
        let Some(doc) = &mut self.doc else { return };
        match csv_io::save(&target, &doc.table, doc.delimiter, doc.encoding, doc.line_ending) {
            Ok(()) => {
                self.status = format!("保存しました: {}", target.display());
                doc.mark_saved();
                let resume_reparse = match self.loading.take() {
                    Some(LoadRequest { purpose: LoadPurpose::Reparse { delimiter, .. }, .. }) => Some(delimiter),
                    Some(req) if same_file(&req.path, &target) => None,
                    other => {
                        self.loading = other;
                        None
                    }
                };
                let stale = matches!(&then, Some(PendingAction::Replace(new))
                    if new.path.as_deref().is_some_and(|p| same_file(p, &target)));
                if let Some(doc) = &mut self.doc {
                    doc.path = Some(target);
                }
                match then {
                    Some(_) if stale => {}
                    Some(a) => self.perform(a),
                    None => {
                        if let Some(delimiter) = resume_reparse {
                            self.start_reparse(delimiter, None);
                            self.status = "保存しました。保存した内容を指定の区切り文字で読み直しています".into();
                        }
                    }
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
    use super::{DocState, reparse_needs_confirm, same_file};
    use crate::csv_io::TextEncoding;

    #[test]
    fn reparse_confirm_depends_on_consented_state() {
        let s = |generation, encoding| Some(DocState { generation, encoding });
        let consent = s(3, TextEncoding::Utf8);
        assert!(!reparse_needs_confirm(true, consent, s(3, TextEncoding::Utf8)));
        assert!(reparse_needs_confirm(true, consent, s(4, TextEncoding::Utf8)));
        assert!(reparse_needs_confirm(true, consent, s(3, TextEncoding::ShiftJis)));
        assert!(reparse_needs_confirm(true, None, s(3, TextEncoding::Utf8)));
        // Undo などで保存済みの状態に戻っていれば、同意時点と違っても確認しない。
        assert!(!reparse_needs_confirm(false, consent, s(5, TextEncoding::Utf8)));
    }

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
