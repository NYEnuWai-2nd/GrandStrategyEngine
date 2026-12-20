//! 効果音 (チップチューン風 SE)。
//!
//! 音声ファイルは同梱せず、`sfx.json` のパラメータ (`params`) から起動時に PCM を合成し (`synth`)、
//! Native は rodio、Web は Web Audio で鳴らす。シナリオは各音を音声ファイル (WAV / OGG、`clip`) に差し替えられる
//! (読めないときは合成音のまま)。**UI だけの仕組み**で、`World` / `WorldSave` / `state_hash` /
//! シミュレーションの決定性には一切触れない (鳴らす側は読むだけ)。
//!
//! - 鳴らすのは「自分の操作」と「自陣営に関わる出来事」だけ (`triggers`)。観戦中は何も鳴らさない。
//! - 同じ音は最短間隔 (音の長さの 3/4、0.1〜0.6 秒) を空け、1 フレームに最大 `MAX_PER_FRAME` 個まで。
//!   間隔は UI の時間 (egui の入力時刻) で数えるので、5 倍速でも音は増えない。
//! - 出力デバイスが開けないときは無音のまま続ける (落ちない)。画面キャプチャ・テストは無音 / 記録だけのバックエンド。

pub mod clip;
pub mod params;
pub mod synth;
mod triggers;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web_audio;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use clip::ClipKind;
use params::LoadedParams;

/// 鳴らす効果音の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sfx {
    /// ボタン・パネルの短いティック。
    Tap,
    /// 自軍の部隊を選んだとき (Tap より高い)。
    Select,
    /// 移動命令を出した (上がる 2 音)。
    MoveOrder,
    /// 命令が拒否された・エラーのトースト (低い 2 音)。
    Refused,
    /// 自陣営に関わる戦闘が始まった (ノイズ)。
    Battle,
    /// 県を占領した (明るい上昇 3 音)。
    Capture,
    /// 県を失った (下がる 3 音)。
    Loss,
    /// 自陣営に関わる宣戦 (低く重い)。
    War,
    /// 自陣営の講和が成立した (和音)。
    Peace,
    /// 講和の提案を受けた・出来事の窓が開いた (ベル)。
    Bell,
    /// 勝利のジングル。
    Victory,
    /// 敗北・滅亡のジングル。
    Defeat,
}

impl Sfx {
    pub const ALL: [Sfx; 12] = [
        Sfx::Tap,
        Sfx::Select,
        Sfx::MoveOrder,
        Sfx::Refused,
        Sfx::Battle,
        Sfx::Capture,
        Sfx::Loss,
        Sfx::War,
        Sfx::Peace,
        Sfx::Bell,
        Sfx::Victory,
        Sfx::Defeat,
    ];

