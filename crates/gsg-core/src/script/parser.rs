//! 式の構文解析 (型のない構文木 [`Syn`])。型付けと名前の解決は `compile.rs`。
//!
//! ```text
//! or   := and (("or" | "||") and)*
//! and  := not (("and" | "&&") not)*
//! not  := ("not" | "!") not | cmp
//! cmp  := add (("==" | "!=" | "<" | "<=" | ">" | ">=") add)?     (連鎖しない)
//! add  := mul (("+" | "-") mul)*
//! mul  := neg (("*" | "/") neg)*
//! neg  := "-" neg | prim
//! prim := 数値 | 'token' | @TAG | true | false | none | "(" or ")"
//!       | 名前 "(" 引数 ("," 引数)* ")" | 名前 ("." 名前)* | @TAG ("." 名前)*
//! ```

use super::lexer::{lex, Tok};
use crate::fixed::Fixed;

/// 構文木の深さの上限 (スタックを使い切らないように)。
pub(crate) const MAX_DEPTH: usize = 64;
/// 1 つの式の節の数の上限。
pub(crate) const MAX_NODES: usize = 4096;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Syn {
    Num(Fixed),
    Bool(bool),
    Token(String),
    RealmTag(String),
    NoneLit,
    /// `realm.parent.resource.main` のようなドット区切りの名前 (先頭は束縛名)。
    Path(Vec<String>),
    Call(String, Vec<Syn>),
    Unary(UnOp, Box<Syn>),
    Binary(BinOp, Box<Syn>, Box<Syn>),
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    depth: usize,
    nodes: usize,
    src_len: usize,
}

pub(crate) fn parse(src: &str) -> Result<Syn, String> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        nodes: 0,
        src_len: src.len(),
    };
    if p.toks.is_empty() {
        return Err("式が空です".to_string());
    }
    let e = p.or()?;
    if p.pos < p.toks.len() {
        return Err(format!("{} 文字目: 式の後に余分な字句があります", p.at()));
    }
    Ok(e)
}

