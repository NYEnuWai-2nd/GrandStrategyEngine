//! `data/variables.json` (任意) の読み込みと静的検証。
//!
//! ```json
//! {
//!   "tokens": ["peace", "war"],
//!   "variables": [
//!     { "name": "realm.morale", "type": "fixed", "default": 1, "min": 0, "max": 2 },
//!     { "name": "realm.stance", "type": "token", "default": "peace", "access": "readonly" }
//!   ],
//!   "formulas": [
//!     { "name": "realm.power", "type": "fixed", "expr": "realm.strength * realm.morale" }
//!   ],
//!   "initial": [
//!     { "variable": "realm.stance", "target": "EJP", "value": "'war'" }
//!   ],
//!   "max_steps": 200000
//! }
//! ```
//!
//! 誤りはまとめて報告する (1 つ目で止めない)。`gsg-cli validate` も同じ検証を通る。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Deserialize;

use super::compile::{Compiler, Expr, StaticRef};
use super::eval::evaluate;
use super::{
    Access, Bindings, DailyChange, FieldSrc, Formula, InitialAssign, Script, ScopeKey, ScopeKind, TokenId, Value,
    ValueType, VarDecl, BUILTINS, RESERVED_ROOTS,
};
use crate::fixed::Fixed;
use crate::types::{ProvinceId, RealmId, StateId};
use crate::world::World;

pub const VARIABLES_FILE: &str = "data/variables.json";

/// M7d-2: `buildings.json` があるときだけ予約する名前空間の先頭 (`state.building.<id>` など)。
const BUILDING_ROOT: &str = "building";

