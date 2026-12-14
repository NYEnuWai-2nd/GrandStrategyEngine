//! 式の字句解析。

use crate::fixed::Fixed;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    /// 識別子 (英小文字・数字・`_`。先頭は数字以外)。ドット区切りの名前は [`Tok::Dot`] で分ける。
    Ident(String),
    /// 数値リテラル (`Fixed`。小数は 3 桁まで)。
    Number(Fixed),
    /// Token リテラル `'name'`。
    TokenLit(String),
    /// Realm のタグ `@EJP`。
    RealmTag(String),
    Dot,
    Comma,
    LParen,
    RParen,
    Plus,
    Minus,
    Star,
    Slash,
    Lt,
    Le,
    Gt,
    Ge,
    EqEq,
    Ne,
    AndAnd,
    OrOr,
    Bang,
}

/// 字句と、その開始位置 (バイト位置。エラー表示用)。
pub(crate) fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let start = i;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let two = |a: u8, b: u8| c == a && bytes.get(i + 1) == Some(&b);
        let tok = if c.is_ascii_digit() {
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let text = &src[start..i];
            let value: Fixed = text
                .parse()
                .map_err(|_| format!("{start} 文字目: 数値 `{text}` を読めません (小数は 3 桁まで)"))?;
            out.push((Tok::Number(value), start));
            continue;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((Tok::Ident(src[start..i].to_string()), start));
            continue;
        } else if c == b'\'' {
            i += 1;
            let s = i;
            while i < bytes.len() && bytes[i] != b'\'' {
                i += 1;
            }
            if i >= bytes.len() {
                return Err(format!("{start} 文字目: Token リテラルの `'` が閉じていません"));
            }
            let name = src[s..i].to_string();
            i += 1;
            out.push((Tok::TokenLit(name), start));
            continue;
        } else if c == b'@' {
            i += 1;
            let s = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if s == i {
                return Err(format!("{start} 文字目: `@` の後に Realm のタグがありません"));
            }
            out.push((Tok::RealmTag(src[s..i].to_string()), start));
            continue;
        } else if two(b'<', b'=') {
            i += 2;
            Tok::Le
        } else if two(b'>', b'=') {
            i += 2;
            Tok::Ge
        } else if two(b'=', b'=') {
            i += 2;
            Tok::EqEq
        } else if two(b'!', b'=') {
            i += 2;
            Tok::Ne
        } else if two(b'&', b'&') {
            i += 2;
            Tok::AndAnd
        } else if two(b'|', b'|') {
            i += 2;
            Tok::OrOr
        } else {
            i += 1;
            match c {
                b'.' => Tok::Dot,
                b',' => Tok::Comma,
                b'(' => Tok::LParen,
                b')' => Tok::RParen,
                b'+' => Tok::Plus,
                b'-' => Tok::Minus,
                b'*' => Tok::Star,
                b'/' => Tok::Slash,
                b'<' => Tok::Lt,
                b'>' => Tok::Gt,
                b'!' => Tok::Bang,
                _ => {
                    let ch = src[start..].chars().next().unwrap_or('?');
                    return Err(format!("{start} 文字目: 使えない文字 `{ch}` です"));
                }
            }
        };
        out.push((tok, start));
    }
    Ok(out)
}
