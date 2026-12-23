# 引継書（2026-12-22 時点、v0.2.0 公開後・M7c-2 完了）

次の作業者（人・エージェント）が、このファイルだけで続きを始められるようにまとめる。詳細は各 `docs/milestone*_instructions.md` を参照。

## 現在地

- 公開リポジトリ（MIT OR Apache-2.0）。`main` に push すると GitHub Pages のデモが更新される。`v0.1.0`・`v0.2.0`（`9c8039f`）リリース公開済み。タグは `v0.1.0` / `v0.2.0` のみ（試行タグ `m5c-labels-*` は削除済み）。
- **M5a（首都と要衝）完了。** 修正値レイヤー（`data/modifiers.json`、`on_actions`）、VP と臨時首都（元の首都は元のまま。奪還で戻る）、EJP の師団 +1。
- **M5b（割譲講和）の予定分は完了。**
  - Step 1 `55c38a0`: 県単位の所有（`owner_overrides`）、`MakePeace{White|CedeOccupied}`、停戦（`truce_days`）、save v8。元の首都は割譲不可。
  - Step 2 `4a467c5`: `peace_acceptance`（〇/× と理由 1 行）、`ProposePeace`/`RespondPeace`、提案の期限、AI の月初の提案、save v9。プロトタイプの勝利条件を 92% → **88%**（時間切れ対策）。
  - Step 3 `5004c55`: 外交パネルの講和 2 行、停戦残り日数、AI 提案カード（非モーダル、来たら自動一時停止）、地方モードで割譲県に斜線、割譲トースト。
- **M5c（国名ラベルと初回ガイド）完了（`origin/main` へ push 済み）。**
  - Step 1 `2023703`: 国家モードの国名ラベル（`ui/country_labels.rs`）。支配（controller）基準、1 陣営 1 ラベル（最大の連結成分）、PCA で傾き、距離変換で中心、部隊カウンターとの重なりが最小の候補位置（35 個）を選ぶ。表示だけでワールドには触れない。
  - Step 1b `3b636e1`: 結果共有カードの地図に国名（ネイティブのプレビューと Web の Canvas）。JSON に `map_labels`。
  - Step 2 `2f0d5f1`: 初回操作ガイド 3 枚（`ui/guide.rs`、既読は `prefs.rs`: Native `saves/.ui_prefs`、Web `gsg:prefs:guide_seen`）。メニュー「操作ガイド」で開き直し。
  - 国名ラベルの作り直し（HoI4 のプレイ画面を研究して、ユーザーの依頼で実施）: タグ `m5c-labels-cp0`〜`cp15`（cp0〜cp4 は第 1 段階、cp5 から第 2 段階、cp10 は必ず横書きと太い字、cp11 は白い縁を太く、cp13 は国名を陸の中心に寄せる、cp14 は大国の名の上限を 72 px（compact 36 px）に上げる。cp15 は字と縁に国の色を 2 割混ぜて少し透けて見せる）。
    - 規則（1 行）: 「国名は自国の陸の主な塊（海峡でつながる島も含む）に沿って大きく置く。部隊は国名の上に重ねて描く」。
    - 塊: 隣接（陸・海峡・運河）でつながり、端と端でつなぐと主軸が 1.25 倍以上長くなる陸はまとめる（北海道と本州はまとめ、四国はまとめない）。背骨は海峡の短い切れ目をまたいでつなぐ。
    - 背骨: 領土の主軸に沿って区切り、各区切りの最長の陸の幅から中心線を作り、緩い弧（たわみは弦の 12% まで）に当てはめる。字間を広げて背骨の 8 割を埋める。国名は必ず横書きで、±90° まで傾ける（HoI4 の日本語・中国語表示と同じく、縦長の国でも字を回して主軸に沿わせる）。字を立てて縦に並べる縦書きはしない（ユーザーの指示、cp10）。
    - 1 文字ずつ置く。字の中心は半分以上が自国の陸、残りはいちばん近い陸が自国の海。他国の陸には字も四隅もかけない。ほかの国名とは重ならない（回した箱で判定）。部隊カウンターと要所マーカーは国名の上に描くので、字 1 つの 45% までは重なってよい。
    - 背骨（主軸に沿う横書きと水平）ごとに置ける最大の大きさを二分探索で探し、その大きさと 2 段下までの全候補から「良さ」（大きさ × (1 − 隠れる割合)² × (1 − 海に出た字の割合) × 陸の外の隅・傾き・ずれの減点）が最大のものを選ぶ。小さな国から先に置く。
    - 陸に入りきらない国名は海に出さず、出さない（近づくと陸に出る）。最小の 12 px でも背骨より長い小さな国だけ、両端が自国の海へはみ出してよい。844×390 の全体表示では東日本連邦だけが出て、1.5 倍で 3 国、2 倍で 4 国が陸の上に出る。
    - 部隊の表示: 1 テクセルが約 0.5 px より小さく映る遠景（基準半径 5.6 未満）では、カードの代わりに陣営色の兵科記号だけの小さな記号（単独 20×12、複数 32×12、数字つき）を描き、要所マーカーも 16 px にする。タップの当たり判定は 36×36 のまま。1920×1200 の全体表示はカードのまま、1280×720 と 844×390 の全体表示は小さな記号になる。
    - 領土変化時のみ `1920×1200` 基準スケールで配置を 1 回だけ計算し、ズーム・パン・画面サイズ・部隊の移動では位置を動かさない（`e937d48`）。部隊カウンターや要所マーカーは障害物にせず上に重ねて描く。小さな国名は画面上の文字サイズ（`8px` → `12px`）と拡大率（`2.2` → `4.2`）で滑らかにフェードし、描画時はフォントサイズのみ整数丸めにして WebGL2 アトラスの肥大化を防ぐ。
    - 結果共有カードも基準配置をそのまま拡縮して描画し、JSON の各国名に 1 文字ずつの位置 `g` を入れる。陸に入りきらない小さな陣営の国名はカードにも出ない。Web の Canvas は `g` があれば 1 文字ずつ描く（node の模擬 Canvas で確認）。
    - 描画の順番（国名は要所マーカー・部隊より下）は元のまま。HUD は避けない。
