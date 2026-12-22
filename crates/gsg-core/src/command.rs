//! シミュレーション状態を変えるコマンド ([`SimCommand`]) と [`World::apply_command`]。
//!
//! 表示・再生制御 (マップモード・速度・一時停止・リロード) は含まない (`gsg-app` の `AppCommand`)。
//! 時間進行も `SimCommand` ではなく [`World::step`] / [`World::step_n`] で行う。

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;
use crate::projects::ProjectTarget;
use crate::types::{CommandError, ProvinceId, ProvinceKind, RealmId, StateId, UnitId, WorldEvent};
use crate::world::World;

/// シミュレーション状態を変えるコマンド。
///
/// リプレイログ用に serde 対応。JSON は内部タグ形式 (`kind` は snake_case、ID は数値):
/// `{"kind":"set_owner","state":6,"realm":2}` / `{"kind":"set_parent","realm":3,"parent":null}` /
/// `{"kind":"move_unit","unit":1,"to":24}` / `{"kind":"declare_war","a":1,"b":2}`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SimCommand {
    SetOwner {
        state: StateId,
        realm: RealmId,
    },
    SetController {
        province: ProvinceId,
        realm: RealmId,
    },
    Annex {
        target: RealmId,
        by: RealmId,
    },
    /// 宗主 (`parent`) の設定。`None` で独立。自己参照・循環はエラー。
    /// 陣営が変わるので、適用後に戦争中でない陣営どうしの占領は所有国へ戻る。
    SetParent {
        realm: RealmId,
        parent: Option<RealmId>,
    },
    /// ユニットを陸プロヴィンスに配置する (`UnitId` は採番)。
    SpawnUnit {
        owner: RealmId,
        province: ProvinceId,
        /// M4d: 部隊の種類の id (省略時は先頭の種類)。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_type: Option<String>,
    },
    /// ユニットを解散する (ID は再利用しない)。
    DisbandUnit {
        unit: UnitId,
    },
    /// 経路を計算して移動を設定する。経路が無ければエラー、`to == location` なら移動解除。
    MoveUnit {
        unit: UnitId,
        to: ProvinceId,
    },
    /// 移動を中止する。
    StopUnit {
        unit: UnitId,
    },
    /// `a` と `b` の最上位陣営どうしで宣戦する。同じ陣営・既に戦争中はエラー。
    DeclareWar {
        a: RealmId,
        b: RealmId,
    },
    /// 講和する。双方の陣営間の占領を所有国へ戻す (その後、戦争中でない陣営の占領も正規化)。戦争中でなければエラー。
    /// 双方の陣営間の戦闘は損害なしで終了する。
    ///
    /// M5b: `terms` (省略時 `white` = 上の白紙講和。JSON にも書かないので既存のリプレイと同じ) が
    /// `cede_occupied` なら、双方間の占領地を先に支配者の所有へ移す (本来の首都を除く。[`crate::cession`])。
    /// 成功すると `rules.truce_days` の停戦が始まる。
    /// `{"kind":"make_peace","a":1,"b":2,"terms":"cede_occupied"}`。
    MakePeace {
        a: RealmId,
        b: RealmId,
        #[serde(default, skip_serializing_if = "crate::cession::PeaceTerms::is_white")]
        terms: crate::cession::PeaceTerms,
    },
    /// M5b Step 2: `from` の陣営が `to` の陣営に講和を提案する (`terms` 省略時は白紙)。相手が AI 担当なら
    /// その場で受諾判定し ([`crate::peace::peace_acceptance`])、受諾なら `MakePeace` と同じ講和をする
    /// (拒否もエラーではなく `PeaceAnswered` で返す)。相手がプレイヤーなら提案を保留にする ([`crate::peace`])。
    /// `{"kind":"propose_peace","from":1,"to":2,"terms":"cede_occupied"}`。
    ProposePeace {
        from: RealmId,
        to: RealmId,
        #[serde(default, skip_serializing_if = "crate::cession::PeaceTerms::is_white")]
        terms: crate::cession::PeaceTerms,
    },
    /// M5b Step 2: `to` の陣営が `from` の陣営の保留中の講和の提案に答える
    /// (`{"kind":"respond_peace","from":2,"to":1,"accept":true}`)。
    RespondPeace {
        from: RealmId,
        to: RealmId,
        accept: bool,
    },
    /// デバッグ用: ユニットの兵力を設定する (`0 < strength <= rules.unit_max_strength`)。
    /// JSON では `strength` は文字列の固定小数 (`{"kind":"set_strength","unit":1,"strength":"40"}`)。
    SetStrength {
        unit: UnitId,
        strength: Fixed,
    },
    /// M4a: 部隊を編成する。`owner` が直接支配する (`controller == Some(owner)`) 陸プロヴィンスで、
    /// そこで戦闘が起きておらず、資源が `rules.recruit_cost` 以上のとき、費用を払って兵力
    /// `rules.recruit_initial_strength` のユニットを置く。資源の仕組みが無効なシナリオではエラー。
    /// (デバッグ用の無条件配置は `SpawnUnit`。)
    RecruitUnit {
        owner: RealmId,
        province: ProvinceId,
        /// M4d: 部隊の種類の id (省略時は先頭の種類)。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_type: Option<String>,
    },
    /// M4a Step 4: Realm の AI 担当を切り替える (`{"kind":"set_realm_ai","realm":2,"enabled":true}`)。
    /// 外部コマンドなのでリプレイに記録される (AI 自身のコマンドは記録しない)。日次処理で評価されるのは
    /// AI 担当の **最上位** Realm で、その陣営のうち AI 担当の Realm のユニットを動かす。
    SetRealmAi {
        realm: RealmId,
        enabled: bool,
    },
    /// M4b-1: カスタム変数 `variable` (`realm.morale` のような完全な名前) の値を、式 `value` の評価結果に
    /// する。`target` は持ち主の ID (realm・province・state スコープ。global は `null`)。
    /// `{"kind":"set_variable","variable":"realm.morale","target":2,"value":"realm.morale + 0.1"}`。
    /// 式の中では持ち主が `realm` などに束縛される。未宣言・readonly・型・範囲の誤りはエラー。
    SetVariable {
        variable: String,
        target: Option<u32>,
        value: String,
    },
    /// M4b-2: 陣営 `realm` (最上位) が決定 `decision` (id) を実行する
    /// (`{"kind":"execute_decision","realm":2,"decision":"mobilize"}`)。条件・費用・cooldown を満たさなければエラー。
    ExecuteDecision {
        realm: RealmId,
        decision: String,
    },
    /// M4b-2: 保留中のイベント `pending` の選択肢 `option` (0 始まり) を選ぶ
    /// (`{"kind":"choose_event_option","realm":2,"pending":0,"option":1}`)。
    ChooseEventOption {
        realm: RealmId,
        pending: u32,
        option: u8,
    },
    /// M7d-1: 陣営 `realm` (最上位) がプロジェクト `project` (id) を `target` を対象に始める
    /// (`{"kind":"start_project","realm":1,"project":"build_factory","target":{"state":3}}`。対象の無いものは
    /// `target` を省略できる)。枠・対象・条件・費用を満たさなければエラー ([`crate::projects`])。
    StartProject {
        realm: RealmId,
        project: String,
        #[serde(default, skip_serializing_if = "ProjectTarget::is_none")]
        target: ProjectTarget,
    },
    /// M7d-1: 進行中のプロジェクトを自分でやめる (`refund_permille` の分の費用を返し、`on_cancel` を実行する)。
    /// `{"kind":"cancel_project","realm":1,"project":"build_factory","target":{"state":3}}`。
    CancelProject {
        realm: RealmId,
        project: String,
        #[serde(default, skip_serializing_if = "ProjectTarget::is_none")]
        target: ProjectTarget,
    },
    /// M6 (開発者用): `a` と `b` の陣営に同盟を結ばせる (上限・停戦・待ち期間・受諾判定を飛ばす。
    /// [`crate::diplomacy`])。`{"kind":"form_alliance","a":1,"b":2}`。
    FormAlliance {
        a: RealmId,
        b: RealmId,
    },
    /// M6: `from` の陣営が `to` の陣営に同盟を提案する (相手が AI ならその場で判定し、プレイヤーなら保留)。
    /// `{"kind":"propose_alliance","from":1,"to":2}`。
    ProposeAlliance {
        from: RealmId,
        to: RealmId,
    },
    /// M6: `to` の陣営が `from` の陣営の保留中の同盟の提案に答える。
    /// `{"kind":"respond_alliance","from":2,"to":1,"accept":true}`。
    RespondAlliance {
        from: RealmId,
        to: RealmId,
        accept: bool,
    },
    /// M6: `a` の陣営が `b` の陣営との同盟を破棄する (停戦が始まる)。`{"kind":"break_alliance","a":1,"b":2}`。
    BreakAlliance {
        a: RealmId,
        b: RealmId,
    },
    /// M6: `realm` の陣営が `target` の陣営への包囲網に加わる。`{"kind":"join_coalition","realm":3,"target":1}`。
    JoinCoalition {
        realm: RealmId,
        target: RealmId,
    },
    /// M6: `realm` の陣営が `target` の陣営への包囲網から抜ける。`{"kind":"leave_coalition","realm":3,"target":1}`。
    LeaveCoalition {
        realm: RealmId,
        target: RealmId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandResult {
    pub events: Vec<WorldEvent>,
    pub message: String,
}

impl World {
    pub(crate) fn check_state(&self, id: StateId) -> Result<(), CommandError> {
        if id.0 == 0 {
            Err(CommandError::ReservedState)
        } else if let Some(st) = self.state(id) {
            let has_land = st.provinces.iter().any(|&pid| {
                self.province(pid)
                    .is_some_and(|p| p.kind == ProvinceKind::Land)
            });
            if has_land {
                Ok(())
            } else {
                Err(CommandError::NonLandState(id))
            }
        } else {
            Err(CommandError::UnknownState(id))
        }
    }

    pub(crate) fn check_province(&self, id: ProvinceId) -> Result<(), CommandError> {
        if id.0 == 0 {
            Err(CommandError::ReservedProvince)
        } else if let Some(p) = self.province(id) {
            if p.kind != ProvinceKind::Land {
                Err(CommandError::NonLandProvince {
                    province: id,
                    kind: p.kind,
                })
            } else {
                Ok(())
            }
        } else {
            Err(CommandError::UnknownProvince(id))
        }
    }

    pub(crate) fn check_realm(&self, id: RealmId) -> Result<(), CommandError> {
        if id.0 == 0 {
            Err(CommandError::ReservedRealm)
        } else if self.realm(id).is_none() {
            Err(CommandError::UnknownRealm(id))
        } else {
            Ok(())
        }
    }

    pub(crate) fn realm_label(&self, id: RealmId) -> String {
        self.realm(id)
            .map_or_else(|| id.to_string(), |c| format!("{} ({})", c.name, c.tag))
    }

    /// コマンドを適用する。失敗時は `self` を変更しない。
    ///
    /// M5a: 成功したら、コマンドが出したイベント (宣戦・支配の変化など) に `on_actions` を走らせ、
    /// その効果のイベントも結果に足す。
    pub fn apply_command(&mut self, cmd: SimCommand) -> Result<CommandResult, CommandError> {
        let mut result = self.apply_command_without_on_actions(cmd)?;
        self.dispatch_on_actions(&mut result.events, 0);
        Ok(result)
    }

    /// `on_actions` を走らせない [`World::apply_command`] (日次処理の中の AI 用。日次処理の最後に
    /// まとめて走らせるので、ここで走らせると 2 回になる)。
    pub(crate) fn apply_command_without_on_actions(
        &mut self,
        cmd: SimCommand,
    ) -> Result<CommandResult, CommandError> {
        match cmd {
            SimCommand::SetOwner { state, realm } => self.cmd_set_owner(state, realm),
            SimCommand::SetController { province, realm } => {
                self.cmd_set_controller(province, realm)
            }
            SimCommand::Annex { target, by } => self.cmd_annex(target, by),
            SimCommand::SetParent { realm, parent } => self.cmd_set_parent(realm, parent),
            SimCommand::SpawnUnit {
                owner,
                province,
                unit_type,
            } => Self::wrap(self.cmd_spawn_unit(owner, province, unit_type.as_deref())),
            SimCommand::DisbandUnit { unit } => Self::wrap(self.cmd_disband_unit(unit)),
            SimCommand::MoveUnit { unit, to } => Self::wrap(self.cmd_move_unit(unit, to)),
            SimCommand::StopUnit { unit } => Self::wrap(self.cmd_stop_unit(unit)),
            SimCommand::DeclareWar { a, b } => Self::wrap(self.cmd_declare_war(a, b)),
            SimCommand::MakePeace { a, b, terms } => Self::wrap(self.cmd_make_peace(a, b, terms)),
            SimCommand::ProposePeace { from, to, terms } => {
                Self::wrap(self.cmd_propose_peace(from, to, terms))
            }
            SimCommand::RespondPeace { from, to, accept } => {
                Self::wrap(self.cmd_respond_peace(from, to, accept))
            }
            SimCommand::SetStrength { unit, strength } => {
                Self::wrap(self.cmd_set_strength(unit, strength))
            }
            SimCommand::RecruitUnit {
                owner,
                province,
                unit_type,
            } => Self::wrap(self.cmd_recruit_unit(owner, province, unit_type.as_deref())),
            SimCommand::SetRealmAi { realm, enabled } => {
                Self::wrap(self.cmd_set_realm_ai(realm, enabled))
            }
            SimCommand::SetVariable {
                variable,
                target,
                value,
            } => self
                .cmd_set_variable(&variable, target, &value)
                .map(|message| CommandResult {
                    events: Vec::new(),
                    message,
                })
                .map_err(CommandError::Script),
            SimCommand::ExecuteDecision { realm, decision } => {
                Self::wrap(self.cmd_execute_decision(realm, &decision))
            }
            SimCommand::ChooseEventOption {
                realm,
                pending,
                option,
            } => Self::wrap(self.cmd_choose_event_option(realm, pending, option)),
            SimCommand::StartProject {
                realm,
                project,
                target,
            } => Self::wrap(self.cmd_start_project(realm, &project, target)),
            SimCommand::CancelProject {
                realm,
                project,
                target,
            } => Self::wrap(self.cmd_cancel_project(realm, &project, target)),
            SimCommand::FormAlliance { a, b } => Self::wrap(self.cmd_form_alliance(a, b)),
            SimCommand::ProposeAlliance { from, to } => {
                Self::wrap(self.cmd_propose_alliance(from, to))
            }
            SimCommand::RespondAlliance { from, to, accept } => {
                Self::wrap(self.cmd_respond_alliance(from, to, accept))
            }
            SimCommand::BreakAlliance { a, b } => Self::wrap(self.cmd_break_alliance(a, b)),
            SimCommand::JoinCoalition { realm, target } => {
                Self::wrap(self.cmd_join_coalition(realm, target))
            }
            SimCommand::LeaveCoalition { realm, target } => {
                Self::wrap(self.cmd_leave_coalition(realm, target))
            }
        }
    }

    fn wrap(
        r: Result<(String, Vec<WorldEvent>), CommandError>,
    ) -> Result<CommandResult, CommandError> {
        r.map(|(message, events)| CommandResult { events, message })
    }

    /// 自動終了した戦争の件数をメッセージに付け足す。
    fn wars_ended_suffix(ended: usize) -> String {
        if ended == 0 {
            String::new()
        } else {
            format!(" (戦争 {ended} 件が自動終了)")
        }
    }

    /// 占領の正規化で戻した件数をメッセージに付け足す。
    fn normalized_suffix(restored: usize, cancelled: usize) -> String {
        if restored == 0 {
            String::new()
        } else {
            format!(" (中立化した占領 {restored} / 移動取消 {cancelled})")
        }
    }

    fn cmd_set_parent(
        &mut self,
        realm: RealmId,
        parent: Option<RealmId>,
    ) -> Result<CommandResult, CommandError> {
        self.check_realm(realm)?;
        if let Some(parent) = parent {
            self.check_realm(parent)?;
            if parent == realm {
                return Err(CommandError::SelfParent(realm));
            }
            // `parent` の祖先に `realm` がいれば、`realm -> parent` を足すと輪になる。
            let mut cur = parent;
            for _ in 0..self.realms.len() {
                match self.realm(cur).and_then(|r| r.parent) {
                    Some(up) if up == realm => {
                        return Err(CommandError::ParentCycle { realm, parent });
                    }
                    Some(up) => cur = up,
                    None => break,
                }
            }
        }

        let old_parent = self.realms[realm.0 as usize].parent;
        if old_parent == parent {
            return Ok(CommandResult {
                events: Vec::new(),
                message: format!("{} の宗主は既に同じです (変更なし)", self.realm_label(realm)),
            });
        }
        // 最上位でなくなる Realm の戦争は、宗主を付け替える前の陣営で終了処理をする。
        let mut events = Vec::new();
        let ended = if parent.is_some() {
            self.end_wars_involving(realm, &mut events)
        } else {
            0
        };
        self.realms[realm.0 as usize].parent = parent;
        self.lookup_dirty = true;
        // 陣営が変わったので、最上位陣営の組でなくなった戦争の記録・提案を外す。
        self.prune_war_state();
        // M6: 最上位でなくなった陣営の同盟・提案・包囲網を黙って外す (下の追放が取り残された部隊を移す)。
        self.prune_diplomacy_state();
        // 陣営が変わったので、戦争中でなくなった陣営どうしの占領を所有国へ戻す。
        let mut norm_events = Vec::new();
        let (norm_restored, norm_cancelled) = self.normalize_occupation(&mut norm_events);
        // 陣営が変わったので、戦争中でなくなったユニットを戦闘から外す。
        self.prune_battles(&mut norm_events);
        // 入れなくなった土地に取り残されたユニットを追放する。
        self.expel_stranded_units(&mut norm_events);
        let describe = |w: &World, p: Option<RealmId>| {
            p.map_or_else(|| "独立".to_string(), |p| w.realm_label(p))
        };
        events.push(WorldEvent::RealmParentChanged {
            realm,
            old_parent,
            new_parent: parent,
        });
        events.extend(norm_events);
        Ok(CommandResult {
            message: format!(
                "{} の宗主を {} → {} に変更しました{}{}",
                self.realm_label(realm),
                describe(self, old_parent),
                describe(self, parent),
                Self::wars_ended_suffix(ended),
                Self::normalized_suffix(norm_restored, norm_cancelled)
            ),
            events,
        })
    }

    fn cmd_set_owner(
        &mut self,
        state: StateId,
        realm: RealmId,
    ) -> Result<CommandResult, CommandError> {
        self.check_state(state)?;
        self.check_realm(realm)?;

        let old_owner = self.states[state.0 as usize].owner;
        if old_owner == realm {
            return Ok(CommandResult {
                events: Vec::new(),
                message: format!(
                    "ステート {} は既に {} の所有です (変更なし)",
                    self.states[state.0 as usize].name,
                    self.realm_label(realm)
                ),
            });
        }

        let mut events = vec![WorldEvent::StateOwnerChanged {
            state,
            old_owner,
            new_owner: realm,
        }];
        let st = &mut self.states[state.0 as usize];
        st.owner = realm;
        // 旧所有国が占領していた陸地プロヴィンスのみ連動。第三国占領中は維持する。
        // M5b: 所有の上書きのある県はステートの所有者が変わっても所有者が変わらないので連動しない。
        for pid in &st.provinces {
            if self.owner_overrides.contains_key(pid) {
                continue;
            }
            let prov = &mut self.provinces[pid.0 as usize];
            if prov.kind == ProvinceKind::Land && prov.controller == Some(old_owner) {
                prov.controller = Some(realm);
                events.push(WorldEvent::ProvinceControllerChanged {
                    province: prov.id,
                    old_controller: old_owner,
                    new_controller: realm,
                });
            }
        }
        self.lookup_dirty = true;
        let linked = events.len() - 1;
        // M5b: 新しい所有者と同じになった上書きを消す (正規化。上書きが無ければ何もしない)。
        self.normalize_ownership(&mut events);

        Ok(CommandResult {
            message: format!(
                "ステート {} の所有国を {} → {} に変更しました (連動したプロヴィンス: {})",
                self.states[state.0 as usize].name,
                self.realm_label(old_owner),
                self.realm_label(realm),
                linked
            ),
            events,
        })
    }

    fn cmd_set_controller(
        &mut self,
        province: ProvinceId,
        realm: RealmId,
    ) -> Result<CommandResult, CommandError> {
        self.check_province(province)?;
        self.check_realm(realm)?;

        let prov = &mut self.provinces[province.0 as usize];
        let old_controller = prov.controller.unwrap_or(RealmId(0));
        if prov.controller == Some(realm) {
            return Ok(CommandResult {
                events: Vec::new(),
                message: format!("プロヴィンス {} は既に占領済みです (変更なし)", prov.name),
            });
        }
        prov.controller = Some(realm);
        let name = prov.name.clone();
        self.lookup_dirty = true;
        Ok(CommandResult {
            events: vec![WorldEvent::ProvinceControllerChanged {
                province,
                old_controller,
                new_controller: realm,
            }],
            message: format!(
                "プロヴィンス {} の占領国を {} → {} に変更しました",
                name,
                self.realm_label(old_controller),
                self.realm_label(realm)
            ),
        })
    }

    fn cmd_annex(
        &mut self,
        target: RealmId,
        by: RealmId,
    ) -> Result<CommandResult, CommandError> {
        self.check_realm(target)?;
        self.check_realm(by)?;
        if target == by {
            return Err(CommandError::SameRealm(target));
        }

        // 被併合国 (消滅する Realm) の戦争は、領土を移す前の陣営で終了処理をする。
        // 占領を戻した後で下の移譲 (`controller == target` → `by`) が走るので、相手の占領も残らない。
        let mut war_events = Vec::new();
        let ended = self.end_wars_involving(target, &mut war_events);

        let mut states_transferred = 0;
        for st in self.states.iter_mut().filter(|s| s.owner == target) {
            st.owner = by;
            states_transferred += 1;
        }
        // M5b: 被併合国が割譲で得ていた県 (所有の上書き) も移し (州 ID 昇順に `ProvinceOwnerChanged`)、
        // 正規化する (上書きが無ければ何もしない)。
        let mut owner_events = Vec::new();
        self.transfer_overrides(target, by, &mut owner_events);
        self.normalize_ownership(&mut owner_events);
        // 支配が実際に移るプロヴィンスには `ProvinceControllerChanged` を出す (併合でも
        // `on_province_controller_changed` を走らせるため。`SetOwner` / `occupy` と同じ形)。
        // `provinces` は `ProvinceId` 昇順なので、イベントも ID 昇順になる。
        let mut province_events = Vec::new();
        let mut provinces_transferred = 0;
        for prov in self
            .provinces
            .iter_mut()
            .filter(|p| p.kind == ProvinceKind::Land && p.controller == Some(target))
        {
            prov.controller = Some(by);
            provinces_transferred += 1;
            province_events.push(WorldEvent::ProvinceControllerChanged {
                province: prov.id,
                old_controller: target,
                new_controller: by,
            });
        }
        // 被併合国の直属傀儡 (併合した側自身を含む) と被併合国自身の宗主関係を解く。
        // 引き継ぎ (`parent = Some(by)`) は 3 段階層で循環を生むため、独立に倒す。
        let mut parent_events = Vec::new();
        for r in self.realms.iter_mut() {
            let detach = r.parent.is_some() && (r.parent == Some(target) || r.id == target);
            if detach {
                parent_events.push(WorldEvent::RealmParentChanged {
                    realm: r.id,
                    old_parent: r.parent,
                    new_parent: None,
                });
                r.parent = None;
            }
        }
        // 被併合国のユニットは解散する (戦争も終わっているので、残すと除去できなくなる)。
        // `units` は UnitId 昇順なので、イベントも ID 昇順になる。
        let disbanded: Vec<UnitId> = self
            .units
            .iter()
            .filter(|u| u.owner == target)
            .map(|u| u.id)
            .collect();
        let mut disband_events = Vec::new();
        for &unit in &disbanded {
            disband_events.push(WorldEvent::UnitDisbanded { unit });
            self.remove_from_all_battles(unit, None, &mut disband_events);
        }
        self.units.retain(|u| u.owner != target);
        self.lookup_dirty = true;
        // 陣営が変わったので、最上位陣営の組でなくなった戦争の記録・提案を外す。
        self.prune_war_state();
        // M6: 滅んだ陣営の同盟・提案・包囲網を黙って外す (下の追放が取り残された部隊を移す)。
        self.prune_diplomacy_state();
        // 切り離された傀儡などが残していた、戦争中でない陣営間の占領を所有国へ戻す。
        let mut norm_events = Vec::new();
        let (norm_restored, norm_cancelled) = self.normalize_occupation(&mut norm_events);
        self.prune_battles(&mut norm_events);
        self.expel_stranded_units(&mut norm_events);

        // イベント順は決定的: 戦争の終了 (`WarEnded` など) → `RealmAnnexed` → (M5b) 上書きの移った県の
        // `ProvinceOwnerChanged` (`ProvinceId` 昇順) と正規化の `StateOwnerChanged` → 引き継いだ
        // プロヴィンスの `ProvinceControllerChanged` (`ProvinceId` 昇順) → 宗主の解除 →
        // ユニットの解散 → 占領の正規化。`on_actions` はこの順に走るので、`RealmAnnexed` を
        // 見るフックが先、支配の変化を見るフックが後になる。
        let mut events = war_events;
        events.push(WorldEvent::RealmAnnexed {
            target,
            by,
            states_transferred,
            provinces_transferred,
        });
        events.extend(owner_events);
        events.extend(province_events);
        events.extend(parent_events);
        events.extend(disband_events);
        events.extend(norm_events);
        Ok(CommandResult {
            message: format!(
                "{} が {} を併合しました (ステート {} / プロヴィンス {}){}{}",
                self.realm_label(by),
                self.realm_label(target),
                states_transferred,
                provinces_transferred,
                Self::wars_ended_suffix(ended),
                Self::normalized_suffix(norm_restored, norm_cancelled)
            ),
            events,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{realm_tree_world, sample_world};

    #[test]
    fn set_owner_links_controller_but_keeps_third_party_occupation() {
        let mut w = sample_world();
        // 州1 = {P1, P2}、AAA(1) 所有。P2 は BBB(2) が占領中。
        w.provinces[2].controller = Some(RealmId(2));
        w.lookup_dirty = false;
        let r = w
            .apply_command(
                SimCommand::SetOwner {
                    state: StateId(1),
                    realm: RealmId(3),
                },
            )
            .unwrap();
        assert_eq!(w.states[1].owner, RealmId(3));
        assert_eq!(w.provinces[1].controller, Some(RealmId(3))); // 連動
        assert_eq!(w.provinces[2].controller, Some(RealmId(2))); // 占領維持
        assert!(w.lookup_dirty);
        assert_eq!(r.events.len(), 2);
        assert_eq!(
            r.events[0],
            WorldEvent::StateOwnerChanged {
                state: StateId(1),
                old_owner: RealmId(1),
                new_owner: RealmId(3)
            }
        );
    }

    #[test]
    fn set_owner_validation() {
        let mut w = sample_world();
        let e = |w: &mut World, s, c| {
            w.apply_command(
                SimCommand::SetOwner {
                    state: StateId(s),
                    realm: RealmId(c),
                },
            )
            .unwrap_err()
        };
        assert!(matches!(e(&mut w, 0, 1), CommandError::ReservedState));
        assert!(matches!(e(&mut w, 9, 1), CommandError::UnknownState(_)));
        assert!(matches!(e(&mut w, 1, 0), CommandError::ReservedRealm));
        assert!(matches!(e(&mut w, 1, 9), CommandError::UnknownRealm(_)));
        // 失敗時は無変更
        assert_eq!(w.states[1].owner, RealmId(1));
    }

    #[test]
    fn set_controller() {
        let mut w = sample_world();
        w.lookup_dirty = false;
        let r = w
            .apply_command(
                SimCommand::SetController {
                    province: ProvinceId(1),
                    realm: RealmId(2),
                },
            )
            .unwrap();
        assert_eq!(w.provinces[1].controller, Some(RealmId(2)));
        assert!(w.lookup_dirty);
        assert_eq!(r.events.len(), 1);
        assert!(matches!(
            w.apply_command(
                SimCommand::SetController {
                    province: ProvinceId(0),
                    realm: RealmId(2)
                }
            ),
            Err(CommandError::ReservedProvince)
        ));
        assert!(matches!(
            w.apply_command(
                SimCommand::SetController {
                    province: ProvinceId(1),
                    realm: RealmId(0)
                }
            ),
            Err(CommandError::ReservedRealm)
        ));
    }

    #[test]
    fn annex() {
        let mut w = sample_world();
        // P1 は AAA 所有だが BBB が占領、P3 は BBB 所有。BBB(2) を CCC(3) が併合。
        // 併合後の占領 (CCC が AAA の P1 を占領) が正規化で戻らないよう、AAA と CCC は戦争中にする。
        w.provinces[1].controller = Some(RealmId(2));
        w.apply_command(SimCommand::DeclareWar {
            a: RealmId(1),
            b: RealmId(3),
        })
        .unwrap();
        let r = w
            .apply_command(
                SimCommand::Annex {
                    target: RealmId(2),
                    by: RealmId(3),
                },
            )
            .unwrap();
        assert_eq!(w.states[2].owner, RealmId(3));
        assert_eq!(w.provinces[1].controller, Some(RealmId(3)));
        assert_eq!(w.provinces[3].controller, Some(RealmId(3)));
        assert_eq!(
            r.events,
            vec![
                WorldEvent::RealmAnnexed {
                    target: RealmId(2),
                    by: RealmId(3),
                    states_transferred: 1,
                    provinces_transferred: 2
                },
                // `RealmAnnexed` の直後に、引き継いだプロヴィンスの支配の変化が ID 昇順で続く。
                WorldEvent::ProvinceControllerChanged {
                    province: ProvinceId(1),
                    old_controller: RealmId(2),
                    new_controller: RealmId(3)
                },
                WorldEvent::ProvinceControllerChanged {
                    province: ProvinceId(3),
                    old_controller: RealmId(2),
                    new_controller: RealmId(3)
                },
            ]
        );
        assert!(matches!(
            w.apply_command(
                SimCommand::Annex {
                    target: RealmId(1),
                    by: RealmId(1)
                }
            ),
            Err(CommandError::SameRealm(_))
        ));
        assert!(matches!(
            w.apply_command(
                SimCommand::Annex {
                    target: RealmId(0),
                    by: RealmId(1)
                }
            ),
            Err(CommandError::ReservedRealm)
        ));
    }

    #[test]
    fn annex_emits_one_controller_changed_event_per_province_in_id_order() {
        let mut w = sample_world();
        // BBB(2) が AAA の P1 / P2 を占領し、自分の P3 も押さえている。
        // BBB を CCC(3) が併合すると、3 つとも CCC の支配になる。
        w.provinces[1].controller = Some(RealmId(2));
        w.provinces[2].controller = Some(RealmId(2));
        // 併合後の占領 (CCC が AAA の P1 / P2 を占領) が正規化で戻らないよう、AAA と CCC は戦争中にする。
        w.apply_command(SimCommand::DeclareWar {
            a: RealmId(1),
            b: RealmId(3),
        })
        .unwrap();

        let r = w
            .apply_command(SimCommand::Annex {
                target: RealmId(2),
                by: RealmId(3),
            })
            .unwrap();
        let changed = |province: u16| WorldEvent::ProvinceControllerChanged {
            province: ProvinceId(province),
            old_controller: RealmId(2),
            new_controller: RealmId(3),
        };
        assert_eq!(
            r.events,
            vec![
                WorldEvent::RealmAnnexed {
                    target: RealmId(2),
                    by: RealmId(3),
                    states_transferred: 1,
                    provinces_transferred: 3
                },
                changed(1),
                changed(2),
                changed(3),
            ],
            "RealmAnnexed の直後に、移したプロヴィンス 1 つにつき 1 件を ID 昇順で"
        );
    }

    fn set_parent(w: &mut World, realm: u16, parent: Option<u16>) -> Result<CommandResult, CommandError> {
        w.apply_command(SimCommand::SetParent {
            realm: RealmId(realm),
            parent: parent.map(RealmId),
        })
    }

    #[test]
    fn set_parent_sets_clears_and_reports_events() {
        let mut w = sample_world();
        w.lookup_dirty = false;
        let r = set_parent(&mut w, 2, Some(1)).unwrap();
        assert_eq!(w.realms[2].parent, Some(RealmId(1)));
        assert!(w.lookup_dirty, "国家モードの色が変わるので LUT 再生成が必要");
        assert_eq!(
            r.events,
            vec![WorldEvent::RealmParentChanged {
                realm: RealmId(2),
                old_parent: None,
                new_parent: Some(RealmId(1)),
            }]
        );
        assert!(r.message.contains("Beta") && r.message.contains("Alpha"), "{}", r.message);

        // 3 段目 (CCC -> BBB -> AAA)。
        set_parent(&mut w, 3, Some(2)).unwrap();
        assert_eq!(w.top_realm(RealmId(3)), RealmId(1));

        // 同じ指定は変更なし (イベントなし・dirty も立てない)。
        w.lookup_dirty = false;
        let r = set_parent(&mut w, 3, Some(2)).unwrap();
        assert!(r.events.is_empty());
        assert!(!w.lookup_dirty);

        // 付け替えと独立化。
        let r = set_parent(&mut w, 3, Some(1)).unwrap();
        assert_eq!(
            r.events,
            vec![WorldEvent::RealmParentChanged {
                realm: RealmId(3),
                old_parent: Some(RealmId(2)),
                new_parent: Some(RealmId(1)),
            }]
        );
        let r = set_parent(&mut w, 3, None).unwrap();
        assert_eq!(w.realms[3].parent, None);
        assert!(r.message.contains("独立"), "{}", r.message);
        assert_eq!(w.top_realm(RealmId(3)), RealmId(3));
    }

    #[test]
    fn set_parent_rejects_self_cycles_and_invalid_ids_without_changing_the_world() {
        let mut w = sample_world();
        set_parent(&mut w, 2, Some(1)).unwrap(); // BBB -> AAA
        set_parent(&mut w, 3, Some(2)).unwrap(); // CCC -> BBB -> AAA
        let before = format!("{w:?}");

        assert!(matches!(
            set_parent(&mut w, 1, Some(1)),
            Err(CommandError::SelfParent(RealmId(1)))
        ));
        // 直接の輪 (AAA <-> BBB) と、3 段の輪 (AAA -> CCC -> BBB -> AAA)。
        assert!(matches!(
            set_parent(&mut w, 1, Some(2)),
            Err(CommandError::ParentCycle { realm: RealmId(1), parent: RealmId(2) })
        ));
        assert!(matches!(
            set_parent(&mut w, 1, Some(3)),
            Err(CommandError::ParentCycle { realm: RealmId(1), parent: RealmId(3) })
        ));
        assert!(matches!(
            set_parent(&mut w, 2, Some(3)),
            Err(CommandError::ParentCycle { .. })
        ));
        assert!(matches!(set_parent(&mut w, 0, Some(1)), Err(CommandError::ReservedRealm)));
        assert!(matches!(set_parent(&mut w, 1, Some(0)), Err(CommandError::ReservedRealm)));
        assert!(matches!(set_parent(&mut w, 9, Some(1)), Err(CommandError::UnknownRealm(_))));
        assert!(matches!(set_parent(&mut w, 1, Some(9)), Err(CommandError::UnknownRealm(_))));
        assert_eq!(format!("{w:?}"), before, "失敗したコマンドは World を変更しない");

        // 独立化 (None) は常に通る。
        assert!(set_parent(&mut w, 2, None).is_ok());
    }

    #[test]
    fn non_land_provinces_and_states_reject_set_controller_and_set_owner() {
        let mut w = sample_world();
        w.provinces.push(crate::types::Province {
            id: ProvinceId(4),
            name: "Sea4".into(),
            rgb: [4, 4, 4],
            kind: ProvinceKind::Sea,
            state_id: None,
            controller: None,
        });
        w.provinces.push(crate::types::Province {
            id: ProvinceId(5),
            name: "Lake5".into(),
            rgb: [5, 5, 5],
            kind: ProvinceKind::Lake,
            state_id: None,
            controller: None,
        });
        w.provinces.push(crate::types::Province {
            id: ProvinceId(6),
            name: "Alps6".into(),
            rgb: [6, 6, 6],
            kind: ProvinceKind::Impassable,
            state_id: Some(StateId(3)),
            controller: None,
        });
        w.states.push(crate::types::State {
            id: StateId(3),
            name: "ImpassableOnly".into(),
            owner: RealmId(1),
            color: [30, 30, 30],
            provinces: vec![ProvinceId(6)],
        });
        let before = format!("{w:?}");

        for (pid, expected_kind) in [
            (4, ProvinceKind::Sea),
            (5, ProvinceKind::Lake),
            (6, ProvinceKind::Impassable),
        ] {
            let err = w
                .apply_command(SimCommand::SetController {
                    province: ProvinceId(pid),
                    realm: RealmId(2),
                })
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    CommandError::NonLandProvince {
                        province,
                        kind
                    } if province == ProvinceId(pid) && kind == expected_kind
                ),
                "{err}"
            );
        }

        let err = w
            .apply_command(SimCommand::SetOwner {
                state: StateId(3),
                realm: RealmId(2),
            })
            .unwrap_err();
        assert!(matches!(err, CommandError::NonLandState(StateId(3))), "{err}");
        assert_eq!(format!("{w:?}"), before);
    }
    #[test]
    fn annex_detaches_puppets_of_target_and_target_itself() {
        // AAA <- BBB <- CCC。最下位 CCC が中間 BBB を併合する。
        let mut w = realm_tree_world();
        let r = w
            .apply_command(SimCommand::Annex {
                target: RealmId(2),
                by: RealmId(3),
            })
            .unwrap();
        assert_eq!(w.realm(RealmId(3)).unwrap().parent, None);
        assert_eq!(w.realm(RealmId(2)).unwrap().parent, None);
        assert_eq!(w.realm(RealmId(1)).unwrap().parent, None);
        assert!(r.events.contains(&WorldEvent::RealmParentChanged {
            realm: RealmId(3),
            old_parent: Some(RealmId(2)),
            new_parent: None,
        }));
        assert!(r.events.contains(&WorldEvent::RealmParentChanged {
            realm: RealmId(2),
            old_parent: Some(RealmId(1)),
            new_parent: None,
        }));
    }

    #[test]
    fn annex_of_top_realm_frees_direct_puppets_only() {
        // CCC が最上位 AAA を併合: 直属の BBB だけ独立し、CCC -> BBB は残る (循環なし)。
        let mut w = realm_tree_world();
        w.apply_command(SimCommand::Annex {
            target: RealmId(1),
            by: RealmId(3),
        })
        .unwrap();
        assert_eq!(w.realm(RealmId(2)).unwrap().parent, None);
        assert_eq!(w.realm(RealmId(3)).unwrap().parent, Some(RealmId(2)));
        assert_eq!(w.top_realm(RealmId(3)), RealmId(2));
    }
}
