//! M5a Step 2: 修正値の内訳 (基礎値・出典ごとの寄与・残り日数・合計) のページの内容。
//!
//! UI Rev4 Step 2 からカードの描画は [`super::inspect`] に統一した (ホバーのプレビューも固定したカードも同じ内容)。
//! ここは **何を見せるか** だけを作る: [`build_view`] が数値の内訳のページ、[`source_view`] が内訳の中の 1 つの
//! 修正値 (出どころ・期限・効果・1 行の決まり) のページを返す。値は [`World::modifier_breakdown`] (コアが合成式で計算
//! したもの) をそのまま並べ、GUI で式を再計算しない。内容は毎フレーム `World` から作るので、残り日数は時間が進むと減る。
//!
//! M7c-2: シナリオが宣言した数値 (`stats`) の内訳と、その一覧 ([`stats_view`])、ステートと県の修正値も扱う。
//! 数値の名前は文言の表 (`stat.<id>`)、説明は `stat.<id>.desc`、修正値の理由は `modifier.<id>.desc`。
//!
//! 構成 (上から): 見出し帯 → [陣営の切替 (見通しの攻め側・守り側。2 陣営のときだけ)] →
//! [対象数値の切替 (寄与がある数値だけ。2 つ以上のとき)] → 基礎値 → 寄与の行 (名前・出どころと残り日数・値。押すと
//! その修正値のページ) → 合計。

use gsg_core::script::{ScopeKey, ScopeKind};
use gsg_core::{
    compose_modifier, Fixed, ModifierBreakdown, ModifierContribution, ModifierKind, ModifierSource, ModifierTarget,
    ProjectTarget, ProvinceId, RealmId, ResourceId, Stat, StatGood, StatId, StatUnit, World,
};

use super::icons::Icon as Picto;
use super::inspect::{CardView, InspectPage, Line, RowView, TabView};
pub use super::inspect::Tone;
use super::landmarks::tag_label;
use super::{loc, province_display, realm_display, UiMode};

/// 内訳の対象: 陣営と数値 (`resource` は資源を取る数値だけ意味を持つ)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BreakdownTarget {
    /// 陣営 (ステートと県の数値では、陣営の修正値を取る国)。
    pub realm: RealmId,
    pub kind: ModifierKind,
    pub resource: ResourceId,
    /// M7c-2: ステートか県の値ならその場所 (ステートと県の数値・県の産出・県にいる部隊の防御)。
    pub place: Option<ScopeKey>,
}

impl BreakdownTarget {
    /// 資源を取らない数値の `resource` は既定の資源に揃える。
    pub fn new(realm: RealmId, kind: ModifierKind, resource: ResourceId) -> Self {
        let t = ModifierTarget::with_resource(kind, resource);
        Self { realm, kind: t.kind, resource: t.resource, place: None }
    }

    /// M7c-2: 宣言された数値 `stat` の、実体 `key` での値。
    pub fn stat(world: &World, stat: StatId, key: ScopeKey) -> Self {
        let place = matches!(key, ScopeKey::State(_) | ScopeKey::Province(_)).then_some(key);
        Self { place, ..Self::of(world.stat_realm(stat, key), ModifierKind::Stat(stat)) }
    }

    /// M7c-2: 県 1 つの産出 (`realm` は支配国)。
    pub fn province_income(realm: RealmId, province: ProvinceId, resource: ResourceId) -> Self {
        Self { place: Some(ScopeKey::Province(province)), ..Self::income(realm, resource) }
    }

    /// 修正値 (スコープ `from`) の効果の対象を、`self` を見ている場所から開くときの内訳。開けないものは `None`。
    fn follow(self, world: &World, from: ScopeKind, target: ModifierTarget) -> Option<Self> {
        let place = match target.kind {
            ModifierKind::Stat(s) => {
                let scope = world.modifiers().stat(s)?.scope;
                if scope == ScopeKind::Realm {
                    ScopeKey::Realm(self.realm)
                } else {
                    self.key_in(world, scope)?
                }
            }
            _ if from == ScopeKind::Realm => ScopeKey::Realm(self.realm),
            _ => self.key_in(world, ScopeKind::Province)?,
        };
        Some(match target.kind {
            ModifierKind::Stat(s) => Self::stat(world, s, place),
            kind => {
                let place = matches!(place, ScopeKey::Province(_)).then_some(place);
                Self { place, ..Self::new(self.realm, kind, target.resource) }
            }
        })
    }