- **UI Rev4 ＆ 新ロゴ統合 ＆ モバイル仕上げ・暗幕修正完了（`origin/main` へ push 済み）。**
  - Step 1 `8e587f3`: 3 段の面トーン（`#FFFFFF` / 無彩色 `#F7F7F7` / `#EFEFEF`）、入れ子黒枠の撤廃、4 種シグニファイア、黒反転の速度バー（ポーズ連動）、エラー文整形。
  - Step 2 `ad3d9dc`: ホバー即プレビュー＋クリック固定・同枠ドリルダウン（`ui/inspect.rs`）、モーダル背面スクリム、`844×390` ポップアップ排他と重なり修正。
  - Step 3 `9bb7cc4`: 新ロゴ資産（`tools/gen_brand.py`）・純白 `#FFFFFF` の表紙（Web ローディング・ランチャー帯・OGP・マニフェスト）・`map.wgsl` での選択陣営 C2 二重輪郭（純白内側＋墨黒外側）・ランチャー帯の正方形マークのみ化・左端オレンジ縦帯の廃止とブラックリスト化。
  - 仕上げ `e937d48`: 地図固定の国名ラベル、スマホの丸角・ノッチ向け安全領域（`SafeInsets` / `#gsg_safe_probe`）、残り色付き縦装飾バー（`OP_BAR_W`・停止中時計の赤帯）の撤廃とブラックリスト拡大、Muse Ember レビュー指摘（狭幅 portrait 勢力表・`letterSpacing` 計測順など）修正。
  - 修正 `b6becae`: `egui::Context::move_to_top` の安定ソートにより、一度閉じたモーダル（完全占領時の `gsg_end_screen` や再表示の `gsg_confirm`）が暗幕の裏へ取り残されて操作不能になる不具合を、`set_sublayer` による暗幕直上固定（`widgets::raise_scrim_with_modal`）＋終局遷移時の即時再描画で修正（回帰テスト 4 本追加）。
  - v0.2.0 仕上げ: 講和内訳カードの `SIGN_NOTE` 折り返し調整、`docs/screenshot_prototype.png` 刷新、`README.md`・`docs/release_notes_v0.2.md`・`docs/handoff.md` 同期、Muse Ember 指摘反映（`raise_scrim_with_modal` 収束リトライ上限・コメント、`share_modal` 重ね表示テスト、2 段階リペイント収束テスト、`foreground_pos` 可視判定）。
