//! Native の再生 (rodio 0.23)。準備済みの PCM をミキサーへ足すだけ。
//!
//! - 出力デバイスは**別スレッド**で開く (起動を止めない)。UI スレッドは準備ができるまで鳴らさず (捨てる)、
//!   できたら `Mixer` (複製して渡せる) だけを受け取る。デバイスの `Stream` は開いたスレッドに置いたままにする
//!   (スレッドをまたげない環境があるため)。アプリが終わってバックエンドが捨てられると、スレッドも終わる。
//! - デバイスが開けない・途中でストリームが壊れたときは「止まった」旗を立て、以後は何も足さない
//!   (ミキサーの待ち行列に PCM が溜まり続けるのを防ぐ)。理由は `take_note` で 1 行だけ届く。
//! - 音は `Arc<[f32]>` を共有する自前の `Source` で足すので、鳴らすたびに PCM を複製しない。

use std::num::NonZero;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::mixer::Mixer;
use rodio::{ChannelCount, DeviceSinkBuilder, Sample, SampleRate, Source};

use super::synth::SAMPLE_RATE;
use super::{AudioBackend, Sfx};

const MONO: ChannelCount = NonZero::<u16>::MIN;

/// 共有の `Arc<[f32]>` をそのまま読むモノラルの音 (ゲイン付き)。
struct SharedClip {
    samples: Arc<[f32]>,
    pos: usize,
    gain: f32,
    rate: SampleRate,
}

impl Iterator for SharedClip {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let v = self.samples.get(self.pos).copied()?;
        self.pos += 1;
        Some(v * self.gain)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.samples.len().saturating_sub(self.pos);
        (left, Some(left))
    }
}

impl Source for SharedClip {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.samples.len().saturating_sub(self.pos))
    }

    fn channels(&self) -> ChannelCount {
        MONO
    }

    fn sample_rate(&self) -> SampleRate {
        self.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(self.samples.len() as f64 / f64::from(self.rate.get())))
    }
}

/// UI スレッドと音声スレッドで共有する状態。
#[derive(Default)]
struct Shared {
    /// デバイスが開けなかった・ストリームが壊れた (以後は鳴らさない)。
    dead: AtomicBool,
    /// 上の理由 (コンソールに出す 1 行。1 度だけ取り出す)。
    note: Mutex<Option<String>>,
}

impl Shared {
    fn kill(&self, why: String) {
        // 先に理由を置いてから旗を立てる。理由は最初の 1 つだけ残す。
        if let Ok(mut note) = self.note.lock() {
            note.get_or_insert(why);
        }
        self.dead.store(true, Ordering::Release);
    }

    fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Acquire)
    }
}

enum State {
    /// デバイスを開いている最中 (鳴らす音は捨てる)。
    Pending(Receiver<Mixer>),
    Ready(Mixer),
    /// 開けなかった・壊れた。
    Dead,
}

pub struct NativeBackend {
    state: State,
    shared: Arc<Shared>,
    rate: SampleRate,
    /// 捨てられると音声スレッドが終わる (デバイスを閉じる)。
    _shutdown: Option<mpsc::Sender<()>>,
}

impl NativeBackend {
    /// 既定の出力デバイスを別スレッドで開き始める。すぐ返る。
    pub fn start() -> Self {
        let shared = Arc::new(Shared::default());
        let rate = SampleRate::new(SAMPLE_RATE).unwrap_or(NonZero::<u32>::MIN);
        let (mixer_tx, mixer_rx) = mpsc::channel();
        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
        let thread_shared = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("gsg-audio".to_string())
            .spawn(move || audio_thread(&thread_shared, &mixer_tx, &shutdown_rx));
        match spawned {
            Ok(_) => Self { state: State::Pending(mixer_rx), shared, rate, _shutdown: Some(shutdown_tx) },
            Err(e) => {
                shared.kill(format!("効果音: 音声のスレッドを作れないので無音で続けます ({e})"));
                Self { state: State::Dead, shared, rate, _shutdown: None }
            }
        }
    }

