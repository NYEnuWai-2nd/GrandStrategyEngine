//! Web の再生 (Web Audio)。合成済みの PCM から `AudioBuffer` を作って鳴らす。
//!
//! - ブラウザの自動再生規則により、`AudioContext` は最初のユーザー操作 (タップ・クリック・キー) の中で作って
//!   `resume()` する。操作の待ち受けは **window の捕捉 (capture) 段階** に付ける: eframe は
//!   `pointerdown` / `pointerup` / `touchend` / `keydown` などをキャンバスで止める (`should_stop_propagation`)
//!   ので、通常の (バブリング段階の) 待ち受けではタッチ端末で一度も届かない。捕捉段階なら eframe より先に届く。
//!   一度作ったあとも、中断されたら次の操作で `resume()` し直す。
//! - 鳴らせるのは `AudioContext` が **running** のときだけ。止まっている間に予約した音が、再開の瞬間にまとめて鳴らないように、
//!   その間の音は黙って捨てる。
//! - 音はすべて 1 つのマスターゲイン (コンテキストと一緒に作って 1 度だけ接続) を通す。鳴らすたびにノードを増やして
//!   つなぎっぱなしにしない。
//! - `sfx.json` のファイル指定 (`ClipSource`) は、その音を最初に鳴らすときに読み込む (まず vfs、無ければ fetch)。
//!   読み込み中・失敗のときは合成音で鳴らす。失敗の理由は `take_note` で 1 行だけ届く。

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AudioBuffer, AudioContext, AudioContextState, GainNode};

use super::clip::{MAX_CLIP_SECS, MAX_FILE_BYTES};
use super::synth::SAMPLE_RATE;
use super::{AudioBackend, ClipSource, Sfx, SfxBank};

/// 「ユーザーの操作」として扱われるイベント (autoplay の解除に使える)。
const GESTURE_EVENTS: [&str; 6] = ["pointerdown", "pointerup", "touchend", "mousedown", "click", "keydown"];

/// 音声ファイルの読み込みの進み具合。
enum FileState {
    /// まだ読んでいない (最初に鳴らすときに始める)。
    Idle,
    Loading,
    Ready(AudioBuffer),
    /// 読めなかった (以後は試さず、合成音のまま)。
    Failed,
}

struct State {
    ctx: Option<AudioContext>,
    /// すべての音が通るゲイン (コンテキストと一緒に 1 度だけ作る)。
    master: Option<GainNode>,
    /// `Sfx::index` 順の合成音の `AudioBuffer` (最初に鳴らすときに作る)。
    synth: Vec<Option<AudioBuffer>>,
    /// `Sfx::index` 順の音声ファイルの状態。
    files: Vec<FileState>,
    /// コンテキストを作れなかった (以後は試さない)。
    failed: bool,
    /// コンソールへ出したい 1 行 (`take_note` が取り出す)。
    notes: Vec<String>,
    /// 読み込み終わった音声ファイルの実長 (秒。`take_clip_duration` が取り出す)。
    durations: Vec<(Sfx, f64)>,
}

pub struct WebBackend {
    state: Rc<RefCell<State>>,
    /// `Sfx::index` 順のファイル指定 (`attach` で受け取る)。
    clips: Vec<Option<ClipSource>>,
}

impl WebBackend {
    /// 待ち受けを付ける。`window` が無い環境では `None`。
    pub fn new() -> Option<Self> {
        let window = web_sys::window()?;
        let n = Sfx::ALL.len();
        let state = Rc::new(RefCell::new(State {
            ctx: None,
            master: None,
            synth: vec![None; n],
            files: (0..n).map(|_| FileState::Idle).collect(),
            failed: false,
            notes: Vec::new(),
            durations: Vec::new(),
        }));
        for name in GESTURE_EVENTS {
            let state = Rc::clone(&state);
            let handler = Closure::<dyn FnMut()>::new(move || unlock(&state));
            // 第 3 引数 `true` = 捕捉段階 (eframe が伝播を止める前に届く)。
            // アプリが動いている間ずっと使うので、閉包は解放しない。
            if window.add_event_listener_with_callback_and_bool(name, handler.as_ref().unchecked_ref(), true).is_ok() {
                handler.forget();
            }
        }
        Some(Self { state, clips: vec![None; n] })
    }
}

/// 操作の中で呼ばれる。コンテキストが無ければ作り、止まっていれば再開する。
fn unlock(state: &Rc<RefCell<State>>) {
    let Ok(mut s) = state.try_borrow_mut() else { return };
    if s.ctx.is_none() && !s.failed {
        match create_context() {
            Some((ctx, master)) => {
                s.ctx = Some(ctx);
                s.master = Some(master);
            }
            None => s.failed = true,
        }
    }
    if let Some(ctx) = &s.ctx {
        if ctx.state() != AudioContextState::Running {
            // 返る Promise は待たない (失敗しても次の操作でやり直す)。
            let _ = ctx.resume();
        }
    }
}

/// コンテキストとマスターゲイン (出力へ接続済み) を作る。
fn create_context() -> Option<(AudioContext, GainNode)> {
    let ctx = AudioContext::new().ok()?;
    let master = ctx.create_gain().ok()?;
    master.connect_with_audio_node(&ctx.destination()).ok()?;
    Some((ctx, master))
}