- **効果音（チップチューン風 SE＋音声ファイル再生、第 1 弾・第 2 弾）完了。**（2026-12-20 ユーザー承認、Sonnet＋Muse Ember レビュー修正）sfxr 風のパラメータ（`assets/sfx.json`、シナリオの `data/sfx.json` で項目単位に上書き可）から起動時に PCM を合成する。音声ファイルは同梱しない。各音は `"file"`（WAV / OGG、MP3 は見送り）で差し替え可（読めないときは合成音に戻す）。Native は `rodio`（`playback`＋`hound` / `lewton`、`gsg-core` には足さない）、Web は Web Audio（`decodeAudioData`）。自分の操作と自分に関わる出来事だけ鳴らし、観戦では無音。連打抑制とメニューの音量・オン / オフ（既定 40%、`prefs` 保存）。詳細は下の「効果音 実装メモ」。
- **AI の降伏と県の継承完了。**（2026-12-20 ユーザー承認、Opus＋Muse Ember レビュー指摘反映）「AI の陣営は陸地をすべて失うと降伏して滅び、その県は占領している陣営のものになる（プレイヤーは部隊が残る限り戦える）」。詳細は `economy.rs` のモジュール説明の 3.、バランスは `docs/balance_m5b.md` の追記（時間切れ 8.2% → 5.9%）。画面では降伏による県の移動を「〜の領土になりました」と書き、同じ処理の講和の割譲とは分ける。
- **属国付け替え後の古い戦争状態の整理完了。**（DeepSeek）`SetParent` / 併合の後に `prune_war_state()` で生きていない組の `war_started` / 講和の提案を消し、`note_front_moves` で陣営組み替えイベントを数えない。
- **他国どうしの講和トースト（音なし）完了。**（`session.rs`）`report_peace_events` で AI 同士の本物の白紙・割譲講和を `minor = false` でトースト表示する。降伏・`SetParent` / `Annex` による自動終戦は `newly_fallen` / `reorganized` ガードで履歴のみとし、効果音は鳴らさない。
- **英語対応 Step 1（言語基盤・自動判定・メニュー切替・Web 表紙・共有カード枠組み）完了。**（Sonnet＋Muse Ember レビュー修正）`ui/loc.rs` をスレッドローカル化し、埋め込み `crates/gsg-app/assets/loc/en.json`・シナリオ `loc/<lang>.json` 読み込み（検証は `gsg-core::loc` と同規則）・`prefs.rs`（`lang=auto|ja|en`）・CLI `--lang` / Web `#en` `#ja`（完全一致トークン）・OS `sys-locale 0.3`／ブラウザ `navigator.languages` 自動判定（`ja` 系以外は英語）・メニューの言語 3 択・`index.html` の表紙＆横画面案内・手動切替時の `history.replaceState` による URL ハッシュ巻き戻り防止・共有カード枠ラベル（`fallback_headline` / `map_caption` / `standings_title`）を実装。`crates/gsg-core`・`assets/` は無変更。
- **英語対応 Step 2（プレイヤー向け UI 本文・通知・初回ガイド・共有カード本文・陣営選択 1 タップ言語トグル）完了。**（Sonnet＋Helium＋Muse Ember レビュー修正）プレイヤー向け UI・通知・初回ガイド・終局／共有カード本文を `en.json`（649 キー）へ移し、`844×390` 目視で確認した 4 件の文言切れを短縮。陣営選択のブランド帯右上に一体型 `[日本語|EN]` セグメントトグルを追加（メニューのセグメントは未変更）。Muse 指摘に基づき、英語時の `decision_check` 理由 9 種の写像と開発者モード `"付与元"` の `loc::t` 化を反映。
- **英語対応 Step 3（シナリオ `loc/en.json`・表示名ローカライズ・地図の国名ラベル英語化）完了。**（Sonnet）`assets/prototype/loc/en.json`（90 キー）と `assets/examples/fictional_continent/loc/en.json`（55 キー）を追加。`ui/loc.rs` のヘルパーでラベル・陣営・地方・県・地形・資源・兵科・政策・出来事・選択肢を英語化し、`country_labels.rs`（キャッシュ無効化＋半角空白送り `0.3`）・`screens.rs`（英語列幅 `EN_COL_*`）・`hud.income_per_day`（`+{amounts}`）を調整。`data_hash` / `state_hash` 不変。
- **`gsg-mcp` 修正 F1〜F10 全件完了。**（Helium＋Muse Ember レビュー修正、`crates/gsg-cli` / `crates/gsg-mcp`）F1 `asset_data_hash()` 統一、F2 `gsg-cli::validate` 共有化（`report.ok`/`report.errors` 返却）、F3 `match_outcome` の `tick`/`day`、F4 終了 tick 以降の `rejected` 追加、F5 `list_decisions` 構造化詳細・`availability`（BOM 付き `events.json` 対応）、F6 `-32602` 分離（`observe` の `days`/`timeline`/`jobs` 範囲検証含む）、F7 `-32002` 初期化ガード、F8 `outputSchema` 宣言（再帰的型検証テスト済み）、F9 有効国タグ一覧（`eval` 経路含む）、F10 `README.md` の `.mcp.json` 例・`cwd` 注意。`mcp_stdio.rs` は `gsg-cli` 不在時に無言スキップせずビルド・照合する。
- **効果音 第 2 弾 Muse Ember レビュー修正反映済み。** `event_bell_muted` の `BTreeSet` 化（複数保留・`Later` 再開・`reload_data` 対応）、Web 音声ファイル読み込み完了後の実長間隔更新（`interval_for_secs` 非有限ガード含む）、Web fetch の `Content-Length` 事前確認、パス検証の制御文字・`?`・`#`・`%` 拒否、Native スレッド切断時の理由補完、ヘッドルーム説明の正確化を反映。
- **日本 8 地方シナリオ（`assets/japan_regions/`）＋北海道 7 振興局分割＋外洋航路 6 本＋3 シナリオ切替（既存 4 陣営のシンプルモード化）実装・検証・Muse Ember レビュー修正完了。**（2026-12-20、`6a1c72e` として push 済み）`tools/make_japan_regions.py`（`--check` 可・冪等）で `assets/prototype/`（無変更）から生成。**57 県・8 地方・8 陣営**（`HOK`/`TOH`/`KAN`/`CHU`/`KIN`/`CHG`/`SHK`/`KYU`、北海道を振興局単位で 7 分割し他 50 県は 0 px 差分）、外洋航路 6 本（`38↔44`, `30↔36`, `39↔45`, `12↔54`, `17↔52`, `17↔32`）、192×128 幾何学旗 8 枚、`loc/ja.json`・`loc/en.json`（98 キー、CJK ゼロ）。`hud::compute_strait_coasts` を「水（`Sea`/`Lake`）に 4 近傍で接する海岸画素」優先（陸封県のみ県境フォールバック）に直し、6 本すべて海のみを通ることを回帰テスト・目視で確認。UI は `WebScenario` を 3 択（`#regions` 既定・`#simple`［旧 `#prototype` 互換］・`#fictional`）へ拡張し、既存 `assets/prototype` は「シンプルモード / Simple Mode」に改称。`index.html`（4 リンク・日英説明文）・`share.rs`・`outcome.rs`・`tools/build_web.sh`・`README.md` 同期済み。M6 導入前のバランス・`data_hash` は `docs/balance_japan_regions.md` 参照（M6 で再調整済み）。
- **M6（外交拡張：防衛同盟と包囲網）Step 1〜3 完了。**（2026-12-21）`rules.diplomacy` を持つシナリオだけで有効になり、`diplomacy: None` のシナリオ（`assets/prototype`・`assets/examples/fictional_continent`）は `data_hash`・`state_hash`・AI・UI とも完全非干渉。
  - **Step 1（Core 外交基盤）**（Opus 5.5＋Muse Ember 事前/事後レビュー）: `gsg-core/src/diplomacy.rs` を新設。防衛同盟（`max_allies: 1`、停戦破棄して防衛参戦）・包囲網（`coalition_threshold: 0.30` / `coalition_dissolve_ratio: 0.20`、一斉参戦・攻勢側は停戦尊重）・統一友軍判定 `World::is_friendly`（通行・退却・補充・解放）・非再帰スナップショット自動参戦・`SimCommand` 6 種・セーブ形式 **v10**（v5〜v9 後方互換、`check_diplomacy_invariants` は `eliminated_realms` 標記を参照して日境界前セーブに対応）・`STATE_HASH_VERSION = 7`（条件節 4 つ）・式／コンソール対応。
  - **Step 2 / 2b（AI 能動外交・`observe`・`gsg-mcp`・日本 8 地方再調整）**（Gemini Helium＋Opus 5.5 レビュー/再チェック＋Muse Ember 事前チェック）: `World::preview_war_callers`・`reachable_friends` BFS・月初 AI `BreakAlliance`（共通の敵・共通の脅威がともに無いとき破棄して同日早期 return）・`observe` / `gsg-mcp` の外交統計と `outputSchema` 更新。日本 8 地方再調整後の **`data_hash = 0x1972eceb8378d5cf`**（`ALLIANCE_PROFILE`: `threshold: 50, threat_ratio: 0.40, strong_ratio: 0.20, neighbor: -10`、備蓄 `KAN: 80, KYU: 75`）：training `1..256` 最大 **23.0%** / 最小 **5.9%** / 時間切れ **9.0%**（同盟 78.1%、包囲網 256/256）、held-out `1001..1256` 最大 **23.4%** / 最小 **3.9%** / 時間切れ **12.9%**、参考 `1257..2000` 最大 **23.0%** / 最小 **4.4%** / 時間切れ **12.0%**、エラー 0（詳細 `docs/balance_japan_regions.md`）。
  - **Step 3（外交 GUI・通知・効果音・英語対応）**（Claude Sonnet 5.5＋Muse Ember 事前/事後レビュー）: `ui/diplomacy.rs` を新設し、包囲網セクション（大国出現時のみ）・陣営行 ties 行・同盟操作行（提案・受諾/拒否・破棄確認・見込み・`内訳` インスペクトカード）・AI 同盟提案カード（講和優先、`ToastKind` で厳密に重複抑止）・宣戦確認の自動参戦予告（攻勢包囲網では破棄注記なし、動的拡張＋スクロール）・県パネル `ProvinceAction::Allied`・外交イベント 9 種通知（自動参戦のバッチ統合・`minor` 統一）＆効果音（`AllianceAnswered` は `side(from)` のみ、三角同盟解消時は `War` に `Refused` を重ねない）・外交 `CommandError` 12 種・`en.json` 英語対応（`alliance.threshold` は `"Threshold (at or above)"`）・`capture.rs` `DIPLOMACY_SHOTS` 14 場面（日英 28 PNG 目視確認済み）。
- **Wave 1 性能最適化（Step 1-A `DiplomacySnapshot`＋Step 1-B `country_labels` ビット等価高速化＆再生中間引き）完了（2026-12-21）。**
  - **Step 1-A（`DiplomacySnapshot`）**（Helium＋Muse Ember 事前/事後レビュー）: `gsg-core` に非 panic 防御形の `DiplomacySnapshot`・`alliance_acceptance_with`・`preview_war_callers_with` を追加し、`AiDay`（`OnceCell` 遅延構築、支配変化／`UnitDisbanded` 時に破棄・再構築）と `ui/diplomacy.rs` で共有。T4（10,032 県・80 国）外交 ON 365 日は `25.04 s → 4.63 s`（**5.41×**、ON/OFF 比 `1.81× → 0.97×`）、外交パネル展開（Day 10）は `53.95 ms → 0.54 ms`（**100×**）。全 66 シードの `end_state_hash` 100% 一致。
  - **Step 1-B（`country_labels`）**（Helium＋Muse Ember 事前/事後レビュー）: `ui/country_labels.rs`（`Obb` 軸/AABB 事前計算、背骨到達域 `shape_bounds`＋`f64` 周期交差判定、`Spine` 単調前進＋二分探索 `width_at`、`OnceLock` 候補順、`try_place` ゼロアロケーション、`search_part` 枝刈り＋2 ゲート証人再利用、`0.25 s` 再生中間引き・一時停止時即時反映、`loc::active_table_ptr` によるキャッシュ識別）。T4 day 0 で `10.67 ms → 2.26 ms`（4.7×、`compute_layout` 16.0×）、`japan_regions` で `6.62 ms → 2.58 ms`（2.6×）。全 7 公開シナリオ×言語の配置ビット完全一致ゴールデンテスト（`canonical_layout_matches_bit_golden`）を追加。詳細は `docs/stress_test_large_map.md`。
