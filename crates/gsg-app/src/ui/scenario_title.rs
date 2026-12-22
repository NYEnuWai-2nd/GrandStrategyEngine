//! シナリオの表示名・バージョン・区分 (M7a)。画面に出すシナリオ名は、必ずここから取る。
//!
//! - 名前: シナリオの `loc/<言語>.json` の `scenario.name` → `scenario.json` の `display.name` → フォルダ名
//! - 短い名前 (幅の狭いボタン用): `scenario.short_name` → 名前
//! - バージョンと区分: `scenario.json` の `display`。どちらも任意で、書いていないものは出さない
//!
//! `scenario.name` を埋め込みの `assets/loc/en.json` に入れてはいけない (外部のシナリオの名前まで置き換わる)。

use std::path::Path;

use gsg_core::{ScenarioCategory, ScenarioDisplay, World};

use super::loc::{self, Lang};
use super::screens::WebScenario;

/// 画面に出すシナリオの名前。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScenarioTitle {
    pub name: String,
    pub short_name: String,
    /// バージョン (`1.0`)。書いていないシナリオでは `None`。
    version: Option<String>,
    /// 区分。書いていないシナリオでは `None`。
    category: Option<ScenarioCategory>,
}

impl ScenarioTitle {
    /// 読み込み済みのシナリオの名前 (いま有効な文言の表と `World` から)。
    pub fn current(world: &World, assets_dir: Option<&Path>) -> Self {
        Self::resolve(loc::scenario_text, world.scenario().display.as_ref(), assets_dir)
    }

    /// `dir` のシナリオの名前だけを読む (地図などはロードしない)。読めない項目は理由を `log` に足して飛ばす。
    pub fn load(dir: &Path, lang: Lang, log: &mut Vec<String>) -> Self {
        let table = loc::load_scenario_loc(dir, lang).unwrap_or_else(|e| {
            log.push(format!("{}: {e}", dir.display()));
            Default::default()
        });
        let display = gsg_core::load_scenario_display(dir).unwrap_or_else(|e| {
            log.push(e.to_string());
            None
        });
        Self::resolve(|key| table.get(key).cloned(), display.as_ref(), Some(dir))
    }

    fn resolve(
        text: impl Fn(&str) -> Option<String>,
        display: Option<&ScenarioDisplay>,
        dir: Option<&Path>,
    ) -> Self {
        let text = |key: &str| text(key).filter(|s| !s.trim().is_empty());
        let folder = || dir.and_then(Path::file_name).map(|s| s.to_string_lossy().into_owned());
        let name = text("scenario.name")
            .or_else(|| display.map(|d| d.name.clone()))
            .or_else(folder)
            .unwrap_or_default();
        ScenarioTitle {
            short_name: text("scenario.short_name").unwrap_or_else(|| name.clone()),
            name,
            version: display.and_then(|d| d.version.clone()),
            category: display.and_then(|d| d.category),
        }
    }

    /// `v1.0`。
    pub fn version_text(&self) -> Option<String> {
        self.version.as_ref().map(|version| format!("v{version}"))
    }

    /// 陣営選択の帯に添える `手軽 v1.0` (書いてあるものだけ。どちらも無ければ `None`)。
    pub fn badge(&self) -> Option<String> {
        match (self.category.map(category_text), self.version_text()) {
            (Some(category), Some(version)) => Some(format!("{category} {version}")),
            (category, version) => category.or(version),
        }
    }

    /// 結果共有カードと投稿文の `日本 8 地方 v1.0` (どの版での結果かがわかるようにする)。
    pub fn name_with_version(&self) -> String {
        match self.version_text() {
            Some(version) => format!("{} {version}", self.name),
            None => self.name.clone(),
        }
    }

    /// メニューの `日本 8 地方 v1.0（手軽）` (書いてあるものだけを付ける)。
    pub fn menu_label(&self) -> String {
        let name = self.name_with_version();
        match self.category {
            Some(category) => loc::tf(
                "menu.scenario.row",
                "{name}（{category}）",
                &[("name", &name), ("category", &category_text(category))],
            ),
            None => name,
        }
    }
}

fn category_text(category: ScenarioCategory) -> String {
    match category {
        ScenarioCategory::Light => loc::t("scenario.category.light", "手軽"),
        ScenarioCategory::Full => loc::t("scenario.category.full", "本格"),
    }
}

