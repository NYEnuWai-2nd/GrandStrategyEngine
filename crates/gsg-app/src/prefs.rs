//! M5c: GUI だけの設定 (初回操作ガイドを見たか)。`World` / `WorldSave` / `state_hash` には入れない。
//!
//! - Native: セーブフォルダの `.ui_prefs` (`key=value` の行)。
//! - Web: `localStorage` の `gsg:prefs:<key>`。
//!
//! 読み書きに失敗しても無視する (ガイドがもう一度出るだけで、対局には影響しない)。

use std::path::Path;

/// 初回操作ガイドを閉じたことを表すキー。
pub const GUIDE_SEEN: &str = "guide_seen";

/// Native の設定ファイル名 (セーブフォルダの中。拡張子が `json` でないのでセーブ一覧には出ない)。
#[cfg(not(target_arch = "wasm32"))]
pub const PREFS_FILE: &str = ".ui_prefs";

/// 初回操作ガイドを閉じたことがあるか。
pub fn guide_seen(saves_dir: &Path) -> bool {
    read(saves_dir, GUIDE_SEEN).as_deref() == Some("1")
}

/// 初回操作ガイドを閉じたことを記録する (失敗は無視する)。
pub fn mark_guide_seen(saves_dir: &Path) {
    write(saves_dir, GUIDE_SEEN, "1");
}

#[cfg(not(target_arch = "wasm32"))]
fn read(saves_dir: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(saves_dir.join(PREFS_FILE)).ok()?;
    parse(&text).into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

#[cfg(not(target_arch = "wasm32"))]
fn write(saves_dir: &Path, key: &str, value: &str) {
    let path = saves_dir.join(PREFS_FILE);
    let mut entries = std::fs::read_to_string(&path).map(|t| parse(&t)).unwrap_or_default();
    match entries.iter_mut().find(|(k, _)| k == key) {
        Some(e) => e.1 = value.to_string(),
        None => entries.push((key.to_string(), value.to_string())),
    }
    let text: String = entries.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    if std::fs::create_dir_all(saves_dir).is_ok() {
        let _ = std::fs::write(&path, text);
    }
}

/// `key=value` の行を読む (空行・`=` の無い行は読み飛ばす)。
#[cfg(not(target_arch = "wasm32"))]
fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            let k = k.trim();
            (!k.is_empty()).then(|| (k.to_string(), v.trim().to_string()))
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
fn read(_saves_dir: &Path, key: &str) -> Option<String> {
    crate::web::pref_get(key)
}

#[cfg(target_arch = "wasm32")]
fn write(_saves_dir: &Path, key: &str, value: &str) {
    crate::web::pref_set(key, value);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn guide_flag_round_trips_and_keeps_other_keys() {
        let dir = std::env::temp_dir().join(format!("gsg_prefs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!guide_seen(&dir), "ファイルが無ければ未読");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(PREFS_FILE), "other=7\nbroken line\n").unwrap();
        assert!(!guide_seen(&dir));
        mark_guide_seen(&dir);
        assert!(guide_seen(&dir));
        let text = std::fs::read_to_string(dir.join(PREFS_FILE)).unwrap();
        assert!(text.contains("other=7") && text.contains("guide_seen=1"), "{text}");
        mark_guide_seen(&dir);
        assert_eq!(std::fs::read_to_string(dir.join(PREFS_FILE)).unwrap(), text, "2 回目も同じ内容");
        assert!(crate::saves::list_saves(&dir).is_empty(), "設定ファイルはセーブ一覧に出ない");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unwritable_folder_is_ignored() {
        // セーブフォルダの位置にファイルがあってフォルダを作れなくても落ちない。
        let file = std::env::temp_dir().join(format!("gsg_prefs_file_{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        mark_guide_seen(&file);
        assert!(!guide_seen(&file));
        let _ = std::fs::remove_file(&file);
    }
}
