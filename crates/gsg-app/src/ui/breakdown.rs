//! M5a Step 2: 修正値の内訳 (基礎値・出典ごとの寄与・残り日数・合計) のページの内容。
//!
//! UI Rev4 Step 2 からカードの描画は [`super::inspect`] に統一した (ホバーのプレビューも固定したカードも同じ内容)。
//! ここは **何を見せるか** だけを作る: [`build_view`] が数値の内訳のページ、[`source_view`] が内訳の中の 1 つの
//! 修正値 (出どころ・期限・効果・1 行の決まり) のページを返す。値は [`World::modifier_breakdown`] (コアが合成式で計算
//! したもの) をそのまま並べ、GUI で式を再計算しない。内容は毎フレーム `World` から作るので、残り日数は時間が進むと減る。
//!
//! 構成 (上から): 見出し帯 → [陣営の切替 (見通しの攻め側・守り側。2 陣営のときだけ)] →
//! [対象数値の切替 (寄与がある数値だけ。2 つ以上のとき)] → 基礎値 → 寄与の行 (名前・出どころと残り日数・値。押すと
//! その修正値のページ) → 合計。

use gsg_core::{
    compose_modifier, Fixed, ModifierBreakdown, ModifierContribution, ModifierKind, ModifierSource, ModifierTarget, RealmId,
    ResourceId, World,
};

use super::icons::Icon as Picto;
use super::inspect::{CardView, InspectPage, Line, RowView, TabView};
pub use super::inspect::Tone;
use super::landmarks::tag_label;
use super::{loc, province_display, realm_display, UiMode};

/// 内訳の対象: 陣営と数値 (`resource` は資源を取る数値だけ意味を持つ)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BreakdownTarget {
    pub realm: RealmId,
    pub kind: ModifierKind,
    pub resource: ResourceId,
}

impl BreakdownTarget {
    /// 資源を取らない数値の `resource` は既定の資源に揃える。
    pub fn new(realm: RealmId, kind: ModifierKind, resource: ResourceId) -> Self {
        let t = ModifierTarget::with_resource(kind, resource);
        Self { realm, kind: t.kind, resource: t.resource }
    }

    /// 収入 (`resource_income`)。
    pub fn income(realm: RealmId, resource: ResourceId) -> Self {
        Self::new(realm, ModifierKind::ResourceIncome, resource)
    }

    /// 資源を取らない数値 (攻撃・防御・速度・補充)。
    pub fn of(realm: RealmId, kind: ModifierKind) -> Self {
        Self::new(realm, kind, ResourceId::MAIN)
    }

    pub fn target(self) -> ModifierTarget {
        ModifierTarget::with_resource(self.kind, self.resource)
    }
}

/// 開いているカード。`peer` は攻撃見通しから開いたときの相手の陣営 (カードの上で見比べられる)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BreakdownState {
    pub target: BreakdownTarget,
    pub peer: Option<RealmId>,
}

impl BreakdownState {
    pub fn new(target: BreakdownTarget) -> Self {
        Self { target, peer: None }
    }

    pub fn with_peer(mut self, peer: Option<RealmId>) -> Self {
        self.peer = peer.filter(|&p| p != self.target.realm);
        self
    }
}

/// 数値の表示 (`Fixed` の 10 進表記。整数は `.0` を付けて `14.0`、小数は 3 桁まで)。
pub fn num(v: Fixed) -> String {
    let s = v.to_string();
    if s.contains('.') {
        s
    } else {
        format!("{s}.0")
    }
}

/// 符号つきの数値 (`+2.0` / `-0.5`)。
pub(super) fn signed(v: Fixed) -> String {
    if v >= Fixed::ZERO {
        format!("+{}", num(v))
    } else {
        num(v)
    }
}

/// 倍率の表示 (`+10%` / `-25%`)。
pub(super) fn percent(mult: Fixed) -> String {
    let p = mult * Fixed::from_int(100);
    let s = p.to_string();
    if p >= Fixed::ZERO {
        format!("+{s}%")
    } else {
        format!("{s}%")
    }
}

/// 数値の短い名前 (タブ・見出し。文言の表 `modifier.target.<name>`)。
pub fn kind_label(kind: ModifierKind) -> String {
    let default = match kind {
        ModifierKind::UnitAttack => "攻撃",
        ModifierKind::UnitDefense => "防御",
        ModifierKind::UnitSpeed => "速度",
        ModifierKind::ResourceIncome => "収入",
        ModifierKind::RecruitCost => "編成費",
        ModifierKind::ReinforceRate => "補充",
    };
    loc::t(&format!("modifier.target.{}", kind.name()), default)
}

