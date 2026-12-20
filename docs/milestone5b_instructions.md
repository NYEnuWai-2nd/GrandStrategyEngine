# Milestone 5b 実装指示：講和（占領地の割譲）

前提資料: [`docs/milestone5a_instructions.md`](milestone5a_instructions.md)（共通ルール・既知の挙動）、[`docs/plan_longterm_and_m5_carbon.md`](plan_longterm_and_m5_carbon.md)（4 節 M5b）、[`docs/architecture.md`](architecture.md)。
M5a（首都と要所）完了後のコードに照らして着手する。着手時に影響調査で本書の前提（下の「現状」）を確認し、違っていれば報告する。

**画面 1 行ルール**: 「講和すると、占領している県をそのまま自分の領土にできる（講和後しばらくは再び戦えない）」

## 方針（2026-12-15 ユーザー承認）
- M5b は**まず割譲講和だけ**を出す。同盟・不可侵・関係値・対突出国の包囲網は、割譲講和を試遊してから判断する（本書の対象外）。
- 講和の条件は **「白紙」か「現在の占領地をそのまま割譲」の 2 択だけ**。ポイント入札・金銭・複数条項の交渉は作らない。
- 1 タップで提案し、受諾の見込み（〇/×）と理由 1 行が事前に分かること。
- **首都は割譲できない**（2026-12-15 ユーザー決定）。`CedeOccupied` は占領中の首都（首都の州タグを持つ県。遷都を入れた場合は現在の首都）を対象から外し、首都は白紙講和と同じく元の所有者へ戻す。首都は戦って奪うしかない。

## 現状（`bcbed2a` 時点の調査メモ）
- 所有はステート単位（`State.owner`）。県の所有は `World::province_owner` が所属ステートの所有者を返す。県単位では `Province.controller`（占領）だけが動的。
- `SimCommand::MakePeace { a, b }` は白紙講和のみ（双方間の占領を所有国へ戻す → 占領の正規化 → 戦闘の打ち切り → 取り残された部隊の追放）。
- AI は講和しない。戦争は脱落か白紙講和コマンドでしか終わらない。
- 勝利条件・脱落判定は**支配（controller）**で数える。つまり割譲は勝敗判定より、収入・講和後の領土・次の戦争の前線に効く。
- `Annex` は `ProvinceControllerChanged` を出さない（M5a の既知の挙動）。割譲は必ず支配・所有の変更イベントを出す経路で作る。
  - 2026-12-15 修正済み: `Annex` も移したプロヴィンスの `ProvinceControllerChanged` を `ProvinceId` 昇順で出す（`RealmAnnexed` の直後）。
- 試作シナリオでは 1 ステート＝1 地方で、「中部」は 18 県が 1 ステート。
  - 2026-12-15 確認: 「中部」は 10 県（新潟・富山・石川・福井・山梨・長野・岐阜・静岡・愛知と佐渡島）。CJP の本来の首都（愛知）を含むので、中部の全県割譲は起きない（全県割譲のテストは「東北」で行う）。

## 実装順序

```text
Step 1 県単位の所有と割譲講和・停戦 (gsg-core / gsg-cli)
   ↓
Step 2 AI の講和判断 (gsg-core ai)
   ↓
Step 3 講和 UI と再バランス (gsg-app / assets/prototype)
```

---

## Step 1: 県単位の所有と割譲講和・停戦（Core / Opus）

### 変更内容
1. **県の所有の上書き**: `Province` に動的な任意フィールド `owner_override: Option<RealmId>`（名前は影響調査で決めてよい）。`None` ならステートの所有者。`province_owner` をはじめ所有を参照する箇所（収入、募集できる県、占領の正規化、`expel_stranded_units`、AI、LUT・マップモード、`gsg-cli`/`gsg-mcp` の表示）を上書き込みに揃える。上書きが 1 つもなければ `state_hash`・セーブは M5a と同一。
2. **ステートの所有者との整合**: 県の上書きがステートの所有者と同じになったら `None` に戻す（正規化）。ステートの全県が同じ別の陣営の上書きになったら、ステートの `owner` をその陣営に移して上書きを消す。どちらも決定論的に（県 ID 昇順）。
3. **割譲講和**: `MakePeace` に条件を足す（例: `terms: PeaceTerms { White, CedeOccupied }`、既定 `White` で既存のリプレイ・コンソール・スクリプト互換を保つ）。`CedeOccupied` は、講和する 2 陣営間で**相手が支配している自陣営所有の県**を、その時点の支配者の所有に移す（双方向）。その後は白紙講和と同じ後処理。
4. **イベント**: 所有が変わった県ごとに `ProvinceOwnerChanged { province, from, to }`（新規）を出す。`on_actions` に `on_province_owner_changed` を足すかは影響調査で判断（足すなら旧所有者 → 新所有者の順、`province` を束縛）。
5. **停戦**: `rules.truce_days`（任意、既定 0 = 停戦なし）。講和した陣営ペアは期限まで `DeclareWar` がエラー（`CommandError::Truce { until_day }`）。期限は `state_hash`・セーブに入れる。
6. **コンソールとスクリプト**: `peace <TAG> <TAG> [cede]`、効果 `make_peace { target, terms? }`。
7. **セーブ**: 形式 v8（M5a Step 4 が v7 を使用。v7 は同一 `data_hash` なら上書き・停戦なしで読める）。
8. **臨時首都との連携**: `ProvinceOwnerChanged` を足したら、`capitals.rs` の `refresh_temporary_capitals` の再計算のきっかけにも加える。臨時首都は自陣営が支配している県なので、`CedeOccupied` の対象にはならない。

