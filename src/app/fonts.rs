//! 日本語フォントの設定。

use eframe::egui;
use std::path::PathBuf;

/// Windows のフォントフォルダーから日本語フォント（游ゴシック → メイリオ → MS ゴシックの順）を
/// 探して egui に登録する。見つからなければ何もしない（日本語が豆腐表示になる）。
pub(super) fn install_japanese_font(ctx: &egui::Context) {
    let dir = std::env::var("WINDIR").map(PathBuf::from).unwrap_or_else(|_| "C:\\Windows".into()).join("Fonts");
    let Some(bytes) = ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]
        .iter()
        .find_map(|f| std::fs::read(dir.join(f)).ok())
    else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("jp".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    // 既定フォントの後ろに追加し、英数字は既定フォント、日本語はフォールバックで表示する。
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push("jp".into());
    }
    ctx.set_fonts(fonts);
}
