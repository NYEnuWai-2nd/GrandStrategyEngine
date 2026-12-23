//! 型付きの式 ([`Expr`]) の評価。浮動小数を使わず、0 除算・桁あふれ・上限超過は [`EvalError`]。

use std::cell::OnceCell;

use super::compile::{AggKind, Bound, Coll, Expr, Func};
use super::parser::{BinOp, UnOp};
use super::{Bindings, Builtin, FieldSrc, ScopeKey, ScopeKind, Value};
use crate::fixed::Fixed;
use crate::types::{ProvinceId, ProvinceKind, RealmId, StateId, UnitId};
use crate::world::World;

/// 評価の失敗。黙って丸めたり 0 を返したりせず、呼び出し側に知らせる。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EvalError {
    #[error("0 で割りました / division by zero")]
    DivisionByZero,
    #[error("評価の上限 ({0} 節) を超えました / step limit exceeded")]
    StepLimit(u64),
    #[error("値が Fixed の範囲を超えました / overflow")]
    Overflow,
    #[error("負の数の平方根です / sqrt of a negative number")]
    NegativeSqrt,
    #[error("{0} はありません / missing entity")]
    MissingEntity(String),
}

struct Env {
    realm: Option<RealmId>,
    province: Option<ProvinceId>,
    state: Option<StateId>,
    unit: Option<UnitId>,
    this: Option<Value>,
    acc: Option<Value>,
    root: Option<RealmId>,
    other: Option<RealmId>,
}

impl Env {
    fn from_bindings(b: Bindings) -> Env {
        let this = b
            .unit
            .map(Value::Unit)
            .or(b.province.map(Value::Province))
            .or(b.state.map(Value::State))
            .or(b.realm.map(Value::Realm));
        Env {
            realm: b.realm,
            province: b.province,
            state: b.state,
            unit: b.unit,
            this,
            acc: None,
            root: b.root,
            other: b.other,
        }
    }

    fn for_entity(v: Value) -> Env {
        let mut e = Env {
            realm: None,
            province: None,
            state: None,
            unit: None,
            this: Some(v),
            acc: None,
            root: None,
            other: None,
        };
        e.bind(v);
        e
    }

    fn bind(&mut self, v: Value) {
        match v {
            Value::Realm(r) => self.realm = Some(r),
            Value::Province(p) => self.province = Some(p),
            Value::State(s) => self.state = Some(s),
            Value::Unit(u) => self.unit = Some(u),
            _ => {}
        }
    }
}

/// Realm ごとの集計 (`index == RealmId.0`)。`realm.land_count`・`realm.unit_count`・`realm.strength` を
/// 何度も参照するときに、県と部隊の走査を 1 回で済ませるために使う。
///
/// どれも属国を含めない **直接の** 支配・所有で数える (集計なしで評価したときと同じ定義)。
/// 状態が変わると古くなるので `World` には持たせず、県の支配と部隊が変わらない区間の
/// ローカル変数 (`OnceCell`) に置いて [`evaluate_with_counts`] に渡す。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RealmCounts {
    land: Vec<u32>,
    units: Vec<u32>,
    strength: Vec<Fixed>,
}

impl RealmCounts {
    fn new(world: &World) -> Self {
        let n = world.realms.len();
        let mut units = vec![0u32; n];
        let mut strength = vec![Fixed::ZERO; n];
        for u in world.units() {
            let i = usize::from(u.owner.0);
            if i < n {
                units[i] += 1;
                strength[i] += u.strength;
            }
        }
        RealmCounts {
            land: world.controlled_land_counts(),
            units,
            strength,
        }
    }
}

struct Evaluator<'a> {
    world: &'a World,
    steps: u64,
    max_steps: u64,
    /// `None` なら参照のたびに走査する。`Some` なら最初に参照されたときに 1 回だけ集計する。
    counts: Option<&'a OnceCell<RealmCounts>>,
}

/// `expr` を `bindings` で評価する。
pub(crate) fn evaluate(world: &World, expr: &Expr, bindings: Bindings) -> Result<Value, EvalError> {
    evaluate_in(world, expr, bindings, None)
}

