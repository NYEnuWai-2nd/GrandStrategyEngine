//! 効果音の合成器 (sfxr 風)。パラメータから、モノラルの PCM (`f32`, 44.1 kHz) を作る。
//!
//! - 音声ファイルは同梱せず、起動時に 1 度だけ全部を合成する (数十 ms)。
//! - ノイズは固定シードの LCG なので、同じパラメータは必ず同じ波形になる (テストで確認)。
//! - どの音も最大振幅が `volume` ちょうどになるよう正規化するので、`[-1, 1]` を超えない。
//! - UI だけの処理で、`gsg-core` のシミュレーションや決定性には触れない。

/// 合成するサンプルレート (Hz)。再生側 (rodio / Web Audio) へもこの値で渡す。
pub const SAMPLE_RATE: u32 = 44_100;

/// 1 つの音の最大の長さ (ミリ秒)。これを超える設定は無効にする。
pub const MAX_TOTAL_MS: f32 = 3000.0;
/// 1 つの音に並べられる音符 (ステップ) の最大数。
pub const MAX_STEPS: usize = 8;

/// 固定のノイズのシード (どの音でも同じ値から始める)。
const NOISE_SEED: u32 = 0x2545_F491;
/// クリック音を避けるための下限 (ミリ秒)。立ち上がり・終わりの減衰はこれ未満にしない。
const MIN_ATTACK_MS: f32 = 1.0;
const MIN_DECAY_MS: f32 = 2.0;

/// 波形。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wave {
    /// 矩形波 (`duty` でパルス幅を変える)。
    Square,
    Triangle,
    Sine,
    /// 周波数の速さで値を取り替えるノイズ (低いほど荒く、高いほどシャーッとする)。
    Noise,
}

impl Wave {
    pub const ALL: [Wave; 4] = [Wave::Square, Wave::Triangle, Wave::Sine, Wave::Noise];

    pub fn key(self) -> &'static str {
        match self {
            Wave::Square => "square",
            Wave::Triangle => "triangle",
            Wave::Sine => "sine",
            Wave::Noise => "noise",
        }
    }

    pub fn from_key(key: &str) -> Option<Wave> {
        Wave::ALL.into_iter().find(|w| w.key() == key)
    }
}

/// 1 つの効果音のパラメータ。
///
/// `steps` が 1 つなら単音、複数なら順に鳴らす (アルペジオ / 短いジングル)。`chord` が真なら同時に鳴らす (和音)。
/// 各ステップに立ち上がり (`attack_ms`) と終わりの減衰 (`decay_ms`) の包絡線がかかる。
#[derive(Clone, Debug, PartialEq)]
pub struct SfxParams {
    pub wave: Wave,
    /// 矩形波のパルス幅 (`0.05..=0.95`、0.5 で正方形)。
    pub duty: f32,
    /// 基準の周波数 (Hz, `20..=12000`)。
    pub freq: f32,
    /// 周波数の変化 (オクターブ/秒, `-4..=4`)。ステップごとに頭から数える。
    pub slide: f32,
    /// 基準周波数からの半音の差 (`-48..=48`, 1〜`MAX_STEPS` 個)。
    pub steps: Vec<f32>,
    /// 真ならステップを順に鳴らさず同時に鳴らす (和音。長さは `step_ms`)。
    pub chord: bool,
    /// 1 ステップの長さ (ミリ秒, `5..=1500`)。
    pub step_ms: f32,
    /// 最後のステップだけの長さ (ミリ秒, `5..=1500`)。ジングルの余韻用。和音では使わない。
    pub last_step_ms: Option<f32>,
    /// 立ち上がり (ミリ秒, `0..=200`)。
    pub attack_ms: f32,
    /// 終わりの減衰 (ミリ秒, `0..=1500`)。ステップの長さを超えるときはステップ全体にかかる。
    pub decay_ms: f32,
    /// ピークの大きさ (`0..=1`)。
    pub volume: f32,
}

impl SfxParams {
    /// 何も鳴らさない音 (既定の読み込みに失敗したときの最後の拠り所)。
    pub fn silent() -> Self {
        Self {
            wave: Wave::Square,
            duty: 0.5,
            freq: 440.0,
            slide: 0.0,
            steps: vec![0.0],
            chord: false,
            step_ms: 10.0,
            last_step_ms: None,
            attack_ms: 1.0,
            decay_ms: 5.0,
            volume: 0.0,
        }
    }