/// Web 版で切り替えられる同梱 3 シナリオの名前 ([`WebScenario::ALL`] の順)。`root` は `assets/` のある場所。
///
/// ファイルを読むので、起動時と表示言語を変えたときだけ呼ぶ。
pub fn load_web_titles(root: &Path, lang: Lang, log: &mut Vec<String>) -> [ScenarioTitle; 3] {
    WebScenario::ALL.map(|s| ScenarioTitle::load(&root.join(s.assets_path()), lang, log))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// 同梱 3 シナリオの名前 (読み込みの注意書きが出ないことも確かめる)。
    pub(crate) fn bundled_titles(lang: Lang) -> [ScenarioTitle; 3] {
        let mut log = Vec::new();
        let titles = load_web_titles(&repo_root(), lang, &mut log);
        assert!(log.is_empty(), "{log:?}");
        titles
    }

    fn world_with(display: Option<(&str, Option<&str>, Option<ScenarioCategory>)>) -> World {
        let mut w = World::empty([0, 0, 0]);
        w.scenario.display = display.map(|(name, version, category)| ScenarioDisplay {
            name: name.into(),
            version: version.map(Into::into),
            category,
            sea_color: None,
        });
        w
    }

    #[test]
    fn names_come_from_loc_then_display_then_folder() {
        let dir = Some(Path::new("mods/my_world"));
        let table = |pairs: &[(&str, &str)]| -> Arc<BTreeMap<String, String>> {
            Arc::new(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
        };
        loc::set_active(Lang::Ja, &Arc::default());
        let plain = ScenarioTitle::current(&world_with(None), dir);
        assert_eq!((plain.name.as_str(), plain.short_name.as_str()), ("my_world", "my_world"));
        assert_eq!((plain.version_text(), plain.badge()), (None, None), "display が無ければ名前だけ");
        assert_eq!((plain.name_with_version(), plain.menu_label()), ("my_world".into(), "my_world".into()));
        assert_eq!(ScenarioTitle::current(&world_with(None), None).name, "");

        let w = world_with(Some(("私の世界", Some("2.10"), Some(ScenarioCategory::Full))));
        let ja = ScenarioTitle::current(&w, dir);
        assert_eq!((ja.name.as_str(), ja.short_name.as_str()), ("私の世界", "私の世界"));
        assert_eq!(ja.badge().as_deref(), Some("本格 v2.10"));
        assert_eq!(ja.name_with_version(), "私の世界 v2.10");
        assert_eq!(ja.menu_label(), "私の世界 v2.10（本格）");

        // 英語でも、シナリオの表に名前が無ければ `display.name` のまま (埋め込みの英語の表では置き換えない)。
        loc::set_active(Lang::En, &Arc::default());
        assert_eq!(ScenarioTitle::current(&w, dir).menu_label(), "私の世界 v2.10 (In-depth)");
        loc::set_active(Lang::En, &table(&[("scenario.name", "My World"), ("scenario.short_name", "Mine")]));
        let en = ScenarioTitle::current(&w, dir);
        assert_eq!((en.name.as_str(), en.short_name.as_str()), ("My World", "Mine"));
        assert_eq!(en.badge().as_deref(), Some("In-depth v2.10"));
        // 空の値は無いものとして扱う。
        loc::set_active(Lang::En, &table(&[("scenario.name", " ")]));
        assert_eq!(ScenarioTitle::current(&w, dir).name, "私の世界");
        loc::set_active(Lang::Ja, &Arc::default());
    }

    /// バージョンと区分は任意。書いていないものは、どの画面にも出さない。
    #[test]
    fn version_and_category_are_shown_only_when_present() {
        let light = Some(ScenarioCategory::Light);
        // (バージョン, 区分) → (帯, ボタンの 2 行目, 共有カード, メニュー)
        let cases = [
            (Some("1.2.3"), light, Some("手軽 v1.2.3"), Some("v1.2.3"), "世界 v1.2.3", "世界 v1.2.3（手軽）"),
            (Some("1.0"), None, Some("v1.0"), Some("v1.0"), "世界 v1.0", "世界 v1.0"),
            (None, light, Some("手軽"), None, "世界", "世界（手軽）"),
            (None, None, None, None, "世界", "世界"),
        ];
        loc::set_active(Lang::Ja, &Arc::default());
        for (version, category, badge, button, card, menu) in cases {
            let t = ScenarioTitle::current(&world_with(Some(("世界", version, category))), None);
            assert_eq!((t.badge().as_deref(), t.version_text().as_deref()), (badge, button), "{version:?} {category:?}");
            assert_eq!((t.name_with_version().as_str(), t.menu_label().as_str()), (card, menu), "{version:?} {category:?}");
        }
        loc::set_active(Lang::En, &Arc::default());
        let t = ScenarioTitle::current(&world_with(Some(("World", None, light))), None);
        assert_eq!((t.badge().as_deref(), t.menu_label().as_str()), (Some("Casual"), "World (Casual)"));
        loc::set_active(Lang::Ja, &Arc::default());
    }

    #[test]
    fn bundled_titles_follow_the_language_and_match_the_loaded_world() {
        let menu = |lang| {
            loc::set_active(lang, &Arc::default());
            let labels = bundled_titles(lang).map(|t| (t.menu_label(), t.short_name));
            loc::set_active(Lang::Ja, &Arc::default());
            labels
        };
        // バージョンの値は gsg-core のテスト (`display` と `data_hash` の組) で固定しているので、ここではデータから読む。
        let versions = WebScenario::ALL.map(|s| {
            gsg_core::load_scenario_display(repo_root().join(s.assets_path())).unwrap().expect("display").version.expect("version")
        });
        let row = |i: usize, name: &str, category: &str, short: &str| {
            (format!("{name} v{}{category}", versions[i]), short.to_string())
        };
        assert_eq!(
            menu(Lang::Ja),
            [
                row(0, "日本 8 地方", "（手軽）", "日本 8 地方"),
                row(1, "シンプルモード", "（手軽）", "シンプル"),
                row(2, "架空の大陸", "（手軽）", "架空の大陸"),
            ]
        );
        assert_eq!(
            menu(Lang::En),
            [
                row(0, "Japan 8 Regions", " (Casual)", "8 Regions"),
                row(1, "Simple Mode", " (Casual)", "Simple"),
                row(2, "Fictional Continent", " (Casual)", "Fictional"),
            ]
        );
        for lang in [Lang::Ja, Lang::En] {
            for (scenario, title) in WebScenario::ALL.into_iter().zip(bundled_titles(lang)) {
                let dir = repo_root().join(scenario.assets_path());
                let world = gsg_core::load_from_dir(&dir).unwrap();
                loc::set_active(lang, &Arc::new(loc::load_scenario_loc(&dir, lang).unwrap()));
                assert_eq!(ScenarioTitle::current(&world, Some(&dir)), title, "{lang:?} {scenario:?}");
                loc::set_active(Lang::Ja, &Arc::default());
            }
        }
    }

    #[test]
    fn unreadable_files_are_logged_and_fall_back_to_the_folder_name() {
        let dir = crate::tests::TestTempDir::new("gsg_scenario_title_bad");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join("loc")).unwrap();
        std::fs::write(dir.join("data/scenario.json"), r#"{ "display": { "name": "x", "version": "v1" } }"#).unwrap();
        std::fs::write(dir.join("loc/ja.json"), "not json").unwrap();
        let mut log = Vec::new();
        let title = ScenarioTitle::load(&dir, Lang::Ja, &mut log);
        assert_eq!(log.len(), 2, "{log:?}");
        assert_eq!(title.name, dir.file_name().unwrap().to_string_lossy());
        assert_eq!(title.badge(), None);
    }

    /// 埋め込みの英語の表に、シナリオの名前を入れない (外部のシナリオの名前まで置き換わる)。
    #[test]
    fn embedded_english_table_has_no_scenario_names() {
        let table: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../../assets/loc/en.json")).unwrap();
        assert!(!table.contains_key("scenario.name") && !table.contains_key("scenario.short_name"));
        for title in bundled_titles(Lang::En) {
            let hit = table.iter().find(|(_, v)| **v == title.name || **v == title.short_name);
            assert_eq!(hit, None, "シナリオの表示名は、シナリオの loc/en.json に書く");
        }
    }

    /// Web の表紙は起動前に出るので名前を直接書いてある。データの名前とずれていないことを確かめる。
    #[test]
    fn web_cover_names_match_the_scenario_data() {
        let html = include_str!("../../web/index.html");
        let (ja, en) = (bundled_titles(Lang::Ja), bundled_titles(Lang::En));
        for (i, scenario) in WebScenario::ALL.into_iter().enumerate() {
            let token = scenario.hash_token();
            let link = format!(
                "<a href=\"#{token}\" data-i18n=\"nav_{token}\" data-scenario=\"{token}\">{}</a>",
                ja[i].name
            );
            assert!(html.contains(&link), "index.html に `{link}` がない");
            let listed: Vec<&str> = html
                .lines()
                .filter_map(|l| l.trim().strip_prefix(&format!("nav_{token}: \""))?.strip_suffix("\","))
                .collect();
            assert_eq!(listed, [ja[i].name.as_str(), en[i].name.as_str()], "nav_{token} (日本語、英語の順)");
        }
        // 説明文 (meta・OGP・日英の文言) も正式名で書く。
        assert_eq!(html.matches("シンプルモード（日本 4 陣営）").count(), 3);
        assert_eq!(html.matches("Simple Mode (Japan in 4 realms)").count(), 1);
        assert!(!html.contains("シンプル（") && !html.contains("Simple ("), "短い名前は狭いボタンだけで使う");
    }
}