/// [`evaluate`] と同じ値を、Realm ごとの集計 `counts` を使い回して求める。
///
/// `counts` は空で渡す。集計が要る式を最初に評価したときに埋まる。同じ `counts` を渡し続けてよいのは、
/// `world` の県の支配と部隊が変わらない間だけ。
pub(crate) fn evaluate_with_counts(
    world: &World,
    expr: &Expr,
    bindings: Bindings,
    counts: &OnceCell<RealmCounts>,
) -> Result<Value, EvalError> {
    evaluate_in(world, expr, bindings, Some(counts))
}

fn evaluate_in(
    world: &World,
    expr: &Expr,
    bindings: Bindings,
    counts: Option<&OnceCell<RealmCounts>>,
) -> Result<Value, EvalError> {
    let mut ev = Evaluator {
        world,
        steps: 0,
        max_steps: world.script().limits().max_steps,
        counts,
    };
    let mut env = Env::from_bindings(bindings);
    ev.eval(expr, &mut env)
}

/// 式で定義する値 `formula` を、持ち主 `owner` (`Global` なら `None`) について評価する。
pub(crate) fn evaluate_formula(world: &World, formula: u32, owner: Option<Value>) -> Result<Value, EvalError> {
    let mut ev = Evaluator {
        world,
        steps: 0,
        max_steps: world.script().limits().max_steps,
        counts: None,
    };
    ev.formula(formula, owner)
}

fn fixed_from_i128(v: i128) -> Result<Fixed, EvalError> {
    i64::try_from(v).map(Fixed::from_milli).map_err(|_| EvalError::Overflow)
}

fn count(n: usize) -> Value {
    Value::Fixed(Fixed::from_int(n as i64))
}