- **Wave 2（開発者導線・文書同期・CI/Web ガード）完了（2026-12-21）。**
  - **Step 2-A**: `README.md` の Linux 必要パッケージへ `libasound2-dev` 反映・M6/Wave 1 同期、`docs/architecture.md` ロードマップ同期、Web `index.html` と共有カードの GitHub リポジトリリンク、`pages.yml` / `tools/build_web.sh` の `wasm-opt` 後サイズ出力と 3.5 MiB 警告、`render.rs` / `main.rs` の `max_texture_dimension_2d` 超過警告＋1×1 リセット。
  - **Step 2-B**: `README.en.md` 新設＋`README.md` 相互リンク、`docs/scenario_quickstart.md`（最小シナリオ検証済み）・`docs/m6_reference.md`（M5b 講和＋M6 外交リファレンス）新設。
- **M7a（土台の修正）完了（2026-12-22、ローカルのコミットまで）。** 指示書は `docs/milestone7a_instructions.md`。対局結果・`data_hash`・`state_hash`・セーブ形式は変わらない（3 シナリオ × シード `1..64` の `observe --json` が `5fad23b` と完全一致）。
  - **イベント判定の集計**: `realm.land_count`・`realm.unit_count`・`realm.strength` を、`run_scripted` の「1. 発火」の間だけローカルの `OnceCell<RealmCounts>` から読む。3,000 県・60 国・イベント 1,000 件・365 日の合成データで `49.4 s → 2.9 s`（3 回の中央値、4 コアのクラウド環境）。`assets/japan_regions` のシード `1..256` は `4.52 s → 4.56 s`（5 回の中央値、差 1.1%）。
  - **必須データの未知キーの拒否**: `realms`・`states`・`provinces`・`scenario`（`labels`・`calendar`）・`adjacencies` の 8 つの構造体に `deny_unknown_fields`。必須ファイルに注釈用のキーを書いた外部のシナリオは読めなくなる。
  - **シナリオの表示名・バージョン・区分**: `scenario.json` の任意の `display`（ハッシュの対象外）と `loc/en.json` の `scenario.name`・`scenario.short_name`。取得は `ui/scenario_title.rs` に集約。`display` と `data_hash` の組を `bundled_scenarios_pin_display_and_data_hash_together` で固定した。
  - **push の注意**: 未知キーの拒否と表示名のコミットは同じ push に含める（指示書の「共通ルール」）。
  - **未確認**: 公開後の Web 版（切替ボタンとメニューのシナリオ欄、更新前のセーブの読み込み、wasm のサイズ）。
- **M7a-2（首都陥落のデバフの修正）完了（2026-12-22、ローカルのコミットまで）。** 指示書は `docs/milestone7a2_instructions.md`。
  - 式に `realm.capital`（その国の今の首都の県）を足し、日本 8 地方とシンプルモードの `capital_lost` の条件を `realm.capital == province` に変えた。取り込んだ他国の首都を奪われても付かず、取り返しても外れず、期限も延びない。強さ・期間・首都の収入ボーナスは変えていない。
  - 2 シナリオを v1.1 に上げた。`data_hash` は `assets/prototype` が **`0x3586c1c8eed151c5`**、`assets/japan_regions` が **`0x84496a68bf4c1941`**。`assets/`・架空の大陸は不変。
  - バランスは基準内で、値は調整していない。シンプルモードは勝率 23.0〜27.7%・時間切れ 5.1% / 6.6%、日本 8 地方は最大 21.1% / 22.3% / 21.0%・最小 4.7% / 4.7% / 4.4%・時間切れ 10.2% / 13.7% / 12.6%（`docs/balance_m5b.md`・`docs/balance_japan_regions.md` の追記）。
  - **次のリリースノートに書くこと**: 日本 8 地方とシンプルモードは、v1.0 までのセーブとリプレイを読み込めない。読み込もうとすると案内が出て、対局中の状態は変わらない。
- **PR #1 のレビュー対応（2026-12-22）。** 対局結果と `data_hash` は変わらない。
  - 正式な表示名を「シンプルモード」/「Simple Mode」に戻した。「シンプル」/「Simple」は、幅の狭い切替ボタン用の `scenario.short_name` だけで使う。
  - `display` で必須なのは `name` だけにした。`version`（`X.Y` か `X.Y.Z`）と `category` は任意で、書いたものだけを画面に出す。
  - `RealmCounts` の参照を `.get()` に改めた。テスト **991 件通過**（2 ignored）、clippy（native / wasm32）警告なし。
- **M7b（外交マップ）完了（2026-12-22、ローカルのコミットまで）。** 指示書は `docs/milestone7b_instructions.md`。`gsg-app` とシェーダーだけの変更で、`gsg-core`・シナリオのデータ・`data_hash`・対局結果は変わらない。
  - 4 つ目のマップモード（右下の「外交」、`4`、`mapmode diplomacy`）。中心の国（既定は自国。県のタップで変わる）から見た同盟・戦争・停戦を色で塗り、戦争中と同盟中の国どうしを弧で結び、包囲網の参加国を枠で囲む。凡例は右下の帯の上で、広い画面では開いて、圧縮レイアウトでは閉じて始まる。
  - 最初の案から変えた点: 同盟どうしも線で結ぶ、線を弧にする、中心の国に二重輪郭を付ける、要所のマーカーとステート境を出さない、画面の線が 30 本を超えたらよその線を薄くする。
  - 架空の大陸には停戦のルール（`rules.truce_days`）がないので、停戦の行は出ない。戦争は見える。
  - 独自の `shaders/map.wgsl` を持つ外部のシナリオでは、包囲網の枠だけが出ない。枠を出すには、同梱のシェーダーの `FLAG_DIPLOMACY` の処理を写す。
  - 負荷（ソフトウェア描画、1920×1200、1 フレームの中央値）: 日本 8 地方は国家モード 41.6 ms・外交マップ 41.6 ms。80 国・線 90 本の合成データは 95 ms・100 ms（約 5% 増。増えた分は線の描画なので、指示書の「悪化しない」は合成データでは満たしていない）。UI の CPU 時間は同じか短い（0.39 ms・0.40 ms、合成データで 1.9 ms・1.8 ms）。二重輪郭は全画素で調べると約 25% 遅くなったので、外交マップでは県境の近くの画素だけで調べる（レビューで全画素に戻した。下の「PR #2 のレビュー対応」）。
  - **未確認**: 実際の GPU とスマホの実機での見え方、公開後の Web 版。
