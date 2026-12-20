//! セーブファイルの入出力 (`saves/` 配下の JSON)。
//!
//! 形式は `gsg_core::WorldSave`。ここは「どこへ書く / どれを読む / 失敗をどう伝えるか」だけを持ち、
//! 状態の検査はすべて `World::apply_save` に任せる (どこで失敗しても `World` は変わらない)。

use std::path::{Path, PathBuf};
use gsg_core::{SaveError, World, WorldSave};

/// クイックセーブのファイル名 (`F5` / `F9`)。
pub const QUICKSAVE_FILE: &str = "quicksave.json";

/// 一覧に出す 1 つのセーブ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveEntry {
    /// 拡張子を除いたファイル名。
    pub name: String,
    pub path: PathBuf,
    /// 新しさの比較用 (大きいほど新しい)。ネイティブは更新時刻、Web は書き込み順。
    pub modified: Option<u128>,
}

pub fn quicksave_path(dir: &Path) -> PathBuf {
    dir.join(QUICKSAVE_FILE)
}

/// 現在の tick で新しいセーブ名を作る (`save_00000072.json`。既にあれば連番を付ける)。
pub fn new_save_path(dir: &Path, tick: u64) -> PathBuf {
    let base = format!("save_{tick:08}");
    let first = dir.join(format!("{base}.json"));
    if !gsg_core::vfs::is_file(&first) {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{base}_{n}.json")))
        .find(|p| !gsg_core::vfs::is_file(p))
        .unwrap_or(first)
}

/// `saves/` 内の `*.json` を新しい順に並べる (更新時刻が同じなら名前の降順)。ディレクトリが無ければ空。
pub fn list_saves(dir: &Path) -> Vec<SaveEntry> {
    let Ok(read) = gsg_core::vfs::list_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<SaveEntry> = read
        .into_iter()
        .filter_map(|e| {
            let path = e.path;
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let name = path.file_stem()?.to_str()?.to_string();
            Some(SaveEntry { name, path, modified: e.modified })
        })
        .collect();
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.name.cmp(&a.name)));
    out
}

/// `world` の動的状態を `path` に書く (一時ファイルへ書いてから置き換える。失敗しても `world` は変えない)。
pub fn write_save(world: &World, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        gsg_core::vfs::create_dir_all(parent).map_err(|e| format!("フォルダを作成できません ({}): {e}", parent.display()))?;
    }
    let json = world.to_save().to_json_pretty();
    let tmp = path.with_extension("json.tmp");
    gsg_core::vfs::write(&tmp, json).map_err(|e| format!("書き込めません ({}): {e}", tmp.display()))?;
    gsg_core::vfs::rename(&tmp, path).map_err(|e| {
        let _ = gsg_core::vfs::remove_file(&tmp);
        format!("保存先を置き換えられません ({}): {e}", path.display())
    })
}

/// ロードの失敗理由。`player` はプレイヤー向けの短い文、`detail` は開発者向けの詳細 (原因の連鎖つき)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadFailure {
    pub player: String,
    pub detail: String,
}

fn save_error_player_text(e: &SaveError) -> String {
    match e {
        SaveError::UnsupportedVersion { .. } | SaveError::StateHashVersionMismatch { .. } => {
            crate::ui::loc::t("save.err.version", "このセーブは別のバージョンで作られたため読み込めません")
        }
        SaveError::DataHashMismatch { .. } => {
            crate::ui::loc::t("save.err.data", "このセーブは別のシナリオデータで作られたため読み込めません")
        }
        SaveError::Invalid { .. } | SaveError::StateHashMismatch { .. } => {
            crate::ui::loc::t("save.err.corrupt", "セーブデータが壊れているため読み込めません")
        }
    }
}

/// `path` のセーブを読んで `world` に反映する。失敗したら理由を返し、`world` は変わらない。
pub fn load_save(world: &mut World, path: &Path) -> Result<(), LoadFailure> {
    let raw = gsg_core::vfs::read_to_string(path).map_err(|e| LoadFailure {
        player: crate::ui::loc::t("save.err.read", "セーブファイルを読み込めません"),
        detail: format!("`{}` を読み込めません: {e}", path.display()),
    })?;
    let save = WorldSave::from_json(&raw).map_err(|e| LoadFailure {
        player: crate::ui::loc::t("save.err.corrupt", "セーブデータが壊れているため読み込めません"),
        detail: format!("`{}` の JSON 解析に失敗: {e}", path.display()),
    })?;
    world.apply_save(&save).map_err(|e| LoadFailure {
        player: save_error_player_text(&e),
        detail: format!("`{}` を復元できません: {e}", path.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl std::ops::Deref for TempDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TempDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("gsg_app_saves_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        TempDir(dir)
    }

    #[test]
    fn new_save_names_do_not_collide_and_listing_is_newest_first() {
        let dir = temp_dir("names");
        std::fs::create_dir_all(&dir).unwrap();
        let a = new_save_path(&dir, 72);
        assert_eq!(a.file_name().unwrap().to_str().unwrap(), "save_00000072.json");
        std::fs::write(&a, "{}").unwrap();
        let b = new_save_path(&dir, 72);
        assert_eq!(b.file_name().unwrap().to_str().unwrap(), "save_00000072_2.json");
        std::fs::write(&b, "{}").unwrap();
        std::fs::write(dir.join("memo.txt"), "x").unwrap();
        let names: Vec<String> = list_saves(&dir).into_iter().map(|s| s.name).collect();
        assert_eq!(names.len(), 2, "json だけを列挙する: {names:?}");
        assert!(list_saves(&dir.join("none")).is_empty());
    }

    #[test]
    fn write_then_load_roundtrips_and_failures_keep_the_world() {
        let dir = temp_dir("roundtrip");
        let mut world = World::empty([1, 2, 3]);
        world.reseed(7);
        let path = quicksave_path(&dir);
        write_save(&world, &path).unwrap();
        let before = world.state_hash();
        load_save(&mut world, &path).unwrap();
        assert_eq!(world.state_hash(), before);

        // 壊れた JSON・存在しないファイルは理由を返し、World は無変更。
        std::fs::write(&path, "{ not json").unwrap();
        let err = load_save(&mut world, &path).unwrap_err();
        assert!(err.player.contains("壊れている") && !err.player.contains("json"), "{err:?}");
        assert_eq!(world.state_hash(), before);
        let err = load_save(&mut world, &dir.join("missing.json")).unwrap_err();
        assert!(err.player.contains("読み込めません"), "{err:?}");
    }
}