    /// 県 `province` (支配国 `holder`) から見た、スコープ `scope` の修正値の対象 `target` の内訳。
    pub fn for_province(
        world: &World,
        holder: RealmId,
        province: ProvinceId,
        scope: ScopeKind,
        target: ModifierTarget,
    ) -> Option<Self> {
        let here = Self { place: Some(ScopeKey::Province(province)), ..Self::new(holder, target.kind, target.resource) };
        here.follow(world, scope, target)
    }

    /// 見ている場所の、`scope` の実体 (県を見ているときのステートはその県のステート)。
    fn key_in(self, world: &World, scope: ScopeKind) -> Option<ScopeKey> {
        match (scope, self.place) {
            (ScopeKind::Realm, _) => Some(ScopeKey::Realm(self.realm)),
            (ScopeKind::State, Some(ScopeKey::Province(p))) => world.province(p)?.state_id.map(ScopeKey::State),
            (_, Some(key)) if key.kind() == scope => Some(key),
            _ => None,
        }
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
    /// M7c-2: 戦場の県と守り側の陣営 (攻撃見通し・戦闘から開いたとき)。守り側の防御に、その県の修正値を含める。
    pub site: Option<(ProvinceId, RealmId)>,
}

impl BreakdownState {
    pub fn new(target: BreakdownTarget) -> Self {
        Self { target, peer: None, site: None }
    }

    /// 戦場の県 (`defender` の防御に、その県の修正値を含める)。
    pub fn at_site(mut self, province: ProvinceId, defender: Option<RealmId>) -> Self {
        self.site = defender.map(|d| (province, d));
        self
    }

    /// 値を取る対象 (守り側の防御なら戦場の県を入れる)。
    fn resolved(self) -> BreakdownTarget {
        match self.site {
            Some((p, defender)) if self.target.kind == ModifierKind::UnitDefense && self.target.realm == defender => {
                BreakdownTarget { place: Some(ScopeKey::Province(p)), ..self.target }
            }
            _ => self.target,
        }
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
        // 名前はシナリオが決める ([`stat_name`])。
        ModifierKind::Stat(_) => return loc::t("modifier.target.stat", "数値"),
    };
    loc::t(&format!("modifier.target.{}", kind.name()), default)
}

/// 資源を取る数値は、資源が 2 つ以上あるときだけ資源名を添える (`収入 (燃料)`)。
fn target_label(world: &World, t: ModifierTarget) -> String {
    if let Some(s) = stat_of(world, t.kind) {
        return stat_name(s);
    }
    let base = kind_label(t.kind);
    if t.kind.takes_resource() && world.catalog.resources.len() >= 2 {
        if let Some(r) = world.catalog.resource(t.resource) {
            return format!("{base} ({})", loc::resource_name_of(world, usize::from(t.resource.0)).unwrap_or_else(|| r.name.clone()));
        }
    }
    base
}

/// 日あたりの数値の注記。`/日` を数値の末尾に付けると行ごとに桁がずれるので、見出し側に 1 度だけ出す。
fn unit_label(world: &World, kind: ModifierKind) -> String {
    let per_day = match kind {
        ModifierKind::ResourceIncome | ModifierKind::ReinforceRate => true,
        _ => stat_of(world, kind).and_then(|s| s.display).is_some_and(|d| d.unit == StatUnit::PerDay),
    };
    if per_day {
        loc::t("breakdown.unit.daily", "（日次）")
    } else {
        String::new()
    }
}

/// 宣言された数値の定義 (組み込みの数値では `None`)。
fn stat_of(world: &World, kind: ModifierKind) -> Option<&Stat> {
    match kind {
        ModifierKind::Stat(s) => world.modifiers().stat(s),
        _ => None,
    }
}

/// 宣言された数値の表示名 (文言の表の `name` のキー。無ければ id)。
pub fn stat_name(s: &Stat) -> String {
    loc::t(&s.name, &s.id)
}

/// 数値の書式 (組み込みの数値と `display` の無い数値は [`num`] と同じ)。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct NumberFormat {
    percent: bool,
    decimals: Option<u8>,
}

