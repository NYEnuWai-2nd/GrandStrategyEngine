//! 決定論シミュレーション用の固定小数点型 [`Fixed`]。
//!
//! 内部表現は `i64` で、**1/1000 単位**（`Fixed::SCALE == 1000`、`Fixed::ONE == Fixed(1000)`）。
//! 演算はすべて整数演算（乗除は `i128` 中間値）で、デバッグ・リリースを問わず同一の結果になる。
//!
//! # 丸め・飽和の規則
//! - `+` / `-` / 単項 `-` / `abs`: 飽和（`i64` の範囲に収める。ラップも panic もしない）。
//! - `*`: `i128` で `a.raw * b.raw / 1000`。**0 方向への切り捨て**。結果は `i64` 範囲に飽和。
//! - `/`: `i128` で `a.raw * 1000 / b.raw`。0 方向への切り捨て。結果は飽和。`b == 0` は panic
//!   （[`Fixed::checked_div`] は `None`）。
//! - `floor_int` / `ceil_int` は負数でも数学的な floor / ceil。
//!
//! [`Fixed::from_f64_load`] はロード時（JSON など）専用で、tick 中の処理からは呼ばない。

use std::fmt;
use std::iter::Sum;
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

/// [`Fixed`] の変換エラー。
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum FixedError {
    /// `NaN` または無限大。
    #[error("値が有限ではありません (NaN / 無限大)")]
    NotFinite,
    /// 表現可能な範囲 (`i64` の 1/1000 単位) を超えている。
    #[error("固定小数点の範囲外です")]
    OutOfRange,
    /// 小数第 4 位以下を持っている (1/1000 単位で表せない)。
    #[error("小数第 4 位以下は指定できません (1/1000 単位まで)")]
    TooPrecise,
    /// 文字列が `-?<整数>(.<小数>)?` の形式ではない。
    #[error("固定小数点として解釈できない文字列です: {0:?}")]
    InvalidFormat(String),
}

/// 1/1000 単位の固定小数点数。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fixed(i64);

/// 乗除算の中間値 (`i128`) を `i64` 範囲に飽和させて [`Fixed`] にする。
#[inline]
fn saturate_i128(v: i128) -> Fixed {
    match i64::try_from(v) {
        Ok(raw) => Fixed(raw),
        Err(_) if v < 0 => Fixed(i64::MIN),
        Err(_) => Fixed(i64::MAX),
    }
}

impl Fixed {
    /// 1.0 の内部値 (1/1000 単位なので `1000`)。
    pub const SCALE: i64 = 1000;
    pub const ZERO: Fixed = Fixed(0);
    pub const ONE: Fixed = Fixed(Self::SCALE);
    pub const MAX: Fixed = Fixed(i64::MAX);
    pub const MIN: Fixed = Fixed(i64::MIN);

    /// 整数から作る (`n * 1000`、範囲外は飽和)。
    #[inline]
    pub const fn from_int(n: i64) -> Fixed {
        Fixed(n.saturating_mul(Self::SCALE))
    }

    /// 1/1000 単位の内部値から作る (`from_milli(1500)` は `1.5`)。
    #[inline]
    pub const fn from_milli(milli: i64) -> Fixed {
        Fixed(milli)
    }

    /// 1/1000 単位の内部値。
    #[inline]
    pub const fn raw(self) -> i64 {
        self.0
    }

    /// 比率 `num / den` (`num * 1000 / den`、0 方向切り捨て、飽和)。`den == 0` は panic。
    #[inline]
    pub fn ratio(num: i64, den: i64) -> Fixed {
        Self::checked_ratio(num, den).expect("Fixed::ratio: 分母が 0 です")
    }

    /// [`Fixed::ratio`] の安全版。`den == 0` なら `None`。
    #[inline]
    pub fn checked_ratio(num: i64, den: i64) -> Option<Fixed> {
        if den == 0 {
            return None;
        }
        Some(saturate_i128(
            i128::from(num) * i128::from(Self::SCALE) / i128::from(den),
        ))
    }