/// 資源を取る数値は、資源が 2 つ以上あるときだけ資源名を添える (`収入 (燃料)`)。
fn target_label(world: &World, t: ModifierTarget) -> String {
    let base = kind_label(t.kind);
    if t.kind.takes_resource() && world.catalog.resources.len() >= 2 {
        if let Some(r) = world.catalog.resource(t.resource) {
            return format!("{base} ({})", loc::resource_name_of(world, usize::from(t.resource.0)).unwrap_or_else(|| r.name.clone()));
        }
    }
    base
}

/// 日あたりの数値の注記。`/日` を数値の末尾に付けると行ごとに桁がずれるので、見出し側に 1 度だけ出す。
fn unit_label(kind: ModifierKind) -> String {
    match kind {
        ModifierKind::ResourceIncome | ModifierKind::ReinforceRate => loc::t("breakdown.unit.daily", "（日次）"),
        _ => String::new(),
    }
}

/// 数値の種類を表す単色ピクトグラム (見出し左)。
pub fn kind_picto(kind: ModifierKind) -> Picto {
    match kind {
        ModifierKind::ResourceIncome => Picto::Supply,
        ModifierKind::UnitAttack => Picto::Swords,
        ModifierKind::UnitDefense => Picto::Shield,
        ModifierKind::UnitSpeed => Picto::Compass,
        ModifierKind::RecruitCost | ModifierKind::ReinforceRate => Picto::Helmet,
    }
}

/// その数値は大きいほど持ち主に有利か (編成費は小さいほど有利)。
fn higher_is_better(kind: ModifierKind) -> bool {
    kind != ModifierKind::RecruitCost
}

fn tone_of(kind: ModifierKind, add: Fixed, mult: Fixed) -> Tone {
    // 基礎値 1 に当てたときの合成後の増減 ((1 + add) × (1 + mult) − 1) で損得を決める。
    let net = (Fixed::ONE + add) * (Fixed::ONE + mult) - Fixed::ONE;
    match (net.cmp(&Fixed::ZERO), higher_is_better(kind)) {
        (std::cmp::Ordering::Equal, _) => Tone::Neutral,
        (std::cmp::Ordering::Greater, true) | (std::cmp::Ordering::Less, false) => Tone::Good,
        _ => Tone::Bad,
    }
}

/// 修正値が持ち主に不利な効果のほうが多いか (通知を赤にするかの判断。未知の id は `false`)。
pub fn is_detrimental(world: &World, id: &str) -> bool {
    let Some(m) = world.modifiers().index(id).and_then(|i| world.modifiers().get(i)) else {
        return false;
    };
    let (mut bad, mut good) = (0, 0);
    for e in &m.effects {
        match tone_of(e.target.kind, e.add, e.mult) {
            Tone::Bad => bad += 1,
            Tone::Good => good += 1,
            Tone::Neutral => {}
        }
    }
    bad > good
}

/// 修正値の表示名 (定義の `name` のキーを文言の表で引く。無ければ id)。
pub fn modifier_name(world: &World, id: &str) -> String {
    let key = world
        .modifiers()
        .index(id)
        .and_then(|i| world.modifiers().get(i))
        .map_or_else(|| format!("modifier.{id}"), |m| m.name.clone());
    loc::t(&key, id)
}

/// 修正値 1 つ分の値の表示 (`+2.0` / `+10%` / `+2.0 +10%`)。
fn effect_value(add: Fixed, mult: Fixed) -> String {
    match (add != Fixed::ZERO, mult != Fixed::ZERO) {
        (true, true) => format!("{} {}", signed(add), percent(mult)),
        (true, false) => signed(add),
        (false, true) => percent(mult),
        (false, false) => "±0".to_string(),
    }
}

/// 寄与の出どころの 1 行 (`東京（首都）`)。付与された修正値 (`Active`) は期限だけを返す。
fn source_text(world: &World, source: &ModifierSource, mode: UiMode) -> String {
    match source {
        ModifierSource::ProvinceTag { province, tag } => {
            loc::tf("breakdown.source.place_tag", "{place}（{tag}）", &[("place", &province_display(world, *province, mode)), ("tag", &tag_label(tag))])
        }
        // M5a Step 4: 臨時首都の修正値。
        ModifierSource::TemporaryCapital { province } => {
            loc::tf("breakdown.source.place_tag", "{place}（{tag}）", &[("place", &province_display(world, *province, mode)), ("tag", &super::landmarks::temporary_capital_label())])
        }
        ModifierSource::Active { .. } => loc::t("modifier.source.active", "出来事・決定の効果"),
    }
}

