//! 効果音の音声ファイル (`sfx.json` の `"file"`)。WAV と OGG Vorbis だけ (MP3 は扱わない)。
//!
//! - エンジンは音声ファイルを同梱しない。ファイルはシナリオが持ち、`<シナリオ>/data/` からの相対パスで指す
//!   (ライセンスはシナリオ側の責任)。
//! - Native は起動時にデコードして、合成音と同じ形 (モノラル・`SAMPLE_RATE` の `f32` PCM) に直す。
//!   Web は使うときに fetch して `decodeAudioData` する (`web_audio`)。
//! - 無い・壊れている・大きすぎる・長すぎるファイルは 1 行のログを出して合成音のまま。panic しない。
//!
//! 将来の BGM (ループする別チャンネル) は、同じ `ClipKind` / デコードを使い回せるようにしてある (まだ実装しない)。

use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
use super::synth::SAMPLE_RATE;

/// 読み込むファイルの大きさの上限 (バイト)。
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// 1 つの効果音の長さの上限 (秒)。
pub const MAX_CLIP_SECS: f32 = 10.0;
/// `"file"` のパスの長さの上限 (文字)。
const MAX_PATH_CHARS: usize = 200;

/// 対応する音声ファイルの形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Wav,
    Ogg,
}

impl ClipKind {
    /// 拡張子 (大小文字は区別しない) から。`.wav` / `.ogg` だけ。
    pub fn from_path(path: &str) -> Option<ClipKind> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "wav" => Some(ClipKind::Wav),
            "ogg" => Some(ClipKind::Ogg),
            _ => None,
        }
    }
}

/// `"file"` の値を検証する。`data/` からの相対パスで、`/` 区切り。絶対パス・`..`・ドライブ名・対応外の拡張子は拒否する。
/// 戻り値は (正規化したパス, 形式)。
pub fn validate_rel_path(path: &str) -> Result<(String, ClipKind), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("のパスが空です".to_string());
    }
    if path.chars().count() > MAX_PATH_CHARS {
        return Err(format!("のパスが {MAX_PATH_CHARS} 文字を超えています"));
    }
    if path.contains('\\') || path.contains(':') || path.starts_with('/') {
        return Err("のパスは `sfx/tap.ogg` のように `/` 区切りの相対パスにしてください".to_string());
    }
    if path.chars().any(|c| c.is_control() || matches!(c, '?' | '#' | '%')) {
        return Err("のパスに制御文字・`?`・`#`・`%` は使えません".to_string());
    }
    if path.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
        return Err("のパスに `.` / `..` / 空の区切りは使えません".to_string());
    }
    let kind = ClipKind::from_path(path).ok_or_else(|| "は .wav か .ogg のファイルにしてください (MP3 は使えません)".to_string())?;
    Ok((path.to_string(), kind))
}

/// デコード済みの音を、合成音と同じ形 (モノラル・`SAMPLE_RATE`・`[-1, 1]`) にそろえる。`volume` は倍率。
#[cfg(not(target_arch = "wasm32"))]
fn normalize(interleaved: &[f32], channels: usize, rate: u32, volume: f32) -> Vec<f32> {
    let channels = channels.max(1);
    let mono: Vec<f32> = interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    let resampled = if rate == SAMPLE_RATE || mono.len() < 2 {
        mono
    } else {
        // 線形補間 (効果音なので十分)。
        let ratio = f64::from(rate) / f64::from(SAMPLE_RATE);
        let out_len = ((mono.len() as f64) / ratio).floor() as usize;
        (0..out_len)
            .map(|i| {
                let pos = i as f64 * ratio;
                let k = pos.floor() as usize;
                let frac = (pos - k as f64) as f32;
                let a = mono[k.min(mono.len() - 1)];
                let b = mono[(k + 1).min(mono.len() - 1)];
                a + (b - a) * frac
            })
            .collect()
    };
    resampled
        .into_iter()
        .map(|v| if v.is_finite() { (v * volume).clamp(-1.0, 1.0) } else { 0.0 })
        .collect()
}

