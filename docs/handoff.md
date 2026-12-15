# 引継書（2026-12-15 時点、`5004c55` の次のコミット）

次の作業者（人・エージェント）が、このファイルだけで続きを始められるようにまとめる。詳細は各 `docs/milestone*_instructions.md` を参照。

## 現在地

- 公開リポジトリ（MIT OR Apache-2.0）。`main` に push すると GitHub Pages のデモが更新される。`v0.1.0` リリース公開済み。
- **M5a（首都と要衝）完了。** 修正値レイヤー（`data/modifiers.json`、`on_actions`）、VP と臨時首都（元の首都は元のまま。奪還で戻る）、EJP の師団 +1。
- **M5b（割譲講和）の予定分は完了。**
  - Step 1 `55c38a0`: 県単位の所有（`owner_overrides`）、`MakePeace{White|CedeOccupied}`、停戦（`truce_days`）、save v8。元の首都は割譲不可。
  - Step 2 `4a467c5`: `peace_acceptance`（〇/× と理由 1 行）、`ProposePeace`/`RespondPeace`、提案の期限、AI の月初の提案、save v9。プロトタイプの勝利条件を 92% → **88%**（時間切れ対策）。
  - Step 3 `5004c55`: 外交パネルの講和 2 行、停戦残り日数、AI 提案カード（非モーダル、来たら自動一時停止）、地方モードで割譲県に斜線、割譲トースト。
- テスト 697 件全通過、clippy（native / wasm32）警告なし。

## ユーザーの確認待ち（未回答）

1. 勝利条件 88% のままでよいか（元は 92%）。
2. AI から講和提案が来たときの自動一時停止を残すか（指示外の追加）。
3. M5c の Neon 未決 3 点を推奨どおりにするか: 国名ラベルは支配（controller）基準／1 国 1 ラベル／PC の設定は `saves/` に保存。
4. M5b の試遊をしてから M5c に進むか。同盟・包囲網は試遊後に判断する予定。

## 次の作業

- **M5c**: 国名ラベルと初回ガイド。仕様は `docs/mockups/m5c/m5c_design_spec.md`。ラベルは部隊マーカーと重ならないよう候補位置から重なり最小を選ぶ。
- その後 **v0.2 リリース**（README・リリースノートは日本語）。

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