impl Parser {
    fn at(&self) -> usize {
        self.toks.get(self.pos).map_or(self.src_len, |t| t.1)
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.0)
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Ident(s)) if s == w) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn node(&mut self) -> Result<(), String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(format!("式が長すぎます (節が {MAX_NODES} を超えます)"));
        }
        Ok(())
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("式の入れ子が深すぎます (上限 {MAX_DEPTH})"));
        }
        Ok(())
    }

    fn bin(&mut self, op: BinOp, l: Syn, r: Syn) -> Result<Syn, String> {
        self.node()?;
        Ok(Syn::Binary(op, Box::new(l), Box::new(r)))
    }

    fn or(&mut self) -> Result<Syn, String> {
        self.enter()?;
        let mut l = self.and()?;
        while self.eat(&Tok::OrOr) || self.eat_word("or") {
            let r = self.and()?;
            l = self.bin(BinOp::Or, l, r)?;
        }
        self.depth -= 1;
        Ok(l)
    }

    fn and(&mut self) -> Result<Syn, String> {
        let mut l = self.not()?;
        while self.eat(&Tok::AndAnd) || self.eat_word("and") {
            let r = self.not()?;
            l = self.bin(BinOp::And, l, r)?;
        }
        Ok(l)
    }

    fn not(&mut self) -> Result<Syn, String> {
        if self.eat(&Tok::Bang) || self.eat_word("not") {
            self.enter()?;
            let e = self.not()?;
            self.depth -= 1;
            self.node()?;
            return Ok(Syn::Unary(UnOp::Not, Box::new(e)));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Syn, String> {
        let l = self.add()?;
        let op = match self.peek() {
            Some(Tok::Lt) => BinOp::Lt,
            Some(Tok::Le) => BinOp::Le,
            Some(Tok::Gt) => BinOp::Gt,
            Some(Tok::Ge) => BinOp::Ge,
            Some(Tok::EqEq) => BinOp::Eq,
            Some(Tok::Ne) => BinOp::Ne,
            _ => return Ok(l),
        };
        self.pos += 1;
        let r = self.add()?;
        if matches!(
            self.peek(),
            Some(Tok::Lt | Tok::Le | Tok::Gt | Tok::Ge | Tok::EqEq | Tok::Ne)
        ) {
            return Err(format!("{} 文字目: 比較は連鎖できません (and でつなぐ)", self.at()));
        }
        self.bin(op, l, r)
    }

    fn add(&mut self) -> Result<Syn, String> {
        let mut l = self.mul()?;
        loop {
            let op = if self.eat(&Tok::Plus) {
                BinOp::Add
            } else if self.eat(&Tok::Minus) {
                BinOp::Sub
            } else {
                return Ok(l);
            };
            let r = self.mul()?;
            l = self.bin(op, l, r)?;
        }
    }

    fn mul(&mut self) -> Result<Syn, String> {
        let mut l = self.neg()?;
        loop {
            let op = if self.eat(&Tok::Star) {
                BinOp::Mul
            } else if self.eat(&Tok::Slash) {
                BinOp::Div
            } else {
                return Ok(l);
            };
            let r = self.neg()?;
            l = self.bin(op, l, r)?;
        }
    }

    fn neg(&mut self) -> Result<Syn, String> {
        if self.eat(&Tok::Minus) {
            self.enter()?;
            let e = self.neg()?;
            self.depth -= 1;
            self.node()?;
            // 数値リテラルの符号はその場で畳む (`-1` を定数として扱う)。
            if let Syn::Num(n) = e {
                return Ok(Syn::Num(-n));
            }
            return Ok(Syn::Unary(UnOp::Neg, Box::new(e)));
        }
        self.prim()
    }

    fn path_tail(&mut self, path: &mut Vec<String>) -> Result<(), String> {
        while self.eat(&Tok::Dot) {
            match self.toks.get(self.pos).cloned() {
                Some((Tok::Ident(seg), _)) => {
                    self.pos += 1;
                    path.push(seg);
                }
                _ => return Err(format!("{} 文字目: `.` の後に名前がありません", self.at())),
            }
        }
        Ok(())
    }

    fn prim(&mut self) -> Result<Syn, String> {
        self.node()?;
        let at = self.at();
        let Some((tok, _)) = self.toks.get(self.pos).cloned() else {
            return Err(format!("{at} 文字目: 式が途中で終わっています"));
        };
        self.pos += 1;
        match tok {
            Tok::Number(n) => Ok(Syn::Num(n)),
            Tok::TokenLit(s) => Ok(Syn::Token(s)),
            Tok::RealmTag(s) => {
                if self.peek() == Some(&Tok::Dot) {
                    // `@EJP.strength`: 先頭が陣営の定数の名前。
                    let mut path = vec![format!("@{s}")];
                    self.path_tail(&mut path)?;
                    return Ok(Syn::Path(path));
                }
                Ok(Syn::RealmTag(s))
            }
            Tok::LParen => {
                let e = self.or()?;
                if !self.eat(&Tok::RParen) {
                    return Err(format!("{} 文字目: `)` がありません", self.at()));
                }
                Ok(e)
            }
            Tok::Ident(name) => match name.as_str() {
                "true" => Ok(Syn::Bool(true)),
                "false" => Ok(Syn::Bool(false)),
                "none" => Ok(Syn::NoneLit),
                "and" | "or" | "not" => Err(format!("{at} 文字目: `{name}` の位置に値がありません")),
                _ => {
                    if self.eat(&Tok::LParen) {
                        let mut args = Vec::new();
                        if !self.eat(&Tok::RParen) {
                            loop {
                                args.push(self.or()?);
                                if self.eat(&Tok::RParen) {
                                    break;
                                }
                                if !self.eat(&Tok::Comma) {
                                    return Err(format!("{} 文字目: `,` か `)` がありません", self.at()));
                                }
                            }
                        }
                        return Ok(Syn::Call(name, args));
                    }
                    let mut path = vec![name];
                    self.path_tail(&mut path)?;
                    Ok(Syn::Path(path))
                }
            },
            _ => Err(format!("{at} 文字目: ここに値がありません")),
        }
    }
}