    /// `sfx.json` のキー。
    pub fn key(self) -> &'static str {
        match self {
            Sfx::Tap => "tap",
            Sfx::Select => "select",
            Sfx::MoveOrder => "move_order",
            Sfx::Refused => "refused",
            Sfx::Battle => "battle",
            Sfx::Capture => "capture",
            Sfx::Loss => "loss",
            Sfx::War => "war",
            Sfx::Peace => "peace",
            Sfx::Bell => "bell",
            Sfx::Victory => "victory",
            Sfx::Defeat => "defeat",
        }
    }

    pub fn from_key(key: &str) -> Option<Sfx> {
        Sfx::ALL.into_iter().find(|s| s.key() == key)
    }

    /// `Sfx::ALL` の中の位置 (バッファ・パラメータの添字)。
    pub fn index(self) -> usize {
        Sfx::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// 同じ音の最短間隔 (秒) の下限・上限と、音の長さに対する割合。
const MIN_INTERVAL_FLOOR: f64 = 0.1;
const MIN_INTERVAL_CEIL: f64 = 0.6;
const MIN_INTERVAL_OF_LEN: f64 = 0.75;
/// 1 フレームに鳴らせる効果音の数。
pub const MAX_PER_FRAME: u8 = 3;

/// 音の長さ (秒) から、同じ音を続けて鳴らせる最短間隔 (秒) を決める。非有限・0 以下は下限値に落とす。
pub(crate) fn interval_for_secs(secs: f64) -> f64 {
    if !secs.is_finite() || secs <= 0.0 {
        return MIN_INTERVAL_FLOOR;
    }
    (secs * MIN_INTERVAL_OF_LEN).clamp(MIN_INTERVAL_FLOOR, MIN_INTERVAL_CEIL)
}

/// Native: ファイル指定の音を今読む。読めなければ理由を `log` へ 1 行足して `None` (合成音のまま)。
#[cfg(not(target_arch = "wasm32"))]
fn decode_now(src: &ClipSource, sfx: Sfx, log: &mut Vec<String>) -> Option<Arc<[f32]>> {
    match clip::load(&src.path, src.kind, src.volume) {
        Ok(pcm) => Some(pcm.into()),
        Err(why) => {
            log.push(format!("効果音 `{}`: `{}` を使えません ({why})。合成の音を使います", sfx.key(), src.path.display()));
            None
        }
    }
}

/// Web: ファイルは使うときに読む (ここでは何もしない)。
#[cfg(target_arch = "wasm32")]
fn decode_now(_src: &ClipSource, _sfx: Sfx, _log: &mut Vec<String>) -> Option<Arc<[f32]>> {
    None
}

/// 音声ファイルの置き場所 (シナリオの `data/` からの相対パスを解決したもの)。
#[derive(Clone, Debug, PartialEq)]
pub struct ClipSource {
    pub path: PathBuf,
    pub kind: ClipKind,
    /// ファイルの音への倍率 (`0..=1`)。
    pub volume: f32,
}

/// 全効果音 (PCM とレート制限の間隔)。
///
/// 既定はパラメータからの合成音。ファイル指定の音は、Native では起動時に読めたものをここへ入れ、
/// 読めなかったものは合成音のまま (理由は `build` の `log` に 1 行)。Web はここの合成音で鳴らし始め、
/// `clip` のファイルを使うとき (最初に鳴らす時) に読み込む。
#[derive(Debug)]
pub struct SfxBank {
    samples: Vec<Arc<[f32]>>,
    intervals: Vec<f64>,
    /// ファイル指定 (`Sfx::index` 順。Web が使うときに読む)。
    clips: Vec<Option<ClipSource>>,
    /// そのファイルが読めて `samples` に入っているか (Native)。
    #[cfg_attr(not(test), allow(dead_code))]
    from_file: Vec<bool>,
}

impl SfxBank {
    /// 読み込んだパラメータから全部を作る。`data_dir` はファイル指定の基準 (シナリオの `data/`)。
    /// 読めないファイルは合成音のまま、理由を `log` へ 1 行ずつ足す。
    pub fn build(loaded: &LoadedParams, data_dir: Option<&Path>, log: &mut Vec<String>) -> Self {
        let n = Sfx::ALL.len();
        let mut bank = Self {
            samples: Vec::with_capacity(n),
            intervals: Vec::with_capacity(n),
            clips: Vec::with_capacity(n),
            from_file: Vec::with_capacity(n),
        };
        for sfx in Sfx::ALL {
            let i = sfx.index();
            let mut pcm: Arc<[f32]> = loaded.params.get(i).map(synth::render).unwrap_or_default().into();
            let mut source = None;
            let mut from_file = false;
            if let Some(spec) = loaded.files.get(i).and_then(Option::as_ref) {
                match data_dir {
                    None => log.push(format!(
                        "効果音 `{}`: シナリオのフォルダが不明なので `{}` を読めません。合成の音を使います",
                        sfx.key(),
                        spec.path
                    )),
                    Some(dir) => {
                        let src = ClipSource { path: dir.join(&spec.path), kind: spec.kind, volume: spec.volume };
                        if let Some(decoded) = decode_now(&src, sfx, log) {
                            pcm = decoded;
                            from_file = true;
                        }
                        source = Some(src);
                    }
                }
            }
            let secs = pcm.len() as f64 / f64::from(synth::SAMPLE_RATE);
            bank.intervals.push(interval_for_secs(secs));
            bank.samples.push(pcm);
            bank.clips.push(source);
            bank.from_file.push(from_file);
        }
        bank
    }

    /// パラメータ (`Sfx::ALL` の並び) だけから全部を合成する (ファイル指定なし)。
    pub fn render(params: &[synth::SfxParams]) -> Self {
        let files = params.iter().map(|_| None).collect();
        Self::build(&LoadedParams { params: params.to_vec(), files, log: Vec::new() }, None, &mut Vec::new())
    }

    /// 埋め込みの既定だけで合成した束 (プロセスで 1 度だけ作って共有する。テストが多数のアプリを作っても軽い)。
    pub fn shared_default() -> Arc<SfxBank> {
        static DEFAULT: OnceLock<Arc<SfxBank>> = OnceLock::new();
        Arc::clone(DEFAULT.get_or_init(|| Arc::new(SfxBank::render(&params::load(None).params))))
    }

    /// その音がファイル指定なら、ファイルの場所 (Web がここから読む)。
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn clip(&self, sfx: Sfx) -> Option<&ClipSource> {
        self.clips[sfx.index()].as_ref()
    }

    /// その音がいま音声ファイルのものか (Native。読めなかった・ファイル指定なしは `false`)。
    #[cfg(test)]
    pub fn is_from_file(&self, sfx: Sfx) -> bool {
        self.from_file[sfx.index()]
    }

    pub fn samples(&self, sfx: Sfx) -> &Arc<[f32]> {
        &self.samples[sfx.index()]
    }

    /// 同じ音を続けて鳴らせる最短の間隔 (UI の秒)。
    pub fn min_interval(&self, sfx: Sfx) -> f64 {
        self.intervals[sfx.index()]
    }
}

/// メニューで選べる音量 (%)。0 は「効果音 オフ」と同じなので置かない。
pub const VOLUME_STEPS: [u8; 5] = [20, 40, 60, 80, 100];
/// 既定の音量 (%)。控えめ。
pub const DEFAULT_VOLUME: u8 = 40;

/// 音量を `VOLUME_STEPS` のいちばん近い値にそろえる。
pub fn snap_volume(percent: u8) -> u8 {
    VOLUME_STEPS
        .into_iter()
        .min_by_key(|s| s.abs_diff(percent.min(100)))
        .unwrap_or(DEFAULT_VOLUME)
}

/// 効果音の設定 (メニューで変える。`prefs` に残す)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSettings {
    pub enabled: bool,
    /// `VOLUME_STEPS` のどれか (%)。
    pub volume: u8,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { enabled: true, volume: DEFAULT_VOLUME }
    }
}