    /// 全体の長さ (ミリ秒)。
    pub fn total_ms(&self) -> f32 {
        if self.chord {
            self.step_ms
        } else {
            let n = self.steps.len().max(1);
            self.step_ms * (n - 1) as f32 + self.last_step_ms.unwrap_or(self.step_ms)
        }
    }

    /// 各ステップの長さ (サンプル数)。和音は 1 つ。
    fn segment_lens(&self) -> Vec<usize> {
        if self.chord {
            return vec![ms_to_samples(self.step_ms)];
        }
        let n = self.steps.len().max(1);
        (0..n)
            .map(|i| ms_to_samples(if i + 1 == n { self.last_step_ms.unwrap_or(self.step_ms) } else { self.step_ms }))
            .collect()
    }
}

fn ms_to_samples(ms: f32) -> usize {
    ((ms.max(0.0) / 1000.0) * SAMPLE_RATE as f32).round() as usize
}

/// 次のノイズ値 `[-1, 1)` (線形合同法の上位 24 bit)。
fn next_noise(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*state >> 8) as f32 / 8_388_608.0) * 2.0 - 1.0
}

/// 1 ステップ分の包絡線 (0..1)。立ち上がりは直線、減衰は 2 次曲線で尻すぼみにする。
fn envelope(i: usize, n: usize, attack: usize, decay: usize) -> f32 {
    let mut e = 1.0;
    if attack > 0 && i < attack {
        e = i as f32 / attack as f32;
    }
    let release_start = n.saturating_sub(decay);
    if decay > 0 && i >= release_start {
        let x = (i - release_start) as f32 / decay as f32;
        e *= (1.0 - x).max(0.0).powi(2);
    }
    e
}

/// 1 つの声を `buf` へ足し込む (`semitones` は基準からの半音の差)。
fn add_voice(buf: &mut [f32], p: &SfxParams, semitones: f32) {
    let n = buf.len();
    if n == 0 {
        return;
    }
    let sr = SAMPLE_RATE as f64;
    let attack = ms_to_samples(p.attack_ms.max(MIN_ATTACK_MS)).min(n);
    let decay = ms_to_samples(p.decay_ms.max(MIN_DECAY_MS)).min(n.saturating_sub(attack).max(1));
    let base = f64::from(p.freq) * 2f64.powf(f64::from(semitones) / 12.0);
    let mut phase = 0.0f64;
    let mut noise_state = NOISE_SEED;
    let mut held = next_noise(&mut noise_state);
    for (i, out) in buf.iter_mut().enumerate() {
        let t = i as f64 / sr;
        let freq = (base * 2f64.powf(f64::from(p.slide) * t)).clamp(10.0, 20_000.0);
        phase += freq / sr;
        let wrapped = phase >= 1.0;
        if wrapped {
            phase -= phase.floor();
        }
        let v = match p.wave {
            Wave::Square => {
                if phase < f64::from(p.duty) {
                    1.0
                } else {
                    -1.0
                }
            }
            Wave::Triangle => (4.0 * (phase - 0.5).abs() - 1.0) as f32,
            Wave::Sine => (phase * std::f64::consts::TAU).sin() as f32,
            Wave::Noise => {
                if wrapped {
                    held = next_noise(&mut noise_state);
                }
                held
            }
        };
        *out += v * envelope(i, n, attack, decay);
    }
}

/// パラメータから PCM を作る。長さは `total_ms()` 相当、最大振幅は `volume`、NaN は出さない。
pub fn render(p: &SfxParams) -> Vec<f32> {
    let lens = p.segment_lens();
    let total: usize = lens.iter().sum();
    let mut out = vec![0.0f32; total];
    if p.chord {
        for &semi in &p.steps {
            add_voice(&mut out, p, semi);
        }
    } else {
        let mut offset = 0;
        for (i, len) in lens.iter().enumerate() {
            let semi = p.steps.get(i).copied().unwrap_or(0.0);
            add_voice(&mut out[offset..offset + len], p, semi);
            offset += len;
        }
    }
    let peak = out.iter().fold(0.0f32, |m, v| if v.is_finite() { m.max(v.abs()) } else { m });
    let gain = if peak > 0.0 { p.volume.clamp(0.0, 1.0) / peak } else { 0.0 };
    for v in &mut out {
        *v = if v.is_finite() { (*v * gain).clamp(-1.0, 1.0) } else { 0.0 };
    }
    out
}

