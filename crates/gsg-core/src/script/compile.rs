//! 構文木 ([`Syn`]) を型付きの式 ([`Expr`]) にする。名前の解決と型の検査はすべてここで行い、
//! 評価 (`eval.rs`) では型の誤りが起きないようにする。

use super::parser::{parse, BinOp, Syn, UnOp};
use super::{Bindings, Builtin, FieldInfo, FieldSrc, Script, ScopeKind, ScriptError, Value, ValueType};
use crate::types::RealmId;
use crate::world::World;

/// 集合 (集計関数の第 1 引数)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Coll {
    Realms,
    Provinces,
    States,
    Units,
}

impl Coll {
    fn from_name(s: &str) -> Option<Coll> {
        Some(match s {
            "realms" => Coll::Realms,
            "provinces" => Coll::Provinces,
            "states" => Coll::States,
            "units" => Coll::Units,
            _ => return None,
        })
    }

    pub(crate) fn scope(self) -> ScopeKind {
        match self {
            Coll::Realms => ScopeKind::Realm,
            Coll::Provinces => ScopeKind::Province,
            Coll::States => ScopeKind::State,
            Coll::Units => ScopeKind::Unit,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum AggKind {
    Sum,
    Count,
    Any,
    All,
    Reduce,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Func {
    Min,
    Max,
    Abs,
    Clamp,
    Sqrt,
    Floor,
    Ceil,
    AtWar,
    SameSide,
    /// M6: `allied_with(a, b)` (同盟しているか。最上位に射影)。
    AlliedWith,
    /// M6: `in_coalition(a, target)` (`a` が `target` への包囲網に加わっているか。最上位に射影)。
    InCoalition,
}

/// 束縛名 (式の中で値を持つ名前)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Bound {
    Scope(ScopeKind),
    /// 評価を始めたときの実体 (式で定義する値なら、その持ち主)。
    This,
    /// `reduce` の途中の結果。
    Acc,
    /// M7c-1: 効果の列を始めた陣営。
    Root,
    /// M7c-1: 戦争・講和の相手。
    Other,
}

/// 式が読む、ほかの式から決まる値 ([`Expr::static_refs`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StaticRef {
    /// 式で定義する値 (`formulas`)。
    Formula(u32),
    /// M7c-2: シナリオが宣言した数値 (`stats`)。
    Stat(u16),
    /// M7c-2: 修正値が付いているか (`has_modifier`)。`when` を持つ修正値だけが、式から決まる。
    Modifier(u16),
    /// M7d-2: 施設のレベル (`building`)。
    Building(u16),
    /// カスタム変数。式からは決まらない (初期値を決める順序だけに使う)。
    Var(u32),
}

/// 型付きの式。
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Const(Value),
    Bound(Bound, ValueType),
    /// `base` (実体。`Global` のときは `None`) のフィールドを読む。
    Field {
        base: Option<Box<Expr>>,
        scope: ScopeKind,
        src: FieldSrc,
        ty: ValueType,
    },
    Unary(UnOp, Box<Expr>, ValueType),
    Binary(BinOp, Box<Expr>, Box<Expr>, ValueType),
    If(Box<Expr>, Box<Expr>, Box<Expr>, ValueType),
    Call(Func, Vec<Expr>, ValueType),
    Agg {
        kind: AggKind,
        coll: Coll,
        init: Option<Box<Expr>>,
        body: Box<Expr>,
        ty: ValueType,
    },
}

impl Expr {
    pub(crate) fn ty(&self) -> ValueType {
        match self {
            Expr::Const(v) => v.ty(),
            Expr::Bound(_, t)
            | Expr::Field { ty: t, .. }
            | Expr::Unary(_, _, t)
            | Expr::Binary(_, _, _, t)
            | Expr::If(_, _, _, t)
            | Expr::Call(_, _, t)
            | Expr::Agg { ty: t, .. } => *t,
        }
    }

