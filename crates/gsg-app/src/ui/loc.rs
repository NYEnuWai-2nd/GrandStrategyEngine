//! M4d: 文言の表 (`<assets>/loc/ja.json`) の参照。
//!
//! アセットを読み込むたびに [`install`] で表を入れ替え、表示側は [`t`] / [`tf`] でキーを引く。
//! 表に無いキーは呼び出し側の既定の文言を使うので、表が無いシナリオの表示は変わらない。
//! 表示専用で、シミュレーション (`World`) やハッシュには関わらない。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

fn table() -> &'static RwLock<BTreeMap<String, String>> {
    static TABLE: OnceLock<RwLock<BTreeMap<String, String>>> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// `dir` の文言の表を読み込んで入れ替える (ファイルが無ければ空にする)。項目数を返す。
pub fn install(dir: &Path) -> Result<usize, String> {
    let loaded = gsg_core::loc::load_loc_table(dir);
    let mut guard = table().write().unwrap_or_else(|e| e.into_inner());
    match loaded {
        Ok(t) => {
            let n = t.len();
            *guard = t;
            Ok(n)
        }
        Err(e) => {
            guard.clear();
            Err(e.to_string())
        }
    }
}

/// キー `key` の文言 (無ければ `default`)。
pub fn t(key: &str, default: &str) -> String {
    let guard = table().read().unwrap_or_else(|e| e.into_inner());
    guard.get(key).cloned().unwrap_or_else(|| default.to_string())
}

/// [`t`] の結果の `{名前}` を `args` で置き換える。
pub fn tf(key: &str, default: &str, args: &[(&str, &str)]) -> String {
    gsg_core::loc::format_loc(&t(key, default), args)
}