/// 予約語 (名前の一部に使えない)。
const KEYWORDS: &[&str] = &[
    "and", "or", "not", "true", "false", "none", "this", "acc", "global", "realm", "province",
    "state", "unit", "realms", "provinces", "states", "units",
];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VariablesFile {
    #[serde(default)]
    pub tokens: Vec<String>,
    #[serde(default)]
    pub variables: Vec<VarDef>,
    #[serde(default)]
    pub formulas: Vec<FormulaDef>,
    #[serde(default)]
    pub initial: Vec<InitialDef>,
    #[serde(default)]
    pub max_steps: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VarDef {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ValueType,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub min: Option<Fixed>,
    #[serde(default)]
    pub max: Option<Fixed>,
    #[serde(default)]
    pub access: Access,
    /// M7c-2: 1 日の変化 (fixed の式。日次処理の最初に足して `min`・`max` で止める)。
    #[serde(default)]
    pub daily: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormulaDef {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ValueType,
    pub expr: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialDef {
    pub variable: String,
    /// realm スコープはタグ、province・state スコープは ID、global は省略。
    #[serde(default)]
    pub target: Option<serde_json::Value>,
    /// 値の式 (Token なら `"'war'"`、陣営なら `"@EJP"`)。
    pub value: String,
}

/// 名前 (`realm.morale`) を検証して (スコープ, フィールド名) にする。
fn split_name(name: &str, allow_unit: bool) -> Result<(ScopeKind, String), String> {
    let Some((scope, field)) = name.split_once('.') else {
        return Err(format!("`{name}`: 名前は「スコープ.フィールド」の形です (例: realm.morale)"));
    };
    let Some(kind) = ScopeKind::from_name(scope) else {
        return Err(format!(
            "`{name}`: スコープ `{scope}` はありません (global・realm・province・state{})",
            if allow_unit { "・unit" } else { "" }
        ));
    };
    if kind == ScopeKind::Unit && !allow_unit {
        return Err(format!(
            "`{name}`: unit スコープのカスタム変数はまだ使えません (ユニットは消えるので式で定義する値を使う)"
        ));
    }
    let segs: Vec<&str> = field.split('.').collect();
    for seg in &segs {
        let ok = !seg.is_empty()
            && seg.bytes().next().is_some_and(|c| c.is_ascii_lowercase() || c == b'_')
            && seg.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        if !ok {
            return Err(format!(
                "`{name}`: `{seg}` は名前に使えません (英小文字・数字・`_`、先頭は数字以外)"
            ));
        }
        if KEYWORDS.contains(seg) {
            return Err(format!("`{name}`: `{seg}` は予約語です"));
        }
    }
    if RESERVED_ROOTS.contains(&segs[0]) {
        return Err(format!(
            "`{name}`: `{}.*` は資源・ユニット種別・地形・州タグ・修正値・数値・プロジェクトの定義のために予約されています",
            segs[0]
        ));
    }
    if BUILTINS
        .iter()
        .any(|(s, n, _, _)| *s == kind && n.split('.').next() == Some(segs[0]))
    {
        return Err(format!("`{name}`: 組み込みの状態 `{scope}.{}` と同じ名前です", segs[0]));
    }
    Ok((kind, field.to_string()))
}

fn json_kind(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "真偽値",
        serde_json::Value::Number(_) => "数値",
        serde_json::Value::String(_) => "文字列",
        serde_json::Value::Array(_) => "配列",
        serde_json::Value::Object(_) => "オブジェクト",
    }
}

fn default_value(
    def: &VarDef,
    tokens: &[String],
    tag: &dyn Fn(&str) -> Option<RealmId>,
) -> Result<Value, String> {
    let name = &def.name;
    let Some(json) = &def.default else {
        if def.ty == ValueType::Token && tokens.is_empty() {
            return Err(format!("`{name}`: token 型の変数には tokens の宣言が要ります"));
        }
        return Ok(Value::zero(def.ty));
    };
    let bad = || {
        format!(
            "`{name}`: default に {} は使えません ({} 型)",
            json_kind(json),
            def.ty
        )
    };
    Ok(match def.ty {
        ValueType::Fixed => {
            let f: Fixed = serde_json::from_value(json.clone()).map_err(|_| bad())?;
            Value::Fixed(f)
        }
        ValueType::Bool => Value::Bool(json.as_bool().ok_or_else(bad)?),
        ValueType::Token => {
            let s = json.as_str().ok_or_else(bad)?;
            let i = tokens
                .iter()
                .position(|t| t == s)
                .ok_or_else(|| format!("`{name}`: default の Token `{s}` は tokens にありません"))?;
            Value::Token(TokenId(i as u32))
        }
        ValueType::Realm => match json {
            serde_json::Value::Null => Value::Realm(RealmId(0)),
            serde_json::Value::String(s) => Value::Realm(
                tag(s)
                    .filter(|r| r.0 != 0)
                    .ok_or_else(|| format!("`{name}`: default の陣営 `{s}` はありません"))?,
            ),
            _ => return Err(bad()),
        },
        _ => {
            return Err(format!(
                "`{name}`: カスタム変数の型は fixed・bool・token・realm のどれかです"
            ))
        }
    })
}

/// 範囲 (`min`・`max`) の検査。
pub(crate) fn check_range(decl: &VarDecl, v: Value) -> Result<(), String> {
    if let Value::Fixed(x) = v {
        if decl.min.is_some_and(|m| x < m) || decl.max.is_some_and(|m| x > m) {
            return Err(format!(
                "`{}` の値 {x} が範囲 [{}, {}] の外です",
                decl.name,
                decl.min.map_or("-".to_string(), |m| m.to_string()),
                decl.max.map_or("-".to_string(), |m| m.to_string()),
            ));
        }
    }
    Ok(())
}

/// コマンド・セーブの「持ち主の ID」を検証して [`ScopeKey`] にする。
pub(crate) fn scope_key(world: &World, scope: ScopeKind, target: Option<u32>) -> Result<ScopeKey, String> {
    let need = |what: &str| format!("{} スコープの変数には {what} の ID が要ります", scope.name());
    let id16 = |id: u32| u16::try_from(id).ok().filter(|v| *v != 0);
    match scope {
        ScopeKind::Global => match target {
            None => Ok(ScopeKey::Global),
            Some(_) => Err("global スコープの変数に持ち主の ID は要りません".to_string()),
        },
        ScopeKind::Realm => {
            let id = target.ok_or_else(|| need("陣営"))?;
            let r = id16(id).map(RealmId).filter(|r| world.realm(*r).is_some());
            r.map(ScopeKey::Realm).ok_or_else(|| format!("陣営 {id} はありません"))
        }
        ScopeKind::Province => {
            let id = target.ok_or_else(|| need("プロヴィンス"))?;
            let p = id16(id).map(ProvinceId).filter(|p| world.province(*p).is_some());
            p.map(ScopeKey::Province).ok_or_else(|| format!("プロヴィンス {id} はありません"))
        }
        ScopeKind::State => {
            let id = target.ok_or_else(|| need("ステート"))?;
            let s = id16(id).map(StateId).filter(|s| world.state(*s).is_some());
            s.map(ScopeKey::State).ok_or_else(|| format!("ステート {id} はありません"))
        }
        ScopeKind::Unit => Err("unit スコープのカスタム変数はありません".to_string()),
    }
}

/// `initial` の `target` (JSON) を持ち主の ID にする。
fn initial_target(world: &World, scope: ScopeKind, t: &Option<serde_json::Value>) -> Result<ScopeKey, String> {
    let id = match (scope, t) {
        (_, None) | (_, Some(serde_json::Value::Null)) => None,
        (ScopeKind::Realm, Some(serde_json::Value::String(tag))) => {
            let r = world
                .realm_by_tag(tag)
                .filter(|r| r.0 != 0)
                .ok_or_else(|| format!("陣営 `{tag}` はありません"))?;
            Some(u32::from(r.0))
        }
        (_, Some(v)) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("target に {} は使えません", json_kind(v)))?,
        ),
    };
    scope_key(world, scope, id)
}