### テスト
- `assets/`・`fictional_continent`・`prototype` の `data_hash` と、割譲・停戦を使わない軌跡の `state_hash` が M5a と同一。
- 「中部」の数県だけを占領して割譲講和 → その県だけ所有が移り、収入・募集可能県・LUT・支配率が正しく変わる。残りの県とステートは元のまま。
- 全県割譲でステートの所有が移り上書きが消える。取り返して割譲し直すと上書きが消える。
- 停戦中の宣戦はエラー、期限後は可。停戦・上書きをまたぐ継続軌跡テスト（`assert_save_load_trajectory_eq`）。v7 セーブ読込。
- 首都を占領したまま割譲講和すると、首都だけは元の所有者に戻り、首都陥落デバフも解除される（`on_province_controller_changed` の奪還と同じ扱い）ことをテストで固定する。

### 実装後のメモ（2026-12-15、Step 1 実装）
- 上書きは `Province` ではなく `World` の `owner_overrides`（州 → 所有者の `BTreeMap`）に持つ。31 か所の `Province` 構造体リテラル（テスト・gsg-app）を変えずに済み、空なら何も書かない。読み取りは `World::owner_override` / `owner_overrides`。
- 「首都」は本来の首都（`World::original_capital_of` がある州。`rules.capital_tag` が無いシナリオでは割譲できない県は無い）。判定は `World::is_uncedable`。
- 停戦はどちらの条件の講和でも始まる。組は講和した時点の最上位陣営（`war_key`）。`SetParent` で陣営が変わっても付け替えない。エラーは `CommandError::Truce { a, b, until_day }`（a・b を足した）。
- `ProvinceOwnerChanged` は県ごとの所有の変化（割譲・併合で上書きが移ったとき）だけ。`SetOwner` / ステートごとの併合 / 正規化によるステートの統合は `StateOwnerChanged` / `RealmAnnexed` で表す。
- AI の編成目標（平時の「宣戦できるとき隣接する最も弱い相手」）は停戦中の相手も数える（宣戦の候補からは外す）。Step 2 で講和を入れるときに見直す。

---

## Step 2: AI の講和判断（Core / Opus）

### 変更内容
1. **受諾判定の純粋関数**: `peace_acceptance(world, proposer, target, terms) -> PeaceVerdict { accept: bool, reason: ReasonCode }`。材料は戦力比、占領している/されている県の数と価値（M5a の要所の価値を含む）、`war_weariness` などのシナリオ変数（式で `ai_profiles` から指定できると良い）、首都の喪失。理由は GUI で 1 行に訳せるコード（例: 「まだ戦える」「首都を失っている」「割譲が大きすぎる」）。
2. **AI からの提案**: 月初に、戦争中の AI が劣勢なら相手に講和を提案する。AI 同士は `peace_acceptance` で即時解決。相手がプレイヤーなら `WorldEvent::PeaceProposed { from, to, terms }` を出し、プレイヤーの応答コマンド（`RespondPeace { accept }` など）を待つ（期限つき、無応答は拒否扱い）。
3. **AI が受ける提案**: プレイヤーの提案コマンドは `peace_acceptance` で即時に受諾・拒否し、結果をイベントで返す。
4. **`--dump-ai`** に講和の判断と理由を出す。重みは `ai_profiles` で調整可能。

### テスト
- 優勢な側は割譲を要求され拒否、劣勢・高厭戦・首都喪失で受諾、が境界つきで決定論的。
- AI 同士の講和で戦争が永遠に続かない（`observe` で戦争期間の分布を報告）。
- プレイヤーへの提案の期限切れが決定論的。