- **PR #2 のレビュー対応（2026-12-22）。** 対局結果と `data_hash` は変わらない。
  - 外交マップの二重輪郭を、陣営選択と同じく全画素で調べるようにした（県境の近くだけに絞っていたため、輪郭の画素が約 1〜2 割欠けていた）。
  - `diplomacy_map::Scene::invalidate` を足し、ほかのモードからの切り替え・`reload`・セーブの読み込み・やり直し・新しい対局で必ず作り直す。
  - 同梱シナリオの `shaders/map.wgsl` の複製を廃止し、海の色を `scenario.json` の `display.sea_color`（表示専用、ハッシュの対象外）にした。外部のシナリオは今までどおり独自の `shaders/map.wgsl` を置ける。
  - 負荷（ソフトウェア描画、1920×1200、地図の描画だけの中央値、全体表示）: 日本 8 地方の外交マップは 46.6 ms → 63.9 ms、80 国・線 90 本の合成データは 83.5 ms → 92.5 ms。陣営選択の 65.3 ms・106.7 ms と同じか短い。上の M7b の数値は修正前のもの。実際の GPU では未計測。
  - テスト **1004 件通過**（2 ignored）、clippy（native / wasm32）警告なし。
- **M7c-1（県・ステート・相手国への効果）完了（2026-12-22、ローカルのコミットまで）。** 指示書は `docs/milestone7c1_instructions.md`、書き方は `docs/m4b2_reference.md` の「対象を変える効果」「コマンドを呼ぶ効果」。`gsg-core` だけの変更で、同梱シナリオのデータ・`data_hash`・`state_hash`・セーブ形式（v10）・対局結果は変わらない（3 シナリオ × シード `1..64` の `observe --json` が `f9de606` と完全一致）。
  - 対象を変える効果 `with`（`realm`・`province`・`state` を束縛し直す）・`every`（条件に合うものすべて、ID 昇順）・`best`（式の値が最大の 1 つ、同点は ID 最小）。対象は効果を実行する前に決める。1 回の実行の上限 `MAX_EFFECT_OPS`（200,000）。
  - `set_variable` で `province`・`state` スコープの変数を書ける（束縛されている場所だけ。ロード時に検査）。組み込みの `state.victory_points`。
  - 式の束縛名 `root`（効果の列を始めた陣営）と `other`（戦争・講和の相手。`on_war_declared` と `on_peace` だけ）。
  - `SimCommand` を呼ぶ効果 10 種: `set_state_owner`・`set_province_controller`・`annex`・`set_parent`・`propose_peace`・`form_alliance`・`propose_alliance`・`break_alliance`・`join_coalition`・`leave_coalition`。
  - 講和の成立: `MakePeace` の成功で `WorldEvent::PeaceConcluded { a, b, terms }` をイベント列の最後に出し、`on_peace` を `a` → `b` で走らせる。`SetParent`・`Annex`・降伏の自動終了では出ない。`gsg-cli run` のイベント集計に `PeaceConcluded` が加わる。
  - 「遷都」のフックは、発火する場所ができる M7e で足す。「プロジェクトの完了」の共通のフックは作らない（プロジェクトごとの `on_complete` を使う。M7d-1 で決定）。
- **PR #3 のレビュー対応（2026-12-22）。** 指摘 2 件は文書とテストだけの変更で、動作は変えていない。あわせて `scripted_effects` の不具合を 1 件直した。
  - `docs/m6_reference.md` を、外交系の効果 8 種類と `on_peace`（相手は `other`）に合わせた。
  - 入れ子の効果の中の `this` は、今までどおり最も具体的な束縛（県 → ステート → 陣営）を指す。`docs/m4b2_reference.md` に規則と書き方（内側では `realm`・`province`・`state` を名前で書く）を足し、テストで固定した。
  - `scripted_effects` を県やステートを束縛した場所から `call` すると、中の `this` が県やステートになって効果が失敗する不具合を直した。`call` は `realm` と `root` だけを渡す（型付けのときと同じ束縛）。同梱シナリオでは使っていないので、対局結果は変わらない。
  - テスト **1029 件通過**（2 ignored）、clippy（native / wasm32）警告なし。
- **M7c-2（数値と修正値）完了（2026-12-22、ローカルのコミットまで）。** 指示書は `docs/milestone7c2_instructions.md`、書き方は `docs/m7c2_reference.md`。同梱シナリオのデータ・`data_hash`・対局結果は変わらない（3 シナリオ × シード `1..64` の `observe --json` が `10511de` と完全一致）。
  - `gsg_core::stats` を新設。`modifiers.json` の `stats`（シナリオが宣言する数値。式からは `<スコープ>.stat.<id>`）、修正値の `scope`・`when`・式で決まる `add` / `mult`、`variables.json` の `daily`。
  - 式（基礎値・条件・強さ）は日次処理の最初に、参照される側から順に 1 回だけ評価して `HeldValues` に保持する。数値そのものは読むたびに合成する。循環はロードエラー。
  - ステートと県の修正値: `resource_income`（ステート・県）と `unit_defense`（県）にも効く。県の防御は `World::unit_defense_value` が部隊のいる県から読むので、戦闘・攻撃の見通し・AI の必要兵力が同じ値を使う。宣戦の見積もり（`side_bonus`）には、要塞にいる部隊の分だけ平均に入る。
  - セーブ形式は **v11**（v5〜v10 も読める）。`place_modifiers`・`held_modifiers`・`stat_bases` は、使うシナリオだけに出る。`STATE_HASH_VERSION` は 7 のまま（使うシナリオだけ見出し `stats` を足す）。
  - GUI: 県パネルの「数値」の行 → 一覧 → 内訳 → 修正値の理由。`stats` の `display` を書いたシナリオだけに出る。`--capture-dir` は、そのシナリオでは数値の場面 8 枚を撮る。試験用のデータは `crates/gsg-app/testdata/stats_demo/`。
  - 負荷: 日本 8 地方のシード `1..256` は変更前との差 1% 未満。数値 5 種・修正値 4 種を使う合成データ（3,000 県・300 ステート・60 国）は 1 日あたり約 2.6 ms 増える。
  - **未確認**: 実際の GPU とスマホの実機での見え方、公開後の Web 版。
- **M7c-2 のレビュー後の修正（2026-12-22）**: 同梱シナリオの対局結果は変わらない。
  - `variables.json` の初期値の式から数値と条件つきの修正値を読めるようにした。依存の順に決めるので、書いた順番は関係しない。互いに読み合うとロードエラー。
  - 数値・修正値・変数の評価の失敗を、出どころ 1 つにつき 1 日 1 件にそろえた。以前は `add_modifier` を多くの県に使うと、県の数だけ出た。
  - `WorldEvent::ModifierRemoved` に `lost`（外れる直前の効果）を足し、解除と期限切れの通知の色をそこから決める。
  - 脱落した陣営の数値の内訳は、基礎値も寄与も出さず 0 にした。
