//! アプリ本体（GUI）。`CsvApp` の状態定義と、1フレームごとの画面の組み立てを担当する。
//!
//! 機能ごとの処理は `app/` 配下のファイルに分け、それぞれが `impl CsvApp` を持つ。
//!
//! | ファイル | 担当 |
//! |---|---|
//! | `file_ops.rs`   | 読み込み（別スレッド）・保存・ファイル選択・ドロップ |
//! | `editing.rs`    | セル編集の開始／確定、元に戻す／やり直し、行の追加／削除 |
//! | `dialogs.rs`    | 未保存確認などのモーダルダイアログ |
//! | `toolbar.rs`    | 上部ツールバー |
//! | `table.rs`      | 表の描画、絞り込み・並べ替え結果のキャッシュ |
//! | `plot.rs`       | グラフパネル |
//! | `status_bar.rs` | 下部ステータスバー |
//! | `shortcuts.rs`  | キーボードショートカットとウィンドウを閉じる要求 |
//! | `fonts.rs`      | Windows 向け日本語フォントの設定 |
//! | `tests.rs`      | 読み込み・再解析・保存の状態遷移のテスト |
//!
//! ファイル間で呼び合うメソッドや型は `pub(super)`（`app` モジュール内だけで公開）にしている。

mod dialogs;
mod editing;
mod file_ops;
#[cfg(windows)]
mod fonts;
mod plot;
mod shortcuts;
mod status_bar;
mod table;
mod toolbar;

#[cfg(test)]
mod tests;

use self::dialogs::Dialog;
use self::file_ops::LoadRequest;
use self::plot::{PlotCache, PlotSettings};
use self::table::ViewCache;
use crate::document::Document;
use eframe::egui;
use std::path::PathBuf;

/// アプリ全体の状態。eframe から毎フレーム [`eframe::App::ui`] が呼ばれる。
pub struct CsvApp {
    /// egui のコンテキスト。別スレッドからの再描画要求やウィンドウ操作に使う。
    ctx: egui::Context,
    /// 開いている文書。未オープンなら `None`。
    doc: Option<Document>,
    /// 実行中の読み込み要求。
    loading: Option<LoadRequest>,
    /// 直近に読み込みに失敗したファイル。文書を開いていないとき、ツールバーの「読込区切り」の対象にする。
    failed_path: Option<PathBuf>,
    /// 表示中のモーダルダイアログ。表示中は他の操作を受け付けない。
    dialog: Option<Dialog>,
    /// true なら次の「閉じる」要求で確認せずに終了する。
    allow_close: bool,
    /// ステータスバーに出す直近のメッセージ。
    status: String,
    /// 絞り込み文字列（大文字小文字を区別しない部分一致）。
    filter: String,
    /// 並べ替え（列番号, 昇順なら true）。`None` はファイルの順序。
    sort: Option<(usize, bool)>,
    /// 選択中の行（表の元の行番号）。
    selected_row: Option<usize>,
    /// 選択中の列。F2 / Enter での編集開始に使う。
    selected_col: usize,
    /// 編集中のセル（行, 列, 編集中の文字列）。
    editing: Option<(usize, usize, String)>,
    /// グラフパネルを表示するか。
    show_plot: bool,
    plot: PlotSettings,
    /// 絞り込み・並べ替え後の行番号リスト。条件が変わるまで使い回す。
    view_cache: Option<ViewCache>,
    /// グラフ用に変換・間引き済みの系列。条件が変わるまで使い回す。
    plot_cache: Option<PlotCache>,
    /// 最後にウィンドウへ設定したタイトル。
    title: String,
}

impl CsvApp {
    /// アプリを初期化する。`initial` が指定されていれば、そのファイルの読み込みを開始する。
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        #[cfg(windows)]
        fonts::install_japanese_font(&cc.egui_ctx);
        let mut app = Self::with_context(cc.egui_ctx.clone());
        if let Some(p) = initial {
            app.start_load(p);
        }
        app
    }

    /// 文書を開いていない初期状態を作る（フォント設定などの画面準備はしない）。
    fn with_context(ctx: egui::Context) -> Self {
        Self {
            ctx,
            doc: None,
            loading: None,
            failed_path: None,
            dialog: None,
            allow_close: false,
            status: "ファイルを開くか、ウィンドウにドロップしてください".into(),
            filter: String::new(),
            sort: None,
            selected_row: None,
            selected_col: 0,
            editing: None,
            show_plot: false,
            plot: PlotSettings::default(),
            view_cache: None,
            plot_cache: None,
            title: String::new(),
        }
    }

    /// 開いている文書に未保存の変更があれば true。
    fn is_dirty(&self) -> bool {
        self.doc.as_ref().is_some_and(Document::is_dirty)
    }

    /// ウィンドウタイトルを「*ファイル名 - CSV Tool」形式で更新する（* は未保存）。
    /// コマンド送信は再描画を要求するため、変化したときだけ送る（毎フレーム送ると再描画が止まらない）。
    fn update_title(&mut self) {
        let title = match &self.doc {
            Some(d) => format!("{}{} - CSV Tool", if d.is_dirty() { "*" } else { "" }, d.display_name()),
            None => "CSV Tool".into(),
        };
        if title != self.title {
            self.title.clone_from(&title);
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
}

impl eframe::App for CsvApp {
    /// 1フレーム分の処理。入力・読み込み結果を処理してから各パネルを描画する。
    /// ダイアログは最後に描画し、他のパネルより手前に表示する。
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_close_request();
        self.poll_load();
        self.handle_shortcuts();
        self.handle_dropped_files();
        self.update_title();

        egui::Panel::top("toolbar").show(root, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show(root, |ui| self.status_bar(ui));
        if self.show_plot && self.doc.is_some() {
            egui::Panel::right("plot").resizable(true).default_size(480.0).show(root, |ui| self.plot_panel(ui));
        }
        egui::CentralPanel::default().show(root, |ui| {
            if self.doc.is_some() {
                self.table_view(ui);
            } else {
                ui.centered_and_justified(|ui| ui.heading("CSV ファイルをここにドロップ"));
            }
        });
        self.show_dialog();
    }
}
