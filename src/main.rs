//! CSV ビューア／エディタ／グラフツール。
//!
//! モジュール構成（依存は上から下への一方向）:
//!
//! - `app`      … GUI（egui）。画面描画と操作の受付
//! - `document` … 開いている文書の状態（表・保存形式・未保存判定・元に戻す履歴）
//! - `data`     … 表データの加工（数値解釈・絞り込み・並べ替え・グラフ系列）
//! - `csv_io`   … ファイルの読み書き（文字コード・区切り文字の判定、安全な保存）
//!
//! コマンドライン引数でファイルパスを渡すと、起動時にそのファイルを開く。

// GUI アプリとしてビルドし、起動時にコンソールウィンドウを出さない。
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod csv_io;
mod data;
mod document;

/// ウィンドウを作成してアプリを起動する。
fn main() -> eframe::Result {
    let initial = std::env::args_os().nth(1).map(|arg| {
        // エラー画面などで対象を識別できるよう、相対パスは起動時に絶対パスへ直す（存在しなくてもよい）。
        std::path::absolute(&arg).unwrap_or_else(|_| arg.into())
    });
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 760.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "CSV Tool",
        options,
        Box::new(|cc| Ok(Box::new(app::CsvApp::new(cc, initial)))),
    )
}
