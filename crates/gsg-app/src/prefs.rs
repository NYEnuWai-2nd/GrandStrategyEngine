//! GUI だけの設定 (M5c: 初回操作ガイドを見たか / 効果音のオン・オフと音量)。`World` / `WorldSave` / `state_hash` には入れない。
//!
//! - Native: セーブフォルダの `.ui_prefs` (`key=value` の行)。
//! - Web: `localStorage` の `gsg:prefs:<key>`。
//!
//! 読み書きに失敗しても無視する (ガイドがもう一度出る・効果音が既定に戻るだけで、対局には影響しない)。

use std::path::Path;

use crate::audio::AudioSettings;
use crate::ui::loc::LangPref;

/// 初回操作ガイドを閉じたことを表すキー。
pub const GUIDE_SEEN: &str = "guide_seen";

/// 効果音のオン / オフ (`1` / `0`。無ければオン)。
pub const SFX_ON: &str = "sfx_on";
/// 効果音の音量 (%)。無い・読めないときは既定値。
pub const SFX_VOLUME: &str = "sfx_volume";

/// 表示言語の選び方 (`auto` / `ja` / `en`。無い・読めないときは `auto`)。
pub const LANG: &str = "lang";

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

/// 保存してある効果音の設定 (無い・壊れているときは既定。音量は選べる値にそろえる)。
pub fn audio_settings(saves_dir: &Path) -> AudioSettings {
    let defaults = AudioSettings::default();
    AudioSettings {
        enabled: read(saves_dir, SFX_ON).map_or(defaults.enabled, |v| v != "0"),
        volume: read(saves_dir, SFX_VOLUME)
            .and_then(|v| v.parse::<u8>().ok())
            .map_or(defaults.volume, crate::audio::snap_volume),
    }
}

/// 効果音の設定を残す (失敗は無視する)。
pub fn save_audio_settings(saves_dir: &Path, settings: AudioSettings) {
    write(saves_dir, SFX_ON, if settings.enabled { "1" } else { "0" });
    write(saves_dir, SFX_VOLUME, &settings.volume.to_string());
}

/// 保存してある表示言語の選び方 (無い・壊れているときは `Auto`)。
pub fn lang_pref(saves_dir: &Path) -> LangPref {
    read(saves_dir, LANG).and_then(|v| LangPref::from_key(&v)).unwrap_or_default()
}

/// 表示言語の選び方を残す (失敗は無視する)。
pub fn save_lang_pref(saves_dir: &Path, pref: LangPref) {
    write(saves_dir, LANG, pref.key());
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
    fn audio_settings_round_trip_alongside_other_keys() {
        let dir = std::env::temp_dir().join(format!("gsg_prefs_audio_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(audio_settings(&dir), AudioSettings::default(), "ファイルが無ければ既定 (オン・40%)");
        assert!(AudioSettings::default().enabled && AudioSettings::default().volume == 40);
        mark_guide_seen(&dir);
        save_audio_settings(&dir, AudioSettings { enabled: false, volume: 80 });
        assert_eq!(audio_settings(&dir), AudioSettings { enabled: false, volume: 80 });
        assert!(guide_seen(&dir), "ほかのキーを壊さない");
        save_audio_settings(&dir, AudioSettings { enabled: true, volume: 20 });
        assert_eq!(audio_settings(&dir), AudioSettings { enabled: true, volume: 20 });
        // 手で書き換えた壊れた値は既定 / 近い選択肢に直る。
        std::fs::write(dir.join(PREFS_FILE), "sfx_on=maybe\nsfx_volume=abc\n").unwrap();
        assert_eq!(audio_settings(&dir), AudioSettings::default(), "volume が読めなければ既定。on は `0` 以外ならオン");
        std::fs::write(dir.join(PREFS_FILE), "sfx_on=0\nsfx_volume=51\n").unwrap();
        assert_eq!(audio_settings(&dir), AudioSettings { enabled: false, volume: 60 }, "選べる値へそろえる");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lang_pref_round_trips_alongside_guide_and_audio() {
        let dir = std::env::temp_dir().join(format!("gsg_prefs_lang_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(lang_pref(&dir), LangPref::Auto, "ファイルが無ければ自動");
        mark_guide_seen(&dir);
        save_audio_settings(&dir, AudioSettings { enabled: false, volume: 80 });
        for pref in LangPref::ALL {
            save_lang_pref(&dir, pref);
            assert_eq!(lang_pref(&dir), pref);
        }
        save_lang_pref(&dir, LangPref::En);
        assert!(guide_seen(&dir), "ほかのキーを壊さない");
        assert_eq!(audio_settings(&dir), AudioSettings { enabled: false, volume: 80 });
        let text = std::fs::read_to_string(dir.join(PREFS_FILE)).unwrap();
        assert!(text.contains("lang=en"), "{text}");
        // 手で書き換えた壊れた値は自動に戻る。
        std::fs::write(dir.join(PREFS_FILE), "lang=klingon\n").unwrap();
        assert_eq!(lang_pref(&dir), LangPref::Auto);
        std::fs::write(dir.join(PREFS_FILE), "lang=\n").unwrap();
        assert_eq!(lang_pref(&dir), LangPref::Auto);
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