impl AudioSettings {
    /// 再生ゲイン (`0..=1`)。
    pub fn gain(self) -> f32 {
        f32::from(self.volume.min(100)) / 100.0
    }
}

/// 全体の余裕 (ヘッドルーム)。既定の合成音を同一フレームで最大 `MAX_PER_FRAME` 個開始したときに、音量 100% で
/// `[-1, 1]` を超えないように再生ゲインへ掛ける (既定の合成音は最大振幅が 0.5 以下、上位 3 つの合計 1.45 なので 0.65 を掛ける)。
/// シナリオによる上書き・音声ファイル・複数フレームにまたがる重なりでは超えてクリップし得る。
pub const MASTER_HEADROOM: f32 = 0.65;

/// 鳴らす先 (出力デバイス・Web Audio・無音・記録)。
pub trait AudioBackend {
    /// 効果音の束を受け取る (`Audio::new` が 1 度だけ呼ぶ)。Web はここでファイル指定を覚える。
    fn attach(&mut self, _bank: &SfxBank) {}

    /// 合成済みの PCM (モノラル、`synth::SAMPLE_RATE`) を `gain` (`0..=1`) で鳴らす。失敗・準備中・デバイス故障は黙って無視する。
    fn play(&mut self, sfx: Sfx, samples: &Arc<[f32]>, gain: f32);

    /// コンソールへ 1 行出したい出来事 (出力先が開けなかった・途中で壊れた・ファイルが読めなかった等)。1 度出したら `None` に戻る。
    fn take_note(&mut self) -> Option<String> {
        None
    }