    /// 準備ができていれば (または壊れていれば) 状態を進める。
    fn poll(&mut self) {
        if let State::Pending(rx) = &self.state {
            match rx.try_recv() {
                Ok(mixer) => self.state = State::Ready(mixer),
                Err(TryRecvError::Empty) => {}
                // 開けずに終わった (理由は通常 `shared` に入っている。スレッド異常終了など空なら既定の 1 行を補う)。
                Err(TryRecvError::Disconnected) => {
                    self.shared.kill("効果音: 音声の出力先を開けないので無音で続けます".to_string());
                    self.state = State::Dead;
                }
            }
        }
        if self.shared.is_dead() {
            // 壊れたあとは持っているミキサーも手放す。
            self.state = State::Dead;
        }
    }

    /// テスト: 用意したミキサーで始める。
    #[cfg(test)]
    fn ready_with(mixer: Mixer) -> Self {
        Self {
            state: State::Ready(mixer),
            shared: Arc::new(Shared::default()),
            rate: SampleRate::new(SAMPLE_RATE).unwrap(),
            _shutdown: None,
        }
    }
}

/// 音声スレッド: デバイスを開き、`Mixer` を UI へ渡し、バックエンドが捨てられるまでデバイスを持ち続ける。
fn audio_thread(shared: &Arc<Shared>, mixer_tx: &mpsc::Sender<Mixer>, shutdown_rx: &Receiver<()>) {
    let cb_shared = Arc::clone(shared);
    // 既定の出力デバイスを既定の設定で 1 回だけ試す。`open_default_sink` / `open_sink_or_fallback` は他のデバイス・
    // 設定を総当たりするので、開けない環境 (デバイスなし・排他使用) で長く止まる。開けなければ無音で続ける。
    let opened = DeviceSinkBuilder::from_default_device()
        .map(|b| {
            b.with_error_callback(move |e| {
                cb_shared.kill(format!("効果音: 音声の出力が止まったので無音で続けます ({e})"));
            })
        })
        .and_then(DeviceSinkBuilder::open_stream);
    let mut sink = match opened {
        Ok(sink) => sink,
        Err(e) => {
            shared.kill(format!("効果音: 音声の出力先を開けないので無音で続けます ({e})"));
            return;
        }
    };
    // 終了時に stderr へ出る「出力を止めます」の 1 行は要らない。
    sink.log_on_drop(false);
    if mixer_tx.send(sink.mixer().clone()).is_err() {
        return;
    }
    // バックエンドが捨てられる (送り側が閉じる) まで、デバイス (`sink`) を生かしておく。
    let _ = shutdown_rx.recv();
}

impl AudioBackend for NativeBackend {
    fn play(&mut self, _sfx: Sfx, samples: &Arc<[f32]>, gain: f32) {
        self.poll();
        let State::Ready(mixer) = &self.state else { return };
        if samples.is_empty() || gain <= 0.0 {
            return;
        }
        mixer.add(SharedClip { samples: Arc::clone(samples), pos: 0, gain, rate: self.rate });
    }