    /// この式が直接読む、ほかの式から決まる値 (循環の検出と評価の順序用)。
    pub(crate) fn static_refs(&self, out: &mut Vec<StaticRef>) {
        match self {
            Expr::Const(_) | Expr::Bound(..) => {}
            Expr::Field { base, src, .. } => {
                match src {
                    FieldSrc::Formula(i) => out.push(StaticRef::Formula(*i)),
                    FieldSrc::Stat(s) => out.push(StaticRef::Stat(*s)),
                    FieldSrc::Builtin(
                        Builtin::RealmHasModifier(m)
                        | Builtin::StateHasModifier(m)
                        | Builtin::ProvinceHasModifier(m),
                    ) => out.push(StaticRef::Modifier(*m)),
                    FieldSrc::Builtin(Builtin::StateBuilding(b) | Builtin::ProvinceBuilding(b)) => {
                        out.push(StaticRef::Building(*b));
                    }
                    FieldSrc::Var(i) => out.push(StaticRef::Var(*i)),
                    FieldSrc::Builtin(_) => {}
                }
                if let Some(b) = base {
                    b.static_refs(out);
                }
            }
            Expr::Unary(_, a, _) => a.static_refs(out),
            Expr::Binary(_, a, b, _) => {
                a.static_refs(out);
                b.static_refs(out);
            }
            Expr::If(c, a, b, _) => {
                c.static_refs(out);
                a.static_refs(out);
                b.static_refs(out);
            }
            Expr::Call(_, args, _) => args.iter().for_each(|a| a.static_refs(out)),
            Expr::Agg { init, body, .. } => {
                if let Some(i) = init {
                    i.static_refs(out);
                }
                body.static_refs(out);
            }
        }
    }

    /// この式が直接読む、宣言された数値 (M7c-2) と、その持ち主を表す式 (読む順)。
    /// 集計の中は持ち主が 1 つに決まらないので含めない。
    pub(crate) fn stat_reads<'a>(&'a self, out: &mut Vec<(u16, &'a Expr)>) {
        match self {
            Expr::Const(_) | Expr::Bound(..) => {}
            Expr::Field { base, src, .. } => {
                if let Some(b) = base {
                    b.stat_reads(out);
                    if let FieldSrc::Stat(s) = src {
                        out.push((*s, b));
                    }
                }
            }
            Expr::Unary(_, a, _) => a.stat_reads(out),
            Expr::Binary(_, a, b, _) => {
                a.stat_reads(out);
                b.stat_reads(out);
            }
            Expr::If(c, a, b, _) => {
                c.stat_reads(out);
                a.stat_reads(out);
                b.stat_reads(out);
            }
            Expr::Call(_, args, _) => args.iter().for_each(|a| a.stat_reads(out)),
            Expr::Agg { init, .. } => {
                if let Some(i) = init {
                    i.stat_reads(out);
                }
            }
        }
    }
}

/// 型付けの文脈。
#[derive(Clone)]
struct Ctx {
    /// 束縛されているスコープ (`realm` など)。
    bound: [bool; 5],
    /// `this` の型 (評価の起点。無ければ `this` は使えない)。
    this: Option<ValueType>,
    /// `reduce` の中なら `acc` の型。
    acc: Option<ValueType>,
    /// M7c-1: `root` を使えるか。
    root: bool,
    /// M7c-1: `other` を使えるか。
    other: bool,
}

impl Ctx {
    fn is_bound(&self, s: ScopeKind) -> bool {
        self.bound[s as usize]
    }
}

/// 名前の引き先 (式で定義する値の型付けの途中では、まだ型が決まっていないものもある)。
pub(crate) struct Compiler<'a> {
    pub script: &'a Script,
    pub tag: &'a dyn Fn(&str) -> Option<RealmId>,
}