    /// 非同期に読み込んだ音声ファイルの実長 (秒)。届いたら `Audio` がその音の最短間隔を更新する (Web)。
    fn take_clip_duration(&mut self) -> Option<(Sfx, f64)> {
        None
    }

    /// これまでに鳴らした音 (記録バックエンドだけ)。呼ぶと空になる。
    #[cfg(test)]
    fn take_recorded(&mut self) -> Vec<Played> {
        Vec::new()
    }
}

/// 何も鳴らさないバックエンド (画面キャプチャ・デバイスなし)。
#[derive(Debug, Default)]
pub struct NoopBackend;

impl AudioBackend for NoopBackend {
    fn play(&mut self, _sfx: Sfx, _samples: &Arc<[f32]>, _gain: f32) {}
}

/// テストで記録した「鳴らした」1 回分。
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Played {
    pub sfx: Sfx,
    pub gain: f32,
    pub len: usize,
}

/// 鳴らした音を記録するだけのバックエンド (テスト)。
#[cfg(test)]
#[derive(Debug, Default)]
pub struct RecordingBackend {
    played: Vec<Played>,
}

#[cfg(test)]
impl AudioBackend for RecordingBackend {
    fn play(&mut self, sfx: Sfx, samples: &Arc<[f32]>, gain: f32) {
        self.played.push(Played { sfx, gain, len: samples.len() });
    }

    fn take_recorded(&mut self) -> Vec<Played> {
        std::mem::take(&mut self.played)
    }
}

/// 実際の出力デバイスを使うバックエンドを作る。Native は出力デバイスを別スレッドで開く (準備ができるまで鳴らさない。
/// 開けなければ無音のまま続け、理由は `take_note` で届く)。Web Audio が無ければ無音のバックエンドと、その理由 (1 行) を返す。
pub fn open_default_backend() -> (Box<dyn AudioBackend>, Option<String>) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        (Box::new(native::NativeBackend::start()), None)
    }
    #[cfg(target_arch = "wasm32")]
    {
        match web_audio::WebBackend::new() {
            Some(b) => (Box::new(b), None),
            None => (Box::new(NoopBackend), Some("効果音: Web Audio を使えないので無音で続けます".to_string())),
        }
    }
}

/// 効果音の再生口。設定・レート制限・バックエンドをまとめる。
pub struct Audio {
    backend: Box<dyn AudioBackend>,
    bank: Arc<SfxBank>,
    pub settings: AudioSettings,
    /// 今フレームの UI 時間 (秒)。
    now: f64,
    frame_count: u8,
    last_played: [f64; Sfx::ALL.len()],
    /// 音ごとの最短間隔 (秒)。Web で音声ファイルが届いたら実長から更新する。
    intervals: [f64; Sfx::ALL.len()],
}

impl Audio {
    pub fn new(mut backend: Box<dyn AudioBackend>, bank: Arc<SfxBank>, settings: AudioSettings) -> Self {
        backend.attach(&bank);
        let mut intervals = [MIN_INTERVAL_FLOOR; Sfx::ALL.len()];
        for sfx in Sfx::ALL {
            intervals[sfx.index()] = bank.min_interval(sfx);
        }
        Self {
            backend,
            bank,
            settings,
            now: 0.0,
            frame_count: 0,
            last_played: [f64::NEG_INFINITY; Sfx::ALL.len()],
            intervals,
        }
    }

    /// バックエンドからの 1 行のお知らせ (あれば)。毎フレーム呼んでコンソールへ出す。
    pub fn take_note(&mut self) -> Option<String> {
        self.backend.take_note()
    }

    /// 無音の再生口 (テスト用。画面キャプチャは `NoopBackend` を直接渡す)。
    #[cfg(test)]
    pub fn silent() -> Self {
        Self::new(Box::new(NoopBackend), SfxBank::shared_default(), AudioSettings::default())
    }

