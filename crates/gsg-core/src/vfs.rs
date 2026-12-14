//! ファイル読み書きの薄い層。
//!
//! - ネイティブ: すべて `std::fs` にそのまま委ねる (挙動は変えない)。
//! - `wasm32`: ブラウザにはファイルシステムが無いので、ホスト (gsg-app の Web 起動処理) が
//!   HTTP で取ってきたアセットをメモリ上の表に [`insert`] で入れ、ローダーはそこから読む。
//!   書き込み (セーブ・リプレイ) もメモリ上の表に入れ、[`set_write_hook`] で登録した関数に
//!   渡してブラウザの保存領域 (localStorage など) へ写せるようにする。
//!
//! 新しい外部クレートは使わない。

use std::io;
use std::path::{Path, PathBuf};

/// `wasm32` 専用: 書き込みの通知を受ける関数 (正規化したパス, 中身。消したときは `None`)。
#[cfg(target_arch = "wasm32")]
pub type WriteHook = Box<dyn Fn(&str, Option<&[u8]>)>;

/// ディレクトリの中の 1 ファイル ([`list_dir`] の結果)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    /// 新しさの比較だけに使う値 (大きいほど新しい)。ネイティブは更新時刻 (UNIX 時刻のナノ秒)、
    /// `wasm32` は書き込み順の連番。取れなければ `None`。
    pub modified: Option<u128>,
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    pub fn read_to_string(path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }

    pub fn is_file(path: &Path) -> bool {
        path.is_file()
    }

    pub fn list_dir(dir: &Path) -> io::Result<Vec<DirEntry>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir)?.filter_map(Result::ok) {
            let path = e.path();
            if !path.is_file() {
                continue;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos());
            out.push(DirEntry { path, modified });
        }
        Ok(out)
    }

    pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        std::fs::write(path, bytes)
    }

    pub fn create_dir_all(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    pub fn remove_file(path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};
    pub use super::WriteHook;
    use std::collections::BTreeMap;

    struct Entry {
        bytes: Vec<u8>,
        seq: u128,
    }

    thread_local! {
        static FILES: RefCell<BTreeMap<String, Entry>> = const { RefCell::new(BTreeMap::new()) };
        static SEQ: Cell<u128> = const { Cell::new(0) };
        static HOOK: RefCell<Option<WriteHook>> = const { RefCell::new(None) };
    }

    /// `a/./b/../c` → `a/c`。区切りは `/` に揃える (先頭の `/` は落とす)。
    pub fn key(path: &Path) -> String {
        let mut parts: Vec<String> = Vec::new();
        for c in path.components() {
            match c {
                std::path::Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
                std::path::Component::ParentDir => {
                    parts.pop();
                }
                _ => {}
            }
        }
        parts.join("/")
    }

    fn not_found(path: &Path) -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, format!("{} がありません", path.display()))
    }

    fn next_seq() -> u128 {
        SEQ.with(|s| {
            let v = s.get() + 1;
            s.set(v);
            v
        })
    }

    fn put(k: String, bytes: Vec<u8>, notify: bool) {
        if notify {
            HOOK.with(|h| {
                if let Some(f) = h.borrow().as_ref() {
                    f(&k, Some(&bytes));
                }
            });
        }
        let seq = next_seq();
        FILES.with(|f| f.borrow_mut().insert(k, Entry { bytes, seq }));
    }

    pub fn insert(path: &Path, bytes: Vec<u8>) {
        put(key(path), bytes, false);
    }

    pub fn set_write_hook(hook: WriteHook) {
        HOOK.with(|h| *h.borrow_mut() = Some(hook));
    }

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        FILES.with(|f| f.borrow().get(&key(path)).map(|e| e.bytes.clone())).ok_or_else(|| not_found(path))
    }

    pub fn read_to_string(path: &Path) -> io::Result<String> {
        String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn is_file(path: &Path) -> bool {
        FILES.with(|f| f.borrow().contains_key(&key(path)))
    }

    pub fn list_dir(dir: &Path) -> io::Result<Vec<DirEntry>> {
        let prefix = {
            let k = key(dir);
            if k.is_empty() { k } else { format!("{k}/") }
        };
        let out: Vec<DirEntry> = FILES.with(|f| {
            f.borrow()
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix) && !k[prefix.len()..].contains('/'))
                .map(|(k, e)| DirEntry { path: PathBuf::from(k), modified: Some(e.seq) })
                .collect()
        });
        if out.is_empty() {
            return Err(not_found(dir));
        }
        Ok(out)
    }

    pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        put(key(path), bytes.to_vec(), true);
        Ok(())
    }

    pub fn create_dir_all(_path: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        let bytes = read(from)?;
        remove_file(from)?;
        put(key(to), bytes, true);
        Ok(())
    }

    pub fn remove_file(path: &Path) -> io::Result<()> {
        let k = key(path);
        let removed = FILES.with(|f| f.borrow_mut().remove(&k));
        if removed.is_none() {
            return Err(not_found(path));
        }
        HOOK.with(|h| {
            if let Some(f) = h.borrow().as_ref() {
                f(&k, None);
            }
        });
        Ok(())
    }
}

/// ファイル全体をバイト列で読む。
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    imp::read(path)
}

/// ファイル全体を UTF-8 文字列で読む。
pub fn read_to_string(path: &Path) -> io::Result<String> {
    imp::read_to_string(path)
}

/// 通常のファイルとして存在するか。
pub fn is_file(path: &Path) -> bool {
    imp::is_file(path)
}

/// `dir` 直下のファイル (サブディレクトリは含めない) を返す。順序は決まっていない。
pub fn list_dir(dir: &Path) -> io::Result<Vec<DirEntry>> {
    imp::list_dir(dir)
}

/// ファイルを書く (既存なら置き換える)。
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    imp::write(path, bytes.as_ref())
}

/// ディレクトリを親ごと作る (`wasm32` では何もしない)。
pub fn create_dir_all(path: &Path) -> io::Result<()> {
    imp::create_dir_all(path)
}

/// ファイルの名前を変える (置き換え)。
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename(from, to)
}

/// ファイルを消す。
pub fn remove_file(path: &Path) -> io::Result<()> {
    imp::remove_file(path)
}

/// `wasm32` 専用: ホストが取得したファイルをメモリ上の表へ入れる (書き込みの通知は出さない)。
#[cfg(target_arch = "wasm32")]
pub fn insert(path: &Path, bytes: Vec<u8>) {
    imp::insert(path, bytes)
}

/// `wasm32` 専用: [`write`] / [`rename`] / [`remove_file`] のたびに呼ぶ関数を登録する。
/// 引数は正規化したパス (`saves/quicksave.json` など) と、書いた中身 (消したときは `None`)。
#[cfg(target_arch = "wasm32")]
pub fn set_write_hook(hook: WriteHook) {
    imp::set_write_hook(hook)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_roundtrip_and_listing() {
        let dir = std::env::temp_dir().join(format!("gsg_vfs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        create_dir_all(&dir.join("sub")).unwrap();
        let a = dir.join("a.json");
        write(&a, "{}").unwrap();
        assert!(is_file(&a));
        assert!(!is_file(&dir.join("sub")));
        assert_eq!(read_to_string(&a).unwrap(), "{}");
        let b = dir.join("b.json");
        rename(&a, &b).unwrap();
        assert!(!is_file(&a));
        let names: Vec<_> = list_dir(&dir).unwrap().into_iter().map(|e| e.path).collect();
        assert_eq!(names, vec![b.clone()]);
        remove_file(&b).unwrap();
        assert_eq!(read(&b).unwrap_err().kind(), io::ErrorKind::NotFound);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
