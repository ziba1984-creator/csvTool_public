//! 読み込み・再解析・保存の状態遷移のテスト（R4-1〜R4-3）。
//!
//! 画面は描画せず、ダイアログのボタン選択は [`CsvApp::resolve_dialog`] を直接呼んで再現する。
//! 読み込み完了のタイミングを制御したい場合は [`hold`] で結果の受け取り口を差し替える。

use super::CsvApp;
use super::dialogs::{Choice, Dialog, PendingAction};
use crate::csv_io::{self, TextEncoding};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};

/// テスト用の一時フォルダ。破棄時に削除する。
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("csvtool-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// セミコロン区切りの2列1行のCSV。自動判定ではセミコロン、カンマ指定では1列になる。
const SEMI: &[u8] = b"a;b\n1;2\n";

fn app() -> CsvApp {
    CsvApp::with_context(egui::Context::default())
}

/// 実行中の読み込みが終わるまで結果処理を繰り返す。
fn wait(app: &mut CsvApp) {
    for _ in 0..2000 {
        app.poll_load();
        if app.loading.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("読み込みが終わらない");
}

/// `path` を開いて読み込み完了まで待つ。
fn open(app: &mut CsvApp, path: &Path) {
    app.start_load(path.to_path_buf());
    wait(app);
    assert!(app.dialog.is_none());
}

/// 実行中の読み込みの結果をテスト側から送るように差し替える（読み込みスレッドの結果は捨てられる）。
fn hold(app: &mut CsvApp) -> Sender<Result<csv_io::Loaded, String>> {
    let (tx, rx) = channel();
    app.loading.as_mut().expect("読み込み中のはず").rx = rx;
    tx
}

fn take_dialog(app: &mut CsvApp) -> Dialog {
    app.dialog.take().expect("ダイアログが出ているはず")
}

fn rows(app: &CsvApp) -> usize {
    app.doc.as_ref().unwrap().table.rows.len()
}

/// R4-1: 「保存しない」の後に編集がなければ、確認なしで指定区切りの結果に置き換える。
#[test]
fn discard_without_further_edits_replaces_without_asking() {
    let dir = TempDir::new("discard-plain");
    let a = dir.file("a.csv", SEMI);
    let mut app = app();
    open(&mut app, &a);
    app.add_row();
    app.reload_with_delimiter(Some(b','));
    let d = take_dialog(&mut app);
    assert!(matches!(d, Dialog::Unsaved(PendingAction::Reload { delimiter: Some(b',') })));
    app.resolve_dialog(d, Choice::Discard);
    wait(&mut app);
    assert!(app.dialog.is_none());
    let doc = app.doc.as_ref().unwrap();
    assert_eq!((doc.delimiter, doc.delimiter_manual, doc.table.col_count()), (b',', true, 1));
    assert_eq!(rows(&app), 1);
    assert!(!doc.is_dirty());
}

/// R4-1: 「保存しない」の後に加えた編集は黙って捨てず、再確認する。
/// 再確認で「保存」を選ぶと、最新の内容を保存したうえで指定区切りで読み直す。
#[test]
fn edits_after_discard_are_reconfirmed_and_save_keeps_both() {
    let dir = TempDir::new("discard-edit");
    let a = dir.file("a.csv", SEMI);
    let mut app = app();
    open(&mut app, &a);
    app.add_row();
    app.reload_with_delimiter(Some(b','));
    let d = take_dialog(&mut app);
    app.resolve_dialog(d, Choice::Discard);
    let tx = hold(&mut app);
    app.add_row();
    tx.send(csv_io::load(&a, Some(b','))).unwrap();
    app.poll_load();
    let d = take_dialog(&mut app);
    assert!(matches!(d, Dialog::Unsaved(PendingAction::Reparsed { delimiter: Some(b','), .. })));
    assert_eq!(rows(&app), 3, "確認中は編集後の文書を表示し続ける");

    app.resolve_dialog(d, Choice::Save);
    wait(&mut app);
    assert!(app.dialog.is_none());
    let doc = app.doc.as_ref().unwrap();
    assert_eq!((doc.delimiter, doc.delimiter_manual), (b',', true));
    assert_eq!(rows(&app), 3, "保存した最新の行数で読み直す");
    assert!(!doc.is_dirty());
}

/// R4-1: 再確認で「キャンセル」なら編集中の文書を残し、「保存しない」なら読み込み結果を適用する。
#[test]
fn reconfirm_cancel_keeps_edits_and_discard_applies_result() {
    let dir = TempDir::new("discard-cancel");
    let a = dir.file("a.csv", SEMI);
    let mut app = app();
    open(&mut app, &a);
    app.reload_with_delimiter(Some(b','));
    let tx = hold(&mut app);
    app.add_row();
    tx.send(csv_io::load(&a, Some(b','))).unwrap();
    app.poll_load();
    let d = take_dialog(&mut app);
    app.resolve_dialog(d, Choice::Cancel);
    assert_eq!(rows(&app), 2);
    assert_eq!(app.doc.as_ref().unwrap().delimiter, b';');

    app.reload_with_delimiter(Some(b','));
    let d = take_dialog(&mut app);
    app.resolve_dialog(d, Choice::Cancel);
    app.start_reparse(Some(b','), None);
    let tx = hold(&mut app);
    tx.send(csv_io::load(&a, Some(b','))).unwrap();
    app.poll_load();
    let d = take_dialog(&mut app);
    app.resolve_dialog(d, Choice::Discard);
    assert_eq!((rows(&app), app.doc.as_ref().unwrap().delimiter), (1, b','));
}

/// R4-1: 「保存しない」の後に保存文字コードだけを変えた場合も再確認する。
#[test]
fn encoding_change_after_discard_is_reconfirmed() {
    let dir = TempDir::new("discard-encoding");
    let a = dir.file("a.csv", SEMI);
    let mut app = app();
    open(&mut app, &a);
    app.add_row();
    app.reload_with_delimiter(Some(b','));
    let d = take_dialog(&mut app);
    app.resolve_dialog(d, Choice::Discard);
    let tx = hold(&mut app);
    app.doc.as_mut().unwrap().encoding = TextEncoding::ShiftJis;
    tx.send(csv_io::load(&a, Some(b','))).unwrap();
    app.poll_load();
    assert!(matches!(take_dialog(&mut app), Dialog::Unsaved(PendingAction::Reparsed { .. })));
}

/// 再解析の読み込み中に上書き保存した場合は、保存した内容を指定区切りで読み直す。
#[test]
fn saving_during_reparse_resumes_from_saved_file() {
    let dir = TempDir::new("save-during");
    let a = dir.file("a.csv", SEMI);
    let mut app = app();
    open(&mut app, &a);
    app.reload_with_delimiter(Some(b','));
    let _tx = hold(&mut app);
    app.add_row();
    app.request_save(false, None);
    wait(&mut app);
    assert!(app.dialog.is_none());
    assert_eq!((rows(&app), app.doc.as_ref().unwrap().delimiter), (2, b','));
}

/// 中身がタブ区切り1列なら読めるが、自動判定やカンマでは列補完の上限を超えるファイル。
fn too_wide(dir: &TempDir) -> PathBuf {
    let mut s = "x\n".repeat(20_000);
    s.push_str(&",".repeat(39_999));
    s.push('\n');
    dir.file("b.csv", s.as_bytes())
}

/// R4-2: A を表示中に B の読み込みに失敗したら、エラー画面から B を区切り指定で再試行できる。
/// 再試行の失敗・キャンセルでは A の未保存の編集が残る。
#[test]
fn retry_failed_other_file_keeps_current_document() {
    let dir = TempDir::new("retry-other");
    let a = dir.file("a.csv", SEMI);
    let b = too_wide(&dir);
    let mut app = app();
    open(&mut app, &a);
    app.add_row();

    app.start_load(b.clone());
    wait(&mut app);
    let d = take_dialog(&mut app);
    assert!(matches!(&d, Dialog::LoadFailed { path, reparse: false, retry: true, .. } if *path == b));
    assert_eq!(app.reload_target(), Some(&a), "ツールバーの対象は表示中の A のまま");

    app.resolve_dialog(d, Choice::Retry(b','));
    wait(&mut app);
    let d = take_dialog(&mut app);
    assert!(matches!(&d, Dialog::LoadFailed { path, .. } if *path == b));
    assert_eq!(rows(&app), 2);

    app.resolve_dialog(d, Choice::Retry(b'\t'));
    wait(&mut app);
    let d = take_dialog(&mut app);
    assert!(matches!(&d, Dialog::Unsaved(PendingAction::Replace(new)) if new.path.as_deref() == Some(b.as_path())));
    app.resolve_dialog(d, Choice::Cancel);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!((doc.path.as_deref(), rows(&app), doc.is_dirty()), (Some(a.as_path()), 2, true));
}

/// R4-3: 区切り変更前の保存で別名（B）に保存したら、A ではなく B を読み直し、次の保存先も B になる。
#[test]
fn reload_after_save_as_reads_new_path() {
    let dir = TempDir::new("save-as");
    let a = dir.file("a.csv", SEMI);
    let b = dir.0.join("b.csv");
    let mut app = app();
    open(&mut app, &a);
    app.add_row();
    app.reload_with_delimiter(Some(b','));
    let Dialog::Unsaved(action) = take_dialog(&mut app) else { panic!("未保存確認のはず") };
    // 「保存」→ 保存先として B を選んだ場合と同じ。
    app.save_to(b.clone(), Some(action));
    wait(&mut app);
    let doc = app.doc.as_ref().unwrap();
    assert_eq!((doc.path.as_deref(), doc.delimiter, rows(&app)), (Some(b.as_path()), b',', 2));

    app.add_row();
    app.request_save(false, None);
    assert_eq!(std::fs::read(&a).unwrap(), SEMI, "原本 A は変わらない");
    assert_eq!(csv_io::load(&b, Some(b',')).unwrap().table.rows.len(), 3);
}