/// WAV / OGG Vorbis のバイト列をデコードして、モノラル・`SAMPLE_RATE` の PCM にする (Native)。
/// どんな入力でも panic しない (デコーダの想定外の panic も `Err` にする)。
#[cfg(not(target_arch = "wasm32"))]
pub fn decode(bytes: &[u8], kind: ClipKind, volume: f32) -> Result<Vec<f32>, String> {
    if bytes.is_empty() {
        return Err("空のファイルです".to_string());
    }
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{} MB を超えています", MAX_FILE_BYTES / (1024 * 1024)));
    }
    let owned = bytes.to_vec();
    std::panic::catch_unwind(move || decode_inner(owned, kind, volume))
        .unwrap_or_else(|_| Err("デコード中に異常が起きました".to_string()))
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_inner(bytes: Vec<u8>, kind: ClipKind, volume: f32) -> Result<Vec<f32>, String> {
    use rodio::{Decoder, Source};
    let cursor = std::io::Cursor::new(bytes);
    let decoder = match kind {
        ClipKind::Wav => Decoder::new_wav(cursor),
        ClipKind::Ogg => Decoder::new_vorbis(cursor),
    }
    .map_err(|e| format!("{kind:?} として読めません ({e})"))?;
    let channels = usize::from(decoder.channels().get());
    let rate = decoder.sample_rate().get();
    if !(8_000..=192_000).contains(&rate) || channels > 8 {
        return Err(format!("サンプルレート {rate} Hz / {channels} ch には対応していません"));
    }
    let max_samples = (f64::from(MAX_CLIP_SECS) * f64::from(rate)) as usize * channels;
    let mut interleaved = Vec::new();
    for sample in decoder {
        if interleaved.len() >= max_samples {
            return Err(format!("{MAX_CLIP_SECS} 秒を超えています"));
        }
        interleaved.push(sample);
    }
    let pcm = normalize(&interleaved, channels, rate, volume.clamp(0.0, 1.0));
    if pcm.is_empty() {
        return Err("音が入っていません".to_string());
    }
    Ok(pcm)
}

/// ファイルを読んでデコードする (Native)。大きさは読む前に調べる。
#[cfg(not(target_arch = "wasm32"))]
pub fn load(path: &Path, kind: ClipKind, volume: f32) -> Result<Vec<f32>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("読めません ({e})"))?;
    if !meta.is_file() {
        return Err("ファイルではありません".to_string());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("{} MB を超えています", MAX_FILE_BYTES / (1024 * 1024)));
    }
    let bytes = gsg_core::vfs::read(path).map_err(|e| format!("読めません ({e})"))?;
    decode(&bytes, kind, volume)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_must_be_relative_wav_or_ogg() {
        assert_eq!(validate_rel_path("sfx/tap.ogg").unwrap(), ("sfx/tap.ogg".to_string(), ClipKind::Ogg));
        assert_eq!(validate_rel_path(" a.WAV ").unwrap(), ("a.WAV".to_string(), ClipKind::Wav));
        for bad in [
            "", "   ", "/etc/passwd.wav", "C:/x.wav", "..\\x.wav", "../x.wav", "a/../b.wav", "a//b.wav", "./a.wav", "a.mp3", "a.flac", "noext",
            "dir/", "sfx/%2e%2e/a.wav", "sfx/a.wav?x=1", "sfx/a.wav#frag", "sfx/a\0.wav",
        ] {
            assert!(validate_rel_path(bad).is_err(), "{bad:?} は拒否する");
        }
        assert!(validate_rel_path(&format!("{}.wav", "a".repeat(300))).is_err());
    }
}

/// 他のテストが使う、組み立てた WAV と生成した OGG。
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn wav16_for_tests(channels: u16, rate: u32, interleaved: &[i16]) -> Vec<u8> {
    decode_tests::wav16(channels, rate, interleaved)
}