### 実装後のメモ（2026-12-15、Step 2 実装）
- 判定・提案・応答は `gsg_core::peace`。式と理由コードの一覧は `docs/architecture.md` の「講和の判断・提案と応答」。重みは `ai_profiles.<name>.peace`（書かなければ講和の AI も戦争の日付の記録も無く、既存シナリオの軌跡は変わらない）。
- 提案の期限は `rules.peace_proposal_days`（既定 30）。期限切れは `PeaceAnswered { accepted: false, reason: expired }`。`PeaceProposed` に `expires_day` を足した。
- AI は「割譲（現状のまま）→ 白紙」の順に条件を探す。白紙を先にすると膠着した戦争でほぼ滅んだ陣営が全土を取り戻し、時間切れが 20% 前後に増えた（`docs/balance_m5b.md`）。
- 首都の項は両陣営の間だけで数える（第三の陣営に取られた首都は数えない）。
- Step 1 のメモの「AI の編成目標は停戦中の相手も数える」は見直した: 平時の目標は停戦中でない隣国を優先する（全員が停戦中ならこれまでどおり全員）。
- Step 3 のデータの再バランス（`truce_days` と講和の重み、`balance_m5b.md`）は Step 2 で済ませた。勝利の支配率を 0.92 → 0.88 にした。
- GUI（Step 3）が使う API: `peace_acceptance` / `PeaceVerdict`（`factors` の内訳つき）/ `PeaceReason::text_ja`、`World::peace_cessions`（Step 1）/ `truce_until`（Step 1）/ `peace_proposals_to` / `peace_proposal_between` / `war_days`、`SimCommand::ProposePeace` / `RespondPeace`、`WorldEvent::PeaceProposed` / `PeaceAnswered`、`CommandError::PeaceProposalPending` / `NoPeaceProposal`。

---

## Step 3: 講和 UI と再バランス（GUI / Sonnet ＋ データ / Opus）

### 変更内容
1. **外交パネル**: 戦争中の相手に「白紙講和」「占領地で講和（N 県）」の 2 ボタン。各ボタンに受諾見込み 〇/× と理由 1 行（`peace_acceptance` をそのまま表示。ホバー不要）。停戦中は残り日数。
2. **AI からの提案カード**: 1 タップで受諾／拒否。モーダルにしない。compact（844×390）で収まる。
3. **地図**: 所有の上書きがある県の塗り分けと、地方マップモードでの混在表示を正しく。
4. **データと再バランス**（Opus）: `assets/prototype/` に `truce_days` と講和の AI 重みを入れ、256 試合（1..256）と held-out（1001..1256）で 4 陣営勝率 15〜35%、時間切れ < 10%、中央値 400〜650 日、放置プレイヤーは勝てない。結果を `docs/balance_m5b.md` に。

### テスト
- タッチのみで 宣戦 → 部分占領 → 割譲講和 → 停戦表示 まで完走する flow テスト。
- AI 提案カードの受諾・拒否・期限切れ。

## 後回し（M5b の試遊後に判断）
- 同盟・不可侵・関係値、対突出国の包囲網（Carbon 案 M5b Step 1〜2 の残り）。
- 講和で賠償・属国化などの追加条件。

## Step 1 レビュー追補（2026-12-15、Muse Ember。いずれも低優先度）
- 停戦の組は講和時点の最上位陣営のまま。`SetParent` で陣営が組み替わると、停戦を迂回・復活しうる（属国を本格的に使うときに見直す）。
- `ProvinceOwnerChanged` は県単位の所有変化（割譲・上書きの移動）だけ。`SetOwner` などステート単位の変化は `StateOwnerChanged` のみ。
- 割譲不可は「本来の首都の県そのもの」で、講和の当事者を問わない。
- セーブ検証は、同じ組が戦争と停戦の両方に入っている手編集セーブを拒否しない（正常系では起きない）。

## Step 2 レビュー追補（2026-12-15、Muse Ember）

- 修正済み: 陣営を `ai <realm> on` にしたとき、その陣営宛ての保留中の提案が残り続け、AI の月初の提案も止まっていた。AI 担当にした時点で期限切れ（`PeaceAnswered{accepted:false, reason:Expired}`）として外す（`withdraw_peace_proposals_to`）。
- 修正済み: `note_front_moves` は処理時点の `top_realm` で前線の動きを数えるため、`SetParent` / `Annex` の後は膠着の判定がずれる → 陣営の組み替えコマンドのイベント列では数えず、古い最上位陣営の組の記録は `prune_war_state` で外す。膠着の重み `stalled_per_year` が既定 0 でも整合する。
- 修正済み: 属国の親を付け替えると、古い最上位陣営の組の `war_started`（と `peace_proposals`）が残る → `SetParent` / `Annex` の末尾で `prune_war_state` が現在の最上位陣営どうしの戦争の組でない記録を外す（イベントなし、`state_hash`・セーブ v9 の対象）。