- **M7d-1（プロジェクト）の Core 完了（2026-12-22、作業用ブランチのローカルのコミットまで）。** 指示書は `docs/milestone7d1_instructions.md` の Step 1〜3 と 5、書き方は `docs/m7d1_reference.md`。同梱シナリオのデータ・`data_hash`・対局結果は変わらない（3 シナリオ × シード `1..64` の `observe --json` が `a764847` と完全一致）。
  - `gsg_core::projects` を新設。任意の `data/projects.json`（グループと枠、対象・必要量・速さ・費用・返金・条件・完了と中止の効果・AI の重み）。`SimCommand::StartProject`・`CancelProject`、`WorldEvent::ProjectStarted`・`ProjectCompleted`・`ProjectCancelled`。式からは `realm.project_done_count.<id>`・`realm.project_active_count.<id>`。
  - セーブ形式は **v12**（v5〜v11 も読める）。`STATE_HASH_VERSION` は 7 のまま。
  - 道具: コンソールの `projects`・`start_project`・`cancel_project`、`gsg-mcp` の `list_projects`、`observe` の `projects_completed`。
  - 負荷: 日本 8 地方のシード `1..256` は変更前との差 2% 未満（測定のばらつきの範囲）。プロジェクト 20 種の合成データ（3,000 県・300 ステート・60 国）は 1 日あたり約 1.0〜1.2 ms 増える。定義がなければ増えない。
  - 指示書にない点の扱い（要確認）: 決着後は進まない。`once` のものは、別の対象で進めている間も 2 つ目を始められない。AI は決定の後にプロジェクトを始める。
  - **残り**: Step 4（画面）は、国家ビューの PR の後に別の PR で作る。
  - テスト **1086 件通過**（2 ignored）、clippy（native / wasm32）警告なし。
- **M7d-2（施設）の Core 完了（2026-12-23、作業用ブランチのローカルのコミットまで）。画面（Step 4）は下の項。** 指示書は `docs/milestone7d2_instructions.md` の Step 1〜3 と 5、書き方は `docs/m7d2_reference.md`。同梱シナリオのデータ・`data_hash`・対局結果は変わらない（3 シナリオ × シード `1..64` の `observe --json` が `749f86a` と完全一致）。
  - `gsg_core::buildings` を新設。任意の `data/buildings.json`（枠のまとまり・施設・開始時のレベル）、`projects.json` の `builds`・`removes`、効果 `change_building`、式 `state.building.<id>`・`province.building.<id>`、`WorldEvent::BuildingChanged`。効果は修正値の仕組みをそのまま使う（内訳の出どころは `ModifierSource::Building { level }`）。
  - セーブ形式は **v13**（v5〜v12 も読める）。`STATE_HASH_VERSION` は 7 のまま。
  - 道具: コンソールの `buildings`、`gsg-mcp` の `list_buildings`、`observe` の `buildings`。
  - 画面が使う読み取り: `World::buildings`・`place_buildings`・`place_building`・`building_level`・`building_slots`・`building_slot_usage`・`building_modifier`・`building_effects`・`building_places`・`building_totals`。
  - 負荷: 定義がなければ増えない（日本 8 地方は変更前との差 1% 未満で、測定のばらつきの範囲）。施設 4 種・プロジェクト 5 種の合成データ（3,000 県・300 ステート・60 国、開始時に 1,300 か所）は 1 日あたり約 1.3 ms 増える。
  - 指示書にない点の扱い（要確認）: `building` の予約は `buildings.json` のあるシナリオだけ。取り除く施設が無い場所では、そのプロジェクトを一覧に出さない（`project_visible`）。
  - テスト **1148 件通過**（2 ignored）、clippy（native / wasm32）警告なし。
- M7c-2 のレビュー後の修正までのテスト **1056 件通過**（2 ignored）、clippy（native / wasm32）警告なし。M7c-1 時点のテスト **1021 件通過**（2 ignored）、clippy（native / wasm32）警告なし。M7b 時点のテスト **999 件通過**（2 ignored）、clippy（native / wasm32）警告なし。M7a-2 時点のテスト **990 件通過**（2 ignored）、clippy（native / wasm32）警告なし。M7a 時点のテスト **981 件通過**（2 ignored）、clippy（native / wasm32）警告なし。M6・Wave 2 の時点はテスト **967 件通過**（2 ignored）、clippy（native / wasm32）警告なし。`assets/prototype`・`assets/examples/fictional_continent`・`Cargo.lock` 無変更、`data_hash`（`assets/` `0x412409b7a4d549b9`・`fictional_continent` `0xb1a464a88c0645b6`）・`diplomacy: None` の状態ハッシュは同じ、セーブ形式は **v11**（v5〜v10 も読める）。

- **国家ビュー（`docs/nation_view_instructions.md`）の Step 1〜4 を実装（2026-12-22）。** 関係の相手は国名ではなく国旗で並べ、関係の種類・状態・操作の行にアイコンを付けた。 `gsg-app` と文書だけの変更で、`gsg-core`・`assets/`・`Cargo.lock` は変えていない。外交の窓は「一覧」と「国」の 2 ページ（`ui/nation_view.rs`、履歴は `DipNav`）になり、操作は国のページに集めた。テストは全 1065 件通過（2 ignored）、clippy（native / wasm32）警告なし。画面 1 行ルールは「国を押すと、その国の外交関係と、その国に対してできることが出る」。
  - 指示書にない点の扱い（確認が必要なら直す）: 外交マップで自国の部隊を押したとき、範囲選択したとき、上端の「部隊」「戦闘」と首都へ移る操作では、窓を閉じて左のパネルを見せる。外交マップの間は「地図で見る」を出さない。滅んだ国のページを出している間は、外交マップの中心もその国のままにする。
  - 公開後の確認: Web 版とスマホの実機で、国家ビューの押しやすさとスクロールを確かめる。