fn contribution_row(world: &World, state: BreakdownState, c: &ModifierContribution, mode: UiMode) -> RowView {
    let kind = state.target.kind;
    let sub = match &c.source {
        ModifierSource::Active { origin } => {
            let left = match c.remaining_days {
                Some(d) => loc::tf("breakdown.days_left", "残り {d} 日", &[("d", &d.to_string())]),
                None => loc::t("breakdown.no_expiry", "期限なし"),
            };
            Some(if mode.is_developer() { format!("{left} ・ {origin}") } else { left })
        }
        other => Some(source_text(world, other, mode)),
    };
    RowView {
        name: modifier_name(world, &c.modifier),
        sub,
        value: effect_value(c.add, c.mult),
        tone: tone_of(kind, c.add, c.mult),
        remaining_days: c.remaining_days,
        go: Some(InspectPage::Source { state, modifier: c.modifier.clone(), source: c.source.clone() }),
    }
}

/// 基礎値つきの内訳。収入・編成費・補充は陣営の基礎値 (`World::modifier_base`)。
fn breakdown_of(world: &World, t: BreakdownTarget) -> ModifierBreakdown {
    world.modifier_breakdown(t.realm, t.target())
}

/// 攻撃見通しから開くカード: 攻め側の攻撃 → 守り側の防御の順で、いま寄与がある方を開く
/// (どちらにも無ければ攻め側の攻撃)。
pub fn outlook_state(world: &World, attacker: RealmId, defender: Option<RealmId>) -> BreakdownState {
    let atk = BreakdownState::new(BreakdownTarget::of(attacker, ModifierKind::UnitAttack)).with_peer(defender);
    if !breakdown_of(world, atk.target).contributions.is_empty() {
        return atk;
    }
    if let Some(d) = defender {
        let def = BreakdownState::new(BreakdownTarget::of(d, ModifierKind::UnitDefense)).with_peer(Some(attacker));
        if !breakdown_of(world, def.target).contributions.is_empty() {
            return def;
        }
    }
    atk
}

/// 陣営 `realm` で寄与がある (またはいま開いている) 数値の切替。
fn tabs_for(world: &World, state: BreakdownState) -> Vec<TabView> {
    let realm = state.target.realm;
    let mut out = Vec::new();
    for kind in ModifierKind::ALL {
        if !world.modifiers().affects(kind) {
            continue;
        }
        let resources: Vec<ResourceId> = if kind.takes_resource() {
            (0..world.catalog.resources.len().max(1)).map(|i| ResourceId(i as u16)).collect()
        } else {
            vec![ResourceId::MAIN]
        };
        for resource in resources {
            let target = BreakdownTarget::new(realm, kind, resource);
            let active = target == state.target;
            if active || !breakdown_of(world, target).contributions.is_empty() {
                out.push(TabView {
                    page: InspectPage::Breakdown(BreakdownState { target, peer: state.peer }),
                    label: target_label(world, target.target()),
                    active,
                });
            }
        }
    }
    if out.len() < 2 {
        out.clear();
    }
    out
}

