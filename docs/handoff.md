# 引継書（2026-12-15 時点、M5c の後）

次の作業者（人・エージェント）が、このファイルだけで続きを始められるようにまとめる。詳細は各 `docs/milestone*_instructions.md` を参照。

## 現在地

- 公開リポジトリ（MIT OR Apache-2.0）。`main` に push すると GitHub Pages のデモが更新される。`v0.1.0` リリース公開済み。
- **M5a（首都と要衝）完了。** 修正値レイヤー（`data/modifiers.json`、`on_actions`）、VP と臨時首都（元の首都は元のまま。奪還で戻る）、EJP の師団 +1。
- **M5b（割譲講和）の予定分は完了。**
  - Step 1 `55c38a0`: 県単位の所有（`owner_overrides`）、`MakePeace{White|CedeOccupied}`、停戦（`truce_days`）、save v8。元の首都は割譲不可。
  - Step 2 `4a467c5`: `peace_acceptance`（〇/× と理由 1 行）、`ProposePeace`/`RespondPeace`、提案の期限、AI の月初の提案、save v9。プロトタイプの勝利条件を 92% → **88%**（時間切れ対策）。
  - Step 3 `5004c55`: 外交パネルの講和 2 行、停戦残り日数、AI 提案カード（非モーダル、来たら自動一時停止）、地方モードで割譲県に斜線、割譲トースト。
- **M5c（国名ラベルと初回ガイド）完了（ローカルコミット、未 push）。**
  - Step 1 `2023703`: 国家モードの国名ラベル（`ui/country_labels.rs`）。支配（controller）基準、1 陣営 1 ラベル（最大の連結成分）、PCA で傾き、距離変換で中心、部隊カウンターとの重なりが最小の候補位置（35 個）を選ぶ。表示だけでワールドには触れない。
  - Step 1b `3b636e1`: 結果共有カードの地図に国名（ネイティブのプレビューと Web の Canvas）。JSON に `map_labels`。
  - Step 2 `2f0d5f1`: 初回操作ガイド 3 枚（`ui/guide.rs`、既読は `prefs.rs`: Native `saves/.ui_prefs`、Web `gsg:prefs:guide_seen`）。メニュー「操作ガイド」で開き直し。
  - Web の Canvas に国名を描く部分は構文だけ確認済みで、ブラウザでの見た目は未確認。
- テスト 712 件全通過、clippy（native / wasm32）警告なし。同シードの状態ハッシュと balance_sweep（1..256、1001..1256）は M5b と同一。

## ユーザーの確認待ち（未回答。M5c では仮の判断で進めた）

1. 勝利条件 88% のままでよいか（元は 92%）。→ 仮: 88% のまま。
2. AI から講和提案が来たときの自動一時停止を残すか（指示外の追加）。→ 仮: 残す。
3. M5c の Neon 未決 3 点を推奨どおりにするか: 国名ラベルは支配（controller）基準／1 国 1 ラベル／PC の設定は `saves/` に保存。→ 仮: 推奨どおりに実装。
4. M5b の試遊をしてから M5c に進むか。→ 仮: 試遊を待たずに M5c を実装。同盟・包囲網は試遊後に判断する予定のまま。
5. M5c の 3 コミットと v0.2 の文書の push、v0.2 のタグとリリース公開。

## 次の作業

- **v0.2 リリース**: README を M5 到達版に更新し、`docs/release_notes_v0.2.md` を下書きした。push 後に Pages の Web 版で国名ラベル（共有カードの Canvas を含む）と操作ガイドを実機で確認し、タグを付ける。
- M5c の残り: 844×390 ではメニューの「操作ガイド」行がスクロールした先にある。全体表示（ズーム 1）では九州連合のラベルが部隊カウンターに少しかかる。共有カードのネイティブのプレビューは地図が小さく、国名が近接することがある。

## バックログ

- WJP の備蓄 +20 で KYU 勝率 ~70% に跳ねる崖。時間切れの余裕が小さい（CJP 備蓄 100 で 11.7%）。`docs/balance_m5b.md`。
- 記録のみのレビュー指摘: `docs/milestone5a_instructions.md` / `milestone5b_instructions.md` の「レビュー追補」節（`note_front_moves` と `SetParent`、属国付け替え後の `war_started` 残りなど）。
- `.exe` へのアイコン埋め込み（build-dep の判断が要る）。
- 1 県 1 国モード（1 県 3〜4 プロビ、計 150〜200、M7 前後）。
- Hydrogen による UX レビュー。

## 守ること

- **決定性**: コアは `Fixed` のみ（浮動小数・HashMap の反復順・時刻・スレッド禁止）。動的状態は `state_hash` と `WorldSave` の両方に入れる。新しいハッシュ節は「あるときだけ」足す。
- `assets/` の data_hash `0x412409b7a4d549b9` と `fictional_continent` の `0xb1a464a88c0645b6` を変えない。
- gsg-core に新しいクレートを足さない。
- **公開リポジトリ**: `local_maps/`（HoI4/Mod 由来）、個人のパス、秘密情報をコミットしない。push 前に差分を確認する。
- コミット・push はユーザーの承認を得てから。
- 設計: シンプルで軽く。どのルールも画面上 1 行で説明できること。
- GUI: 幾何学的、角は四角、4px グリッド、テーマのトークンのみ、タッチ前提（ホバーだけの情報なし）、アイコンは単色ピクトグラム。844×390 に収める。
- ユーザーへの返答は日本語。

## 検証コマンド

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app --target wasm32-unknown-unknown -- -D warnings
python tools/balance_sweep.py --seeds 1..256          # held-out は 1001..1256
cargo run -p gsg-app -- --assets assets/prototype --capture-dir <出力先>   # スクリーンショット
```

## 作業の分担（これまでの運用）

- Opus: コア・データ・バランス。Sonnet: GUI。Gemini Neon: 引き算の設計。Gemini Hydrogen: 安全側のレビュー。Gemini Carbon: 計画のみ（ユーザーが頼んだときだけ、実装には使わない）。
- Muse Ember: 速い無料レビュー（15〜30 分）。DeepSeek: 深いが遅いレビュー、worktree での小さなコア修正。
- 流れ: 委任 → 自分でテスト・clippy・スクリーンショットを確認 → レビュー → 小さな指摘は自分で修正 → 承認後にコミット・push。