/// `testdata/sine_440_mono.ogg` の中身 (`decode_tests::SINE_OGG`)。
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) const SINE_OGG_FOR_TESTS: &[u8] = decode_tests::SINE_OGG;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod decode_tests {
    use super::*;
    use crate::audio::synth;

    /// 16 bit PCM の WAV (テスト用に組み立てる。第三者の音は使わない)。
    pub(crate) fn wav16(channels: u16, rate: u32, interleaved: &[i16]) -> Vec<u8> {
        let data_len = (interleaved.len() * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for s in interleaved {
            b.extend_from_slice(&s.to_le_bytes());
        }
        b
    }

    fn sine16(rate: u32, ms: u32, amp: f32) -> Vec<i16> {
        (0..(rate * ms / 1000))
            .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * amp * 32767.0) as i16)
            .collect()
    }

    #[test]
    fn mono_wav_at_the_synth_rate_decodes_as_is() {
        let pcm16 = sine16(synth::SAMPLE_RATE, 100, 0.5);
        let out = decode(&wav16(1, synth::SAMPLE_RATE, &pcm16), ClipKind::Wav, 1.0).unwrap();
        assert_eq!(out.len(), pcm16.len());
        let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.5).abs() < 0.01, "ピーク: {peak}");
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn volume_scales_and_stereo_is_downmixed_and_other_rates_are_resampled() {
        // 48 kHz のステレオ (左 = 0.8, 右 = 0.0 の一定値) → 平均 0.4、44.1 kHz に直る。
        let frames = 4800; // 0.1 秒
        let mut inter = Vec::new();
        for _ in 0..frames {
            inter.push((0.8 * 32767.0) as i16);
            inter.push(0);
        }
        let out = decode(&wav16(2, 48_000, &inter), ClipKind::Wav, 0.5).unwrap();
        assert!((out.len() as i64 - 4410).abs() <= 2, "0.1 秒 ≒ 4410 サンプル: {}", out.len());
        assert!(out[100..out.len() - 100].iter().all(|v| (v - 0.2).abs() < 0.01), "平均 0.4 × 音量 0.5");
    }

    #[test]
    fn empty_corrupt_wrong_kind_and_oversized_inputs_are_errors_not_panics() {
        assert!(decode(&[], ClipKind::Wav, 1.0).is_err());
        assert!(decode(b"RIFFxxxxWAVEfmt garbage", ClipKind::Wav, 1.0).is_err());
        assert!(decode(&[0xff; 4096], ClipKind::Wav, 1.0).is_err());
        assert!(decode(&[0x55; 4096], ClipKind::Ogg, 1.0).is_err());
        assert!(decode(b"OggS\0\x02garbage garbage", ClipKind::Ogg, 1.0).is_err());
        // WAV を OGG として渡しても落ちない。
        let wav = wav16(1, 44_100, &sine16(44_100, 50, 0.5));
        let _ = decode(&wav, ClipKind::Ogg, 1.0);
        // ヘッダだけで中身が無い WAV。
        assert!(decode(&wav16(1, 44_100, &[]), ClipKind::Wav, 1.0).is_err());
        // 上限を超える大きさ。
        assert!(decode(&vec![0u8; MAX_FILE_BYTES as usize + 1], ClipKind::Wav, 1.0).is_err());
    }

    #[test]
    fn clips_longer_than_the_cap_are_rejected() {
        let long = vec![0i16; (synth::SAMPLE_RATE as f32 * (MAX_CLIP_SECS + 1.0)) as usize];
        let err = decode(&wav16(1, synth::SAMPLE_RATE, &long), ClipKind::Wav, 1.0).unwrap_err();
        assert!(err.contains("秒"), "{err}");
        let ok = vec![100i16; (synth::SAMPLE_RATE as f32 * (MAX_CLIP_SECS - 1.0)) as usize];
        assert!(decode(&wav16(1, synth::SAMPLE_RATE, &ok), ClipKind::Wav, 1.0).is_ok());
    }

    /// `testdata/sine_440_mono.ogg`: ffmpeg の `sine` フィルタ (440 Hz・0.1 秒・モノラル・44.1 kHz) を libvorbis で
    /// エンコードしただけの生成音 (第三者の音ではない。製品には載らず、テストだけが読む)。
    pub(crate) const SINE_OGG: &[u8] = include_bytes!("testdata/sine_440_mono.ogg");

    #[test]
    fn ogg_vorbis_decodes_to_mono_pcm_at_the_synth_rate() {
        let out = decode(SINE_OGG, ClipKind::Ogg, 1.0).expect("OGG Vorbis をデコードできる");
        assert!((out.len() as i64 - 4410).abs() < 1500, "約 0.1 秒: {}", out.len());
        let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.05 && peak <= 1.0, "ピーク: {peak}");
        assert!(out.iter().all(|v| v.is_finite()));
        let half = decode(SINE_OGG, ClipKind::Ogg, 0.5).unwrap();
        let half_peak = half.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((half_peak - peak * 0.5).abs() < 0.01, "音量 0.5 で半分: {half_peak} vs {peak}");
        // 途中で切れた OGG は panic せず、Ok (読めた分) か Err のどちらか。
        let _ = decode(&SINE_OGG[..SINE_OGG.len() / 2], ClipKind::Ogg, 1.0);
        let _ = decode(&SINE_OGG[..100], ClipKind::Ogg, 1.0);
    }

    #[test]
    fn load_reads_a_file_and_reports_missing_ones() {
        let dir = std::env::temp_dir().join(format!("gsg_clip_load_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.wav");
        std::fs::write(&path, wav16(1, synth::SAMPLE_RATE, &sine16(synth::SAMPLE_RATE, 50, 0.4))).unwrap();
        assert!(load(&path, ClipKind::Wav, 1.0).is_ok());
        assert!(load(&dir.join("missing.wav"), ClipKind::Wav, 1.0).is_err());
        assert!(load(&dir, ClipKind::Wav, 1.0).is_err(), "フォルダはファイルではない");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
