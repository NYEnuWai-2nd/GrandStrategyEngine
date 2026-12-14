//! M4d: 文言の表 `loc/ja.json` の読み込み (表示専用。`data_hash` と `state_hash` には入らない)。
//!
//! 形式は「キー → 文字列」の平らなオブジェクト。値の中の `{名前}` は表示側が置き換える。
//!
//! ```json
//! { "unit.name": "第{n}歩兵師団", "recruit.line": "この{province}に{type}を 1 部隊編成します" }
//! ```
//!
//! ファイルが無ければ空の表を返す (表示側は既定の日本語を使う)。キーと値の検証はここで行い、
//! 未知のキーはエラーにしない (古い版の表示側でも読めるように)。

use std::collections::BTreeMap;
use std::path::Path;

use crate::types::LoadError;

/// `loc/ja.json` (アセットのルートからの相対パス)。
pub const LOC_FILE: &str = "loc/ja.json";
/// 表の項目数の上限。
pub const MAX_LOC_ENTRIES: usize = 4096;
/// 1 つの値の長さの上限 (バイト)。
pub const MAX_LOC_VALUE_BYTES: usize = 1024;

/// `dir/loc/ja.json` を読む。無ければ空の表。
pub fn load_loc_table(dir: &Path) -> Result<BTreeMap<String, String>, LoadError> {
    let path = dir.join(LOC_FILE);
    let err = |reason: String| LoadError::Catalog { file: LOC_FILE.to_string(), reason };
    let text = match crate::vfs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(err(e.to_string())),
    };
    let table: BTreeMap<String, String> =
        serde_json::from_str(&text).map_err(|e| err(format!("JSON として読めません: {e}")))?;
    if table.len() > MAX_LOC_ENTRIES {
        return Err(err(format!("項目は {MAX_LOC_ENTRIES} 個までです")));
    }
    for (k, v) in &table {
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_') {
            return Err(err(format!("キー `{k}` は英小文字・数字・`.`・`_` にしてください")));
        }
        if v.len() > MAX_LOC_VALUE_BYTES {
            return Err(err(format!("`{k}` の値が長すぎます ({MAX_LOC_VALUE_BYTES} バイトまで)")));
        }
    }
    Ok(table)
}

/// `{名前}` を置き換える (`args` に無い名前はそのまま残す)。
pub fn format_loc(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn missing_file_is_an_empty_table_and_bad_keys_are_rejected() {
        let dir = TempDir::new("gsg_loc_test");
        assert!(load_loc_table(&dir).unwrap().is_empty());
        std::fs::create_dir_all(dir.join("loc")).unwrap();
        std::fs::write(dir.join(LOC_FILE), r#"{"unit.name":"第{n}部隊"}"#).unwrap();
        let t = load_loc_table(&dir).unwrap();
        assert_eq!(format_loc(&t["unit.name"], &[("n", "3")]), "第3部隊");
        std::fs::write(dir.join(LOC_FILE), r#"{"Unit Name":"x"}"#).unwrap();
        assert!(load_loc_table(&dir).is_err());
        std::fs::write(dir.join(LOC_FILE), r#"{"a": 1}"#).unwrap();
        assert!(load_loc_table(&dir).is_err());
    }
}