/// `variables.json` を検証して [`Script`] を作り、`world` に入れる (初期値も変数ストアに入れる)。
/// 誤りがあれば、すべての誤りを返す (World は呼び出し側で捨てる)。
///
/// 初期値のうち、数値 (`stat`) か条件つきの修正値 (`has_modifier`) を読むものは、まだ値が無いので評価せずに返す。
/// 呼び出し側が、修正値の式を型付けした後に [`install_deferred`] へ渡す。
pub(crate) fn install(world: &mut World, file: VariablesFile) -> Result<Vec<DeferredInitial>, Vec<String>> {
    let mut errors = Vec::new();
    let tag_table = world.tag_to_realm.clone();
    let tag = move |t: &str| tag_table.get(&t.to_ascii_uppercase()).copied();

    // ---- tokens (UTF-8 バイト順に採番) ----
    let mut tokens = file.tokens.clone();
    for t in &tokens {
        if t.is_empty() || t.contains('\'') || t.chars().any(char::is_control) {
            errors.push(format!("Token `{t}` は使えません (空・`'`・制御文字は不可)"));
        }
    }
    tokens.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    for w in tokens.windows(2) {
        if w[0] == w[1] {
            errors.push(format!("Token `{}` が重複しています", w[0]));
        }
    }
    tokens.dedup();

    let mut script = Script {
        present: true,
        tokens: tokens.clone(),
        limits: super::EvalLimits {
            max_steps: file.max_steps.unwrap_or(super::DEFAULT_MAX_STEPS),
        },
        resource_ids: world.script.resource_ids.clone(),
        // M5a: ローダーが先に写した州タグ・修正値の名前も引き継ぐ (`province.tag.<tag>` / `realm.has_modifier.<id>`)。
        tag_ids: world.script.tag_ids.clone(),
        modifier_ids: world.script.modifier_ids.clone(),
        // M7c-2: 修正値のスコープと、宣言された数値の名前も同じ。
        modifier_scopes: world.script.modifier_scopes.clone(),
        stat_ids: world.script.stat_ids.clone(),
        // M7d-1: プロジェクトの id も同じ。
        project_ids: world.script.project_ids.clone(),
        // M7d-2: 施設のスコープと id も同じ。
        building_ids: world.script.building_ids.clone(),
        ..Script::default()
    };
    if script.limits.max_steps == 0 {
        errors.push("max_steps は 1 以上です".to_string());
    }

    let buildings_present = world.buildings.present;
    let split_name = move |name: &str, allow_unit: bool| {
        let (scope, field) = split_name(name, allow_unit)?;
        if buildings_present && field.split('.').next() == Some(BUILDING_ROOT) {
            return Err(format!("`{name}`: `{BUILDING_ROOT}.*` は施設のレベルのために予約されています"));
        }
        Ok((scope, field))
    };

    // ---- variables ----
    let mut names: BTreeSet<(ScopeKind, String)> = BTreeSet::new();
    let mut daily: Vec<(u32, String)> = Vec::new();
    for def in &file.variables {
        let (scope, field) = match split_name(&def.name, false) {
            Ok(x) => x,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if !names.insert((scope, field.clone())) {
            errors.push(format!("`{}` が重複しています", def.name));
            continue;
        }
        if (def.min.is_some() || def.max.is_some()) && def.ty != ValueType::Fixed {
            errors.push(format!("`{}`: min・max は fixed 型だけに使えます", def.name));
        }
        if let (Some(lo), Some(hi)) = (def.min, def.max) {
            if lo > hi {
                errors.push(format!("`{}`: min {lo} が max {hi} より大きいです", def.name));
            }
        }
        let default = match default_value(def, &tokens, &tag) {
            Ok(v) => v,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        let decl = VarDecl {
            name: def.name.clone(),
            scope,
            field: field.clone(),
            ty: def.ty,
            default,
            min: def.min,
            max: def.max,
            access: def.access,
        };
        if let Err(e) = check_range(&decl, default) {
            errors.push(format!("default: {e}"));
        }
        let index = script.vars.len() as u32;
        if let Some(src) = &def.daily {
            if def.ty == ValueType::Fixed {
                daily.push((index, src.clone()));
            } else {
                errors.push(format!("`{}`: daily は fixed 型だけに使えます", def.name));
            }
        }
        script.custom.insert((scope, field), FieldSrc::Var(index));
        script.vars.push(decl);
    }

    // ---- formulas (型は宣言から。本体は全部の名前が揃ってから型付けする) ----
    let mut pending = Vec::new();
    for def in &file.formulas {
        let (scope, field) = match split_name(&def.name, true) {
            Ok(x) => x,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if !names.insert((scope, field.clone())) {
            errors.push(format!("`{}` が重複しています", def.name));
            continue;
        }
        let index = script.formulas.len() as u32;
        script.custom.insert((scope, field.clone()), FieldSrc::Formula(index));
        script.formulas.push(Formula {
            name: def.name.clone(),
            scope,
            field,
            ty: def.ty,
            source: def.expr.clone(),
            expr: super::Expr::Const(Value::zero(def.ty)),
        });
        pending.push(index);
    }
    let mut compiled = Vec::new();
    let mut changes = Vec::new();
    {
        let c = Compiler {
            script: &script,
            tag: &tag,
        };
        for (var, source) in daily {
            let decl = &script.vars[var as usize];
            match c.compile_for_scope(&source, decl.scope) {
                Ok(expr) if expr.ty() == ValueType::Fixed => {
                    changes.push(DailyChange { var, source, expr });
                }
                Ok(e) => errors.push(format!(
                    "`{}`: daily には fixed 型の式が要りますが、{} 型です",
                    decl.name,
                    e.ty()
                )),
                Err(e) => errors.push(format!("`{}`: daily: {e}", decl.name)),
            }
        }
        for &i in &pending {
            let f = &script.formulas[i as usize];
            match c.compile_for_scope(&f.source, f.scope) {
                Ok(e) if e.ty() != f.ty => errors.push(format!(
                    "`{}`: 宣言は {} 型ですが、式は {} 型です",
                    f.name,
                    f.ty,
                    e.ty()
                )),
                Ok(e) => compiled.push((i, e)),
                Err(e) => errors.push(format!("`{}`: {e}", f.name)),
            }
        }
    }
    script.daily = changes;
    for (i, e) in compiled {
        script.formulas[i as usize].expr = e;
    }
    if let Some(cycle) = find_cycle(&script) {
        errors.push(format!("式で定義する値が循環しています: {cycle}"));
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // ---- initial (他の値がそろった World で評価する) ----
    world.script = Arc::new(script);
    world.variables.clear();
    let mut initial = Vec::new();
    let mut deferred = Vec::new();
    let mut seen = BTreeMap::new();
    for def in &file.initial {
        let script = Arc::clone(&world.script);
        let Some(var) = script.variable_index(&def.variable) else {
            let readonly = def
                .variable
                .split_once('.')
                .and_then(|(s, f)| Some((ScopeKind::from_name(s)?, f)))
                .is_some_and(|(s, f)| script.field(s, f).is_some());
            errors.push(if readonly {
                format!(
                    "initial: `{}` は組み込みの状態か式で定義する値 (readonly) なので代入できません",
                    def.variable
                )
            } else {
                format!("initial: 変数 `{}` は宣言されていません", def.variable)
            });
            continue;
        };
        let decl = &script.vars[var as usize];
        let key = match initial_target(world, decl.scope, &def.target) {
            Ok(k) => k,
            Err(e) => {
                errors.push(format!("initial `{}`: {e}", def.variable));
                continue;
            }
        };
        if seen.insert((var, key), ()).is_some() {
            errors.push(format!("initial `{}`: 同じ持ち主への代入が重複しています", def.variable));
            continue;
        }
        let bindings = Bindings::for_key(key);
        let c = Compiler {
            script: &script,
            tag: &tag,
        };
        let expr = match c.compile_with(&def.value, bindings) {
            Ok(e) => e,
            Err(e) => {
                errors.push(format!("initial `{}`: {e}", def.variable));
                continue;
            }
        };
        if expr.ty() != decl.ty {
            errors.push(format!(
                "initial `{}`: 変数は {} 型ですが、値は {} 型です",
                def.variable,
                decl.ty,
                expr.ty()
            ));
            continue;
        }
        let d = DeferredInitial { var, key, expr, source: def.value.clone() };
        if reads(world, &d.expr).0 {
            deferred.push(d);
            continue;
        }
        match d.assign(world) {
            Ok(a) => initial.push(a),
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    initial.sort_by_key(|a| (a.var, a.target));
    Arc::make_mut(&mut world.script).initial = initial;
    world.init_variables();
    Ok(deferred)
}

/// 型付けまで済んだ初期値 1 件。
pub(crate) struct DeferredInitial {
    var: u32,
    key: ScopeKey,
    expr: Expr,
    source: String,
}

impl DeferredInitial {
    fn assign(self, world: &World) -> Result<InitialAssign, String> {
        let decl = &world.script.vars[self.var as usize];
        let value = evaluate(world, &self.expr, Bindings::for_key(self.key))
            .map_err(|e| format!("initial `{}`: {e}", decl.name))?;
        check_range(decl, value).map_err(|e| format!("initial: {e}"))?;
        Ok(InitialAssign {
            var: self.var,
            target: self.key,
            value,
            source: self.source,
        })
    }
}

/// 式が読むもの: (数値か条件つきの修正値を読むか, 自分で読む変数, 数値と修正値の式を通して読む変数)。
/// `formulas` の中も見る。修正値の式は、型付けの後 (`stats::link`) でなければ分からない。
fn reads(world: &World, expr: &Expr) -> (bool, BTreeSet<u32>, BTreeSet<u32>) {
    let mods = &world.modifiers;
    let (mut direct, mut through) = (BTreeSet::new(), BTreeSet::new());
    let mut evaluated = false;
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    expr.static_refs(&mut found);
    let mut queue: Vec<(StaticRef, bool)> = found.into_iter().map(|r| (r, false)).collect();
    while let Some((r, inside)) = queue.pop() {
        if !seen.insert((r, inside)) {
            continue;
        }
        let mut next = Vec::new();
        let mut enters = inside;
        match r {
            StaticRef::Var(v) => {
                if inside { &mut through } else { &mut direct }.insert(v);
            }
            // M7d-2: 施設の開始時のレベルは、初期値より先に決まっている。
            StaticRef::Building(_) => {}
            StaticRef::Formula(i) => world.script.formulas[i as usize].expr.static_refs(&mut next),
            StaticRef::Stat(s) => {
                (evaluated, enters) = (true, true);
                if let Some(e) = mods.stats.get(usize::from(s)).and_then(|s| s.base_expr.as_ref()) {
                    e.static_refs(&mut next);
                }
                // 付け外しする修正値も、強さの式が変数を読む。
                let users = mods.users(crate::modifiers::ModifierKind::Stat(crate::stats::StatId(s)));
                for md in users.iter().filter_map(|&m| mods.get(m)) {
                    md.expressions().for_each(|e| e.static_refs(&mut next));
                }
            }
            StaticRef::Modifier(m) => {
                if let Some(md) = mods.get(m).filter(|md| md.when.is_some()) {
                    (evaluated, enters) = (true, true);
                    md.expressions().for_each(|e| e.static_refs(&mut next));
                }
            }
        }
        queue.extend(next.into_iter().map(|r| (r, enters)));
    }
    (evaluated, direct, through)
}

/// 数値を読む初期値を入れる。ほかの初期値を入れた状態で数値を評価し、その値から決める。
///
/// 読む数値が、まだ決まっていない初期値の変数を使うなら、その変数を先に決める。書いた順番で結果は変わらない。
/// 互いに読み合っていて順番が決まらなければエラー。
pub(crate) fn install_deferred(world: &mut World, deferred: Vec<DeferredInitial>) -> Result<(), Vec<String>> {
    let mut left: Vec<(DeferredInitial, BTreeSet<u32>)> = deferred
        .into_iter()
        .map(|d| {
            let (_, mut direct, mut needs) = reads(world, &d.expr);
            // 自分の変数を直に読むと、今までどおり既定値になる。
            direct.remove(&d.var);
            needs.append(&mut direct);
            (d, needs)
        })
        .collect();
    while !left.is_empty() {
        let open: BTreeSet<u32> = left.iter().map(|(d, _)| d.var).collect();
        let (ready, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|(_, needs)| needs.is_disjoint(&open));
        if ready.is_empty() {
            let names: Vec<_> = open.iter().map(|&v| format!("`{}`", world.script.vars[v as usize].name)).collect();
            return Err(vec![format!(
                "initial: 数値を通して互いの初期値を読んでいるので、決める順番がありません: {}",
                names.join("・")
            )]);
        }
        left = rest;
        // この評価は途中のものなので、失敗は残さない (残る失敗は、ロードの最後の評価が知らせる)。
        let diagnostics = world.diagnostics.clone();
        world.evaluate_held(&mut Vec::new());
        world.diagnostics = diagnostics;
        let mut errors = Vec::new();
        let mut assigned = Vec::new();
        for (d, _) in ready {
            match d.assign(world) {
                Ok(a) => assigned.push(a),
                Err(e) => errors.push(e),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let initial = &mut Arc::make_mut(&mut world.script).initial;
        initial.append(&mut assigned);
        initial.sort_by_key(|a| (a.var, a.target));
        world.init_variables();
    }
    Ok(())
}

/// 式で定義する値の循環を探す (見つかれば `a -> b -> a` の形で返す)。
fn find_cycle(script: &Script) -> Option<String> {
    let n = script.formulas.len();
    let edges: Vec<Vec<u32>> = script
        .formulas
        .iter()
        .map(|f| {
            let mut v = Vec::new();
            f.expr.static_refs(&mut v);
            v.into_iter()
                .filter_map(|r| match r {
                    StaticRef::Formula(i) => Some(i),
                    // 数値と修正値を通る循環は、それらの式を型付けした後に調べる (`modifiers::link`)。
                    StaticRef::Stat(_) | StaticRef::Modifier(_) | StaticRef::Building(_) | StaticRef::Var(_) => None,
                })
                .collect()
        })
        .collect();
    // 0 = 未訪問, 1 = 訪問中, 2 = 完了
    let mut mark = vec![0u8; n];
    let mut stack = Vec::new();
    fn dfs(i: usize, edges: &[Vec<u32>], mark: &mut [u8], stack: &mut Vec<usize>) -> Option<Vec<usize>> {
        mark[i] = 1;
        stack.push(i);
        for &j in &edges[i] {
            let j = j as usize;
            if mark[j] == 1 {
                let start = stack.iter().position(|&x| x == j).unwrap_or(0);
                let mut cyc = stack[start..].to_vec();
                cyc.push(j);
                return Some(cyc);
            }
            if mark[j] == 0 {
                if let Some(c) = dfs(j, edges, mark, stack) {
                    return Some(c);
                }
            }
        }
        stack.pop();
        mark[i] = 2;
        None
    }
    for i in 0..n {
        if mark[i] == 0 {
            if let Some(c) = dfs(i, &edges, &mut mark, &mut stack) {
                return Some(
                    c.iter()
                        .map(|&k| script.formulas[k].name.as_str())
                        .collect::<Vec<_>>()
                        .join(" -> "),
                );
            }
        }
    }
    None
}