    /// 除算の安全版。`rhs == 0` なら `None`。それ以外は `/` と同じ丸め・飽和。
    #[inline]
    pub fn checked_div(self, rhs: Fixed) -> Option<Fixed> {
        if rhs.0 == 0 {
            return None;
        }
        Some(saturate_i128(
            i128::from(self.0) * i128::from(Self::SCALE) / i128::from(rhs.0),
        ))
    }

    /// 整数倍 (`raw * n`、飽和)。
    #[inline]
    pub const fn mul_int(self, n: i64) -> Fixed {
        Fixed(self.0.saturating_mul(n))
    }

    /// 整数での除算 (`raw / n`、0 方向切り捨て、飽和)。`n == 0` は panic。
    #[inline]
    pub fn div_int(self, n: i64) -> Fixed {
        assert!(n != 0, "Fixed::div_int: 0 では割れません");
        // `i64::MIN / -1` のオーバーフローを飽和で扱うため i128 を経由する。
        saturate_i128(i128::from(self.0) / i128::from(n))
    }

    /// 平方根 (M4a Step 7)。負数は `None`。結果は真値以下で最大の raw (切り捨て)。
    /// 整数の二分法だけで求め、浮動小数を使わない。
    pub fn checked_sqrt(self) -> Option<Fixed> {
        if self.0 < 0 {
            return None;
        }
        // sqrt(raw / 1000) × 1000 = sqrt(raw × 1000)。
        let n = (self.0 as u128) * (Self::SCALE as u128);
        Some(Fixed(isqrt_u128(n) as i64))
    }

    /// 絶対値。**飽和**: `Fixed::MIN.abs() == Fixed::MAX`。
    #[inline]
    pub const fn abs(self) -> Fixed {
        Fixed(self.0.saturating_abs())
    }

    /// 数学的な floor (負数では -∞ 方向)。
    #[inline]
    pub const fn floor_int(self) -> i64 {
        self.0.div_euclid(Self::SCALE)
    }

    /// 数学的な ceil (負数でも +∞ 方向)。
    #[inline]
    pub const fn ceil_int(self) -> i64 {
        let q = self.0.div_euclid(Self::SCALE);
        if self.0.rem_euclid(Self::SCALE) != 0 {
            q + 1 // q <= i64::MAX / 1000 なのでオーバーフローしない
        } else {
            q
        }
    }

    /// ロード時専用: `f64` から変換する (tick 中の処理からは呼ばない)。
    ///
    /// `x * 1000` を `f64::round` (0.5 は 0 から遠い方へ) で丸める。非有限値・範囲外・
    /// 小数第 4 位以下を持つ値はエラー。小数桁の判定は `f64` の `Display`
    /// (最短往復表記。指数表記にならない) の小数点以下の桁数が 3 を超えるかで行う。
    pub fn from_f64_load(x: f64) -> Result<Fixed, FixedError> {
        if !x.is_finite() {
            return Err(FixedError::NotFinite);
        }
        let scaled = (x * Self::SCALE as f64).round();
        // 2^63 は i64 に収まらない (下限 -2^63 は収まる)。x * 1000 が inf になる場合もここで弾く。
        const LIMIT: f64 = 9_223_372_036_854_775_808.0;
        if !(-LIMIT..LIMIT).contains(&scaled) {
            return Err(FixedError::OutOfRange);
        }
        let text = x.to_string();
        if let Some((_, frac)) = text.split_once('.') {
            if frac.len() > 3 {
                return Err(FixedError::TooPrecise);
            }
        }
        Ok(Fixed(scaled as i64))
    }
}

impl fmt::Display for Fixed {
    /// 末尾の 0 を落とした 10 進表記 (`1.5`、`-0.25`、`3`)。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let magnitude = i128::from(self.0).unsigned_abs();
        let scale = Self::SCALE as u128;
        let (int_part, frac_part) = (magnitude / scale, magnitude % scale);
        if self.0 < 0 {
            f.write_str("-")?;
        }
        write!(f, "{int_part}")?;
        if frac_part != 0 {
            let digits = format!("{frac_part:03}");
            write!(f, ".{}", digits.trim_end_matches('0'))?;
        }
        Ok(())
    }
}

impl FromStr for Fixed {
    type Err = FixedError;