    fn take_note(&mut self) -> Option<String> {
        self.poll();
        self.shared.note.lock().ok().and_then(|mut n| n.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::SfxBank;
    use rodio::mixer::mixer;

    fn clip() -> Arc<[f32]> {
        vec![0.5f32; 64].into()
    }

    fn fresh_mixer() -> (Mixer, rodio::mixer::MixerSource) {
        mixer(MONO, SampleRate::new(SAMPLE_RATE).unwrap())
    }

    #[test]
    fn a_ready_backend_enqueues_a_shared_clip_scaled_by_gain_without_copying() {
        let (mixer, mut out) = fresh_mixer();
        let mut b = NativeBackend::ready_with(mixer);
        let samples = clip();
        b.play(Sfx::Tap, &samples, 0.5);
        assert_eq!(Arc::strong_count(&samples), 2, "PCM は複製せず共有する");
        let first = out.next().expect("音が足された");
        assert!((first - 0.25).abs() < 1e-6, "0.5 × ゲイン 0.5: {first}");
    }

    #[test]
    fn a_dead_flag_stops_enqueueing_and_reports_the_reason_once() {
        let (mixer, mut out) = fresh_mixer();
        let mut b = NativeBackend::ready_with(mixer);
        b.shared.kill("壊れた".to_string());
        b.shared.kill("2 回目は残さない".to_string());
        b.play(Sfx::Tap, &clip(), 0.5);
        assert!(out.next().is_none(), "壊れたあとは何も足さない (待ち行列が増えない)");
        assert!(matches!(b.state, State::Dead), "ミキサーも手放す");
        assert_eq!(b.take_note().as_deref(), Some("壊れた"));
        assert_eq!(b.take_note(), None, "お知らせは 1 度だけ");
    }

    #[test]
    fn sounds_requested_while_the_device_is_still_opening_are_dropped() {
        let (tx, rx) = mpsc::channel::<Mixer>();
        let mut b = NativeBackend {
            state: State::Pending(rx),
            shared: Arc::new(Shared::default()),
            rate: SampleRate::new(SAMPLE_RATE).unwrap(),
            _shutdown: None,
        };
        let (mixer, mut out) = fresh_mixer();
        b.play(Sfx::Tap, &clip(), 0.5);
        assert!(matches!(b.state, State::Pending(_)));
        assert!(out.next().is_none(), "準備中の音は捨てる");
        // 準備ができたら、次の音から鳴る。
        tx.send(mixer).unwrap();
        b.play(Sfx::Tap, &clip(), 0.5);
        assert!(matches!(b.state, State::Ready(_)));
        assert!(out.next().is_some());
        // 開けずに終わった (送り側が閉じた) ら止まる。
        let (tx2, rx2) = mpsc::channel::<Mixer>();
        drop(tx2);
        let mut c = NativeBackend {
            state: State::Pending(rx2),
            shared: Arc::new(Shared::default()),
            rate: SampleRate::new(SAMPLE_RATE).unwrap(),
            _shutdown: None,
        };
        c.play(Sfx::Tap, &clip(), 0.5);
        assert!(matches!(c.state, State::Dead));
    }

    #[test]
    fn empty_clips_and_zero_gain_enqueue_nothing() {
        let (mixer, mut out) = fresh_mixer();
        let mut b = NativeBackend::ready_with(mixer);
        b.play(Sfx::Tap, &Vec::<f32>::new().into(), 0.5);
        b.play(Sfx::Tap, &clip(), 0.0);
        assert!(out.next().is_none());
    }

    /// 試聴用: 環境変数 `GSG_SFX_PLAY` があれば既定の出力デバイスで全効果音を順に鳴らす (無ければ何もしない)。
    /// `GSG_SFX_PLAY=1 cargo test -p gsg-app audition_sfx -- --nocapture`
    /// デバイスが開けなくても失敗にはしない (無音へ落ちる動作の確認)。
    #[test]
    fn audition_sfx() {
        if std::env::var_os("GSG_SFX_PLAY").is_none() {
            return;
        }
        let mut backend = NativeBackend::start();
        // 準備ができるのを最大 3 秒待つ。
        for _ in 0..60 {
            backend.poll();
            if !matches!(backend.state, State::Pending(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(note) = backend.take_note() {
            println!("出力先を開けませんでした (無音で続けます): {note}");
            return;
        }
        println!("出力先を開きました。全効果音を順に鳴らします");
        let bank = SfxBank::shared_default();
        for sfx in Sfx::ALL {
            println!("  {}", sfx.key());
            backend.play(sfx, bank.samples(sfx), 0.4);
            std::thread::sleep(Duration::from_millis(900));
        }
    }
}
