//! 決定論 PRNG [`SimRng`] (xoshiro256** + SplitMix64 シード展開)。
//!
//! 外部クレートを使わず自前実装する (プラットフォーム・クレート更新で乱数列が変わらないように)。
//! 演算はすべて `u64` の wrapping 演算とビット演算のみで、デバッグ・リリースで同一の結果になる。
//!
//! 参照実装: David Blackman & Sebastiano Vigna, <https://prng.di.unimi.it/>
//! (`xoshiro256starstar.c` / `splitmix64.c`)。

use crate::fixed::Fixed;

/// SplitMix64 の 1 ステップ。`state` を進めて 64bit を返す (シード展開専用)。
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// シミュレーション用の決定論 PRNG (xoshiro256**)。
///
/// シミュレーション処理からは `World::rng_mut()` 経由でのみ使う。内部状態は
/// [`SimRng::state`] で読め、`World::state_hash` の対象になる。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SimRng {
    s: [u64; 4],
}

impl Default for SimRng {
    /// `SimRng::from_seed(0)`。
    fn default() -> Self {
        Self::from_seed(0)
    }
}

impl SimRng {
    /// `seed` を SplitMix64 で 4 語に展開して初期化する (参照実装の推奨手順)。
    /// SplitMix64 は 4 連続で 0 を出さないので、全 0 の禁止状態にはならない。
    pub fn from_seed(seed: u64) -> Self {
        let mut sm = seed;
        let s = [
            splitmix64(&mut sm),
            splitmix64(&mut sm),
            splitmix64(&mut sm),
            splitmix64(&mut sm),
        ];
        Self { s }
    }

    /// 内部状態を直接与える (テスト・検証用)。全 0 は xoshiro の禁止状態なので `None`。
    pub fn from_state(s: [u64; 4]) -> Option<Self> {
        (s != [0; 4]).then_some(Self { s })
    }

    /// 内部状態 (ハッシュ・リプレイ検証用)。
    pub fn state(&self) -> [u64; 4] {
        self.s
    }

    /// 次の 64bit (xoshiro256**)。
    pub fn next_u64(&mut self) -> u64 {
        let s = &mut self.s;
        let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }

    /// `[0, n)` の一様乱数。偏りのない棄却法 (`2^64 mod n` 未満の値を捨てる)。
    ///
    /// # Panics
    /// `n == 0` のとき。
    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0, "SimRng::below: n must be > 0");
        // 2^64 mod n。これ未満の値を捨てると、残りの個数は n の倍数になる。
        let threshold = n.wrapping_neg() % n;
        loop {
            let r = self.next_u64();
            if r >= threshold {
                return r % n;
            }
        }
    }

    /// `[lo, hi]` の一様乱数 (両端を含む)。
    ///
    /// # Panics
    /// `lo > hi` のとき。
    pub fn range_inclusive(&mut self, lo: i64, hi: i64) -> i64 {
        assert!(lo <= hi, "SimRng::range_inclusive: lo ({lo}) > hi ({hi})");
        // 幅 - 1 は u64 に収まる (最大 2^64 - 1)。
        let span_minus_one = hi.wrapping_sub(lo) as u64;
        let offset = match span_minus_one.checked_add(1) {
            Some(span) => self.below(span),
            None => self.next_u64(), // i64 全域
        };
        lo.wrapping_add(offset as i64)
    }

    /// 確率 `p / 1000` で `true`。`p >= 1000` は常に真、`p == 0` は常に偽。
    ///
    /// `p` の値に関わらず **常に `below(1000)` を 1 回呼ぶ** ので、乱数列の消費位置は
    /// `p` に依存しない (確率データを変えても後続の乱数がずれない)。
    pub fn chance_permille(&mut self, p: u32) -> bool {
        let roll = self.below(1000);
        p >= 1000 || roll < u64::from(p)
    }

    /// `[0, 1)` を 1/1000 刻みで返す (`Fixed::from_milli(below(1000))`)。
    pub fn fixed_unit(&mut self) -> Fixed {
        Fixed::from_milli(self.below(1000) as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SplitMix64 の既知ベクタ。
    /// 出典: 参照実装 <https://prng.di.unimi.it/splitmix64.c> を `x = 0` から実行した最初の 4 出力
    /// (先頭 `0xe220a8397b1dcdaf` は Java `SplittableRandom` / 多数の移植のテストでも使われる値)。
    #[test]
    fn splitmix64_known_vector_seed_zero() {
        let mut s = 0u64;
        let out: Vec<u64> = (0..4).map(|_| splitmix64(&mut s)).collect();
        assert_eq!(
            out,
            [
                0xe220_a839_7b1d_cdaf,
                0x6e78_9e6a_a1b9_65f4,
                0x06c4_5d18_8009_454f,
                0xf88b_b8a8_724c_81ec
            ]
        );
    }

    /// xoshiro256** の既知ベクタ。
    /// 出典: 参照実装 <https://prng.di.unimi.it/xoshiro256starstar.c> を状態 `[1, 2, 3, 4]` から実行した
    /// 最初の 10 出力 (Rust `rand_xoshiro` クレートの `Xoshiro256StarStar` テストベクタと同一)。
    #[test]
    fn xoshiro256starstar_known_vector_state_1234() {
        let mut rng = SimRng::from_state([1, 2, 3, 4]).unwrap();
        let out: Vec<u64> = (0..10).map(|_| rng.next_u64()).collect();
        assert_eq!(
            out,
            [
                11520,
                0,
                1509978240,
                1215971899390074240,
                1216172134540287360,
                607988272756665600,
                16172922978634559625,
                8476171486693032832,
                10595114339597558777,
                2904607092377533576
            ]
        );
    }

    /// `from_seed(0)` = SplitMix64(0) の 4 出力を状態にした xoshiro256** (ゴールデン値)。
    #[test]
    fn from_seed_zero_golden() {
        let mut rng = SimRng::from_seed(0);
        assert_eq!(
            rng.state(),
            [
                0xe220_a839_7b1d_cdaf,
                0x6e78_9e6a_a1b9_65f4,
                0x06c4_5d18_8009_454f,
                0xf88b_b8a8_724c_81ec
            ]
        );
        let out: Vec<u64> = (0..4).map(|_| rng.next_u64()).collect();
        assert_eq!(
            out,
            [
                0x99ec_5f36_cb75_f2b4,
                0xbf6e_1f78_4956_452a,
                0x1a5f_849d_4933_e6e0,
                0x6aa5_94f1_262d_2d2c
            ]
        );
        assert_eq!(SimRng::default(), SimRng::from_seed(0));
    }

    #[test]
    fn from_state_rejects_all_zero() {
        assert!(SimRng::from_state([0; 4]).is_none());
    }

    #[test]
    fn same_seed_same_sequence_different_seed_differs() {
        let mut a = SimRng::from_seed(42);
        let mut b = SimRng::from_seed(42);
        let mut c = SimRng::from_seed(43);
        let xa: Vec<u64> = (0..100).map(|_| a.next_u64()).collect();
        let xb: Vec<u64> = (0..100).map(|_| b.next_u64()).collect();
        let xc: Vec<u64> = (0..100).map(|_| c.next_u64()).collect();
        assert_eq!(xa, xb);
        assert_ne!(xa, xc);
        assert_eq!(a.state(), b.state());
    }

    #[test]
    fn below_stays_in_range_and_covers_all_values() {
        let mut rng = SimRng::from_seed(7);
        let mut seen = [0u32; 7];
        for _ in 0..7000 {
            let v = rng.below(7);
            seen[v as usize] += 1;
        }
        assert!(seen.iter().all(|&c| c > 800), "{seen:?}");
        for n in [1, 2, 3, 1000, u64::MAX, (1 << 63) + 1] {
            for _ in 0..100 {
                assert!(rng.below(n) < n);
            }
        }
        assert_eq!(rng.below(1), 0);
    }

    #[test]
    fn below_rejects_the_biased_zone() {
        // n = 2^63 + 1 なら閾値 = 2^64 mod n = 2^63 - 1。それ未満の生値は捨てられる。
        // 状態 [1,2,3,4] の出力は 1〜6 番目がすべて閾値未満なので捨てられ、
        // 7 番目 16172922978634559625 から結果を作る (単純剰余なら 1 番目の 11520 を返してしまう)。
        let n = (1u64 << 63) + 1;
        let mut rng = SimRng::from_state([1, 2, 3, 4]).unwrap();
        let v = rng.below(n);
        let mut raw = SimRng::from_state([1, 2, 3, 4]).unwrap();
        let threshold = n.wrapping_neg() % n;
        let expected = loop {
            let r = raw.next_u64();
            if r >= threshold {
                break r % n;
            }
        };
        assert_eq!(v, expected);
        assert_ne!(v, 11520, "単純剰余の結果ではない");
        assert_eq!(v, 16_172_922_978_634_559_625 - n);
        assert_eq!(rng.state(), raw.state());
    }

    #[test]
    #[should_panic(expected = "n must be > 0")]
    fn below_zero_panics() {
        SimRng::from_seed(0).below(0);
    }

    #[test]
    fn range_inclusive_bounds() {
        let mut rng = SimRng::from_seed(1);
        let mut lo_seen = false;
        let mut hi_seen = false;
        for _ in 0..2000 {
            let v = rng.range_inclusive(-3, 3);
            assert!((-3..=3).contains(&v));
            lo_seen |= v == -3;
            hi_seen |= v == 3;
        }
        assert!(lo_seen && hi_seen);
        assert_eq!(rng.range_inclusive(5, 5), 5);
        // 全域・端の幅でもオーバーフローしない。
        let _ = rng.range_inclusive(i64::MIN, i64::MAX);
        for _ in 0..100 {
            let v = rng.range_inclusive(i64::MAX - 1, i64::MAX);
            assert!(v >= i64::MAX - 1);
            let v = rng.range_inclusive(i64::MIN, i64::MIN + 1);
            assert!(v <= i64::MIN + 1);
        }
    }

    #[test]
    #[should_panic(expected = "lo (1) > hi (0)")]
    fn range_inclusive_inverted_panics() {
        SimRng::from_seed(0).range_inclusive(1, 0);
    }

    #[test]
    fn chance_permille_edges_and_constant_consumption() {
        let mut rng = SimRng::from_seed(3);
        assert!((0..1000).all(|_| rng.chance_permille(1000)));
        assert!((0..1000).all(|_| rng.chance_permille(u32::MAX)));
        assert!((0..1000).all(|_| !rng.chance_permille(0)));
        let hits = (0..10_000).filter(|_| rng.chance_permille(250)).count();
        assert!((2200..2800).contains(&hits), "{hits}");

        // p に関わらず乱数列の消費量は同じ。
        let mut a = SimRng::from_seed(9);
        let mut b = SimRng::from_seed(9);
        for _ in 0..100 {
            a.chance_permille(0);
            b.chance_permille(1000);
        }
        assert_eq!(a.state(), b.state());
    }

    #[test]
    fn fixed_unit_is_in_unit_interval_with_milli_steps() {
        let mut rng = SimRng::from_seed(11);
        let mut twin = SimRng::from_seed(11);
        for _ in 0..1000 {
            let f = rng.fixed_unit();
            assert!((0..1000).contains(&f.raw()), "{}", f.raw());
            assert_eq!(f.raw(), twin.below(1000) as i64);
        }
    }
}
