//! 効果音パラメータ (`sfx.json`) の読み込み。
//!
//! 既定の `assets/sfx.json` (実行ファイルに埋め込み) を土台に、シナリオの `data/sfx.json` があれば項目ごとに上書きする。
//! 各音は **合成パラメータ** か **音声ファイル** (`{ "file": "sfx/tap.ogg", "volume": 0.8 }`、WAV / OGG Vorbis) のどちらか。
//! ファイル指定の音も、読めなかったときのために合成の既定値を持つ (`LoadedParams::params`)。
//! 読めない・範囲外・未知のキーは **既定値のまま** にして、理由を 1 行ずつ返す (呼び出し側がコンソールへ出す)。
//! どんな入力でも panic しない。

use serde_json::{Map, Value};

use super::clip::{self, ClipKind};
use super::synth::{SfxParams, Wave, MAX_STEPS, MAX_TOTAL_MS};
use super::Sfx;

/// 実行ファイルに埋め込む既定のパラメータ。
pub const DEFAULT_JSON: &str = include_str!("../../assets/sfx.json");

/// 音声ファイルの指定 (`{ "file": ..., "volume": ... }`)。パスは検証済みの `data/` からの相対パス。
#[derive(Clone, Debug, PartialEq)]
pub struct FileSpec {
    pub path: String,
    pub kind: ClipKind,
    /// ファイルの音への倍率 (`0..=1`、既定 1)。
    pub volume: f32,
}

/// 全 `Sfx` 分の合成パラメータ・ファイル指定 (`Sfx::index` 順) と、読み込み中に出た 1 行の注意書き。
#[derive(Clone, Debug)]
pub struct LoadedParams {
    /// 合成音のパラメータ。ファイル指定の音では、ファイルが使えないときの代わりの音。
    pub params: Vec<SfxParams>,
    /// ファイル指定 (あれば)。
    pub files: Vec<Option<FileSpec>>,
    pub log: Vec<String>,
}

/// 読み込み途中の 1 層分。
#[derive(Clone)]
struct Layer {
    params: Vec<SfxParams>,
    files: Vec<Option<FileSpec>>,
}

/// 既定 + (あれば) シナリオの上書き。
pub fn load(user_json: Option<&str>) -> LoadedParams {
    let mut log = Vec::new();
    let silent = Layer {
        params: Sfx::ALL.iter().map(|_| SfxParams::silent()).collect(),
        files: Sfx::ALL.iter().map(|_| None).collect(),
    };
    // 既定が壊れていても (テストで防ぐ) 無音になるだけで落ちない。
    let base = parse_set(DEFAULT_JSON, &silent, "既定の効果音", &mut log);
    let layer = match user_json {
        Some(text) => parse_set(text, &base, "sfx.json", &mut log),
        None => base,
    };
    LoadedParams { params: layer.params, files: layer.files, log }
}

/// `json` を `base` に重ねた結果を返す。`base` と同じ並びで `Sfx::ALL` 分。
fn parse_set(json: &str, base: &Layer, source: &str, log: &mut Vec<String>) -> Layer {
    let mut out = base.clone();
    let root: Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => {
            log.push(format!("効果音: {source} を読めません ({e})。既定の音を使います"));
            return out;
        }
    };
    let Some(root) = root.as_object() else {
        log.push(format!("効果音: {source} の最上位がオブジェクトではありません。既定の音を使います"));
        return out;
    };
    for key in root.keys().filter(|k| !matches!(k.as_str(), "version" | "sfx")) {
        log.push(format!("効果音: {source} の未知のキー `{key}` を無視しました"));
    }
    let Some(entries) = root.get("sfx").and_then(Value::as_object) else {
        log.push(format!("効果音: {source} に `sfx` のオブジェクトがありません。既定の音を使います"));
        return out;
    };
    for (name, entry) in entries {
        let Some(sfx) = Sfx::from_key(name) else {
            log.push(format!("効果音: {source} の未知の音 `{name}` を無視しました"));
            continue;
        };
        let Some(entry) = entry.as_object() else {
            log.push(format!("効果音 `{name}`: オブジェクトではないので既定値を使います"));
            continue;
        };
        if entry.contains_key("file") {
            // ファイル指定の音。合成パラメータは (代わりの音として) 既定のまま。
            out.files[sfx.index()] = parse_file_entry(entry, name, log);
            continue;
        }
        let merged = apply_entry(&out.params[sfx.index()], entry, name, log);
        out.params[sfx.index()] = merged;
        out.files[sfx.index()] = None;
    }
    out
}