impl NumberFormat {
    fn of(world: &World, kind: ModifierKind) -> Self {
        stat_of(world, kind).and_then(|s| s.display).map_or_else(Self::default, |d| Self {
            percent: d.unit == StatUnit::Percent,
            decimals: Some(d.decimals),
        })
    }

    /// 単位の付かない数字 (百分率なら 100 倍した数)。
    fn digits(self, v: Fixed) -> String {
        let v = if self.percent { v * Fixed::from_int(100) } else { v };
        match self.decimals {
            Some(d) => round_to(v, d),
            None => num(v),
        }
    }

    fn value(self, v: Fixed) -> String {
        format!("{}{}", self.digits(v), if self.percent { "%" } else { "" })
    }

    /// 加算の寄与。百分率の数値では、倍率 (`+10%`) と区別するため `+10pt` と書く。
    fn signed(self, v: Fixed) -> String {
        let sign = if v >= Fixed::ZERO { "+" } else { "" };
        format!("{sign}{}{}", self.digits(v), if self.percent { "pt" } else { "" })
    }
}

/// 小数 `decimals` 桁に四捨五入した表記 (末尾の 0 も出す。桁数はシナリオが決める)。
fn round_to(v: Fixed, decimals: u8) -> String {
    let d = u32::from(decimals.min(3));
    let step = i128::from(10i64.pow(3 - d));
    let raw = i128::from(v.raw());
    let n = (raw.abs() + step / 2) / step;
    let scale = i128::from(10i64.pow(d));
    let sign = if raw < 0 && n != 0 { "-" } else { "" };
    if d == 0 {
        format!("{sign}{n}")
    } else {
        format!("{sign}{}.{:0width$}", n / scale, n % scale, width = d as usize)
    }
}

/// 宣言された数値の値の表示。
pub fn stat_value_text(world: &World, stat: StatId, v: Fixed) -> String {
    NumberFormat::of(world, ModifierKind::Stat(stat)).value(v)
}

/// 数値の種類を表す単色ピクトグラム (見出し左)。
pub fn kind_picto(kind: ModifierKind) -> Picto {
    match kind {
        ModifierKind::ResourceIncome => Picto::Supply,
        ModifierKind::UnitAttack => Picto::Swords,
        ModifierKind::UnitDefense => Picto::Shield,
        ModifierKind::UnitSpeed => Picto::Compass,
        ModifierKind::RecruitCost | ModifierKind::ReinforceRate => Picto::Helmet,
        ModifierKind::Stat(_) => Picto::Policy,
    }
}

/// 増えると持ち主に有利か (編成費は小さいほど有利。宣言された数値は `display.good`)。
fn good_direction(world: &World, kind: ModifierKind) -> StatGood {
    match kind {
        ModifierKind::RecruitCost => StatGood::Down,
        ModifierKind::Stat(_) => stat_of(world, kind).and_then(|s| s.display).map_or(StatGood::None, |d| d.good),
        _ => StatGood::Up,
    }
}

fn tone_of(good: StatGood, add: Fixed, mult: Fixed) -> Tone {
    // 基礎値 1 に当てたときの合成後の増減 ((1 + add) × (1 + mult) − 1) で損得を決める。
    let net = (Fixed::ONE + add) * (Fixed::ONE + mult) - Fixed::ONE;
    match (net.cmp(&Fixed::ZERO), good) {
        (std::cmp::Ordering::Equal, _) | (_, StatGood::None) => Tone::Neutral,
        (std::cmp::Ordering::Greater, StatGood::Up) | (std::cmp::Ordering::Less, StatGood::Down) => Tone::Good,
        _ => Tone::Bad,
    }
}

/// 陣営 `realm` に付いている修正値の、いまの効果 (対象・加算・倍率。未知の id は空)。
pub fn current_effects(world: &World, realm: RealmId, id: &str) -> Vec<(ModifierTarget, Fixed, Fixed)> {
    let Some(m) = world.modifiers().index(id) else {
        return Vec::new();
    };
    let effects = world.modifier_strengths(m, ScopeKey::Realm(realm));
    effects
        .into_iter()
        .map(|(target, strength)| {
            let (add, mult) = strength.unwrap_or_default();
            (target, add, mult)
        })
        .collect()
}