    /// `"1.5"` / `"-0.001"` / `"3"` を受け付ける。小数 4 桁以上はエラー。
    fn from_str(s: &str) -> Result<Fixed, FixedError> {
        let invalid = || FixedError::InvalidFormat(s.to_owned());
        let (negative, body) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let (int_text, frac_text) = match body.split_once('.') {
            Some((i, f)) => (i, Some(f)),
            None => (body, None),
        };
        let all_digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if !all_digits(int_text) || frac_text.is_some_and(|f| !all_digits(f)) {
            return Err(invalid());
        }
        let frac_text = frac_text.unwrap_or("");
        if frac_text.len() > 3 {
            return Err(FixedError::TooPrecise);
        }
        // 整数部は桁あふれしうるので、u128 に収まらなければ範囲外。
        let int_value: u128 = int_text.parse().map_err(|_| FixedError::OutOfRange)?;
        let frac_value: u128 = if frac_text.is_empty() {
            0
        } else {
            let padded = format!("{frac_text:0<3}");
            padded.parse().map_err(|_| invalid())?
        };
        let magnitude = int_value
            .checked_mul(Self::SCALE as u128)
            .and_then(|v| v.checked_add(frac_value))
            .ok_or(FixedError::OutOfRange)?;
        // 負数は i64::MIN (大きさ 2^63) まで許す。
        let raw = if negative {
            0i128.checked_sub_unsigned(magnitude)
        } else {
            0i128.checked_add_unsigned(magnitude)
        }
        .and_then(|v| i64::try_from(v).ok())
        .ok_or(FixedError::OutOfRange)?;
        Ok(Fixed(raw))
    }
}

impl Add for Fixed {
    type Output = Fixed;
    #[inline]
    fn add(self, rhs: Fixed) -> Fixed {
        Fixed(self.0.saturating_add(rhs.0))
    }
}

impl Sub for Fixed {
    type Output = Fixed;
    #[inline]
    fn sub(self, rhs: Fixed) -> Fixed {
        Fixed(self.0.saturating_sub(rhs.0))
    }
}

impl Neg for Fixed {
    type Output = Fixed;
    #[inline]
    fn neg(self) -> Fixed {
        Fixed(self.0.saturating_neg())
    }
}

impl Mul for Fixed {
    type Output = Fixed;
    #[inline]
    fn mul(self, rhs: Fixed) -> Fixed {
        saturate_i128(i128::from(self.0) * i128::from(rhs.0) / i128::from(Self::SCALE))
    }
}

impl Div for Fixed {
    type Output = Fixed;
    /// `rhs == 0` は panic。
    #[inline]
    fn div(self, rhs: Fixed) -> Fixed {
        self.checked_div(rhs).expect("Fixed: 0 では割れません")
    }
}

impl AddAssign for Fixed {
    #[inline]
    fn add_assign(&mut self, rhs: Fixed) {
        *self = *self + rhs;
    }
}

impl SubAssign for Fixed {
    #[inline]
    fn sub_assign(&mut self, rhs: Fixed) {
        *self = *self - rhs;
    }
}

impl MulAssign for Fixed {
    #[inline]
    fn mul_assign(&mut self, rhs: Fixed) {
        *self = *self * rhs;
    }
}

impl DivAssign for Fixed {
    #[inline]
    fn div_assign(&mut self, rhs: Fixed) {
        *self = *self / rhs;
    }
}

impl Sum for Fixed {
    fn sum<I: Iterator<Item = Fixed>>(iter: I) -> Fixed {
        iter.fold(Fixed::ZERO, |acc, x| acc + x)
    }
}

