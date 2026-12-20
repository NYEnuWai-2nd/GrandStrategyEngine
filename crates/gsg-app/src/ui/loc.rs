//! 表示言語と文言の表の参照 (表示専用。シミュレーション (`World`) やハッシュには関わらない)。
//!
//! - M4d: シナリオの文言の表 (`<assets>/loc/<言語>.json`)。表示側は [`t`] / [`tf`] でキーを引く。
//! - i18n Step 1: 表示言語 [`Lang`] (日本語 / 英語) と、選び方 [`LangPref`] (自動 / 日本語 / 英語)。
//!   自動は OS (Native) / ブラウザ (Web) の言語から決める ([`detect_system_lang`])。
//!
//! 引く順番は次のとおり (見つかった最初のもの)。
//! 1. シナリオの表 (`loc/<言語>.json`。[`set_active`] で入れる)
//! 2. 表示言語が英語なら、埋め込みの既定の英語の表 (`assets/loc/en.json`)
//! 3. 呼び出し側の既定の文言 (日本語)
//!
//! 有効な言語と表は **スレッドごと** (`thread_local!`) に持つ。並列に走る単体テストが互いの言語を書き換えて
//! 不安定にならないよう、また英語の CI でも既定 (日本語) のまま動くようにするため。GUI は 1 本のスレッドで描くので、
//! `GsgApp` が毎フレームの頭で [`set_active`] すれば足りる。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// 表示言語。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    Ja,
    En,
}

impl Lang {
    /// 言語コード (`ja` / `en`。`<assets>/loc/<コード>.json` のファイル名にもなる)。
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ja => "ja",
            Lang::En => "en",
        }
    }

    /// `ja` / `ja-JP` / `ja_JP.UTF-8` / `en-US` のようなロケール名から言語を決める (大文字小文字・前後の空白は無視)。
    /// 日本語・英語以外は `None`。`.UTF-8` や `@euro` の付記は読み飛ばす。
    pub fn from_code(s: &str) -> Option<Lang> {
        let lower = s.trim().to_ascii_lowercase();
        let base = lower.split(['.', '@']).next().unwrap_or("");
        let is = |lang: &str| base == lang || base.strip_prefix(lang).is_some_and(|rest| rest.starts_with(['-', '_']));
        if is("ja") {
            Some(Lang::Ja)
        } else if is("en") {
            Some(Lang::En)
        } else {
            None
        }
    }
}

/// 表示言語の選び方 (メニュー「言語」)。`Auto` は OS / ブラウザの言語に合わせる。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LangPref {
    #[default]
    Auto,
    Ja,
    En,
}

impl LangPref {
    pub const ALL: [LangPref; 3] = [LangPref::Auto, LangPref::Ja, LangPref::En];

    /// 設定ファイル・`localStorage` に残すキー。
    pub fn key(self) -> &'static str {
        match self {
            LangPref::Auto => "auto",
            LangPref::Ja => "ja",
            LangPref::En => "en",
        }
    }

    pub fn from_key(s: &str) -> Option<LangPref> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(LangPref::Auto),
            "ja" => Some(LangPref::Ja),
            "en" => Some(LangPref::En),
            _ => None,
        }
    }
}

/// 優先順の言語タグ (`navigator.languages` や OS のロケール一覧) から、最初に日本語・英語として読めるものを選ぶ。
/// 1 つも読めない (空を含む) ときは英語。
pub fn detect_from_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Lang {
    first_recognized(tags).unwrap_or(Lang::En)
}

/// 優先順の言語タグのうち、最初に日本語・英語として読めるもの (1 つも無ければ `None`)。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn first_recognized<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<Lang> {
    tags.into_iter().find_map(Lang::from_code)
}

/// 表示言語を決める: 起動時の指定 (`--lang` / URL の `#en` `#ja`) > 保存した選び方 > 自動 (`system_lang`)。
pub fn resolve_lang(override_lang: Option<Lang>, pref: LangPref, system_lang: Lang) -> Lang {
    match (override_lang, pref) {
        (Some(l), _) => l,
        (None, LangPref::Ja) => Lang::Ja,
        (None, LangPref::En) => Lang::En,
        (None, LangPref::Auto) => system_lang,
    }
}