- **M7d-1 の画面（Step 4）を実装（2026-12-22）。** `ui/projects.rs`（一覧・詳細・中止の確認）、上端のボタン、県パネルと国家ビューの行、通知。「1日の進み」を押すと、速さを決めている数値の内訳が開く（Core に読み取り専用の `World::project_speed_stats` を追加。計算は変えていない）。県と国から開く一覧は、いま始められるものだけを出す。**上端の「交戦」は、相手の名前ではなく国旗で出す**（3 国まで、残りは `+N`、旗の画像が無い国は名前を添える。ユーザー決定）。同梱シナリオの表示も変わる。844×390 で右上の段に届くときは、仕事のボタンをアイコンと数だけにする。仕事を定義したシナリオの撮影は `--capture-dir` で別の場面の組（`PROJECT_SHOTS`）になる。テストは全 1116 件通過（2 ignored）、clippy（native / wasm32）警告なし。`observe` のシード `1..16` は変更前と一致（prototype・japan_regions）。同梱シナリオの画像 118 枚の違いは、上端の 2 段目と、それに合わせて寄る通知だけ。負荷: 仕事 20 種の合成データ（3,000 県・300 ステート・60 国、枠と条件に県数の集計を使う）で、1 フレームの CPU 時間（描画命令を作るまで）の中央値は、窓を閉じて 0.27 ms、県から開いた一覧 0.60 ms、国家ビュー 0.36 ms。残り: スマホの実機と Web 版での確認。
- **M7d-2 の画面（Step 4）を実装（2026-12-23、作業用ブランチのローカルのコミットまで）。** `ui/buildings.rs`（県パネルの行、インスペクトカードの一覧と説明、枠の四角）、プロジェクトの「完了時」と一覧のアイコン、ピクトグラム `factory`・`arms`・`fort`・`port`、圧縮レイアウトの県パネルのスクロール。`gsg-core`・`assets/`・`Cargo.lock`・セーブ形式は変えていない。同梱シナリオの撮影画像 118 枚は `749f86a` と完全に一致。内訳は、`modifiers.json` が無く `buildings.json` だけのシナリオでも開く。書き方は `docs/m7d2_reference.md` の 9 節。画面のレビュー後に、小さい画面の県パネルのはみ出し、計算できない枠の表示（`?`）、再読み込みで消えた施設のページを直した。全体のテスト **1165 件通過**（2 ignored）、clippy（native / wasm32）警告なし。残り: スマホの実機と Web 版での確認。
  - 指示書にない点の扱い（要確認）: レベルも枠も無くても、建設中のものがあれば行を出す。枠の `4/6` は建っている数（建設中は `+1` で別）。

## 決定済み（v0.2.0）

- 勝利条件はプロトタイプで支配率 88%（元 92%）。
- AI から講和提案が来たときの自動一時停止は残す。

## 次の作業

- **M7d-2 の画面の確認**: スマホの実機と Web 版で、施設の行・県パネルのスクロール・一覧の押しやすさを確かめる。
- **M7b の公開後の確認**: Web 版とスマホの実機で、外交マップの色・線・凡例の読みやすさと、国のタップでの切り替えを確かめる。
- **M7a・M7a-2 の公開後の確認**: `#regions`・`#simple`・`#fictional` で起動し、陣営選択とメニューの名前・バージョン、日英の切り替え、更新前に保存したセーブを開いたときの案内（日本 8 地方とシンプルモードは読み込めず、架空の大陸は読める）、Actions に出る wasm のサイズ（3.5 MiB 以下）を確かめる。
- **Web デモでの M6 外交実機確認**: 公開版の日本 8 地方（既定 `#regions`）で、防衛同盟（提案・内訳・破棄確認・AI 提案カード）・包囲網（大国出現時の参加/離脱）・宣戦確認ダイアログの自動参戦予告・`844×390` レイアウト（日英）を確認。あわせてシンプルモード（`#simple` / 旧 `#prototype`）・架空の大陸（`#fictional`）への切替と非干渉も確認。
- 効果音・AI 降伏の実機確認: Web 版の基本動作は問題なし。スピーカーでの音色調整、音声ファイル差し替えの fetch / `decodeAudioData`、iOS Safari は引き続き未確認。
- M5c の残り: 844×390 ではメニューの「操作ガイド」行がスクロールした先にある。結果共有カードでは小さな陣営の国名は省かれる。
- 次の候補（M7 の合間に入れられるもの）: 架空の大陸（`fictional_continent`）のバランス調整／`docs/scenario_quickstart.md` の最小シナリオで戦争が起きない点の調整／Web 版の再生中の描画回数の上限／Web 版で選んだシナリオだけを読み込む改修／シェーダーの重複解消／`gsg-app` モジュール分割／英語対応・Mod Overlay の残り／844×390 日本語陣営選択の 5 文字陣営名（`北海道...`・`西日本...` 等）の列幅見直し／1 県 1 国モード（Carbon で計画）／v0.3.0 リリース仕上げ。

## 効果音 実装メモ（第 1 弾）

- **構成**: `crates/gsg-app/src/audio/`（`synth.rs` 合成器・`params.rs` `sfx.json` 読み込み・`mod.rs` `Sfx` / `Audio`（設定・レート制限）/ `AudioBackend` / `SfxBank`・`native.rs` rodio・`web_audio.rs` Web Audio・`triggers.rs` 鳴らすきっかけ）と `crates/gsg-app/assets/sfx.json`（埋め込みの既定）。設計は `docs/architecture.md` の「効果音」。
- **依存**: `rodio 0.23`（`default-features = false, features = ["playback"]`、wasm32 以外だけ）、`serde_json 1`（既存クレート。`[dependencies]` へ移動）、web-sys の Audio 系の機能。CI の Linux ランナーには ALSA の開発ヘッダが要るので `.github/workflows/ci.yml` に `libasound2-dev` を足した（`pages.yml` は wasm だけなので不要）。
- **鳴らす音（12 種、`Sfx`）**: `tap`（ボタン・パネル・メニュー）/ `select`（自軍の部隊を選ぶ）/ `move_order`（移動命令）/ `refused`（`notify(.., true)` の拒否・失敗トースト）/ `battle` / `capture` / `loss`（`ProvinceControllerChanged`）/ `war` / `peace`（`WarEnded`。同じ処理の占領・喪失は重ねない）/ `bell`（講和の提案を受けた・出来事の窓が開いた）/ `victory` / `defeat`。観戦（`player == None`）では何も鳴らさない。
- **調整は `sfx.json`**: 音色・音程・長さはすべてこのファイル。シナリオの `data/sfx.json` があれば項目単位で上書きされる（起動時に 1 度だけ読む。`reload` では読み直さない）。値の範囲は `params.rs` の `apply_field`。
- **試聴**: `GSG_SFX_WAV_DIR=<dir> cargo test -p gsg-app export_sfx_wavs` で全効果音を WAV に書き出す。`GSG_SFX_PLAY=1 cargo test -p gsg-app audition_sfx -- --nocapture` で既定の出力デバイスから全効果音を順に鳴らす（どちらも環境変数が無ければ何もしないテスト。出力デバイスが開けなければ「無音で続けます」と出して終わる）。
- **確認済み**: `cargo test --workspace` 804 件（`gsg-app` 326 件、うち効果音 32 件）、clippy（native / wasm32）警告なし、`--capture-dir` は無音で完走（メニューに「サウンド」の 2 行を確認）。**未確認**: 実機のスピーカーでの音色・音量の聴き比べ（開発に使った環境は既定の出力デバイスを開けず、無音へ落ちる経路だけ確認）と、ブラウザ（Web Audio の自動再生の解除・iOS Safari）での実鳴動。
- **既知の注意**: Web で最初のタップの音は、その操作の中で `AudioContext` を作るため鳴らないことがある。844×390 ではメニューの「サウンド」もスクロールした先にある（「操作ガイド」と同じ）。

### 第 2 弾（レビュー修正 + 音声ファイル再生）