impl Compiler<'_> {
    /// `scope` の実体 1 つを束縛した文脈で `src` を型付けする (`Global` なら束縛なし)。
    pub(crate) fn compile_for_scope(&self, src: &str, scope: ScopeKind) -> Result<Expr, String> {
        let mut ctx = Ctx {
            bound: [false; 5],
            this: None,
            acc: None,
            root: false,
            other: false,
        };
        if scope != ScopeKind::Global {
            ctx.bound[scope as usize] = true;
            ctx.this = Some(scope_type(scope));
        }
        let syn = parse(src)?;
        self.expr(&syn, &ctx)
    }

    /// 与えられた束縛で `src` を型付けする (コンソール・コマンド用)。
    pub(crate) fn compile_with(&self, src: &str, b: Bindings) -> Result<Expr, String> {
        let mut ctx = Ctx {
            bound: [false; 5],
            this: None,
            acc: None,
            root: b.root.is_some(),
            other: b.other.is_some(),
        };
        // `this` は最も具体的な束縛 (unit → province → state → realm)。
        for (set, scope) in [
            (b.realm.is_some(), ScopeKind::Realm),
            (b.state.is_some(), ScopeKind::State),
            (b.province.is_some(), ScopeKind::Province),
            (b.unit.is_some(), ScopeKind::Unit),
        ] {
            if set {
                ctx.bound[scope as usize] = true;
                ctx.this = Some(scope_type(scope));
            }
        }
        let syn = parse(src)?;
        self.expr(&syn, &ctx)
    }

    fn expr(&self, syn: &Syn, ctx: &Ctx) -> Result<Expr, String> {
        match syn {
            Syn::Num(n) => Ok(Expr::Const(Value::Fixed(*n))),
            Syn::Bool(b) => Ok(Expr::Const(Value::Bool(*b))),
            Syn::NoneLit => Ok(Expr::Const(Value::Realm(RealmId(0)))),
            Syn::Token(name) => match self.script.token_id(name) {
                Some(id) => Ok(Expr::Const(Value::Token(id))),
                None => Err(format!("Token `'{name}'` は tokens で宣言されていません")),
            },
            Syn::RealmTag(tag) => match (self.tag)(tag) {
                Some(id) if id.0 != 0 => Ok(Expr::Const(Value::Realm(id))),
                _ => Err(format!("陣営 `@{tag}` は realms.json にありません")),
            },
            Syn::Path(path) => self.path(path, ctx),
            Syn::Unary(op, a) => {
                let a = self.expr(a, ctx)?;
                let want = match op {
                    UnOp::Neg => ValueType::Fixed,
                    UnOp::Not => ValueType::Bool,
                };
                expect(&a, want, if *op == UnOp::Neg { "`-`" } else { "`not`" })?;
                Ok(Expr::Unary(*op, Box::new(a), want))
            }
            Syn::Binary(op, a, b) => {
                let a = self.expr(a, ctx)?;
                let b = self.expr(b, ctx)?;
                let ty = binary_type(*op, a.ty(), b.ty())?;
                Ok(Expr::Binary(*op, Box::new(a), Box::new(b), ty))
            }
            Syn::Call(name, args) => self.call(name, args, ctx),
        }
    }

    fn path(&self, path: &[String], ctx: &Ctx) -> Result<Expr, String> {
        let head = path[0].as_str();
        let (mut cur, mut scope): (Option<Expr>, Option<ScopeKind>) = match head {
            "global" => (None, Some(ScopeKind::Global)),
            _ if head.starts_with('@') => match (self.tag)(&head[1..]) {
                Some(id) if id.0 != 0 => (Some(Expr::Const(Value::Realm(id))), Some(ScopeKind::Realm)),
                _ => return Err(format!("陣営 `{head}` は realms.json にありません")),
            },
            "this" => match ctx.this {
                Some(t) => (Some(Expr::Bound(Bound::This, t)), t.scope()),
                None => return Err("`this` はこの式では使えません (起点の実体がありません)".into()),
            },
            "acc" => match ctx.acc {
                Some(t) => (Some(Expr::Bound(Bound::Acc, t)), t.scope()),
                None => return Err("`acc` は reduce の第 3 引数の中でだけ使えます".into()),
            },
            "root" if ctx.root => (
                Some(Expr::Bound(Bound::Root, ValueType::Realm)),
                Some(ScopeKind::Realm),
            ),
            "other" if ctx.other => (
                Some(Expr::Bound(Bound::Other, ValueType::Realm)),
                Some(ScopeKind::Realm),
            ),
            "root" => {
                return Err("`root` はイベント・決定・プロジェクト・on_actions の式でだけ使えます".into())
            }
            "other" => {
                return Err("`other` は on_war_declared と on_peace の効果と、相手国が対象のプロジェクトの中でだけ使えます".into())
            }
            _ => match ScopeKind::from_name(head) {
                Some(s) if s != ScopeKind::Global => {
                    if !ctx.is_bound(s) {
                        return Err(format!(
                            "`{head}` はこの式では束縛されていません (集計の中か、{head} の式でだけ使えます)"
                        ));
                    }
                    (Some(Expr::Bound(Bound::Scope(s), scope_type(s))), Some(s))
                }
                _ if Coll::from_name(head).is_some() => {
                    return Err(format!("`{head}` は集計関数 (sum・count など) の第 1 引数でだけ使えます"))
                }
                _ => return Err(format!("名前 `{head}` はありません")),
            },
        };
        if head == "global" && path.len() == 1 {
            return Err("`global` の後にフィールド名が要ります (例: global.day)".into());
        }
        let mut i = 1;
        while i < path.len() {
            let Some(s) = scope else {
                return Err(format!(
                    "`{}` は {} 型なのでフィールド `{}` を持ちません",
                    path[..i].join("."),
                    cur.as_ref().map_or(ValueType::Fixed, Expr::ty),
                    path[i]
                ));
            };
            // 最長一致 (`resource.main` のように「.」を含むフィールド名がある)。
            let mut found: Option<(usize, FieldInfo)> = None;
            for end in (i + 1..=path.len()).rev() {
                let name = path[i..end].join(".");
                if let Some(info) = self.script.field(s, &name) {
                    found = Some((end, info));
                    break;
                }
            }
            let Some((end, info)) = found else {
                let name = path[i..].join(".");
                if super::RESERVED_ROOTS.contains(&path[i].as_str()) {
                    return Err(format!(
                        "`{}.{name}` は予約済みの名前空間で、まだ定義されていません",
                        s.name()
                    ));
                }
                return Err(format!("{} にフィールド `{name}` はありません", s.name()));
            };
            if info.access == super::Access::Internal {
                return Err(format!(
                    "`{}.{}` は internal なので式から読めません",
                    s.name(),
                    path[i..end].join(".")
                ));
            }
            cur = Some(Expr::Field {
                base: cur.map(Box::new),
                scope: s,
                src: info.src,
                ty: info.ty,
            });
            scope = info.ty.scope();
            i = end;
        }
        cur.ok_or_else(|| "`global` の後にフィールド名が要ります".to_string())
    }

    fn call(&self, name: &str, args: &[Syn], ctx: &Ctx) -> Result<Expr, String> {
        let agg = match name {
            "sum" => Some(AggKind::Sum),
            "count" => Some(AggKind::Count),
            "any" => Some(AggKind::Any),
            "all" => Some(AggKind::All),
            "reduce" => Some(AggKind::Reduce),
            _ => None,
        };
        if let Some(kind) = agg {
            return self.aggregate(name, kind, args, ctx);
        }
        if name == "if" {
            arity(name, args, 3)?;
            let c = self.expr(&args[0], ctx)?;
            expect(&c, ValueType::Bool, "if の第 1 引数")?;
            let a = self.expr(&args[1], ctx)?;
            let b = self.expr(&args[2], ctx)?;
            if a.ty() != b.ty() {
                return Err(format!(
                    "if の 2 つの値の型が違います ({} と {})",
                    a.ty(),
                    b.ty()
                ));
            }
            let ty = a.ty();
            return Ok(Expr::If(Box::new(c), Box::new(a), Box::new(b), ty));
        }
        let (func, params, ret): (Func, &[ValueType], ValueType) = match name {
            "min" => (Func::Min, &[], ValueType::Fixed),
            "max" => (Func::Max, &[], ValueType::Fixed),
            "abs" => (Func::Abs, &[ValueType::Fixed], ValueType::Fixed),
            "sqrt" => (Func::Sqrt, &[ValueType::Fixed], ValueType::Fixed),
            "floor" => (Func::Floor, &[ValueType::Fixed], ValueType::Fixed),
            "ceil" => (Func::Ceil, &[ValueType::Fixed], ValueType::Fixed),
            "clamp" => (
                Func::Clamp,
                &[ValueType::Fixed, ValueType::Fixed, ValueType::Fixed],
                ValueType::Fixed,
            ),
            "at_war" => (
                Func::AtWar,
                &[ValueType::Realm, ValueType::Realm],
                ValueType::Bool,
            ),
            "same_side" => (
                Func::SameSide,
                &[ValueType::Realm, ValueType::Realm],
                ValueType::Bool,
            ),
            "allied_with" => (
                Func::AlliedWith,
                &[ValueType::Realm, ValueType::Realm],
                ValueType::Bool,
            ),
            "in_coalition" => (
                Func::InCoalition,
                &[ValueType::Realm, ValueType::Realm],
                ValueType::Bool,
            ),
            _ => return Err(format!("関数 `{name}` はありません")),
        };
        let compiled = args
            .iter()
            .map(|a| self.expr(a, ctx))
            .collect::<Result<Vec<_>, _>>()?;
        if matches!(func, Func::Min | Func::Max) {
            if compiled.len() < 2 {
                return Err(format!("{name} には引数が 2 つ以上要ります"));
            }
            for a in &compiled {
                expect(a, ValueType::Fixed, name)?;
            }
        } else {
            arity(name, args, params.len())?;
            for (a, p) in compiled.iter().zip(params) {
                expect(a, *p, name)?;
            }
        }
        Ok(Expr::Call(func, compiled, ret))
    }

    fn aggregate(&self, name: &str, kind: AggKind, args: &[Syn], ctx: &Ctx) -> Result<Expr, String> {
        let want = if kind == AggKind::Reduce { 3 } else { 2 };
        arity(name, args, want)?;
        let coll = match &args[0] {
            Syn::Path(p) if p.len() == 1 => Coll::from_name(&p[0]),
            _ => None,
        }
        .ok_or_else(|| {
            format!("{name} の第 1 引数は realms・provinces・states・units のどれかです")
        })?;
        let mut inner = ctx.clone();
        inner.bound[coll.scope() as usize] = true;
        let init = if kind == AggKind::Reduce {
            let init = self.expr(&args[1], ctx)?;
            inner.acc = Some(init.ty());
            Some(Box::new(init))
        } else {
            None
        };
        let body = self.expr(&args[want - 1], &inner)?;
        let ty = match kind {
            AggKind::Sum => {
                expect(&body, ValueType::Fixed, "sum の第 2 引数")?;
                ValueType::Fixed
            }
            AggKind::Count => {
                expect(&body, ValueType::Bool, "count の第 2 引数")?;
                ValueType::Fixed
            }
            AggKind::Any | AggKind::All => {
                expect(&body, ValueType::Bool, &format!("{name} の第 2 引数"))?;
                ValueType::Bool
            }
            AggKind::Reduce => {
                let t = init.as_ref().map_or(ValueType::Fixed, |i| i.ty());
                expect(&body, t, "reduce の第 3 引数 (初期値と同じ型)")?;
                t
            }
        };
        Ok(Expr::Agg {
            kind,
            coll,
            init,
            body: Box::new(body),
            ty,
        })
    }
}