    /// 新しいフレームの始まり。`now` は egui の入力時刻 (秒、UI の時間)。
    pub fn begin_frame(&mut self, now: f64) {
        self.now = now;
        self.frame_count = 0;
        while let Some((sfx, secs)) = self.backend.take_clip_duration() {
            if secs.is_finite() && secs > 0.0 {
                self.intervals[sfx.index()] = interval_for_secs(secs);
            }
        }
    }

    /// 効果音を 1 つ鳴らす。オフ・音量 0・同じ音が直前・このフレームの上限のときは鳴らさない (`false`)。
    pub fn play(&mut self, sfx: Sfx) -> bool {
        if !self.settings.enabled || self.settings.volume == 0 || self.frame_count >= MAX_PER_FRAME {
            return false;
        }
        let i = sfx.index();
        if self.now - self.last_played[i] < self.intervals[i] {
            return false;
        }
        self.last_played[i] = self.now;
        self.frame_count += 1;
        self.backend.play(sfx, self.bank.samples(sfx), self.settings.gain() * MASTER_HEADROOM);
        true
    }

    /// テスト: 記録バックエンドが受け取った音 (呼ぶと空になる)。
    #[cfg(test)]
    pub fn take_recorded(&mut self) -> Vec<Played> {
        self.backend.take_recorded()
    }