/// `{ "file": ..., "volume": ... }` を読む。パスが不正なら `None` (合成音のまま)。ほかのキーは無視して 1 行出す。
fn parse_file_entry(entry: &Map<String, Value>, name: &str, log: &mut Vec<String>) -> Option<FileSpec> {
    let mut volume = 1.0;
    for (key, value) in entry {
        match key.as_str() {
            "file" => {}
            "volume" => match number(value, 0.0, 1.0) {
                Ok(v) => volume = v,
                Err(why) => log.push(format!("効果音 `{name}`: `volume` {why}。1 を使います")),
            },
            _ => log.push(format!("効果音 `{name}`: `file` と一緒の `{key}` は使えないので無視しました")),
        }
    }
    let Some(raw) = entry.get("file").and_then(Value::as_str) else {
        log.push(format!("効果音 `{name}`: `file` は文字列にしてください。合成の音を使います"));
        return None;
    };
    match clip::validate_rel_path(raw) {
        Ok((path, kind)) => Some(FileSpec { path, kind, volume }),
        Err(why) => {
            log.push(format!("効果音 `{name}`: `file` {why}。合成の音を使います"));
            None
        }
    }
}

/// 1 つの音の上書きを `base` に重ねる。1 つでも不正な値があればその項目だけ既定のまま。
/// 重ねた結果が長すぎる (`MAX_TOTAL_MS` 超) ときは、その音の上書き全体を捨てる。
fn apply_entry(base: &SfxParams, entry: &Map<String, Value>, name: &str, log: &mut Vec<String>) -> SfxParams {
    let mut p = base.clone();
    for (key, value) in entry {
        let result = apply_field(&mut p, key, value);
        if let Err(why) = result {
            log.push(format!("効果音 `{name}`: `{key}` {why}。既定値を使います"));
        }
    }
    if p.total_ms() > MAX_TOTAL_MS {
        log.push(format!("効果音 `{name}`: 全体が {MAX_TOTAL_MS} ms を超えるので、上書きを使わず既定値にします"));
        return base.clone();
    }
    p
}

fn number(value: &Value, lo: f32, hi: f32) -> Result<f32, String> {
    let n = value.as_f64().ok_or_else(|| "は数値にしてください".to_string())?;
    let n = n as f32;
    if !n.is_finite() || n < lo || n > hi {
        return Err(format!("は {lo} 〜 {hi} の範囲にしてください"));
    }
    Ok(n)
}