## Step 3 実装後のメモ（GUI 項目 1〜3、Sonnet）

`gsg-core` と `assets/`（データハッシュ）は変更なし。GUI は `gsg-app` だけ。

### 画面
- **外交パネル**（`ui/hud.rs` + 新規 `ui/peace.rs`）: 戦争中の相手の行の下に 2 行。「白紙講和」「占領地で講和（N県）」。N は移る県の数（得る県＋失う県）。N=0 は押せない行（理由「占領地がありません」を表示）。右に 〇/×（`peace_acceptance` の判定）と理由 1 行（`peace.reason.<code>` → `PeaceReason::text_ja`）を常に表示（ホバー不要、`TouchKind::Action`）。AI でない相手は「相手が答えます」。長押しの説明に停戦の長さと画面 1 行ルール。
- **停戦**: 外交パネルの行は「停戦 あと N 日」の表示のみ（宣戦布告ボタンなし）。県パネルも「〇〇とは停戦中（あと N 日）」。`declare_war_on` は `CommandError::Truce` を「停戦中のため宣戦布告できません（あと N 日）」のトーストにする。
- **AI からの提案カード**（`ui::peace::proposal_card`）: 非モーダル（`Order::Foreground`）。画面下中央、左の軍/県パネル・右の地図モード帯・開発者帯を避けて置く。見出し（Flag + 「〇〇が講和を提案」+ あと N 日）、条件、「あなたが N 県を得て M 県を失います」、期限の日付、受諾/拒否の 2 ボタン。複数あれば「（ほか N 件）」。確認ダイアログなど他のモーダルが出ている間は描かない。844×390 で画面内に収まり、常設 HUD と重ならない（テストで確認）。
- **講和の結果**: 自分が出した提案の返答（受諾/拒否+理由）、期限切れ、戦争終結（停戦 N 日）をトーストに。`ProvinceOwnerChanged` は (from,to) ごとに 1 件にまとめる（「〇〇が△△へ N 県を割譲しました」）。自分が関わらない割譲は履歴のみ。自分への提案が来たら自動一時停止。
- **地図**: 国家モードは core の `build_lookup`（`province_owner` 経由）がすでに県ごとの所有を塗るので変更なし。地方モードは `render::display_lookup`（アプリ側の後処理、シェーダと core は変更なし）で、上書きのある県に「地方色 × 新しい所有国の色」の斜線を重ねる。

### 設計上の判断（ずれ）
- 提案カードは「PeaceProposed で開き、PeaceAnswered / 期限切れ / WarEnded で閉じる」を、イベントではなく **ワールドの状態**（`World::peace_proposals_to(player)`）から毎フレーム導く形で実現した。開閉のタイミングは指定どおりで、セーブ/ロードを跨いでも正しい。イベントはトースト・自動一時停止・ログにだけ使う。
- 文言を一部変更: 宣戦の確認「戦争は外交パネルの講和で終えられます（講和後しばらくは再び戦えません）」、戦争チップ・外交ボタン・地方モードの説明。旧テスト `declare_war_needs_confirmation_and_there_is_no_peace_button` は上記に合わせて改名・更新。

### テスト・撮影
- `flow_tests.rs`: `peace_flow_declare_occupy_cede_and_see_the_truce_with_taps_only`（宣戦→部分占領→拒否→追い込んで受諾→停戦表示、すべてタップ。占領だけコマンドで設定）、`white_peace_button_...`、提案カードの受諾 / 拒否+期限切れ+戦争終結 / 開発者帯・モーダルとの両立、`ceded_provinces_paint_...`（国家・地方モードの塗り）。
- `capture.rs`: 場面 19（外交パネルの講和 2 択）・20（提案カード）・21（割譲後の地図）・22（地方モード）を追加（`truce_days` と CJP があるシナリオだけ）。

## Step 3 レビュー追補（2026-12-15、Muse Ember）

- 修正済み: 割譲講和を受諾すると、終戦の通知が割譲の通知で上書きされ、停戦の日数がトーストに出なかった → 割譲の通知に「（停戦 N 日）」を載せる。
- 修正済み: compact で提案カードが外交・履歴の窓に重なっていた → 外交・履歴の窓と出来事の窓が開いている間はカードを出さない（提案は状態から作るので、閉じればまた出る）。
- 修正済み: 停戦の無いシナリオでも「講和後しばらくは再び戦えません」と出ていた → `truce_days` があるときだけ出す（`ui::peace::truce_suffix`）。
- 記録のみ: `render::display_lookup` は存在しない陣営に黒を使う（コアは灰色）。妥当なセーブでは起きない。