    /// テスト: 記録した音の種類だけ。
    #[cfg(test)]
    pub fn take_recorded_sfx(&mut self) -> Vec<Sfx> {
        self.take_recorded().into_iter().map(|p| p.sfx).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(settings: AudioSettings) -> Audio {
        Audio::new(Box::new(RecordingBackend::default()), SfxBank::shared_default(), settings)
    }

    #[test]
    fn sfx_keys_round_trip_and_indices_are_dense() {
        for (i, sfx) in Sfx::ALL.into_iter().enumerate() {
            assert_eq!(sfx.index(), i);
            assert_eq!(Sfx::from_key(sfx.key()), Some(sfx));
        }
        assert_eq!(Sfx::from_key("nope"), None);
    }

    #[test]
    fn bank_has_a_buffer_and_a_sane_interval_for_every_sfx() {
        let bank = SfxBank::shared_default();
        for sfx in Sfx::ALL {
            assert!(!bank.samples(sfx).is_empty(), "{}", sfx.key());
            let iv = bank.min_interval(sfx);
            assert!((MIN_INTERVAL_FLOOR..=MIN_INTERVAL_CEIL).contains(&iv), "{}: {iv}", sfx.key());
        }
        assert!(bank.min_interval(Sfx::Tap) <= 0.12, "短いティックは約 100 ms");
    }

    #[test]
    fn the_same_sfx_is_rate_limited_by_ui_time() {
        let mut a = recording(AudioSettings::default());
        a.begin_frame(1.0);
        assert!(a.play(Sfx::Tap));
        a.begin_frame(1.05);
        assert!(!a.play(Sfx::Tap), "50 ms 後は鳴らさない");
        a.begin_frame(1.11);
        assert!(a.play(Sfx::Tap), "100 ms 空けば鳴る");
        assert_eq!(a.take_recorded_sfx(), vec![Sfx::Tap, Sfx::Tap]);
        // 違う音は間隔に関係なく鳴る。
        a.begin_frame(1.12);
        assert!(a.play(Sfx::Select));
    }

    #[test]
    fn long_sfx_wait_longer_and_a_frame_has_a_cap() {
        let mut a = recording(AudioSettings::default());
        a.begin_frame(2.0);
        for sfx in [Sfx::Tap, Sfx::Select, Sfx::MoveOrder, Sfx::Refused, Sfx::Battle] {
            a.play(sfx);
        }
        assert_eq!(a.take_recorded().len(), MAX_PER_FRAME as usize, "1 フレームの上限");
        a.begin_frame(2.5);
        assert!(a.play(Sfx::Peace));
        a.begin_frame(2.5 + 0.2);
        assert!(!a.play(Sfx::Peace), "和音 (約 0.5 秒) は 0.2 秒後には鳴らさない");
    }

    #[test]
    fn disabled_or_zero_volume_plays_nothing_and_gain_follows_volume() {
        let mut off = recording(AudioSettings { enabled: false, volume: 40 });
        off.begin_frame(1.0);
        assert!(!off.play(Sfx::Tap));
        assert!(off.take_recorded().is_empty());
        let mut zero = recording(AudioSettings { enabled: true, volume: 0 });
        zero.begin_frame(1.0);
        assert!(!zero.play(Sfx::Tap));
        let mut on = recording(AudioSettings { enabled: true, volume: 60 });
        on.begin_frame(1.0);
        on.play(Sfx::Bell);
        let played = on.take_recorded();
        assert_eq!(played.len(), 1);
        assert!((played[0].gain - 0.6 * MASTER_HEADROOM).abs() < 1e-6, "音量 × 余裕");
        assert_eq!(played[0].len, SfxBank::shared_default().samples(Sfx::Bell).len());
    }

    #[test]
    fn volume_snaps_to_the_menu_steps() {
        assert_eq!(snap_volume(0), 20);
        assert_eq!(snap_volume(40), 40);
        assert_eq!(snap_volume(49), 40);
        assert_eq!(snap_volume(51), 60);
        assert_eq!(snap_volume(250), 100);
        assert!(VOLUME_STEPS.contains(&DEFAULT_VOLUME));
    }

    #[test]
    fn clip_duration_updates_the_rate_limit_interval() {
        struct DurationBackend(Option<(Sfx, f64)>);
        impl AudioBackend for DurationBackend {
            fn play(&mut self, _sfx: Sfx, _samples: &Arc<[f32]>, _gain: f32) {}
            fn take_clip_duration(&mut self) -> Option<(Sfx, f64)> {
                self.0.take()
            }
        }
        let mut a = Audio::new(
            Box::new(DurationBackend(Some((Sfx::Tap, 2.0)))),
            SfxBank::shared_default(),
            AudioSettings::default(),
        );
        a.begin_frame(1.0);
        assert!(a.play(Sfx::Tap));
        // 既定の短い間隔 (0.1 秒) より長くても、読み込んだ実長 (上限 0.6 秒) を満たすまでは鳴らさない。
        a.begin_frame(1.3);
        assert!(!a.play(Sfx::Tap));
        a.begin_frame(1.61);
        assert!(a.play(Sfx::Tap));
        assert_eq!(interval_for_secs(f64::NAN), MIN_INTERVAL_FLOOR);
        assert_eq!(interval_for_secs(-1.0), MIN_INTERVAL_FLOOR);
    }

    #[test]
    fn silent_audio_never_panics() {
        let mut a = Audio::silent();
        a.begin_frame(0.0);
        for sfx in Sfx::ALL {
            a.play(sfx);
        }
    }

    #[test]
    fn master_headroom_keeps_the_loudest_simultaneous_sounds_below_full_scale() {
        let bank = SfxBank::shared_default();
        let mut peaks: Vec<f32> =
            Sfx::ALL.iter().map(|&s| bank.samples(s).iter().fold(0.0f32, |m, v| m.max(v.abs()))).collect();
        peaks.sort_by(|a, b| b.total_cmp(a));
        let worst: f32 = peaks.iter().take(MAX_PER_FRAME as usize).sum::<f32>() * AudioSettings { enabled: true, volume: 100 }.gain() * MASTER_HEADROOM;
        assert!(worst <= 1.0, "音量 100% で最大 {MAX_PER_FRAME} つが同時でも割れない: {worst}");
    }

    /// 一時フォルダ (テスト用。後で消す)。
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("gsg_sfxbank_{tag}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn file_entries_replace_the_synth_and_unreadable_ones_fall_back_with_one_log_line() {
        let dir = TempDir::new("files");
        std::fs::create_dir_all(dir.0.join("sfx")).unwrap();
        // 0.2 秒の WAV (テストで組み立てた定数) と、壊れた OGG・中身が WAV でない WAV・大きすぎるファイル。
        let tone: Vec<i16> = (0..8820).map(|i| ((i as f32 * 0.05).sin() * 12000.0) as i16).collect();
        std::fs::write(dir.0.join("sfx/tap.wav"), clip::wav16_for_tests(1, synth::SAMPLE_RATE, &tone)).unwrap();
        std::fs::write(dir.0.join("sfx/select.ogg"), b"OggS this is not vorbis").unwrap();
        std::fs::write(dir.0.join("sfx/refused.wav"), b"not a wav at all").unwrap();
        std::fs::write(dir.0.join("sfx/battle.wav"), vec![0u8; clip::MAX_FILE_BYTES as usize + 1]).unwrap();
        let json = r#"{ "sfx": {
            "tap": { "file": "sfx/tap.wav", "volume": 0.5 },
            "select": { "file": "sfx/select.ogg" },
            "refused": { "file": "sfx/refused.wav" },
            "battle": { "file": "sfx/battle.wav" },
            "war": { "file": "sfx/missing.ogg" }
        } }"#;
        let loaded = params::load(Some(json));
        assert!(loaded.log.is_empty(), "{:?}", loaded.log);
        let mut log = Vec::new();
        let bank = SfxBank::build(&loaded, Some(&dir.0.join("")), &mut log);
        let default = SfxBank::shared_default();