impl Serialize for Fixed {
    /// 文字列 (`Display`) で出す。
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fixed {
    /// JSON の整数・小数 (`from_f64_load` 経由) と文字列 (`FromStr` 経由) の両方を受ける。
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Fixed, D::Error> {
        struct FixedVisitor;

        impl Visitor<'_> for FixedVisitor {
            type Value = Fixed;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("固定小数点数 (小数第 3 位までの数値、または \"1.5\" 形式の文字列)")
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Fixed, E> {
                // 整数は f64 を経由せず厳密に変換する (大きな値で精度が落ちないように)。
                v.checked_mul(Fixed::SCALE)
                    .map(Fixed)
                    .ok_or_else(|| E::custom(FixedError::OutOfRange))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Fixed, E> {
                i64::try_from(v)
                    .map_err(|_| E::custom(FixedError::OutOfRange))
                    .and_then(|v| self.visit_i64(v))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Fixed, E> {
                Fixed::from_f64_load(v).map_err(E::custom)
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Fixed, E> {
                v.parse().map_err(E::custom)
            }
        }

        deserializer.deserialize_any(FixedVisitor)
    }
}

/// `floor(sqrt(n))` (整数の二分法。浮動小数を使わない)。
pub(crate) fn isqrt_u128(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    // 2^64 の平方は u128 を超えるので、上限は 2^64 - 1。
    let (mut lo, mut hi) = (1u128, (u64::MAX as u128).min(n));
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if mid.checked_mul(mid).is_some_and(|sq| sq <= n) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// `ceil(sqrt(n))`。
pub(crate) fn isqrt_ceil_u128(n: u128) -> u128 {
    let r = isqrt_u128(n);
    if r * r == n {
        r
    } else {
        r + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(s: &str) -> Fixed {
        s.parse().unwrap()
    }

    #[test]
    fn constants_and_conversions() {
        assert_eq!(Fixed::SCALE, 1000);
        assert_eq!(Fixed::ONE.raw(), 1000);
        assert_eq!(Fixed::default(), Fixed::ZERO);
        assert_eq!(Fixed::from_int(3).raw(), 3000);
        assert_eq!(Fixed::from_int(-3).raw(), -3000);
        assert_eq!(Fixed::from_milli(1500), fx("1.5"));
        assert_eq!(Fixed::from_int(i64::MAX), Fixed::MAX);
        assert_eq!(Fixed::from_int(i64::MIN), Fixed::MIN);
    }

    #[test]
    fn add_sub_neg_saturate() {
        assert_eq!(fx("1.5") + fx("2.25"), fx("3.75"));
        assert_eq!(fx("1.5") - fx("2.25"), fx("-0.75"));
        assert_eq!(Fixed::MAX + Fixed::ONE, Fixed::MAX);
        assert_eq!(Fixed::MIN - Fixed::ONE, Fixed::MIN);
        assert_eq!(-fx("1.5"), fx("-1.5"));
        assert_eq!(-Fixed::MIN, Fixed::MAX);
        let mut a = Fixed::MAX - Fixed::from_milli(1);
        a += Fixed::from_milli(5);
        assert_eq!(a, Fixed::MAX);
        a -= Fixed::MAX;
        assert_eq!(a, Fixed::ZERO);
    }

    #[test]
    fn mul_truncates_toward_zero() {
        assert_eq!(fx("1.5") * fx("2"), fx("3"));
        assert_eq!(fx("1.5") * fx("1.5"), fx("2.25"));
        // -1.5 * 0.001 = -0.0015 -> 0 方向切り捨てで -0.001 ではなく 0 (raw -1500 * 1 / 1000 = -1)
        assert_eq!(fx("-1.5") * fx("0.001"), Fixed::from_milli(-1));
        assert_eq!(fx("1.5") * fx("0.001"), Fixed::from_milli(1));
        // -0.001 * 0.5 = -0.0005 -> 0 (負でも 0 方向)
        assert_eq!(fx("-0.001") * fx("0.5"), Fixed::ZERO);
        assert_eq!(fx("0.001") * fx("-0.5"), Fixed::ZERO);
        assert_eq!(fx("-0.003") * fx("0.5"), Fixed::from_milli(-1));
    }

    #[test]
    fn mul_saturates() {
        assert_eq!(Fixed::MAX * fx("2"), Fixed::MAX);
        assert_eq!(Fixed::MAX * fx("-2"), Fixed::MIN);
        assert_eq!(Fixed::MIN * fx("2"), Fixed::MIN);
        assert_eq!(Fixed::MIN * fx("-1"), Fixed::MAX);
        assert_eq!(Fixed::MIN * Fixed::MIN, Fixed::MAX);
        assert_eq!(Fixed::MAX * Fixed::ONE, Fixed::MAX);
        assert_eq!(Fixed::MIN * Fixed::ONE, Fixed::MIN);
    }

    #[test]
    fn div_truncates_toward_zero() {
        // -7 / 2 = -3.5 (整数除算相当の 0 方向切り捨ては raw で確認)
        assert_eq!(fx("-7") / fx("2"), fx("-3.5"));
        assert_eq!(
            Fixed::from_milli(-7) / Fixed::from_int(2),
            Fixed::from_milli(-3)
        );
        assert_eq!(
            Fixed::from_milli(7) / Fixed::from_int(2),
            Fixed::from_milli(3)
        );
        // 1 / 3 = 0.333..., -1 / 3 = -0.333...
        assert_eq!(fx("1") / fx("3"), fx("0.333"));
        assert_eq!(fx("-1") / fx("3"), fx("-0.333"));
        assert_eq!(fx("2") / fx("3"), fx("0.666"));
        assert_eq!(fx("-2") / fx("-3"), fx("0.666"));
        assert_eq!(fx("1") / fx("0.5"), fx("2"));
    }

    #[test]
    fn div_saturates_and_zero() {
        assert_eq!(Fixed::MAX / fx("0.5"), Fixed::MAX);
        assert_eq!(Fixed::MIN / fx("0.5"), Fixed::MIN);
        assert_eq!(Fixed::MIN / fx("-1"), Fixed::MAX);
        assert_eq!(Fixed::MIN / fx("-0.5"), Fixed::MAX);
        assert_eq!(fx("1").checked_div(Fixed::ZERO), None);
        assert_eq!(fx("1").checked_div(fx("4")), Some(fx("0.25")));
        assert_eq!(Fixed::MIN.checked_div(fx("-1")), Some(Fixed::MAX));
    }

    #[test]
    #[should_panic(expected = "0 では割れません")]
    fn div_by_zero_panics() {
        let _ = fx("1") / Fixed::ZERO;
    }

    #[test]
    #[should_panic(expected = "0 では割れません")]
    fn div_int_by_zero_panics() {
        let _ = fx("1").div_int(0);
    }

    #[test]
    #[should_panic(expected = "分母が 0")]
    fn ratio_zero_den_panics() {
        let _ = Fixed::ratio(1, 0);
    }

    #[test]
    fn int_ops() {
        assert_eq!(fx("1.5").mul_int(3), fx("4.5"));
        assert_eq!(fx("-1.5").mul_int(3), fx("-4.5"));
        assert_eq!(Fixed::MAX.mul_int(2), Fixed::MAX);
        assert_eq!(Fixed::MAX.mul_int(-2), Fixed::MIN);
        assert_eq!(fx("1").div_int(3), fx("0.333"));
        assert_eq!(fx("-1").div_int(3), fx("-0.333"));
        assert_eq!(Fixed::from_milli(-7).div_int(2), Fixed::from_milli(-3));
        assert_eq!(Fixed::from_milli(7).div_int(-2), Fixed::from_milli(-3));
        assert_eq!(Fixed::MIN.div_int(-1), Fixed::MAX);
    }

    #[test]
    fn ratio_truncates_toward_zero() {
        assert_eq!(Fixed::ratio(1, 2), fx("0.5"));
        assert_eq!(Fixed::ratio(1, 3), fx("0.333"));
        assert_eq!(Fixed::ratio(-1, 3), fx("-0.333"));
        assert_eq!(Fixed::ratio(1, -3), fx("-0.333"));
        assert_eq!(Fixed::ratio(-2, -3), fx("0.666"));
        assert_eq!(Fixed::ratio(5, 1), fx("5"));
        assert_eq!(Fixed::ratio(i64::MAX, 1), Fixed::MAX);
        assert_eq!(Fixed::ratio(i64::MIN, 1), Fixed::MIN);
        assert_eq!(Fixed::checked_ratio(1, 0), None);
    }

    #[test]
    fn abs_saturates() {
        assert_eq!(fx("-2.5").abs(), fx("2.5"));
        assert_eq!(fx("2.5").abs(), fx("2.5"));
        assert_eq!(Fixed::MIN.abs(), Fixed::MAX);
        assert_eq!(Fixed::from_milli(i64::MIN + 1).abs(), Fixed::MAX);
    }

    #[test]
    fn floor_and_ceil_with_negatives() {
        for (s, floor, ceil) in [
            ("0", 0, 0),
            ("1", 1, 1),
            ("1.5", 1, 2),
            ("0.001", 0, 1),
            ("-0.001", -1, 0),
            ("-1", -1, -1),
            ("-1.5", -2, -1),
            ("-2.999", -3, -2),
            ("-2.001", -3, -2),
        ] {
            let v = fx(s);
            assert_eq!(v.floor_int(), floor, "floor({s})");
            assert_eq!(v.ceil_int(), ceil, "ceil({s})");
        }
        assert_eq!(Fixed::MAX.ceil_int(), i64::MAX / 1000 + 1);
        assert_eq!(Fixed::MIN.floor_int(), i64::MIN.div_euclid(1000));
    }

    #[test]
    fn ord_min_max_clamp() {
        let (a, b) = (fx("-1.5"), fx("2"));
        assert!(a < b);
        assert_eq!(a.min(b), a);
        assert_eq!(a.max(b), b);
        assert_eq!(fx("5").clamp(a, b), b);
        assert_eq!(fx("-5").clamp(a, b), a);
        assert_eq!(fx("0.5").clamp(a, b), fx("0.5"));
    }

    #[test]
    fn sum_saturates() {
        let total: Fixed = [fx("1.5"), fx("2.5"), fx("-1")].into_iter().sum();
        assert_eq!(total, fx("3"));
        let big: Fixed = [Fixed::MAX, Fixed::ONE].into_iter().sum();
        assert_eq!(big, Fixed::MAX);
    }

    #[test]
    fn from_f64_load_accepts_valid() {
        assert_eq!(Fixed::from_f64_load(0.29), Ok(Fixed::from_milli(290)));
        assert_eq!(Fixed::from_f64_load(0.001), Ok(Fixed::from_milli(1)));
        assert_eq!(
            Fixed::from_f64_load(-123456.789),
            Ok(Fixed::from_milli(-123_456_789))
        );
        assert_eq!(Fixed::from_f64_load(0.0), Ok(Fixed::ZERO));
        assert_eq!(Fixed::from_f64_load(-0.0), Ok(Fixed::ZERO));
        assert_eq!(Fixed::from_f64_load(3.0), Ok(Fixed::from_int(3)));
        assert_eq!(Fixed::from_f64_load(-0.25), Ok(fx("-0.25")));
        // 大きな値でも小数 3 桁以内なら ε 判定に左右されず通る
        assert_eq!(
            Fixed::from_f64_load(1_000_000_000.123),
            Ok(Fixed::from_milli(1_000_000_000_123))
        );
    }

    #[test]
    fn from_f64_load_rejects_invalid() {
        assert_eq!(Fixed::from_f64_load(0.0005), Err(FixedError::TooPrecise));
        assert_eq!(Fixed::from_f64_load(0.2905), Err(FixedError::TooPrecise));
        assert_eq!(Fixed::from_f64_load(-0.0001), Err(FixedError::TooPrecise));
        assert_eq!(Fixed::from_f64_load(1e-7), Err(FixedError::TooPrecise));
        assert_eq!(Fixed::from_f64_load(f64::NAN), Err(FixedError::NotFinite));
        assert_eq!(
            Fixed::from_f64_load(f64::INFINITY),
            Err(FixedError::NotFinite)
        );
        assert_eq!(
            Fixed::from_f64_load(f64::NEG_INFINITY),
            Err(FixedError::NotFinite)
        );
        assert_eq!(Fixed::from_f64_load(1e300), Err(FixedError::OutOfRange));
        assert_eq!(Fixed::from_f64_load(-1e300), Err(FixedError::OutOfRange));
        assert_eq!(Fixed::from_f64_load(1e16), Err(FixedError::OutOfRange));
        assert_eq!(Fixed::from_f64_load(-1e16), Err(FixedError::OutOfRange));
    }

    #[test]
    fn display_formats() {
        assert_eq!(fx("1.5").to_string(), "1.5");
        assert_eq!(fx("-0.25").to_string(), "-0.25");
        assert_eq!(fx("3").to_string(), "3");
        assert_eq!(fx("3.000").to_string(), "3");
        assert_eq!(fx("0.001").to_string(), "0.001");
        assert_eq!(fx("-0.001").to_string(), "-0.001");
        assert_eq!(fx("10.050").to_string(), "10.05");
        assert_eq!(Fixed::ZERO.to_string(), "0");
        assert_eq!(Fixed::MAX.to_string(), "9223372036854775.807");
        assert_eq!(Fixed::MIN.to_string(), "-9223372036854775.808");
    }

    #[test]
    fn from_str_accepts_and_rejects() {
        assert_eq!("1.5".parse::<Fixed>(), Ok(Fixed::from_milli(1500)));
        assert_eq!("-0.001".parse::<Fixed>(), Ok(Fixed::from_milli(-1)));
        assert_eq!("3".parse::<Fixed>(), Ok(Fixed::from_int(3)));
        assert_eq!("-0".parse::<Fixed>(), Ok(Fixed::ZERO));
        assert_eq!("0.5".parse::<Fixed>(), Ok(Fixed::from_milli(500)));
        assert_eq!("007.010".parse::<Fixed>(), Ok(Fixed::from_milli(7010)));
        assert_eq!("9223372036854775.807".parse::<Fixed>(), Ok(Fixed::MAX));
        assert_eq!("-9223372036854775.808".parse::<Fixed>(), Ok(Fixed::MIN));
        // 小数 4 桁以上
        assert_eq!("0.0001".parse::<Fixed>(), Err(FixedError::TooPrecise));
        assert_eq!("1.2345".parse::<Fixed>(), Err(FixedError::TooPrecise));
        assert_eq!("1.0000".parse::<Fixed>(), Err(FixedError::TooPrecise));
        // 範囲外
        assert_eq!(
            "9223372036854775.808".parse::<Fixed>(),
            Err(FixedError::OutOfRange)
        );
        assert_eq!(
            "-9223372036854775.809".parse::<Fixed>(),
            Err(FixedError::OutOfRange)
        );
        assert_eq!(
            "99999999999999999999999999999999999999999".parse::<Fixed>(),
            Err(FixedError::OutOfRange)
        );
        // 形式エラー
        for bad in [
            "", "-", ".", "1.", ".5", "abc", "1e3", "NaN", "inf", "--1", "+1", "1 .5", " 1", "1,5",
        ] {
            assert!(
                matches!(bad.parse::<Fixed>(), Err(FixedError::InvalidFormat(_))),
                "{bad:?} は InvalidFormat になるべき"
            );
        }
    }

    #[test]
    fn roundtrip_display_from_str_and_f64() {
        for raw in [
            0,
            1,
            -1,
            10,
            290,
            999,
            1000,
            1001,
            -123_456_789,
            1_000_000_000_123,
            i64::MAX,
            i64::MIN,
        ] {
            let v = Fixed::from_milli(raw);
            assert_eq!(
                v.to_string().parse::<Fixed>(),
                Ok(v),
                "Display/FromStr raw={raw}"
            );
        }
        // f64 経由 (f64 で厳密に表せる範囲)
        for raw in [0i64, 1, -1, 290, 1500, -123_456_789, 4_503_599_627_370] {
            let v = Fixed::from_milli(raw);
            let as_f64: f64 = v.to_string().parse().unwrap();
            assert_eq!(Fixed::from_f64_load(as_f64), Ok(v), "f64 raw={raw}");
        }
    }

    #[test]
    fn serde_deserialize_numbers_and_strings() {
        let de = |s: &str| serde_json::from_str::<Fixed>(s);
        assert_eq!(de("3").unwrap(), Fixed::from_int(3));
        assert_eq!(de("-3").unwrap(), Fixed::from_int(-3));
        assert_eq!(de("1.5").unwrap(), fx("1.5"));
        assert_eq!(de("0.29").unwrap(), fx("0.29"));
        assert_eq!(de("-123456.789").unwrap(), Fixed::from_milli(-123_456_789));
        assert_eq!(de("\"1.5\"").unwrap(), fx("1.5"));
        assert_eq!(de("\"-0.001\"").unwrap(), Fixed::from_milli(-1));
        assert_eq!(de("\"3\"").unwrap(), Fixed::from_int(3));
        // エラー
        assert!(de("0.0005").is_err());
        assert!(de("0.2905").is_err());
        assert!(de("\"0.0001\"").is_err());
        assert!(de("\"abc\"").is_err());
        assert!(de("null").is_err());
        assert!(de("true").is_err());
        assert!(de("9223372036854776").is_err()); // i64 に収まるが * 1000 が範囲外
        assert!(de("18446744073709551615").is_err()); // u64::MAX
    }

    #[test]
    fn serde_serialize_as_string() {
        assert_eq!(serde_json::to_string(&fx("1.5")).unwrap(), "\"1.5\"");
        assert_eq!(serde_json::to_string(&fx("-0.25")).unwrap(), "\"-0.25\"");
        assert_eq!(serde_json::to_string(&Fixed::from_int(3)).unwrap(), "\"3\"");
        let back: Fixed =
            serde_json::from_str(&serde_json::to_string(&Fixed::MIN).unwrap()).unwrap();
        assert_eq!(back, Fixed::MIN);
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Holder {
            v: Fixed,
        }
        let h: Holder = serde_json::from_str(r#"{"v": 2.5}"#).unwrap();
        assert_eq!(h.v, fx("2.5"));
        assert_eq!(serde_json::to_string(&h).unwrap(), r#"{"v":"2.5"}"#);
    }

    /// 1 万回の乗除算チェーン。入力列は自前の LCG で作るので `Fixed` 以外の実装に依存しない。
    /// 結果は独立実装 (Python の任意精度整数) でも検算済み。実装を変えてこの値が変わったら
    /// 決定論が壊れている。
    fn golden_chain() -> (Fixed, u64) {
        let mut lcg: u64 = 0x1234_5678_9ABC_DEF0;
        let mut acc = Fixed::from_int(7);
        let mut fold: u64 = 0xCBF2_9CE4_8422_2325;
        for _ in 0..10_000 {
            lcg = lcg
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            // m: -1.500 ..= 1.499、d: 0.500 ..= 3.499、c: -0.500 ..= 0.499
            let m = Fixed::from_milli(((lcg >> 33) % 3000) as i64 - 1500);
            let d = Fixed::from_milli(((lcg >> 17) % 3000) as i64 + 500);
            let c = Fixed::from_milli(((lcg >> 5) % 1000) as i64 - 500);
            acc = acc * m / d + c;
            fold = (fold ^ acc.raw() as u64).wrapping_mul(0x0000_0100_0000_01B3);
        }
        (acc, fold)
    }

    #[test]
    fn golden_mul_div_chain() {
        let (acc, fold) = golden_chain();
        assert_eq!(acc.raw(), GOLDEN_ACC_RAW, "最終値");
        assert_eq!(fold, GOLDEN_FOLD, "途中経過の FNV-1a 畳み込み");
    }

    const GOLDEN_ACC_RAW: i64 = 701;
    const GOLDEN_FOLD: u64 = 3_300_574_136_830_034_553;

    #[test]
    fn sqrt_is_exact_floor_without_floats() {
        assert_eq!(Fixed::from_int(4).checked_sqrt(), Some(Fixed::from_int(2)));
        assert_eq!(Fixed::from_milli(1500).checked_sqrt(), Some(Fixed::from_milli(1224)));
        assert_eq!(Fixed::from_milli(2300).checked_sqrt(), Some(Fixed::from_milli(1516)));
        assert_eq!(Fixed::ZERO.checked_sqrt(), Some(Fixed::ZERO));
        assert_eq!(Fixed::from_milli(-1).checked_sqrt(), None);
        assert!(Fixed::MAX.checked_sqrt().is_some());
        for n in 0u128..2000 {
            let c = isqrt_ceil_u128(n);
            assert!(c * c >= n && (c == 0 || (c - 1) * (c - 1) < n), "{n}");
        }
        for n in [0u128, 1, 2, 3, 4, 15, 16, 17, 1 << 40, (1 << 64) - 1, u128::MAX] {
            let r = isqrt_u128(n);
            assert!(r * r <= n, "{n}");
            assert!((r + 1).checked_mul(r + 1).is_none_or(|sq| sq > n), "{n}");
        }
    }
}