fn apply_field(p: &mut SfxParams, key: &str, value: &Value) -> Result<(), String> {
    match key {
        "wave" => {
            let s = value.as_str().ok_or_else(|| "は文字列にしてください".to_string())?;
            p.wave = Wave::from_key(s).ok_or_else(|| format!("の `{s}` は未知の波形です (square / triangle / sine / noise)"))?;
        }
        "duty" => p.duty = number(value, 0.05, 0.95)?,
        "freq" => p.freq = number(value, 20.0, 12_000.0)?,
        "slide" => p.slide = number(value, -4.0, 4.0)?,
        "steps" => {
            let arr = value.as_array().ok_or_else(|| "は数値の配列にしてください".to_string())?;
            if arr.is_empty() || arr.len() > MAX_STEPS {
                return Err(format!("は 1〜{MAX_STEPS} 個にしてください"));
            }
            p.steps = arr.iter().map(|v| number(v, -48.0, 48.0)).collect::<Result<_, _>>()?;
        }
        "chord" => p.chord = value.as_bool().ok_or_else(|| "は true / false にしてください".to_string())?,
        "step_ms" => p.step_ms = number(value, 5.0, 1500.0)?,
        "last_step_ms" => p.last_step_ms = if value.is_null() { None } else { Some(number(value, 5.0, 1500.0)?) },
        "attack_ms" => p.attack_ms = number(value, 0.0, 200.0)?,
        "decay_ms" => p.decay_ms = number(value, 0.0, 1500.0)?,
        "volume" => p.volume = number(value, 0.0, 1.0)?,
        _ => return Err("は未知のキーなので無視しました".to_string()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_defaults_cover_every_sfx_without_warnings() {
        let loaded = load(None);
        assert!(loaded.log.is_empty(), "既定に警告が出ない: {:?}", loaded.log);
        assert_eq!(loaded.params.len(), Sfx::ALL.len());
        for sfx in Sfx::ALL {
            let p = &loaded.params[sfx.index()];
            assert!(p.volume > 0.0, "{}: 既定は無音ではない", sfx.key());
            assert!(p.total_ms() <= MAX_TOTAL_MS, "{}", sfx.key());
        }
        // JSON のキーは Sfx の key と一致 (書き忘れ・綴りミスの検出)。
        let root: Value = serde_json::from_str(DEFAULT_JSON).unwrap();
        let keys: Vec<&str> = root["sfx"].as_object().unwrap().keys().map(String::as_str).collect();
        for sfx in Sfx::ALL {
            assert!(keys.contains(&sfx.key()), "{} が sfx.json にない", sfx.key());
        }
        assert_eq!(keys.len(), Sfx::ALL.len());
    }

    #[test]
    fn a_valid_override_replaces_only_the_named_fields() {
        let base = load(None).params;
        let user = r#"{ "sfx": { "tap": { "freq": 880, "wave": "triangle" } } }"#;
        let loaded = load(Some(user));
        assert!(loaded.log.is_empty(), "{:?}", loaded.log);
        let tap = &loaded.params[Sfx::Tap.index()];
        assert_eq!(tap.freq, 880.0);
        assert_eq!(tap.wave, Wave::Triangle);
        assert_eq!(tap.step_ms, base[Sfx::Tap.index()].step_ms, "書かなかった項目は既定のまま");
        assert_eq!(loaded.params[Sfx::Select.index()], base[Sfx::Select.index()], "書かなかった音は既定のまま");
    }

    #[test]
    fn invalid_values_fall_back_to_defaults_and_log_a_line_each() {
        let base = load(None).params;
        let user = r#"{
            "mystery": 1,
            "sfx": {
                "tap": { "freq": "high", "volume": 9, "duty": 0.5, "color": "red", "wave": "saw" },
                "ghost": {},
                "select": 5,
                "battle": { "steps": [0, 1, 2, 3, 4, 5, 6, 7, 8] },
                "war": { "step_ms": 1500, "chord": false, "steps": [0,1,2,3,4,5,6,7] }
            }
        }"#;
        let loaded = load(Some(user));
        let joined = loaded.log.join("\n");
        for needle in ["mystery", "freq", "volume", "color", "wave", "ghost", "select", "steps", "war"] {
            assert!(joined.contains(needle), "`{needle}` の注意書きがない:\n{joined}");
        }
        let tap = &loaded.params[Sfx::Tap.index()];
        assert_eq!(tap.freq, base[Sfx::Tap.index()].freq);
        assert_eq!(tap.volume, base[Sfx::Tap.index()].volume);
        assert_eq!(tap.wave, base[Sfx::Tap.index()].wave);
        assert_eq!(loaded.params[Sfx::Select.index()], base[Sfx::Select.index()]);
        assert_eq!(loaded.params[Sfx::Battle.index()], base[Sfx::Battle.index()]);
        assert_eq!(loaded.params[Sfx::War.index()], base[Sfx::War.index()], "長すぎる上書きは捨てる");
    }

    #[test]
    fn broken_json_and_wrong_shapes_use_the_defaults_without_panicking() {
        let base = load(None).params;
        for text in ["", "{", "[]", "null", "42", r#"{"sfx": []}"#, r#"{"sfx": null}"#, "\u{0}\u{1}", r#"{"sfx":{"tap":{"freq":1e999}}}"#] {
            let loaded = load(Some(text));
            assert_eq!(loaded.params, base, "{text:?}");
            assert!(!loaded.log.is_empty(), "{text:?} には注意書きが出る");
        }
    }

    #[test]
    fn embedded_defaults_have_no_files() {
        assert!(load(None).files.iter().all(Option::is_none), "エンジンは音声ファイルを同梱しない");
    }

    #[test]
    fn file_entries_are_parsed_and_keep_the_synth_default_as_the_fallback() {
        let base = load(None);
        let user = r#"{ "sfx": {
            "tap": { "file": "sfx/tap.ogg", "volume": 0.5 },
            "bell": { "file": "bell.WAV" },
            "select": { "freq": 880 }
        } }"#;
        let loaded = load(Some(user));
        assert!(loaded.log.is_empty(), "{:?}", loaded.log);
        assert_eq!(
            loaded.files[Sfx::Tap.index()],
            Some(FileSpec { path: "sfx/tap.ogg".to_string(), kind: ClipKind::Ogg, volume: 0.5 })
        );
        assert_eq!(
            loaded.files[Sfx::Bell.index()],
            Some(FileSpec { path: "bell.WAV".to_string(), kind: ClipKind::Wav, volume: 1.0 }),
            "volume を書かなければ 1"
        );
        assert_eq!(loaded.params[Sfx::Tap.index()], base.params[Sfx::Tap.index()], "ファイルが使えないときは合成の既定");
        assert!(loaded.files[Sfx::Select.index()].is_none(), "合成の上書きはファイル指定にならない");
        assert_eq!(loaded.params[Sfx::Select.index()].freq, 880.0);
        assert!(loaded.files[Sfx::War.index()].is_none());
    }

    #[test]
    fn bad_file_entries_log_one_line_and_fall_back_to_synth() {
        let user = r#"{ "sfx": {
            "tap": { "file": "../secret.wav" },
            "select": { "file": "a.mp3" },
            "refused": { "file": 5 },
            "battle": { "file": "/abs/x.ogg" },
            "war": { "file": "w.ogg", "volume": 9, "freq": 100 }
        } }"#;
        let loaded = load(Some(user));
        let joined = loaded.log.join("\n");
        for needle in ["`tap`", "`select`", "`refused`", "`battle`", "volume", "freq"] {
            assert!(joined.contains(needle), "`{needle}` の注意書きがない:\n{joined}");
        }
        for sfx in [Sfx::Tap, Sfx::Select, Sfx::Refused, Sfx::Battle] {
            assert!(loaded.files[sfx.index()].is_none(), "{}", sfx.key());
        }
        assert_eq!(loaded.files[Sfx::War.index()].as_ref().map(|f| f.volume), Some(1.0), "範囲外の volume は 1 に戻す");
        assert_eq!(loaded.params[Sfx::War.index()], load(None).params[Sfx::War.index()], "合成側は触らない");
    }

    #[test]
    fn rendering_every_default_sfx_is_valid_and_short() {
        for sfx in Sfx::ALL {
            let pcm = super::super::synth::render(&load(None).params[sfx.index()]);
            assert!(!pcm.is_empty(), "{}", sfx.key());
            assert!(pcm.len() <= 44_100, "{}: 1 秒以内", sfx.key());
            assert!(pcm.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "{}", sfx.key());
        }
    }
}