/// OS (Native) / ブラウザ (Web) の言語。
#[cfg(target_arch = "wasm32")]
pub fn detect_system_lang() -> Lang {
    let tags = crate::web::browser_languages();
    detect_from_tags(tags.iter().map(String::as_str))
}

/// OS (Native) / ブラウザ (Web) の言語。OS の API が何も返さない (または日本語・英語以外だけ) ときは
/// 環境変数 `LC_ALL` / `LC_MESSAGES` / `LANG` を順に見て、それでも決まらなければ英語。
#[cfg(not(target_arch = "wasm32"))]
pub fn detect_system_lang() -> Lang {
    let locales: Vec<String> = sys_locale::get_locales().collect();
    if let Some(lang) = first_recognized(locales.iter().map(String::as_str)) {
        return lang;
    }
    let vars: Vec<String> = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).collect();
    detect_from_tags(vars.iter().map(String::as_str))
}

// ---------------------------------------------------------------------------
// 文言の表
// ---------------------------------------------------------------------------

/// シナリオの表のキーの検証 (`gsg_core::loc::load_loc_table` と同じ規則)。
fn validate_table(table: &BTreeMap<String, String>, what: &str) -> Result<(), String> {
    if table.len() > gsg_core::loc::MAX_LOC_ENTRIES {
        return Err(format!("{what}: 項目は {} 個までです", gsg_core::loc::MAX_LOC_ENTRIES));
    }
    for (k, v) in table {
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_') {
            return Err(format!("{what}: キー `{k}` は英小文字・数字・`.`・`_` にしてください"));
        }
        if v.len() > gsg_core::loc::MAX_LOC_VALUE_BYTES {
            return Err(format!("{what}: `{k}` の値が長すぎます ({} バイトまで)", gsg_core::loc::MAX_LOC_VALUE_BYTES));
        }
    }
    Ok(())
}

/// `dir/loc/<lang>.json` を読む (シナリオの文言の表)。ファイルが無ければ空の表。壊れていればエラー。
pub fn load_scenario_loc(dir: &Path, lang: Lang) -> Result<BTreeMap<String, String>, String> {
    let rel = format!("loc/{}.json", lang.code());
    let path = dir.join("loc").join(format!("{}.json", lang.code()));
    let text = match gsg_core::vfs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("{rel}: {e}")),
    };
    let table: BTreeMap<String, String> =
        serde_json::from_str(&text).map_err(|e| format!("{rel}: JSON として読めません: {e}"))?;
    validate_table(&table, &rel)?;
    Ok(table)
}

/// 埋め込みの既定の英語の表 (`crates/gsg-app/assets/loc/en.json`)。読めなければ空 (単体テストが読めることを確かめる)。
fn embedded_en() -> &'static BTreeMap<String, String> {
    static EN: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    EN.get_or_init(|| serde_json::from_str(EMBEDDED_EN_JSON).unwrap_or_default())
}

const EMBEDDED_EN_JSON: &str = include_str!("../../assets/loc/en.json");

#[derive(Default)]
struct LocState {
    lang: Lang,
    scenario: Arc<BTreeMap<String, String>>,
}

thread_local! {
    static ACTIVE: RefCell<LocState> = RefCell::new(LocState::default());
}

/// このスレッドの表示言語とシナリオの表を入れ替える (`Arc` の複製だけなので毎フレーム呼んでよい)。
pub fn set_active(lang: Lang, table: &Arc<BTreeMap<String, String>>) {
    ACTIVE.with(|a| {
        let mut a = a.borrow_mut();
        a.lang = lang;
        if !Arc::ptr_eq(&a.scenario, table) {
            a.scenario = Arc::clone(table);
        }
    });
}