impl Evaluator<'_> {
    fn step(&mut self) -> Result<(), EvalError> {
        self.steps += 1;
        if self.steps > self.max_steps {
            return Err(EvalError::StepLimit(self.max_steps));
        }
        Ok(())
    }

    fn fixed(&mut self, e: &Expr, env: &mut Env) -> Result<Fixed, EvalError> {
        match self.eval(e, env)? {
            Value::Fixed(f) => Ok(f),
            // 型付けで除外済み。
            _ => Err(EvalError::MissingEntity("Fixed 型の値".into())),
        }
    }

    fn boolean(&mut self, e: &Expr, env: &mut Env) -> Result<bool, EvalError> {
        match self.eval(e, env)? {
            Value::Bool(b) => Ok(b),
            _ => Err(EvalError::MissingEntity("bool 型の値".into())),
        }
    }

    fn realm(&mut self, e: &Expr, env: &mut Env) -> Result<RealmId, EvalError> {
        match self.eval(e, env)? {
            Value::Realm(r) => Ok(r),
            _ => Err(EvalError::MissingEntity("realm 型の値".into())),
        }
    }

    fn eval(&mut self, e: &Expr, env: &mut Env) -> Result<Value, EvalError> {
        self.step()?;
        match e {
            Expr::Const(v) => Ok(*v),
            Expr::Bound(b, _) => {
                let v = match b {
                    Bound::This => env.this,
                    Bound::Acc => env.acc,
                    Bound::Root => env.root.map(Value::Realm),
                    Bound::Other => env.other.map(Value::Realm),
                    Bound::Scope(ScopeKind::Realm) => env.realm.map(Value::Realm),
                    Bound::Scope(ScopeKind::Province) => env.province.map(Value::Province),
                    Bound::Scope(ScopeKind::State) => env.state.map(Value::State),
                    Bound::Scope(ScopeKind::Unit) => env.unit.map(Value::Unit),
                    Bound::Scope(ScopeKind::Global) => None,
                };
                v.ok_or_else(|| EvalError::MissingEntity("束縛された実体".into()))
            }
            Expr::Field {
                base,
                scope,
                src,
                ..
            } => {
                let owner = match base {
                    Some(b) => Some(self.eval(b, env)?),
                    None => None,
                };
                self.field(*scope, *src, owner)
            }
            Expr::Unary(op, a, _) => match op {
                UnOp::Neg => {
                    let a = self.fixed(a, env)?;
                    fixed_from_i128(-i128::from(a.raw())).map(Value::Fixed)
                }
                UnOp::Not => Ok(Value::Bool(!self.boolean(a, env)?)),
            },
            Expr::Binary(op, a, b, _) => self.binary(*op, a, b, env),
            Expr::If(c, a, b, _) => {
                if self.boolean(c, env)? {
                    self.eval(a, env)
                } else {
                    self.eval(b, env)
                }
            }
            Expr::Call(f, args, _) => self.call(*f, args, env),
            Expr::Agg {
                kind,
                coll,
                init,
                body,
                ..
            } => self.aggregate(*kind, *coll, init.as_deref(), body, env),
        }
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, env: &mut Env) -> Result<Value, EvalError> {
        match op {
            BinOp::And => {
                return Ok(Value::Bool(self.boolean(a, env)? && self.boolean(b, env)?));
            }
            BinOp::Or => {
                return Ok(Value::Bool(self.boolean(a, env)? || self.boolean(b, env)?));
            }
            BinOp::Eq | BinOp::Ne => {
                let (x, y) = (self.eval(a, env)?, self.eval(b, env)?);
                return Ok(Value::Bool((x == y) == (op == BinOp::Eq)));
            }
            _ => {}
        }
        let x = i128::from(self.fixed(a, env)?.raw());
        let y = i128::from(self.fixed(b, env)?.raw());
        let s = i128::from(Fixed::SCALE);
        Ok(match op {
            BinOp::Add => Value::Fixed(fixed_from_i128(x + y)?),
            BinOp::Sub => Value::Fixed(fixed_from_i128(x - y)?),
            BinOp::Mul => Value::Fixed(fixed_from_i128(x * y / s)?),
            BinOp::Div => {
                if y == 0 {
                    return Err(EvalError::DivisionByZero);
                }
                Value::Fixed(fixed_from_i128(x * s / y)?)
            }
            BinOp::Lt => Value::Bool(x < y),
            BinOp::Le => Value::Bool(x <= y),
            BinOp::Gt => Value::Bool(x > y),
            BinOp::Ge => Value::Bool(x >= y),
            BinOp::Eq | BinOp::Ne | BinOp::And | BinOp::Or => unreachable!("上で処理済み"),
        })
    }

    fn call(&mut self, f: Func, args: &[Expr], env: &mut Env) -> Result<Value, EvalError> {
        let v = match f {
            Func::Min | Func::Max => {
                let mut best = self.fixed(&args[0], env)?;
                for a in &args[1..] {
                    let x = self.fixed(a, env)?;
                    if (f == Func::Min && x < best) || (f == Func::Max && x > best) {
                        best = x;
                    }
                }
                Value::Fixed(best)
            }
            Func::Abs => {
                let a = self.fixed(&args[0], env)?;
                Value::Fixed(fixed_from_i128(i128::from(a.raw()).abs())?)
            }
            Func::Clamp => {
                let x = self.fixed(&args[0], env)?;
                let lo = self.fixed(&args[1], env)?;
                let hi = self.fixed(&args[2], env)?;
                Value::Fixed(if x < lo { lo } else if x > hi { hi } else { x })
            }
            Func::Sqrt => {
                let a = self.fixed(&args[0], env)?;
                Value::Fixed(a.checked_sqrt().ok_or(EvalError::NegativeSqrt)?)
            }
            Func::Floor => Value::Fixed(Fixed::from_int(self.fixed(&args[0], env)?.floor_int())),
            Func::Ceil => Value::Fixed(Fixed::from_int(self.fixed(&args[0], env)?.ceil_int())),
            Func::AtWar => {
                let a = self.realm(&args[0], env)?;
                let b = self.realm(&args[1], env)?;
                Value::Bool(self.world.at_war(a, b))
            }
            Func::SameSide => {
                let a = self.realm(&args[0], env)?;
                let b = self.realm(&args[1], env)?;
                Value::Bool(a.0 != 0 && b.0 != 0 && self.world.same_top_realm(a, b))
            }
            Func::AlliedWith => {
                let a = self.realm(&args[0], env)?;
                let b = self.realm(&args[1], env)?;
                Value::Bool(a.0 != 0 && b.0 != 0 && self.world.is_allied(a, b))
            }
            Func::InCoalition => {
                let a = self.realm(&args[0], env)?;
                let b = self.realm(&args[1], env)?;
                Value::Bool(self.world.in_coalition(a, b))
            }
        };
        Ok(v)
    }

    fn members(&self, coll: Coll) -> Vec<Value> {
        let w = self.world;
        match coll {
            Coll::Realms => w.realms.iter().skip(1).map(|r| Value::Realm(r.id)).collect(),
            Coll::Provinces => w.provinces.iter().skip(1).map(|p| Value::Province(p.id)).collect(),
            Coll::States => w.states.iter().skip(1).map(|s| Value::State(s.id)).collect(),
            Coll::Units => w.units().iter().map(|u| Value::Unit(u.id)).collect(),
        }
    }

    fn aggregate(
        &mut self,
        kind: AggKind,
        coll: Coll,
        init: Option<&Expr>,
        body: &Expr,
        env: &mut Env,
    ) -> Result<Value, EvalError> {
        let mut acc = match init {
            Some(i) => self.eval(i, env)?,
            None => match kind {
                AggKind::Sum | AggKind::Count => Value::Fixed(Fixed::ZERO),
                AggKind::Any => Value::Bool(false),
                AggKind::All => Value::Bool(true),
                AggKind::Reduce => Value::Fixed(Fixed::ZERO),
            },
        };
        let saved = (env.realm, env.province, env.state, env.unit, env.acc);
        let mut result = Ok(());
        let mut n: usize = 0;
        for m in self.members(coll) {
            if let Err(e) = self.step() {
                result = Err(e);
                break;
            }
            env.bind(m);
            env.acc = Some(acc);
            let v = match self.eval(body, env) {
                Ok(v) => v,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            match kind {
                AggKind::Sum => {
                    let (Value::Fixed(a), Value::Fixed(b)) = (acc, v) else { unreachable!() };
                    match fixed_from_i128(i128::from(a.raw()) + i128::from(b.raw())) {
                        Ok(s) => acc = Value::Fixed(s),
                        Err(e) => {
                            result = Err(e);
                            break;
                        }
                    }
                }
                AggKind::Count => {
                    if v == Value::Bool(true) {
                        n += 1;
                    }
                }
                AggKind::Any => {
                    if v == Value::Bool(true) {
                        acc = v;
                        break;
                    }
                }
                AggKind::All => {
                    if v == Value::Bool(false) {
                        acc = v;
                        break;
                    }
                }
                AggKind::Reduce => acc = v,
            }
        }
        (env.realm, env.province, env.state, env.unit, env.acc) = saved;
        result?;
        if kind == AggKind::Count {
            return Ok(count(n));
        }
        Ok(acc)
    }

    fn formula(&mut self, index: u32, owner: Option<Value>) -> Result<Value, EvalError> {
        let script = self.world.script();
        let f = &script.formulas[index as usize];
        let mut env = match owner {
            Some(v) => Env::for_entity(v),
            None => Env::from_bindings(Bindings::default()),
        };
        self.eval(&f.expr, &mut env)
    }

    fn field(&mut self, scope: ScopeKind, src: FieldSrc, owner: Option<Value>) -> Result<Value, EvalError> {
        let w = self.world;
        match src {
            FieldSrc::Builtin(b) => self.builtin(b, owner),
            FieldSrc::Formula(i) => self.formula(i, owner),
            FieldSrc::Stat(i) => {
                let key = match owner {
                    Some(Value::Realm(r)) => {
                        self.check_realm(r)?;
                        ScopeKey::Realm(r)
                    }
                    Some(Value::Province(p)) => {
                        self.check_province(p)?;
                        ScopeKey::Province(p)
                    }
                    Some(Value::State(s)) => {
                        self.check_state(s)?;
                        ScopeKey::State(s)
                    }
                    _ => return Err(EvalError::MissingEntity("数値の持ち主".into())),
                };
                w.stat_value(crate::stats::StatId(i), key)
                    .map(Value::Fixed)
                    .ok_or_else(|| EvalError::MissingEntity("ロードが終わる前の数値 (stat)".into()))
            }
            FieldSrc::Var(i) => {
                let key = match (scope, owner) {
                    (ScopeKind::Global, _) => ScopeKey::Global,
                    (ScopeKind::Realm, Some(Value::Realm(r))) => {
                        self.check_realm(r)?;
                        ScopeKey::Realm(r)
                    }
                    (ScopeKind::Province, Some(Value::Province(p))) => {
                        self.check_province(p)?;
                        ScopeKey::Province(p)
                    }
                    (ScopeKind::State, Some(Value::State(s))) => {
                        self.check_state(s)?;
                        ScopeKey::State(s)
                    }
                    _ => return Err(EvalError::MissingEntity("変数の持ち主".into())),
                };
                w.variable_value(i, key)
                    .ok_or_else(|| EvalError::MissingEntity(format!("変数 #{i}")))
            }
        }
    }

    fn check_realm(&self, r: RealmId) -> Result<(), EvalError> {
        if self.world.realm(r).is_none() {
            return Err(EvalError::MissingEntity(format!("realm {}", r.0)));
        }
        Ok(())
    }

    fn check_province(&self, p: ProvinceId) -> Result<(), EvalError> {
        if self.world.province(p).is_none() {
            return Err(EvalError::MissingEntity(format!("province {}", p.0)));
        }
        Ok(())
    }

    fn check_state(&self, s: StateId) -> Result<(), EvalError> {
        if self.world.state(s).is_none() {
            return Err(EvalError::MissingEntity(format!("state {}", s.0)));
        }
        Ok(())
    }

    fn realm_counts(&self) -> Option<&RealmCounts> {
        self.counts.map(|c| c.get_or_init(|| RealmCounts::new(self.world)))
    }

    fn builtin(&mut self, b: Builtin, owner: Option<Value>) -> Result<Value, EvalError> {
        let w = self.world;
        let fx = |n: i64| Value::Fixed(Fixed::from_int(n));
        let realm = |owner: Option<Value>| -> Result<RealmId, EvalError> {
            match owner {
                Some(Value::Realm(r)) if w.realm(r).is_some() => Ok(r),
                Some(Value::Realm(r)) => Err(EvalError::MissingEntity(format!("realm {}", r.0))),
                _ => Err(EvalError::MissingEntity("realm".into())),
            }
        };
        let province = |owner: Option<Value>| -> Result<ProvinceId, EvalError> {
            match owner {
                Some(Value::Province(p)) if w.province(p).is_some() => Ok(p),
                Some(Value::Province(p)) => Err(EvalError::MissingEntity(format!("province {}", p.0))),
                _ => Err(EvalError::MissingEntity("province".into())),
            }
        };
        let state = |owner: Option<Value>| -> Result<StateId, EvalError> {
            match owner {
                Some(Value::State(s)) if w.state(s).is_some() => Ok(s),
                Some(Value::State(s)) => Err(EvalError::MissingEntity(format!("state {}", s.0))),
                _ => Err(EvalError::MissingEntity("state".into())),
            }
        };
        let unit = |owner: Option<Value>| -> Result<&crate::types::Unit, EvalError> {
            match owner {
                Some(Value::Unit(u)) => w
                    .unit(u)
                    .ok_or_else(|| EvalError::MissingEntity(format!("unit {}", u.0))),
                _ => Err(EvalError::MissingEntity("unit".into())),
            }
        };
        Ok(match b {
            Builtin::GlobalDay => fx(w.clock.day_index() as i64),
            Builtin::GlobalTick => fx(w.clock.tick as i64),
            Builtin::GlobalLandCount => fx(i64::from(w.land_province_count())),
            Builtin::RealmParent => Value::Realm(
                w.realm(realm(owner)?).and_then(|r| r.parent).unwrap_or(RealmId(0)),
            ),
            Builtin::RealmTop => Value::Realm(w.top_realm(realm(owner)?)),
            Builtin::RealmResourceMain => Value::Fixed(w.stockpile(realm(owner)?)),
            Builtin::RealmResource(k) => Value::Fixed(
                w.stockpile_of(realm(owner)?, crate::catalog::ResourceId(k)),
            ),
            Builtin::UnitAttack => Value::Fixed(w.catalog.unit_type(unit(owner)?.unit_type).attack),
            Builtin::UnitDefense => Value::Fixed(w.catalog.unit_type(unit(owner)?.unit_type).defense),
            Builtin::UnitMaxStrength => {
                Value::Fixed(w.catalog.unit_type(unit(owner)?.unit_type).max_strength)
            }
            Builtin::UnitSpeed => Value::Fixed(w.catalog.unit_type(unit(owner)?.unit_type).speed),
            Builtin::ProvinceDefenderBonus => {
                Value::Fixed(w.province_defender_bonus(province(owner)?))
            }
            Builtin::ProvinceHasTag(k) => {
                let p = province(owner)?;
                Value::Bool(
                    w.province_tags
                        .get(usize::from(p.0))
                        .is_some_and(|tags| tags.contains(&k)),
                )
            }
            Builtin::RealmHasModifier(k) => {
                Value::Bool(w.modifier_in_effect(k, ScopeKey::Realm(realm(owner)?)))
            }
            Builtin::RealmLandCount => {
                let r = realm(owner)?;
                match self.realm_counts() {
                    Some(c) => fx(i64::from(c.land.get(usize::from(r.0)).copied().unwrap_or(0))),
                    None => fx(w
                        .provinces
                        .iter()
                        .filter(|p| p.kind == ProvinceKind::Land && p.controller == Some(r))
                        .count() as i64),
                }
            }
            Builtin::StateVictoryPoints => {
                let st = match owner {
                    Some(Value::State(s)) => w
                        .state(s)
                        .ok_or_else(|| EvalError::MissingEntity(format!("state {}", s.0)))?,
                    _ => return Err(EvalError::MissingEntity("state".into())),
                };
                let total: u64 = st
                    .provinces
                    .iter()
                    .map(|&p| u64::from(w.province_victory_points(p)))
                    .sum();
                fx(total as i64)
            }
            Builtin::StateController => Value::Realm(w.state_controller(state(owner)?)),
            Builtin::StateHasModifier(k) => {
                Value::Bool(w.modifier_in_effect(k, ScopeKey::State(state(owner)?)))
            }
            Builtin::ProvinceHasModifier(k) => {
                Value::Bool(w.modifier_in_effect(k, ScopeKey::Province(province(owner)?)))
            }
            Builtin::StateBuilding(b) => {
                fx(i64::from(w.level_at(ScopeKey::State(state(owner)?), b)))
            }
            Builtin::ProvinceBuilding(b) => {
                fx(i64::from(w.level_at(ScopeKey::Province(province(owner)?), b)))
            }
            Builtin::ProvinceVictoryPoints => {
                fx(i64::from(w.province_victory_points(province(owner)?)))
            }
            Builtin::ProvinceIsTemporaryCapital => {
                Value::Bool(w.temporary_capital_of(province(owner)?).is_some())
            }
            Builtin::RealmHasTemporaryCapital => {
                Value::Bool(w.temporary_capital(realm(owner)?).is_some())
            }
            Builtin::RealmCapital => {
                Value::Province(w.capital(realm(owner)?).unwrap_or(ProvinceId(0)))
            }
            Builtin::RealmFreeLandCount => {
                let r = realm(owner)?;
                let busy: std::collections::BTreeSet<_> = w.battles().iter().map(|b| b.province).collect();
                fx(w
                    .provinces
                    .iter()
                    .filter(|p| {
                        p.id.0 != 0
                            && p.kind == ProvinceKind::Land
                            && p.controller == Some(r)
                            && !busy.contains(&p.id)
                    })
                    .count() as i64)
            }
            Builtin::RealmSideLandCount => {
                let side = w.top_realm(realm(owner)?);
                let tops = w.top_realm_table();
                fx(w
                    .provinces
                    .iter()
                    .filter(|p| {
                        p.kind == ProvinceKind::Land
                            && p.controller.is_some_and(|c| c.0 != 0 && World::top_of(&tops, c) == side)
                    })
                    .count() as i64)
            }
            Builtin::RealmStrength => {
                let r = realm(owner)?;
                Value::Fixed(match self.realm_counts() {
                    Some(c) => c.strength.get(usize::from(r.0)).copied().unwrap_or(Fixed::ZERO),
                    None => w.units().iter().filter(|u| u.owner == r).map(|u| u.strength).sum(),
                })
            }
            Builtin::RealmUnitCount => {
                let r = realm(owner)?;
                match self.realm_counts() {
                    Some(c) => fx(i64::from(c.units.get(usize::from(r.0)).copied().unwrap_or(0))),
                    None => fx(w.units().iter().filter(|u| u.owner == r).count() as i64),
                }
            }
            Builtin::RealmIsTop => {
                let r = realm(owner)?;
                Value::Bool(r.0 != 0 && w.top_realm(r) == r)
            }
            Builtin::RealmIsAi => Value::Bool(w.is_ai(realm(owner)?)),
            Builtin::RealmEliminated => Value::Bool(w.is_realm_eliminated(realm(owner)?)),
            Builtin::RealmAllyCount => {
                // 最上位でない Realm (属国) と無所属は 0。
                let r = realm(owner)?;
                let n = if r.0 != 0 && w.top_realm(r) == r { w.ally_count(r) } else { 0 };
                fx(n as i64)
            }
            Builtin::RealmCoalitionTarget => {
                Value::Realm(w.coalition_of(realm(owner)?).unwrap_or(RealmId(0)))
            }
            Builtin::RealmProjectDoneCount(k) => {
                fx(i64::from(w.project_done_count(realm(owner)?, usize::from(k))))
            }
            Builtin::RealmProjectActiveCount(k) => {
                fx(w.project_active_count(realm(owner)?, usize::from(k)) as i64)
            }
            Builtin::RealmWarCount => {
                let top = w.top_realm(realm(owner)?);
                fx(w.wars().iter().filter(|(a, b)| *a == top || *b == top).count() as i64)
            }
            Builtin::ProvinceController => Value::Realm(
                w.province(province(owner)?)
                    .and_then(|p| p.controller)
                    .unwrap_or(RealmId(0)),
            ),
            Builtin::ProvinceOwner => Value::Realm(w.province_owner(province(owner)?)),
            Builtin::ProvinceState => Value::State(
                w.province(province(owner)?)
                    .and_then(|p| p.state_id)
                    .unwrap_or(StateId(0)),
            ),
            Builtin::ProvinceIsLand => Value::Bool(
                w.province(province(owner)?).is_some_and(|p| p.kind == ProvinceKind::Land),
            ),
            Builtin::ProvinceUnitCount => fx(w.units_at(province(owner)?).count() as i64),
            Builtin::StateOwner => match owner {
                Some(Value::State(s)) if w.state(s).is_some() => Value::Realm(w.state_owner(s)),
                Some(Value::State(s)) => return Err(EvalError::MissingEntity(format!("state {}", s.0))),
                _ => return Err(EvalError::MissingEntity("state".into())),
            },
            Builtin::UnitOwner => Value::Realm(unit(owner)?.owner),
            Builtin::UnitLocation => Value::Province(unit(owner)?.location),
            Builtin::UnitStrength => Value::Fixed(unit(owner)?.strength),
            Builtin::UnitIsMoving => Value::Bool(unit(owner)?.movement.is_some()),
            Builtin::UnitInBattle => {
                let u = unit(owner)?;
                Value::Bool(w.battles().iter().any(|b| b.attackers.contains(&u.id) || b.defenders.contains(&u.id)))
            }
        })
    }
}