- **レビュー指摘の修正（9 件）**: ① Web の解除の待ち受けを window の**捕捉段階**に（`pointerdown` / `pointerup` / `touchend` / `mousedown` / `click` / `keydown`。eframe の `should_stop_propagation` は変えない）／② Web は `AudioContext` が `running` のときだけ鳴らす（止まっている間の音は捨てる）／③ Native は `Stream` のエラーコールバックで「止まった」旗を立て、以後は何も足さない。PCM は `Arc<[f32]>` を共有する自前の `Source`（複製なし）／④ Native の出力デバイスは別スレッド（`gsg-audio`）で開く。`Stream` はそのスレッドに置いたまま `Mixer` だけを UI へ渡す（`Stream` がスレッドをまたげない環境があるため）。準備中の音は捨てる。デバイスが開けない・壊れた理由は `Audio::take_note` → コンソールに 1 行／⑤ Web はマスターゲインを 1 つ（コンテキストと一緒に作る）／⑥ `audio.begin_frame` を `update_frame` の先頭へ／⑦ ロード・やり直し・対局開始の時点で待っていた出来事は `event_bell_muted` に覚え、その窓が開いてもベルを鳴らさない（`event_modal_since` を使わないのは、Space の猶予 0.3 秒を残すため）／⑧ 選ぶ音は `can_command_unit` を確かめた後だけ（`SelectProvinceUnits` は自軍の部隊があるときだけ）／⑨ `MASTER_HEADROOM` 0.65（既定の最大 3 音の最大振幅の合計 1.45 × 0.65 < 1）。
- **音声ファイル再生**: `audio/clip.rs`（パス検証・WAV / OGG のデコード・上限）、`params.rs` の `FileSpec`、`SfxBank::build`。仕様と JSON の例は `docs/architecture.md` の「音声ファイル」。Native のデコーダは `rodio` の `hound` / `lewton` 機能（symphonia より依存が少ない。追加 crate は `hound 3.5.1` / `lewton 0.10.2` / `ogg 0.8.0` / `tinyvec 1.13.3` / `byteorder 1.5.0`）。OGG のテスト素材 `audio/testdata/sine_440_mono.ogg`（3.6 KB）は ffmpeg の `sine` フィルタを libvorbis で符号化しただけの生成音（第三者の音ではない。テストだけが読む）。
- **BGM への土台**: ループする別チャンネルは未実装。`ClipKind` / `clip::decode` / Web の `load_clip` を使い回せる。
- **未確認**: 実機スピーカーでの音声ファイルの聴き比べ、Web で実際に OGG / WAV を置いたときの fetch と `decodeAudioData`（`Content-Length` 事前チェックと読み込み後間隔更新は反映済み・コンパイル確認のみ）、iOS Safari。Web 版の基本鳴動は問題なしを確認済み。

## バックログ

- **M6 Step 2b 引き継ぎ（Opus 5.5 軽微指摘）**:
  - 本州中央（`KIN` / `CHU` / `CHG`）の最小勝率（3.9〜5.9%）の調整。
  - `max_allies >= 2` の汎用シナリオで三角同盟宣戦当日に AI の `enemies` が 1 日遅れる点（日本 8 地方は `max_allies == 1` のため発生しない）。
- `gsg-mcp` 修正 F1〜F10: **完了**（2026-12-20）。
- WJP の備蓄 +20 で KYU 勝率 ~70% に跳ねる崖。時間切れの余裕が小さい（CJP 備蓄 100 で 11.7%）。`docs/balance_m5b.md`。
- 記録のみのレビュー指摘: `docs/milestone5a_instructions.md` / `milestone5b_instructions.md` の「レビュー追補」節（`note_front_moves` と `SetParent`、属国付け替え後の `war_started` 残りは修正済み）。
- `.exe` へのアイコン埋め込み（build-dep の判断が要る）。
- 1 県 1 国モード（1 県 3〜4 プロビ、計 150〜200、M7 前後）。
- Helium による UX レビュー（旧 Hydrogen の担当を引き継ぐ）。

## 守ること

- **決定性**: コアは `Fixed` のみ（浮動小数・HashMap の反復順・時刻・スレッド禁止）。動的状態は `state_hash` と `WorldSave` の両方に入れる。新しいハッシュ節は「あるときだけ」足す。
- `assets/` の data_hash `0x412409b7a4d549b9` と `fictional_continent` の `0xb1a464a88c0645b6` を変えない。
- gsg-core に新しいクレートを足さない。
- **公開リポジトリ**: `local_maps/`（HoI4/Mod 由来）、個人のパス、秘密情報をコミットしない。push 前に差分を確認する。
- コミット・push はユーザーの承認を得てから。
- 設計（日本シナリオ）: シンプルで軽く。どのルールも画面上 1 行で説明でき、1 局 10〜15 分で終わること。
- 設計（エンジン）: 特定のゲームの概念は直書きせず、データで定義できる汎用部品にする。部品を使わないシナリオの計算量・RAM・対局結果を変えない。詳細は `docs/architecture.md` の「ゲームの方針とエンジンの方針の分離」。
- GUI: 幾何学的、角は四角、4px グリッド、テーマのトークンのみ、タッチ前提（ホバーだけの情報なし）、アイコンは単色ピクトグラム。844×390 に収める。
- 白は純白 #FFFFFF を使う（黄みのある紙白 #F0EEE8・#ECEAE4 等は使わない）。パネル内の段差が必要なときだけ黄みのない中立灰（#F7F7F7 / #EFEFEF）を使う。
- ユーザーへの返答は日本語。

## UI ブラックリスト（禁止事項）

1. パネル・見出し・ブランド帯・説明枠・時計などの左端に**色付きの縦装飾バー（オレンジ・青・赤 等）を付けない**こと（旧 `BRAND_BAR_W` / `OP_BAR_W` / 停止中時計の赤帯は廃止・テストで禁止）。`BRAND_ORANGE` はロゴマークの首都領域・Web ローディング進捗バー・共有カード下端の `ENGINE` 文字にのみ使用可。
2. 黄みのあるオフホワイト（`#F0EEE8` / `#ECEAE4` / `#F8F7F3` 等）を使うこと（白は純白 `#FFFFFF`、面段差は無彩色グレー `#F7F7F7` / `#EFEFEF` のみ）。
3. 陣営選択の地図強調に白い小四角（旧 `draw_nation_focus`）や補色ボーダーを使うこと（C2: 純白内側＋墨黒外側の二重輪郭を使う）。
4. 陣営選択の帯に縦組みロックアップを置くこと（`ENGINE` が読めないためマークのみにする）。

## 検証コマンド

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings
python tools/balance_sweep.py --seeds 1..256          # held-out は 1001..1256
cargo run -p gsg-app -- --assets assets/prototype --capture-dir <出力先>   # スクリーンショット
```

## 作業の分担（これまでの運用）

正本はリポジトリ直下の `AGENTS.md`（`CLAUDE.md` から `@AGENTS.md` で参照）。モデル ID・`claudeAgent` 固定ルール・RustXNG 運用・UI ブラックリストの詳細は `AGENTS.md` を参照する。