/// このスレッドの表示言語 (文言の表を引く側が、いまの言語で分岐したいとき用)。
#[allow(dead_code)]
pub fn active_lang() -> Lang {
    ACTIVE.with(|a| a.borrow().lang)
}

/// キー `key` の文言 (シナリオの表 → 英語なら埋め込みの英語の表 → `default` の順)。
pub fn t(key: &str, default: &str) -> String {
    ACTIVE.with(|a| {
        let a = a.borrow();
        if let Some(v) = a.scenario.get(key) {
            return v.clone();
        }
        if a.lang == Lang::En {
            if let Some(v) = embedded_en().get(key) {
                return v.clone();
            }
        }
        default.to_string()
    })
}

/// [`t`] の結果の `{名前}` を `args` で置き換える。
pub fn tf(key: &str, default: &str, args: &[(&str, &str)]) -> String {
    gsg_core::loc::format_loc(&t(key, default), args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(pairs: &[(&str, &str)]) -> Arc<BTreeMap<String, String>> {
        Arc::new(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn lang_codes_parse_leniently() {
        assert_eq!(Lang::from_code("ja"), Some(Lang::Ja));
        assert_eq!(Lang::from_code(" JA-jp "), Some(Lang::Ja));
        assert_eq!(Lang::from_code("ja_JP.UTF-8"), Some(Lang::Ja));
        assert_eq!(Lang::from_code("en"), Some(Lang::En));
        assert_eq!(Lang::from_code("en-US"), Some(Lang::En));
        assert_eq!(Lang::from_code("en_GB.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::from_code("en_US@euro"), Some(Lang::En));
        assert_eq!(Lang::from_code("fr-FR"), None);
        assert_eq!(Lang::from_code("jam"), None, "前方一致だけでは日本語にしない");
        assert_eq!(Lang::from_code("english"), None);
        assert_eq!(Lang::from_code("C"), None);
        assert_eq!(Lang::from_code(""), None);
        assert_eq!(Lang::Ja.code(), "ja");
        assert_eq!(Lang::En.code(), "en");
        assert_eq!(Lang::default(), Lang::Ja);
    }

    #[test]
    fn lang_pref_keys_round_trip() {
        for p in LangPref::ALL {
            assert_eq!(LangPref::from_key(p.key()), Some(p));
        }
        assert_eq!(LangPref::from_key(" EN "), Some(LangPref::En));
        assert_eq!(LangPref::from_key("Auto"), Some(LangPref::Auto));
        assert_eq!(LangPref::from_key("fr"), None);
        assert_eq!(LangPref::from_key(""), None);
        assert_eq!(LangPref::default(), LangPref::Auto);
    }

    #[test]
    fn detect_from_tags_takes_the_first_recognized_tag() {
        assert_eq!(detect_from_tags(["ja-JP", "en-US"]), Lang::Ja);
        assert_eq!(detect_from_tags(["en-US", "ja-JP"]), Lang::En);
        assert_eq!(detect_from_tags(["fr-FR", "ja-JP", "en-US"]), Lang::Ja);
        assert_eq!(detect_from_tags(["de", "fr"]), Lang::En, "読めるタグが無ければ英語");
        assert_eq!(detect_from_tags([]), Lang::En);
        assert_eq!(detect_from_tags(["ja_JP.UTF-8"]), Lang::Ja);
        assert_eq!(detect_from_tags(["en_US.UTF-8", "ja_JP"]), Lang::En);
        assert_eq!(detect_from_tags(["C", "ja"]), Lang::Ja);
    }

    #[test]
    fn explicit_override_beats_saved_pref_beats_system() {
        for sys in [Lang::Ja, Lang::En] {
            assert_eq!(resolve_lang(Some(Lang::En), LangPref::Ja, sys), Lang::En);
            assert_eq!(resolve_lang(Some(Lang::Ja), LangPref::En, sys), Lang::Ja);
            assert_eq!(resolve_lang(Some(Lang::En), LangPref::Auto, sys), Lang::En);
            assert_eq!(resolve_lang(None, LangPref::Ja, sys), Lang::Ja);
            assert_eq!(resolve_lang(None, LangPref::En, sys), Lang::En);
            assert_eq!(resolve_lang(None, LangPref::Auto, sys), sys);
        }
    }

    #[test]
    fn detecting_the_system_language_does_not_panic() {
        let _ = detect_system_lang();
    }

    #[test]
    fn embedded_english_table_is_valid_and_covers_the_step1_keys() {
        let table: BTreeMap<String, String> = serde_json::from_str(EMBEDDED_EN_JSON).expect("assets/loc/en.json は JSON");
        assert!(!table.is_empty());
        assert!(!embedded_en().is_empty(), "埋め込みの表が読めている");
        validate_table(&table, "en.json").expect("キーと値の長さが規則どおり");
        for (k, v) in &table {
            assert!(!v.trim().is_empty(), "`{k}` の値が空");
            // 日本語が残っていないこと (英語の表なので)。
            assert!(v.chars().all(|c| !('\u{3040}'..='\u{30ff}').contains(&c) && !('\u{4e00}'..='\u{9fff}').contains(&c)), "`{k}`: {v}");
        }
        let must = [
            // ステップ 1 の画面 (メニュー・共有カード) と、既存の `t` / `tf` のキー。
            "menu.title", "menu.language", "menu.ui_scale", "menu.lang.auto", "menu.quit", "menu.restart", "menu.guide",
            "menu.auto_pause", "menu.section.save", "menu.section.display", "menu.section.sound", "menu.section.match",
            "menu.section.scenario", "menu.scenario.prototype", "menu.scenario.fictional", "menu.note.f5",
            "share.standings_title", "share.map_caption", "share.fallback_headline",
            "temporary_capital.moved", "temporary_capital.restored", "temporary_capital.lost", "temporary_capital.rule",
            "modifier.source.active", "modifier.rule.active", "modifier.rule.province_tag", "breakdown.income.rule",
            "hud.units.line", "unit.name", "unit.name_typed", "recruit.line", "recruit.line_typed",
            "landmark.temporary_capital", "landmark.original_capital", "label.victory_points",
            "province_tag.capital", "province_tag.metropolis",
            "modifier.target.unit_attack", "modifier.target.unit_defense", "modifier.target.unit_speed",
            "modifier.target.resource_income", "modifier.target.recruit_cost", "modifier.target.reinforce_rate",
            // ステップ 2 の画面 (国選択・HUD・操作ガイド・終局と共有カード・講和・通知とエラー)。
            "nation.title", "nation.ai_note", "nation.start_as", "end.share", "end.continue", "decisions.title",
            "hud.map.fit", "hud.btn.diplomacy", "hud.recruit.title", "guide.1.title", "guide.2.title", "guide.3.title",
            "guide.skip", "guide.back", "guide.next", "guide.start", "outcome.headline.win", "outcome.headline.loss",
            "outcome.headline.eliminated", "outcome.headline.total_conquest", "outcome.sub.unified", "share.post.win",
            "share.post.over", "peace.card.accept", "peace.card_hint", "peace.notice.proposed", "peace.terms.white",
            "duration.days", "duration.hours", "duration.days_hours", "mode.player", "mode.developer", "move.err.sea",
            "move.err.not_at_war", "error.shortage", "save.quick_saved", "save.err.corrupt", "confirm.war.body",
            "note.battle_started", "note.war_declared", "session.started",
        ];
        for k in must {
            assert!(table.contains_key(k), "en.json に `{k}` がない");
        }
        for r in gsg_core::PeaceReason::ALL {
            assert!(table.contains_key(&format!("peace.reason.{}", r.code())), "peace.reason.{}", r.code());
        }
        for k in ["strength", "occupation", "capital", "duration", "stalemate", "weariness", "cession"] {
            assert!(table.contains_key(&format!("peace.factor.{k}")), "peace.factor.{k}");
            assert!(table.contains_key(&format!("peace.factor.{k}.rule")), "peace.factor.{k}.rule");
        }
    }

    #[test]
    fn scenario_loc_loads_validates_and_tolerates_a_missing_file() {
        let dir = crate::tests::TestTempDir::new("gsg_app_loc_scenario");
        assert!(load_scenario_loc(&dir, Lang::En).unwrap().is_empty(), "ファイルが無ければ空");
        std::fs::create_dir_all(dir.join("loc")).unwrap();
        std::fs::write(dir.join("loc").join("en.json"), r#"{"unit.name":"Division {n}"}"#).unwrap();
        std::fs::write(dir.join("loc").join("ja.json"), r#"{"unit.name":"第{n}部隊"}"#).unwrap();
        assert_eq!(load_scenario_loc(&dir, Lang::En).unwrap()["unit.name"], "Division {n}");
        assert_eq!(load_scenario_loc(&dir, Lang::Ja).unwrap()["unit.name"], "第{n}部隊");
        // キーの規則違反・JSON でないもの・長すぎる値は読み込みエラー。
        std::fs::write(dir.join("loc").join("en.json"), r#"{"Bad Key":"x"}"#).unwrap();
        assert!(load_scenario_loc(&dir, Lang::En).is_err());
        std::fs::write(dir.join("loc").join("en.json"), r#"{"":"x"}"#).unwrap();
        assert!(load_scenario_loc(&dir, Lang::En).is_err());
        std::fs::write(dir.join("loc").join("en.json"), "not json").unwrap();
        assert!(load_scenario_loc(&dir, Lang::En).is_err());
        let long = "x".repeat(gsg_core::loc::MAX_LOC_VALUE_BYTES + 1);
        std::fs::write(dir.join("loc").join("en.json"), format!(r#"{{"ok.key":"{long}"}}"#)).unwrap();
        assert!(load_scenario_loc(&dir, Lang::En).is_err());
        let at_limit = "x".repeat(gsg_core::loc::MAX_LOC_VALUE_BYTES);
        std::fs::write(dir.join("loc").join("en.json"), format!(r#"{{"ok.key":"{at_limit}"}}"#)).unwrap();
        assert!(load_scenario_loc(&dir, Lang::En).is_ok());
    }

    #[test]
    fn lookup_prefers_scenario_then_embedded_english_then_the_japanese_default() {
        let empty = Arc::new(BTreeMap::new());
        // 既定は日本語: 表が無ければ呼び出し側の既定の文言。
        set_active(Lang::Ja, &empty);
        assert_eq!(active_lang(), Lang::Ja);
        assert_eq!(t("menu.quit", "ゲームを終了"), "ゲームを終了");
        assert_eq!(tf("unit.name", "第{n}歩兵師団", &[("n", "3")]), "第3歩兵師団");
        // 日本語でもシナリオの表は効く。
        set_active(Lang::Ja, &table(&[("menu.quit", "終わる")]));
        assert_eq!(t("menu.quit", "ゲームを終了"), "終わる");
        // 英語: 埋め込みの英語の表。
        set_active(Lang::En, &empty);
        assert_eq!(active_lang(), Lang::En);
        assert_eq!(t("menu.quit", "ゲームを終了"), "Quit Game");
        assert_eq!(tf("unit.name", "第{n}歩兵師団", &[("n", "3")]), "Infantry Division 3");
        // 英語でもシナリオの表が最優先。
        set_active(Lang::En, &table(&[("menu.quit", "Exit now")]));
        assert_eq!(t("menu.quit", "ゲームを終了"), "Exit now");
        // どの表にも無いキーは既定の文言。
        assert_eq!(t("no.such.key", "既定"), "既定");
        set_active(Lang::Ja, &empty);
    }

    #[test]
    fn active_state_is_per_thread() {
        let empty = Arc::new(BTreeMap::new());
        set_active(Lang::En, &empty);
        std::thread::spawn(|| assert_eq!(active_lang(), Lang::Ja, "別スレッドは既定の日本語")).join().unwrap();
        assert_eq!(active_lang(), Lang::En);
        set_active(Lang::Ja, &empty);
    }
}