pub(crate) fn scope_type(s: ScopeKind) -> ValueType {
    match s {
        ScopeKind::Realm => ValueType::Realm,
        ScopeKind::Province => ValueType::Province,
        ScopeKind::State => ValueType::State,
        ScopeKind::Unit => ValueType::Unit,
        // Global は実体の型を持たない (呼び出し側で除外する)。
        ScopeKind::Global => ValueType::Fixed,
    }
}

fn arity(name: &str, args: &[Syn], n: usize) -> Result<(), String> {
    if args.len() != n {
        return Err(format!(
            "{name} の引数は {n} 個です ({} 個あります)",
            args.len()
        ));
    }
    Ok(())
}

fn expect(e: &Expr, ty: ValueType, what: &str) -> Result<(), String> {
    if e.ty() != ty {
        return Err(format!(
            "{what} には {ty} 型が要りますが、{} 型です",
            e.ty()
        ));
    }
    Ok(())
}

fn binary_type(op: BinOp, a: ValueType, b: ValueType) -> Result<ValueType, String> {
    use BinOp::*;
    let sym = match op {
        Add => "+",
        Sub => "-",
        Mul => "*",
        Div => "/",
        Lt => "<",
        Le => "<=",
        Gt => ">",
        Ge => ">=",
        Eq => "==",
        Ne => "!=",
        And => "and",
        Or => "or",
    };
    let ok = match op {
        Add | Sub | Mul | Div => a == ValueType::Fixed && b == ValueType::Fixed,
        Lt | Le | Gt | Ge => a == ValueType::Fixed && b == ValueType::Fixed,
        Eq | Ne => a == b,
        And | Or => a == ValueType::Bool && b == ValueType::Bool,
    };
    if !ok {
        return Err(format!("`{sym}` は {a} 型と {b} 型には使えません"));
    }
    Ok(match op {
        Add | Sub | Mul | Div => ValueType::Fixed,
        _ => ValueType::Bool,
    })
}

/// 開発者コンソールなどで、World の陣営タグを使って `src` を型付けする。
pub(crate) fn compile_standalone(
    script: &Script,
    world: &World,
    src: &str,
    bindings: Bindings,
) -> Result<Expr, ScriptError> {
    let tag = |t: &str| world.realm_by_tag(t);
    let c = Compiler {
        script,
        tag: &tag,
    };
    c.compile_with(src, bindings).map_err(ScriptError::Compile)
}