/// 持ち主に不利な効果のほうが多いか (通知を赤にするかの判断)。
pub fn is_detrimental(world: &World, effects: &[(ModifierTarget, Fixed, Fixed)]) -> bool {
    let (mut bad, mut good) = (0, 0);
    for &(target, add, mult) in effects {
        match tone_of(good_direction(world, target.kind), add, mult) {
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
        .find(id)
        .and_then(|i| world.modifiers().get(i))
        .map_or_else(|| format!("modifier.{id}"), |m| m.name.clone());
    loc::t(&key, id)
}

/// 修正値 1 つ分の値の表示 (`+2.0` / `+10%` / `+2.0 +10%`)。
fn effect_value(format: NumberFormat, add: Fixed, mult: Fixed) -> String {
    let add_text = || if format == NumberFormat::default() { signed(add) } else { format.signed(add) };
    match (add != Fixed::ZERO, mult != Fixed::ZERO) {
        (true, true) => format!("{} {}", add_text(), percent(mult)),
        (true, false) => add_text(),
        (false, true) => percent(mult),
        (false, false) => "±0".to_string(),
    }
}

/// M7d-2: 施設の効果 1 件の表示 `(名前, 値, 損得)`。強さがまだ評価されていなければ値は `—`。
pub(super) fn effect_row(world: &World, t: ModifierTarget, strength: Option<(Fixed, Fixed)>) -> (String, String, Tone) {
    let label = format!("{}{}", target_label(world, t), unit_label(world, t.kind));
    match strength {
        Some((add, mult)) => (
            label,
            effect_value(NumberFormat::of(world, t.kind), add, mult),
            tone_of(good_direction(world, t.kind), add, mult),
        ),
        None => (label, "—".to_string(), Tone::Neutral),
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
        ModifierSource::Condition => loc::t("modifier.source.condition", "条件を満たしている間"),
        // M7d-2: 施設の効果。
        ModifierSource::Building { level } => {
            loc::tf("modifier.source.building", "施設（レベル {level}）", &[("level", &level.to_string())])
        }
        ModifierSource::Places { provinces } => loc::tf(
            "modifier.source.places_count",
            "{pl}の産出への補正（{n} か所）",
            &[("pl", &loc::label_province(world)), ("n", &provinces.to_string())],
        ),
    }
}

/// 修正値が付いている先 (陣営・ステート・県) の呼び名。
fn holder_label(world: &World, scope: ScopeKind) -> String {
    match scope {
        ScopeKind::State => loc::label_state(world),
        ScopeKind::Province => loc::label_province(world),
        _ => loc::label_realm(world),
    }
}

/// 場所の表示名。
fn place_name(world: &World, key: ScopeKey, mode: UiMode) -> String {
    match key {
        ScopeKey::Province(p) => province_display(world, p, mode),
        ScopeKey::State(s) => match (world.state(s), mode) {
            (Some(st), UiMode::Developer) => format!("{} ({})", st.name, s.0),
            (Some(st), UiMode::Player) => loc::state_name_of(st),
            (None, _) => loc::t("place.unknown", "不明な地点"),
        },
        ScopeKey::Realm(r) => realm_display(world, r, mode),
        ScopeKey::Global => String::new(),
    }
}

/// カードの副題: 陣営の値ならその陣営、ステートか県の値ならその場所。
fn subject(world: &World, t: BreakdownTarget, mode: UiMode) -> String {
    match t.place {
        Some(key) if t.kind == ModifierKind::UnitDefense => {
            format!("{} ・ {}", realm_display(world, t.realm, mode), place_name(world, key, mode))
        }
        Some(key) => place_name(world, key, mode),
        None => realm_display(world, t.realm, mode),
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
    // ステートと県の値では、修正値が付いている先も添える。
    let sub = match sub {
        Some(s) if state.resolved().place.is_some() => Some(format!("{} ・ {s}", holder_label(world, c.scope))),
        s => s,
    };
    let places = matches!(c.source, ModifierSource::Places { .. });
    RowView {
        name: if places { loc::t(&c.name, "場所ごとの補正") } else { modifier_name(world, &c.modifier) },
        sub,
        value: effect_value(NumberFormat::of(world, kind), c.add, c.mult),
        tone: tone_of(good_direction(world, kind), c.add, c.mult),
        remaining_days: c.remaining_days,
        go: (!places)
            .then(|| InspectPage::Source { state, modifier: c.modifier.clone(), source: c.source.clone() }),
    }
}

/// 基礎値つきの内訳。収入・編成費・補充は陣営の基礎値 (`World::modifier_base`)。
/// M7c-2: ステートと県の値は、その場所の内訳。
fn breakdown_of(world: &World, t: BreakdownTarget) -> ModifierBreakdown {
    match (t.kind, t.place) {
        (ModifierKind::Stat(s), place) => world.stat_breakdown(s, place.unwrap_or(ScopeKey::Realm(t.realm))),
        (ModifierKind::ResourceIncome, Some(ScopeKey::Province(p))) => world.province_income_breakdown(p, t.resource),
        (ModifierKind::UnitDefense, Some(ScopeKey::Province(p))) => world.defense_breakdown_at(t.realm, p),
        _ => world.modifier_breakdown(t.realm, t.target()),
    }
}

/// 攻撃見通しから開くカード: 攻め側の攻撃 → 守り側の防御の順で、いま寄与がある方を開く
/// (どちらにも無ければ攻め側の攻撃)。`province` は攻める先の県。
pub fn outlook_state(
    world: &World,
    attacker: RealmId,
    defender: Option<RealmId>,
    province: ProvinceId,
) -> BreakdownState {
    let atk = BreakdownState::new(BreakdownTarget::of(attacker, ModifierKind::UnitAttack))
        .with_peer(defender)
        .at_site(province, defender);
    if !breakdown_of(world, atk.target).contributions.is_empty() {
        return atk;
    }
    if let Some(d) = defender {
        let def = BreakdownState::new(BreakdownTarget::of(d, ModifierKind::UnitDefense))
            .with_peer(Some(attacker))
            .at_site(province, defender);
        if !breakdown_of(world, def.resolved()).contributions.is_empty() {
            return def;
        }
    }
    atk
}

/// 陣営 `realm` で寄与がある (またはいま開いている) 数値の切替。
/// ステートと県の値では出さない (一覧から選ぶ)。
fn tabs_for(world: &World, state: BreakdownState, mode: UiMode) -> Vec<TabView> {
    if state.target.place.is_some() {
        return Vec::new();
    }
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
            let page = BreakdownState { target, ..state };
            if active || !breakdown_of(world, page.resolved()).contributions.is_empty() {
                out.push(TabView {
                    page: InspectPage::Breakdown(page),
                    label: target_label(world, target.target()),
                    active,
                });
            }
        }
    }
    for (id, s) in visible_stats(world, mode) {
        if s.scope != ScopeKind::Realm {
            continue;
        }
        let target = BreakdownTarget::stat(world, id, ScopeKey::Realm(realm));
        let active = target == state.target;
        if active || !breakdown_of(world, target).contributions.is_empty() {
            out.push(TabView {
                page: InspectPage::Breakdown(BreakdownState { target, ..state }),
                label: stat_name(s),
                active,
            });
        }
    }
    if out.len() < 2 {
        out.clear();
    }
    out
}

/// 画面に出す数値 (`display` のあるもの。開発者モードではすべて)。
fn visible_stats(world: &World, mode: UiMode) -> impl Iterator<Item = (StatId, &Stat)> {
    (0u16..)
        .map(StatId)
        .zip(&world.modifiers().stats)
        .filter(move |(_, s)| s.display.is_some() || mode.is_developer())
}

/// M7c-2: 県のパネルから見せる数値と実体 (支配国 → ステート → 県の順、同じスコープでは id 順)。
pub fn province_stats(world: &World, province: ProvinceId, mode: UiMode) -> Vec<(StatId, ScopeKey)> {
    let Some(p) = world.province(province).filter(|_| world.is_evaluated_entity(ScopeKey::Province(province))) else {
        return Vec::new();
    };
    let keys = [
        p.controller.map(ScopeKey::Realm),
        p.state_id.map(ScopeKey::State),
        Some(ScopeKey::Province(province)),
    ];
    let mut out = Vec::new();
    for key in keys.into_iter().flatten().filter(|&k| world.is_evaluated_entity(k)) {
        out.extend(visible_stats(world, mode).filter(|(_, s)| s.scope == key.kind()).map(|(id, _)| (id, key)));
    }
    out
}

/// M7c-2: 県のパネルの「数値」から開く一覧。行を押すと、その数値の内訳へ進む。
pub fn stats_view(world: &World, province: ProvinceId, mode: UiMode) -> CardView {
    let mut body = stat_lines(world, province_stats(world, province, mode), mode);
    if body.is_empty() {
        body.push(Line::text(loc::t("stats.none", "ここに出す数値はありません")));
    }
    CardView {
        icon: kind_picto(ModifierKind::Stat(StatId(0))),
        title: stats_label(),
        subtitle: Some(province_display(world, province, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: Vec::new(),
    }
}

/// M7d-1: 仕事の 1 日の進みを決めている、画面に出す数値と実体。
pub fn project_speed_stats(world: &World, realm: RealmId, project: usize, target: ProjectTarget, mode: UiMode) -> Vec<(StatId, ScopeKey)> {
    let mut out = world.project_speed_stats(realm, project, target);
    out.retain(|&(id, key)| {
        world.is_evaluated_entity(key)
            && world.modifiers().stat(id).is_some_and(|s| s.display.is_some() || mode.is_developer())
    });
    out
}

/// M7d-1: 「1日の進み」から開くページ。数値が 1 つならその内訳、2 つ以上なら一覧。無ければ `None`。
pub fn project_speed_page(world: &World, realm: RealmId, project: usize, target: ProjectTarget, mode: UiMode) -> Option<InspectPage> {
    match project_speed_stats(world, realm, project, target, mode)[..] {
        [] => None,
        [(id, key)] => Some(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::stat(world, id, key)))),
        _ => Some(InspectPage::ProjectSpeed { realm, project, target }),
    }
}

/// M7d-1: 仕事の 1 日の進みを決めている数値の一覧。
pub fn project_speed_view(world: &World, realm: RealmId, project: usize, target: ProjectTarget, mode: UiMode) -> CardView {
    let mut body = stat_lines(world, project_speed_stats(world, realm, project, target, mode), mode);
    if body.is_empty() {
        body.push(Line::text(loc::t("stats.none", "ここに出す数値はありません")));
    }
    CardView {
        icon: Picto::Progress,
        title: loc::t("projects.speed", "1日の進み"),
        subtitle: Some(super::projects::full_name(world, project, target, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: Vec::new(),
    }
}

/// 数値の一覧の行。押すと、その数値の内訳へ進む。
fn stat_lines(world: &World, stats: Vec<(StatId, ScopeKey)>, mode: UiMode) -> Vec<Line> {
    stats
        .into_iter()
        .filter_map(|(id, key)| {
            let s = world.modifiers().stat(id)?;
            let value = world.stat_value(id, key)?;
            let good = good_direction(world, ModifierKind::Stat(id));
            Some(Line::Row(RowView {
                name: stat_name(s),
                sub: Some(match key {
                    ScopeKey::Realm(_) => place_name(world, key, mode),
                    _ => format!("{} ・ {}", holder_label(world, s.scope), place_name(world, key, mode)),
                }),
                value: stat_value_text(world, id, value),
                // 修正値で基礎値から上下した向きで色を付ける。
                tone: tone_of(good, value - world.stat_base(id, key), Fixed::ZERO),
                remaining_days: None,
                go: Some(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::stat(world, id, key)))),
            }))
        })
        .collect()
}

/// 一覧と県のパネルの行の見出し。
pub fn stats_label() -> String {
    loc::t("stats.title", "数値")
}

/// 数値の内訳のページを作る。
pub fn build_view(world: &World, state: BreakdownState, mode: UiMode) -> CardView {
    let subject_of = state.resolved();
    let b = breakdown_of(world, subject_of);
    let kind = state.target.kind;
    let unit = unit_label(world, kind);
    let format = NumberFormat::of(world, kind);
    let stat = stat_of(world, kind);
    let province_income = kind == ModifierKind::ResourceIncome && subject_of.place.is_some();

    // 合計の補足: 倍率が 0 以下に張り付く / 下限・上限で止まる。
    let mut notes = Vec::new();
    let raw = compose_modifier(b.base, b.total_add, b.total_mult, None, None);
    if !b.contributions.is_empty() {
        if b.total_mult <= -Fixed::ONE {
            notes.push(loc::t("breakdown.note.zero", "倍率の合計が -100% 以下のため 0 になります"));
        }
        if let Some(lo) = b.min.filter(|&lo| raw < lo && b.value == lo) {
            notes.push(loc::tf("breakdown.note.min", "下限 {n} で止まっています", &[("n", &format.value(lo))]));
        }
        if let Some(hi) = b.max.filter(|&hi| raw > hi && b.value == hi) {
            notes.push(loc::tf("breakdown.note.max", "上限 {n} で止まっています", &[("n", &format.value(hi))]));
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
                        ..state
                    }),
                    label: realm_display(world, realm, mode),
                    active: realm == state.target.realm,
                }
            })
            .collect();
        switchers.push(realms);
    }
    let tabs = tabs_for(world, state, mode);
    if !tabs.is_empty() {
        switchers.push(tabs);
    }

    let mut body: Vec<Line> =
        b.contributions.iter().map(|c| Line::Row(contribution_row(world, state, c, mode))).collect();
    if body.is_empty() {
        body.push(Line::text(loc::t("breakdown.none", "いま効いている修正値はありません")));
    }
    if let Some(s) = stat {
        // 数値の説明 (シナリオの文言の表 `stat.<id>.desc`) と、開発者モードでは基礎値の式。
        let desc = loc::t(&format!("{}.desc", s.name), "");
        if let Some(src) = s.base_source.as_ref().filter(|_| mode.is_developer()) {
            body.insert(0, Line::text(format!("base: {src}")));
        }
        if !desc.is_empty() {
            body.insert(0, Line::text(desc));
        }
    }
    if kind == ModifierKind::ResourceIncome && !province_income {
        // 収入のセルのツールチップにあった説明を、カードの中に移した (ホバーでしか見えない情報を作らない)。
        body.insert(0, Line::text(loc::t("breakdown.income.rule", "支配中の陸地から毎日収入を得ます")));
    }
    let mut foot = vec![Line::value(loc::tf("breakdown.total", "合計{unit}", &[("unit", &unit)]), format.value(b.value), Tone::Neutral, true)];
    foot.extend(notes.into_iter().map(Line::text));
    if province_income {
        // 県の産出から、支配国の収入の内訳へ。
        let target = BreakdownTarget::income(state.target.realm, state.target.resource);
        foot.push(Line::Row(RowView {
            name: loc::tf("breakdown.title.income", "{label}（陣営全体）", &[("label", &target_label(world, target.target()))]),
            sub: Some(realm_display(world, state.target.realm, mode)),
            value: num(breakdown_of(world, target).value),
            tone: Tone::Neutral,
            remaining_days: None,
            go: Some(InspectPage::Breakdown(BreakdownState::new(target))),
        }));
    }

    CardView {
        icon: kind_picto(kind),
        title: if province_income {
            loc::tf(
                "breakdown.title.province_income",
                "{label}（この{pl}）",
                &[("label", &target_label(world, state.target.target())), ("pl", &loc::label_province(world))],
            )
        } else if kind == ModifierKind::ResourceIncome {
            loc::tf("breakdown.title.income", "{label}（陣営全体）", &[("label", &target_label(world, state.target.target()))])
        } else {
            target_label(world, state.target.target())
        },
        subtitle: Some(subject(world, subject_of, mode)),
        switchers,
        head: vec![Line::value(loc::tf("breakdown.base", "基礎値{unit}", &[("unit", &unit)]), format.value(b.base), Tone::Neutral, false)],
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
        ModifierSource::Condition => {
            loc::t("modifier.rule.condition", "条件を満たしている間だけ効く修正値です。条件と強さは毎日見直します。")
        }
        ModifierSource::Places { .. } => String::new(),
        ModifierSource::Building { .. } => {
            loc::t("modifier.rule.building", "ここにある施設の効果です。施設のある場所を支配している側に効きます。")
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
    let resolved = state.resolved();
    let b = breakdown_of(world, resolved);
    let found = b.contributions.iter().find(|c| c.modifier == modifier && &c.source == source);
    let from = match source {
        // 「条件を満たしている間」は決まりの文に書くので、見出しの行は短くする。
        ModifierSource::Condition => loc::t("modifier.source.condition_short", "条件"),
        _ => source_text(world, source, mode),
    };
    let mut body = vec![Line::value(loc::t("breakdown.source", "出どころ"), from, Tone::Neutral, false)];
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
    let index = world.modifiers().find(modifier);
    let def = index.and_then(|i| world.modifiers().get(i));
    // M7c-2: 理由の文 (シナリオの文言の表 `modifier.<id>.desc`)。
    // M7d-2: 施設の説明のキーは `name` を上書きしても `building.<id>.desc`。
    let desc_key = match source {
        ModifierSource::Building { .. } => modifier
            .strip_prefix("building.")
            .and_then(|id| world.buildings().index(id))
            .and_then(|i| world.buildings().get(i))
            .map(|b| b.desc.clone()),
        _ => def.map(|m| format!("{}.desc", m.name)),
    };
    let desc = desc_key.map(|k| loc::t(&k, "")).unwrap_or_default();
    if !desc.is_empty() {
        body.push(Line::Text { text: desc, tone: Tone::Neutral, emphasis: true });
    }
    body.push(Line::Text { text: source_rule(world, source, mode), tone: Tone::Neutral, emphasis: true });
    if let (Some(i), Some(m)) = (index, def) {
        if mode.is_developer() {
            let sources = m.when.iter().map(|w| format!("when: {}", w.source));
            let strengths = m.strengths.iter().map(|s| format!("{}: {}", if s.mult { "mult" } else { "add" }, s.source));
            body.extend(sources.chain(strengths).map(Line::text));
        }
        let holder = resolved.key_in(world, m.scope).unwrap_or(ScopeKey::Realm(resolved.realm));
        for (t, strength) in world.modifier_strengths(i, holder) {
            let (add, mult) = strength.unwrap_or_default();
            if add == Fixed::ZERO && mult == Fixed::ZERO {
                continue;
            }
            let target = resolved.follow(world, m.scope, t).filter(|&t| t != resolved && t != state.target);
            body.push(Line::Row(RowView {
                name: target_label(world, t),
                sub: None,
                value: effect_value(NumberFormat::of(world, t.kind), add, mult),
                tone: tone_of(good_direction(world, t.kind), add, mult),
                remaining_days: None,
                go: target.map(|target| InspectPage::Breakdown(BreakdownState { target, ..state })),
            }));
        }
    }
    CardView {
        icon: kind_picto(state.target.kind),
        title: modifier_name(world, modifier),
        subtitle: Some(subject(world, resolved, mode)),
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
        assert_eq!(tone_of(StatGood::Up, up, z), Tone::Good);
        assert_eq!(tone_of(StatGood::Down, z, up), Tone::Bad);
        assert_eq!(tone_of(StatGood::Down, z, -up), Tone::Good);
        assert_eq!(tone_of(StatGood::Up, z, -up), Tone::Bad);
        assert_eq!(tone_of(StatGood::Up, z, z), Tone::Neutral);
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
        let w = World::empty([0, 0, 0]);
        assert_eq!(unit_label(&w, ModifierKind::ResourceIncome), "（日次）");
        assert_eq!(unit_label(&w, ModifierKind::UnitAttack), "");
    }

    #[test]
    fn stat_formats_round_and_mark_points_apart_from_multipliers() {
        let f = |s: &str| s.parse::<Fixed>().unwrap();
        assert_eq!(round_to(f("1.25"), 1), "1.3");
        assert_eq!(round_to(f("-1.25"), 1), "-1.3");
        assert_eq!(round_to(f("-0.04"), 1), "0.0", "-0 とは書かない");
        assert_eq!(round_to(f("1234.5"), 0), "1235");
        assert_eq!(round_to(f("2"), 3), "2.000");
        let pct = NumberFormat { percent: true, decimals: Some(0) };
        assert_eq!((pct.value(f("0.75")), pct.signed(f("0.1")), pct.signed(f("-0.1"))), ("75%".into(), "+10pt".into(), "-10pt".into()));
        assert_eq!(effect_value(pct, f("0.1"), f("-0.25")), "+10pt -25%");
        assert_eq!(NumberFormat::default().value(f("14")), num(f("14")));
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
        assert_eq!(tone_of(StatGood::Up, f("-0.2"), f("0.5")), Tone::Good);
        assert_eq!(tone_of(StatGood::Up, Fixed::ZERO, f("-0.2")), Tone::Bad);
        // 編成費は下がるほど有利。
        assert_eq!(tone_of(StatGood::Down, Fixed::ZERO, f("-0.5")), Tone::Good);
        assert_eq!(tone_of(StatGood::Up, Fixed::ZERO, Fixed::ZERO), Tone::Neutral);
    }
}
