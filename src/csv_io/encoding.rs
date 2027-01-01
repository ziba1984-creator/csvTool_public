//! 文字コードの判定と変換（UTF-8 / UTF-8 BOM 付き / Shift_JIS）。
//!
//! 読み込み時は BOM → UTF-8 として正しいか → Shift_JIS の順に判定する。
//! 保存時は表現できない文字があれば勝手に置換せず、エラーにする。

use super::Table;
use encoding_rs::SHIFT_JIS;

/// 対応している文字コード。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    ShiftJis,
}

impl TextEncoding {
    /// 選択肢として表示する全種類。
    pub const ALL: [TextEncoding; 3] = [Self::Utf8, Self::Utf8Bom, Self::ShiftJis];

    /// 画面表示用の名前。
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 (BOM)",
            Self::ShiftJis => "Shift_JIS",
        }
    }
}

/// UTF-8 の BOM。
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// [`decode`] の結果。
pub(super) struct Decoded {
    pub(super) text: String,
    pub(super) encoding: TextEncoding,
    /// 不正なバイト列を置換文字に置き換えた場合は true。
    pub(super) lossy: bool,
}

/// バイト列の文字コードを判定して文字列に変換する。
///
/// - 先頭が BOM（EF BB BF）なら UTF-8 (BOM)。不正バイトがあれば置換して `lossy`
/// - UTF-8 として正しければ UTF-8
/// - それ以外は Shift_JIS とみなす（不正バイトがあれば置換して `lossy`）
///
/// `known` は、このファイルの文字コードが分かっている場合（開いている文書の読み直し）に渡す。
/// Shift_JIS のバイト列が UTF-8 としても正しいことがあるため、`known` が Shift_JIS なら先に試す。
/// 不正バイトがあれば、外部で書き換えられた可能性があるので自動判定に戻る。
pub(super) fn decode(mut bytes: Vec<u8>, known: Option<TextEncoding>) -> Decoded {
    if bytes.starts_with(&BOM) {
        bytes.drain(..BOM.len());
        let (text, lossy) = match String::from_utf8(bytes) {
            Ok(s) => (s, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        return Decoded { text, encoding: TextEncoding::Utf8Bom, lossy };
    }
    if known == Some(TextEncoding::ShiftJis)
        && let Some(text) = SHIFT_JIS.decode_without_bom_handling_and_without_replacement(&bytes)
    {
        return Decoded { text: text.into_owned(), encoding: TextEncoding::ShiftJis, lossy: false };
    }
    match String::from_utf8(bytes) {
        Ok(text) => Decoded { text, encoding: TextEncoding::Utf8, lossy: false },
        Err(e) => {
            let (text, lossy) = SHIFT_JIS.decode_without_bom_handling(e.as_bytes());
            Decoded { text: text.into_owned(), encoding: TextEncoding::ShiftJis, lossy }
        }
    }
}

/// `encoding_rs` がエラーにせず、別の文字（`\`、`~`、`－`）に置き換えて Shift_JIS にする文字。
const SJIS_SUBSTITUTED: [char; 3] = ['\u{A5}', '\u{203E}', '\u{2212}'];

/// 文字列を Shift_JIS で元どおりに表現できれば true。
fn sjis_can_encode(s: &str) -> bool {
    !s.contains(SJIS_SUBSTITUTED) && !SHIFT_JIS.encode(s).2
}

/// 文字列を指定の文字コードのバイト列に変換する。
/// 表現できない文字があれば置換せずに失敗し、最初の該当文字を返す。
pub(super) fn encode(text: &str, encoding: TextEncoding) -> Result<Vec<u8>, char> {
    match encoding {
        TextEncoding::Utf8 => Ok(text.as_bytes().to_vec()),
        TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(text.len() + 3);
            out.extend_from_slice(&BOM);
            out.extend_from_slice(text.as_bytes());
            Ok(out)
        }
        TextEncoding::ShiftJis => {
            let (bytes, _, had_errors) = SHIFT_JIS.encode(text);
            if !had_errors && !text.contains(SJIS_SUBSTITUTED) {
                return Ok(bytes.into_owned());
            }
            let mut buf = [0u8; 4];
            let bad = text
                .chars()
                .find(|c| !sjis_can_encode(c.encode_utf8(&mut buf)))
                .unwrap_or('\u{FFFD}');
            Err(bad)
        }
    }
}

/// 指定の文字コードで表現できない文字を含む最初のセルを探す（エラーメッセージで位置を示すため）。
/// 戻り値は (行, 列, 文字)。行が `None` なら見出し行。
pub(super) fn find_unencodable(table: &Table, encoding: TextEncoding) -> Option<(Option<usize>, usize, char)> {
    if encoding != TextEncoding::ShiftJis {
        return None;
    }
    let mut buf = [0u8; 4];
    let mut scan = |cells: &[String]| {
        cells.iter().enumerate().find_map(|(c, cell)| {
            if sjis_can_encode(cell) {
                return None;
            }
            cell.chars().find(|ch| !sjis_can_encode(ch.encode_utf8(&mut buf))).map(|ch| (c, ch))
        })
    };
    if let Some((c, ch)) = scan(&table.headers) {
        return Some((None, c, ch));
    }
    table.rows.iter().enumerate().find_map(|(r, row)| scan(row).map(|(c, ch)| (Some(r), c, ch)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_shift_jis_and_roundtrips() {
        let src = "名前,値\r\n東京,1\r\n";
        let sjis = encode(src, TextEncoding::ShiftJis).unwrap();
        let d = decode(sjis, None);
        assert_eq!(d.encoding, TextEncoding::ShiftJis);
        assert!(!d.lossy);
        assert_eq!(d.text, src);
    }

    #[test]
    fn detects_bom() {
        let bytes = encode("a,b\r\n", TextEncoding::Utf8Bom).unwrap();
        let d = decode(bytes, None);
        assert_eq!(d.encoding, TextEncoding::Utf8Bom);
        assert_eq!(d.text, "a,b\r\n");
    }

    #[test]
    fn flags_invalid_bytes_as_lossy() {
        assert!(decode(vec![0xEF, 0xBB, 0xBF, b'a', 0xFF], None).lossy);
        assert!(decode(vec![b'a', b',', 0x82], None).lossy);
    }

    #[test]
    fn known_shift_jis_is_not_mistaken_for_utf8() {
        let bytes = encode("ﾂ｢", TextEncoding::ShiftJis).unwrap();
        assert_eq!(decode(bytes.clone(), None).text, "¢");
        let d = decode(bytes, Some(TextEncoding::ShiftJis));
        assert_eq!((d.text.as_str(), d.encoding), ("ﾂ｢", TextEncoding::ShiftJis));
        // 外部で別の文字コードに書き換えられていれば自動判定に戻る。
        let d = decode("あ".as_bytes().to_vec(), Some(TextEncoding::ShiftJis));
        assert_eq!((d.text.as_str(), d.encoding), ("あ", TextEncoding::Utf8));
    }

    /// 保存できると判定した文字は、すべて読み戻しても同じ文字になる。
    #[test]
    fn every_encodable_shift_jis_char_roundtrips() {
        for ch in '\0'..=char::MAX {
            if let Ok(bytes) = encode(ch.encode_utf8(&mut [0; 4]), TextEncoding::ShiftJis) {
                let (text, _) = SHIFT_JIS.decode_without_bom_handling(&bytes);
                assert!(text.chars().eq([ch]), "U+{:04X} -> {text}", ch as u32);
            }
        }
        for ch in SJIS_SUBSTITUTED {
            assert_eq!(encode(&ch.to_string(), TextEncoding::ShiftJis), Err(ch));
        }
    }
}