        assert!(bank.is_from_file(Sfx::Tap));
        assert_eq!(bank.samples(Sfx::Tap).len(), 8820, "ファイルの長さのまま");
        let peak = bank.samples(Sfx::Tap).iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 12000.0 / 32768.0 * 0.5).abs() < 0.01, "volume 0.5: {peak}");
        assert!(bank.min_interval(Sfx::Tap) > default.min_interval(Sfx::Tap), "間隔はファイルの長さから決まる");

        for sfx in [Sfx::Select, Sfx::Refused, Sfx::Battle, Sfx::War] {
            assert!(!bank.is_from_file(sfx), "{}", sfx.key());
            assert_eq!(bank.samples(sfx), default.samples(sfx), "{}: 合成の既定のまま", sfx.key());
        }
        assert_eq!(log.len(), 4, "壊れた・無い・大きいファイルは 1 行ずつ: {log:?}");
        for key in ["select", "refused", "battle", "war"] {
            assert_eq!(log.iter().filter(|l| l.contains(&format!("`{key}`"))).count(), 1, "{key}: {log:?}");
        }
        assert_eq!(bank.samples(Sfx::Peace), default.samples(Sfx::Peace), "書かなかった音は合成の既定");
        assert!(bank.clip(Sfx::Tap).is_some() && bank.clip(Sfx::Peace).is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_ogg_file_entry_is_decoded_into_the_bank() {
        let dir = TempDir::new("ogg");
        std::fs::write(dir.0.join("bell.ogg"), clip::SINE_OGG_FOR_TESTS).unwrap();
        let loaded = params::load(Some(r#"{ "sfx": { "bell": { "file": "bell.ogg" } } }"#));
        let mut log = Vec::new();
        let bank = SfxBank::build(&loaded, Some(&dir.0), &mut log);
        assert!(log.is_empty(), "{log:?}");
        assert!(bank.is_from_file(Sfx::Bell));
        assert!((bank.samples(Sfx::Bell).len() as i64 - 4410).abs() < 1500);
    }

    #[test]
    fn a_file_entry_without_a_data_dir_falls_back_with_a_log_line() {
        let loaded = params::load(Some(r#"{ "sfx": { "tap": { "file": "t.wav" } } }"#));
        let mut log = Vec::new();
        let bank = SfxBank::build(&loaded, None, &mut log);
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!(bank.samples(Sfx::Tap), SfxBank::shared_default().samples(Sfx::Tap));
    }

    /// 試聴用: 環境変数 `GSG_SFX_WAV_DIR` があれば全効果音を WAV で書き出す (無ければ何もしない)。
    /// `GSG_SFX_WAV_DIR=<dir> cargo test -p gsg-app export_sfx_wavs`
    #[test]
    fn export_sfx_wavs() {
        let Some(dir) = std::env::var_os("GSG_SFX_WAV_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bank = SfxBank::shared_default();
        for sfx in Sfx::ALL {
            let wav = synth::wav_bytes(bank.samples(sfx));
            std::fs::write(dir.join(format!("{:02}_{}.wav", sfx.index() + 1, sfx.key())), wav).unwrap();
        }
    }
}