/// 音声ファイルのバイト列を `ArrayBuffer` で得る。まず vfs (マニフェストで先に読んであれば)、無ければ fetch。
async fn read_bytes(path: &Path) -> Result<js_sys::ArrayBuffer, String> {
    if let Ok(bytes) = gsg_core::vfs::read(path) {
        return Ok(js_sys::Uint8Array::from(bytes.as_slice()).buffer());
    }
    let url = path.to_string_lossy().replace('\\', "/");
    let window = web_sys::window().ok_or("window がありません")?;
    let resp = JsFuture::from(window.fetch_with_str(&url)).await.map_err(|e| format!("{url}: {e:?}"))?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| format!("{url}: Response ではありません"))?;
    if !resp.ok() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    if let Ok(Some(len)) = resp.headers().get("content-length") {
        if let Ok(bytes_len) = len.trim().parse::<u64>() {
            if bytes_len > MAX_FILE_BYTES {
                return Err(format!("{url}: {} MB を超えています", MAX_FILE_BYTES / (1024 * 1024)));
            }
        }
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{url}: {e:?}"))?)
        .await
        .map_err(|e| format!("{url}: {e:?}"))?;
    buf.dyn_into::<js_sys::ArrayBuffer>().map_err(|_| format!("{url}: ArrayBuffer ではありません"))
}

/// 音声ファイルを読んで `decodeAudioData` し、`volume` を掛ける。大きさ・長さの上限を超えたら `Err`。
async fn load_clip(ctx: &AudioContext, clip: &ClipSource) -> Result<AudioBuffer, String> {
    let bytes = read_bytes(&clip.path).await?;
    if f64::from(bytes.byte_length()) > MAX_FILE_BYTES as f64 {
        return Err(format!("{} MB を超えています", MAX_FILE_BYTES / (1024 * 1024)));
    }
    let promise = ctx.decode_audio_data(&bytes).map_err(|e| format!("デコードできません ({e:?})"))?;
    let decoded = JsFuture::from(promise).await.map_err(|e| format!("デコードできません ({e:?})"))?;
    let buffer: AudioBuffer = decoded.dyn_into().map_err(|_| "デコード結果が AudioBuffer ではありません".to_string())?;
    if buffer.duration() > f64::from(MAX_CLIP_SECS) || buffer.length() == 0 {
        return Err(format!("長さが 0 か {MAX_CLIP_SECS} 秒を超えています"));
    }
    if (clip.volume - 1.0).abs() > f32::EPSILON {
        for ch in 0..buffer.number_of_channels() {
            let mut data = buffer.get_channel_data(ch).map_err(|e| format!("{e:?}"))?;
            for v in &mut data {
                *v = (*v * clip.volume).clamp(-1.0, 1.0);
            }
            buffer.copy_to_channel(&data, ch as i32).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(buffer)
}

impl AudioBackend for WebBackend {
    fn attach(&mut self, bank: &SfxBank) {
        self.clips = Sfx::ALL.iter().map(|&s| bank.clip(s).cloned()).collect();
    }

    fn play(&mut self, sfx: Sfx, samples: &Arc<[f32]>, gain: f32) {
        let Ok(mut s) = self.state.try_borrow_mut() else { return };
        let (Some(ctx), Some(master)) = (s.ctx.clone(), s.master.clone()) else { return };
        // 止まっている間 (操作の前・中断中) は鳴らさない。予約したまま再開の瞬間に鳴るのを防ぐ。
        if ctx.state() != AudioContextState::Running || samples.is_empty() {
            return;
        }
        let i = sfx.index();

        // ファイル指定の音は、最初に鳴らすときに読み込み始める (読めるまでは合成音)。
        if matches!(s.files.get(i), Some(FileState::Idle)) {
            if let Some(clip) = self.clips.get(i).cloned().flatten() {
                s.files[i] = FileState::Loading;
                let state = Rc::clone(&self.state);
                let load_ctx = ctx.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let result = load_clip(&load_ctx, &clip).await;
                    let Ok(mut s) = state.try_borrow_mut() else { return };
                    match result {
                        Ok(buffer) => {
                            s.durations.push((sfx, buffer.duration()));
                            s.files[i] = FileState::Ready(buffer);
                        }
                        Err(why) => {
                            s.files[i] = FileState::Failed;
                            s.notes.push(format!(
                                "効果音 `{}`: `{}` を使えません ({why})。合成の音を使います",
                                sfx.key(),
                                clip.path.display()
                            ));
                        }
                    }
                });
            } else {
                s.files[i] = FileState::Failed; // ファイル指定なし (以後は調べない)
            }
        }

        let buffer = match s.files.get(i) {
            Some(FileState::Ready(b)) => b.clone(),
            _ => {
                if s.synth.get(i).is_some_and(Option::is_none) {
                    let Ok(buffer) = ctx.create_buffer(1, samples.len() as u32, SAMPLE_RATE as f32) else { return };
                    if buffer.copy_to_channel(samples, 0).is_err() {
                        return;
                    }
                    s.synth[i] = Some(buffer);
                }
                let Some(Some(buffer)) = s.synth.get(i) else { return };
                buffer.clone()
            }
        };
        let Ok(source) = ctx.create_buffer_source() else { return };
        source.set_buffer(Some(&buffer));
        master.gain().set_value(gain);
        if source.connect_with_audio_node(&master).is_err() {
            return;
        }
        let _ = source.start();
    }

    fn take_note(&mut self) -> Option<String> {
        let mut s = self.state.try_borrow_mut().ok()?;
        if s.notes.is_empty() {
            None
        } else {
            Some(s.notes.remove(0))
        }
    }

    fn take_clip_duration(&mut self) -> Option<(Sfx, f64)> {
        let mut s = self.state.try_borrow_mut().ok()?;
        if s.durations.is_empty() {
            None
        } else {
            Some(s.durations.remove(0))
        }
    }
}