/// 数値の内訳のページを作る。
pub fn build_view(world: &World, state: BreakdownState, mode: UiMode) -> CardView {
    let b = breakdown_of(world, state.target);
    let kind = state.target.kind;
    let unit = unit_label(kind);

    // 合計の補足: 倍率が 0 以下に張り付く / 下限・上限で止まる。
    let mut notes = Vec::new();
    let raw = compose_modifier(b.base, b.total_add, b.total_mult, None, None);
    if !b.contributions.is_empty() {
        if b.total_mult <= -Fixed::ONE {
            notes.push(loc::t("breakdown.note.zero", "倍率の合計が -100% 以下のため 0 になります"));
        }
        if let Some(lo) = b.min.filter(|&lo| raw < lo && b.value == lo) {
            notes.push(loc::tf("breakdown.note.min", "下限 {n} で止まっています", &[("n", &num(lo))]));
        }
        if let Some(hi) = b.max.filter(|&hi| raw > hi && b.value == hi) {
            notes.push(loc::tf("breakdown.note.max", "上限 {n} で止まっています", &[("n", &num(hi))]));
        }
    }

    // 陣営の切替 (見通しの攻め側・守り側)。切り替えても並びが入れ替わらないよう ID 順に並べる。
    let mut switchers = Vec::new();
    if let Some(peer) = state.peer {
        let mut pair = [state.target.realm, peer];
        pair.sort();
        let realms: Vec<TabView> = pair
            .into_iter()
            .map(|realm| {
                let other = if realm == pair[0] { pair[1] } else { pair[0] };
                TabView {
                    page: InspectPage::Breakdown(BreakdownState {
                        target: BreakdownTarget { realm, ..state.target },
                        peer: Some(other),
                    }),
                    label: realm_display(world, realm, mode),
                    active: realm == state.target.realm,
                }
            })
            .collect();
        switchers.push(realms);
    }
    let tabs = tabs_for(world, state);
    if !tabs.is_empty() {
        switchers.push(tabs);
    }

    let mut body: Vec<Line> =
        b.contributions.iter().map(|c| Line::Row(contribution_row(world, state, c, mode))).collect();
    if body.is_empty() {
        body.push(Line::text(loc::t("breakdown.none", "いま効いている修正値はありません")));
    }
    if kind == ModifierKind::ResourceIncome {
        // 収入のセルのツールチップにあった説明を、カードの中に移した (ホバーでしか見えない情報を作らない)。
        body.insert(0, Line::text(loc::t("breakdown.income.rule", "支配中の陸地から毎日収入を得ます")));
    }
    let mut foot = vec![Line::value(loc::tf("breakdown.total", "合計{unit}", &[("unit", &unit)]), num(b.value), Tone::Neutral, true)];
    foot.extend(notes.into_iter().map(Line::text));

    CardView {
        icon: kind_picto(kind),
        title: if kind == ModifierKind::ResourceIncome {
            loc::tf("breakdown.title.income", "{label}（陣営全体）", &[("label", &target_label(world, state.target.target()))])
        } else {
            target_label(world, state.target.target())
        },
        subtitle: Some(realm_display(world, state.target.realm, mode)),
        switchers,
        head: vec![Line::value(loc::tf("breakdown.base", "基礎値{unit}", &[("unit", &unit)]), num(b.base), Tone::Neutral, false)],
        body,
        foot,
    }
}

/// 修正値の出どころごとの 1 行の決まり (文言の表 `modifier.rule.<種類>`)。
fn source_rule(world: &World, source: &ModifierSource, mode: UiMode) -> String {
    match source {
        ModifierSource::Active { .. } => {
            loc::t("modifier.rule.active", "出来事や決定の効果で付いた修正値です。期限が来ると消えます。")
        }
        ModifierSource::ProvinceTag { province, tag } => loc::tf(
            "modifier.rule.province_tag",
            "{province}の「{tag}」を支配している間、その陣営に効きます。",
            &[("province", &province_display(world, *province, mode)), ("tag", &tag_label(tag))],
        ),
        ModifierSource::TemporaryCapital { .. } => loc::t(
            "temporary_capital.rule",
            "首都を失うと、残った県で最も重要な県（勝利点が最大）が臨時首都になります。本来の首都を取り返すと戻ります",
        ),
    }
}