/// 16 bit モノラル PCM の WAV (試聴用の書き出し。テストと `tools` からだけ使い、製品には載せない)。
#[cfg(test)]
pub fn wav_bytes(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    b.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(wave: Wave) -> SfxParams {
        SfxParams { wave, freq: 440.0, step_ms: 100.0, attack_ms: 2.0, decay_ms: 40.0, volume: 0.5, ..SfxParams::silent() }
    }

    #[test]
    fn length_follows_steps_chord_and_last_step() {
        let sr = SAMPLE_RATE as f32;
        let single = render(&params(Wave::Square));
        assert_eq!(single.len(), (0.1 * sr).round() as usize);
        let seq = SfxParams { steps: vec![0.0, 4.0, 7.0], ..params(Wave::Square) };
        assert_eq!(render(&seq).len(), 3 * single.len());
        let held = SfxParams { last_step_ms: Some(300.0), ..seq.clone() };
        assert_eq!(render(&held).len(), 2 * single.len() + (0.3 * sr).round() as usize);
        assert!((held.total_ms() - 500.0).abs() < 1e-3);
        let chord = SfxParams { chord: true, ..seq };
        assert_eq!(render(&chord).len(), single.len(), "和音は 1 ステップの長さ");
    }

    #[test]
    fn every_wave_is_finite_in_range_and_peaks_at_volume() {
        for wave in Wave::ALL {
            let p = SfxParams { slide: -1.5, steps: vec![0.0, 7.0], ..params(wave) };
            let pcm = render(&p);
            assert!(!pcm.is_empty());
            assert!(pcm.iter().all(|v| v.is_finite() && (-1.0..=1.0).contains(v)), "{wave:?}");
            let peak = pcm.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((peak - 0.5).abs() < 1e-4, "{wave:?}: ピークは volume (0.5): {peak}");
        }
    }

    #[test]
    fn extreme_values_never_produce_nan_or_overflow() {
        let p = SfxParams {
            wave: Wave::Sine,
            freq: 12_000.0,
            slide: 4.0,
            steps: vec![48.0, -48.0, 48.0],
            step_ms: 5.0,
            attack_ms: 200.0,
            decay_ms: 1500.0,
            volume: 1.0,
            ..SfxParams::silent()
        };
        let pcm = render(&p);
        assert!(pcm.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        let zero = render(&SfxParams { volume: 0.0, ..p });
        assert!(zero.iter().all(|v| *v == 0.0), "volume 0 は無音");
    }

    #[test]
    fn noise_is_deterministic_and_actually_noisy() {
        let a = render(&params(Wave::Noise));
        let b = render(&params(Wave::Noise));
        assert_eq!(a, b, "固定シードなので毎回同じ");
        let distinct = a.iter().map(|v| v.to_bits()).collect::<std::collections::BTreeSet<_>>().len();
        assert!(distinct > 100, "ノイズなので値がばらける: {distinct}");
        let faster = render(&SfxParams { freq: 2000.0, ..params(Wave::Noise) });
        assert_ne!(a, faster, "周波数で荒さが変わる");
    }

    #[test]
    fn envelope_fades_in_and_out_without_clicks() {
        let pcm = render(&params(Wave::Square));
        assert!(pcm[0].abs() < 0.05, "立ち上がりは 0 から: {}", pcm[0]);
        assert!(pcm[pcm.len() - 1].abs() < 0.01, "終わりは 0 へ減衰: {}", pcm[pcm.len() - 1]);
        let mid = pcm[pcm.len() / 3].abs();
        assert!(mid > 0.4, "中ほどは (正規化後) ほぼ満振幅: {mid}");
    }

    #[test]
    fn slide_changes_pitch_over_time() {
        let zero_crossings = |pcm: &[f32]| pcm.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        let flat = render(&SfxParams { wave: Wave::Sine, decay_ms: 2.0, ..params(Wave::Sine) });
        let up = render(&SfxParams { wave: Wave::Sine, slide: 2.0, decay_ms: 2.0, ..params(Wave::Sine) });
        assert!(zero_crossings(&up) > zero_crossings(&flat), "上昇スライドは周期が増える");
    }

    #[test]
    fn wav_header_is_well_formed() {
        let wav = wav_bytes(&render(&params(Wave::Triangle)));
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_len);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), SAMPLE_RATE);
    }
}