/// 内訳の中の 1 つの修正値のページ: 出どころ・期限・1 行の決まり・効果 (押すとその数値の内訳へ)。
pub fn source_view(world: &World, state: BreakdownState, modifier: &str, source: &ModifierSource, mode: UiMode) -> CardView {
    let b = breakdown_of(world, state.target);
    let found = b.contributions.iter().find(|c| c.modifier == modifier && &c.source == source);
    let mut body = vec![Line::value(loc::t("breakdown.source", "出どころ"), source_text(world, source, mode), Tone::Neutral, false)];
    if let ModifierSource::Active { origin } = source {
        let left = match found.and_then(|c| c.remaining_days) {
            Some(d) => loc::tf("breakdown.days_left", "残り {d} 日", &[("d", &d.to_string())]),
            None => loc::t("breakdown.no_expiry", "期限なし"),
        };
        body.push(Line::value(loc::t("breakdown.expiry", "期限"), left, Tone::Neutral, false));
        if mode.is_developer() {
            body.push(Line::value(loc::t("breakdown.origin", "付与元"), origin.clone(), Tone::Neutral, false));
        }
    }
    if found.is_none() {
        body.push(Line::Text {
            text: loc::t("breakdown.inactive", "いまは効いていません（期限が切れたか、条件を満たさなくなりました）"),
            tone: Tone::Bad,
            emphasis: false,
        });
    }
    body.push(Line::Text { text: source_rule(world, source, mode), tone: Tone::Neutral, emphasis: true });
    if let Some(m) = world.modifiers().index(modifier).and_then(|i| world.modifiers().get(i)) {
        for e in &m.effects {
            if e.add == Fixed::ZERO && e.mult == Fixed::ZERO {
                continue;
            }
            let target = BreakdownTarget::new(state.target.realm, e.target.kind, e.target.resource);
            body.push(Line::Row(RowView {
                name: target_label(world, e.target),
                sub: None,
                value: effect_value(e.add, e.mult),
                tone: tone_of(e.target.kind, e.add, e.mult),
                remaining_days: None,
                go: (target != state.target).then_some(InspectPage::Breakdown(BreakdownState { target, peer: state.peer })),
            }));
        }
    }
    CardView {
        icon: kind_picto(state.target.kind),
        title: modifier_name(world, modifier),
        subtitle: Some(realm_display(world, state.target.realm, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_shown_with_at_least_one_decimal_and_signs() {
        assert_eq!(num(Fixed::from_int(14)), "14.0");
        assert_eq!(num("0.05".parse().unwrap()), "0.05");
        assert_eq!(signed("2".parse().unwrap()), "+2.0");
        assert_eq!(signed("-0.5".parse().unwrap()), "-0.5");
        assert_eq!(percent("-0.25".parse().unwrap()), "-25%");
        assert_eq!(percent("0.1".parse().unwrap()), "+10%");
        assert_eq!(percent("0.125".parse().unwrap()), "+12.5%");
    }

    #[test]
    fn a_higher_recruit_cost_is_bad_and_a_higher_income_is_good() {
        let (z, up) = (Fixed::ZERO, Fixed::ONE);
        assert_eq!(tone_of(ModifierKind::ResourceIncome, up, z), Tone::Good);
        assert_eq!(tone_of(ModifierKind::RecruitCost, z, up), Tone::Bad);
        assert_eq!(tone_of(ModifierKind::RecruitCost, z, -up), Tone::Good);
        assert_eq!(tone_of(ModifierKind::UnitAttack, z, -up), Tone::Bad);
        assert_eq!(tone_of(ModifierKind::UnitAttack, z, z), Tone::Neutral);
    }

    #[test]
    fn every_modifier_kind_has_a_distinct_enough_pictogram_and_daily_units_are_in_the_label() {
        assert_eq!(kind_picto(ModifierKind::ResourceIncome), Picto::Supply);
        assert_eq!(kind_picto(ModifierKind::UnitAttack), Picto::Swords);
        assert_eq!(kind_picto(ModifierKind::UnitDefense), Picto::Shield);
        assert_eq!(kind_picto(ModifierKind::UnitSpeed), Picto::Compass);
        assert_eq!(kind_picto(ModifierKind::RecruitCost), Picto::Helmet);
        assert_eq!(kind_picto(ModifierKind::ReinforceRate), Picto::Helmet);
        for kind in ModifierKind::ALL {
            assert_ne!(kind_picto(kind), Picto::Ledger, "仮置きの帳簿アイコンは使わない");
        }
        assert_eq!(unit_label(ModifierKind::ResourceIncome), "（日次）");
        assert_eq!(unit_label(ModifierKind::UnitAttack), "");
    }

    #[test]
    fn a_peer_equal_to_the_realm_is_dropped() {
        let t = BreakdownTarget::of(RealmId(1), ModifierKind::UnitAttack);
        assert_eq!(BreakdownState::new(t).with_peer(Some(RealmId(1))).peer, None);
        assert_eq!(BreakdownState::new(t).with_peer(Some(RealmId(2))).peer, Some(RealmId(2)));
    }

    #[test]
    fn targets_without_a_resource_are_normalised() {
        let t = BreakdownTarget::new(RealmId(1), ModifierKind::UnitSpeed, ResourceId(3));
        assert_eq!(t.resource, ResourceId::MAIN);
        let t = BreakdownTarget::new(RealmId(1), ModifierKind::ResourceIncome, ResourceId(1));
        assert_eq!(t.resource, ResourceId(1));
    }
}

#[cfg(test)]
mod tone_tests {
    use super::*;

    #[test]
    fn tone_uses_the_combined_effect_of_add_and_mult() {
        let f = |s: &str| s.parse::<Fixed>().unwrap();
        // (1 − 0.2) × 1.5 = 1.2: 有利。
        assert_eq!(tone_of(ModifierKind::UnitAttack, f("-0.2"), f("0.5")), Tone::Good);
        assert_eq!(tone_of(ModifierKind::UnitAttack, Fixed::ZERO, f("-0.2")), Tone::Bad);
        // 編成費は下がるほど有利。
        assert_eq!(tone_of(ModifierKind::RecruitCost, Fixed::ZERO, f("-0.5")), Tone::Good);
        assert_eq!(tone_of(ModifierKind::UnitSpeed, Fixed::ZERO, Fixed::ZERO), Tone::Neutral);
    }
}
