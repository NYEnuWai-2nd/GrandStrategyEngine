//! M5b Step 3: 講和の画面 (外交パネルの講和ボタン・AI からの提案カード・通知の文言)。
//!
//! 画面 1 行ルール: 「講和すると、占領している県をそのまま自分の領土にできる（講和後しばらくは再び戦えない）」
//!
//! - **外交パネル** ([`paint_option_rows`]): 戦争中の相手ごとに「白紙講和」「占領地で講和（N 県）」の 2 行。
//!   各行は 1 タップで提案する白地・黒枠・右端 `›` のボタンで、2 行目に受諾の見込み (`〇` / `×`) と
//!   「相手は…」で始まる理由 1 行を **常に** 出す (ホバー・長押し不要)。
//!   見込みも理由もコアの [`gsg_core::peace_acceptance`] の結果をそのまま訳したもの。
//!   AI の相手の行は右端に `内訳` の小ボタンを持ち、ホバーで受諾の見込みの内訳 (要因ごとの値) をカードにプレビュー、
//!   押すと固定する (UI Rev4 Step 2。カードは [`super::inspect`]、内容は [`build_view`] / [`term_view`])。
//! - **提案カード** ([`proposal_card`]): 相手 (AI) からの提案を 1 タップで受諾 / 拒否する非モーダルのカード。
//!   カードの開閉は World の保留中の提案 (`World::peace_proposals_to`) だけで決まるので、提案が出たとき・
//!   答えたとき・期限が切れたとき・戦争が終わったときにそのまま開閉し、セーブ・ロードをまたいでも崩れない。
//! - 通知の文言 ([`terms_text`] ほか) はここに置き、`session.rs` が使う。

use eframe::egui::{self, Pos2, Rect, Vec2};
use gsg_core::{peace_acceptance, Fixed, PeaceFactors, PeaceProposal, PeaceReason, PeaceTerms, RealmId, World};

use super::breakdown::{num, signed};
use super::hud::InspectorAction;
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::inspect::{CardView, InspectPage, Line, RowView, Tone};
use super::theme;
use super::widgets::{self, CellLook, Glyph, HoiTooltip, TouchKind};
use super::{loc, realm_display, UiMode};

/// 受諾の見込みの印 (`〇` = 受けそう / `×` = 受けない)。
pub const MARK_OK: &str = "〇";
pub const MARK_NG: &str = "×";

/// 提案カードの最大幅 (`88U`)。
pub const CARD_W: f32 = 88.0 * theme::U;

pub fn proposal_card_id() -> egui::Id {
    egui::Id::unique("gsg_peace_card")
}

// ---------------------------------------------------------------------------
// 文言
// ---------------------------------------------------------------------------

/// 講和の条件の名前 (`白紙講和` / `占領地で講和`)。
pub fn terms_name(terms: PeaceTerms) -> String {
    match terms {
        PeaceTerms::White => loc::t("peace.terms.white", "白紙講和"),
        PeaceTerms::CedeOccupied => loc::t("peace.terms.cede", "占領地で講和"),
    }
}

/// 理由コードの 1 行 (文言の表 `peace.reason.<code>` があればそれ、無ければコアの既定)。
pub fn reason_text(reason: PeaceReason) -> String {
    loc::t(&format!("peace.reason.{}", reason.code()), reason.text_ja())
}

/// 画面 1 行ルール (外交パネル・提案カードの長押しの詳細)。
pub fn one_line_rule(world: &World) -> String {
    loc::tf("peace.one_line_rule", "講和すると、占領している県をそのまま自分の領土にできます{suffix}", &[("suffix", &truce_suffix(world))])
}

/// 停戦のあるシナリオだけ「（講和後しばらくは再び戦えません）」。
pub fn truce_suffix(world: &World) -> String {
    if world.scenario().rules.truce_days.is_some_and(|d| d > 0) {
        loc::t("peace.truce_suffix", "（講和後しばらくは再び戦えません）")
    } else {
        String::new()
    }
}

/// 停戦の残り日数 (`a` と `b` の陣営が停戦中のときだけ。`World::truce_until` は明ける日を返す)。
pub fn truce_days_left(world: &World, a: RealmId, b: RealmId) -> Option<u64> {
    world.truce_until(a, b).map(|until| until.saturating_sub(world.clock().day_index()))
}

/// 日付 (`day_index`) の `1936年3月4日` 表記。
pub fn date_text(world: &World, day: u64) -> String {
    let (y, m, d) = world.clock().ymd_at_day(day);
    loc::tf("peace.date", "{y}年{m}月{d}日", &[("y", &y.to_string()), ("m", &m.to_string()), ("d", &d.to_string())])
}

// ---------------------------------------------------------------------------
// 外交パネルの講和の 2 択
// ---------------------------------------------------------------------------

/// 講和ボタン 1 つ分の表示内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeaceOption {
    pub terms: PeaceTerms,
    /// ボタンの文字 (`白紙講和` / `占領地で講和（3県）`)。
    pub label: String,
    /// 割譲講和で所有が移る県の数 (白紙は 0)。
    pub provinces: usize,
    /// うち自分が得る県 / 失う県。
    pub gain: usize,
    pub lose: usize,
    /// 押せるか (移る県が無い割譲講和は押せない)。
    pub enabled: bool,
    /// 相手が AI のときの受諾の見込み (`accept`, `reason`)。人間の相手は `None` (返答待ち)。
    pub outlook: Option<(bool, PeaceReason)>,
}

impl PeaceOption {
    /// 右に出す 1 行 (印と理由)。印の色の判定用に `(印, 理由, 受けそうか)` を返す。
    pub fn outlook_line(&self) -> (Option<&'static str>, String, bool) {
        if !self.enabled {
            return (None, loc::t("peace.no_occupied", "占領地がありません"), false);
        }
        match self.outlook {
            Some((true, reason)) => (Some(MARK_OK), reason_text(reason), true),
            Some((false, reason)) => (Some(MARK_NG), reason_text(reason), false),
            None => (None, loc::t("peace.they_answer", "相手が答えます"), false),
        }
    }
}

/// `player` が戦争中の `foe` に出せる講和の 2 択 (白紙・占領地)。受諾の見込みは `peace_acceptance` そのまま。
pub fn peace_options(world: &World, player: RealmId, foe: RealmId) -> [PeaceOption; 2] {
    let cessions = world.peace_cessions(player, foe);
    let me = world.top_realm(player);
    let gain = cessions.iter().filter(|c| world.top_realm(c.to) == me).count();
    let lose = cessions.len() - gain;
    let province = loc::label_province(world);
    let outlook = |terms| {
        world.is_ai(world.top_realm(foe)).then(|| {
            let v = peace_acceptance(world, player, foe, terms);
            (v.accept, v.reason)
        })
    };
    [
        PeaceOption {
            terms: PeaceTerms::White,
            label: terms_name(PeaceTerms::White),
            provinces: 0,
            gain: 0,
            lose: 0,
            enabled: true,
            outlook: outlook(PeaceTerms::White),
        },
        PeaceOption {
            terms: PeaceTerms::CedeOccupied,
            label: loc::tf("peace.label_cede", "{terms}（{n}{province}）", &[("terms", &terms_name(PeaceTerms::CedeOccupied)), ("n", &cessions.len().to_string()), ("province", &province)]),
            provinces: cessions.len(),
            gain,
            lose,
            enabled: !cessions.is_empty(),
            outlook: outlook(PeaceTerms::CedeOccupied),
        },
    ]
}

/// 長押しで出す詳細 (1 行ルールと、移る県の内訳・停戦の長さ)。
fn option_tip(world: &World, opt: &PeaceOption, foe_name: &str) -> HoiTooltip {
    let province = &loc::label_province(world);
    let mut tip = HoiTooltip::new(loc::tf("peace.tip.title", "{terms}（{foe}）", &[("terms", &terms_name(opt.terms)), ("foe", foe_name)])).icon(Picto::Flag, theme::TEXT_PRIMARY);
    match opt.terms {
        PeaceTerms::White => {
            tip = tip.line(loc::tf("peace.tip.white_line", "占領している{province}を元の持ち主へ戻して、戦争を終えます", &[("province", province)]));
        }
        PeaceTerms::CedeOccupied => {
            if opt.enabled {
                tip = tip
                    .summary(loc::tf("peace.tip.cede_summary", "得る {gain}{province} / 失う {lose}{province}", &[("gain", &opt.gain.to_string()), ("lose", &opt.lose.to_string()), ("province", province)]), theme::TEXT_PRIMARY)
                    .line(loc::tf("peace.tip.cede_line", "占領している{province}をそのまま自分の領土にして、戦争を終えます", &[("province", province)]))
                    .note(loc::t("peace.tip.cede_note", "首都は割譲できず、元の持ち主へ戻ります"));
            } else {
                tip = tip.line(loc::tf("peace.tip.cede_none", "割譲できる{province}がありません（占領した{province}が必要です）", &[("province", province)]));
            }
        }
    }
    if let Some(days) = world.scenario().rules.truce_days.filter(|&d| d > 0) {
        tip = tip.note(loc::tf("peace.tip.truce", "講和したあと {days} 日は再び戦えません", &[("days", &days.to_string())]));
    }
    let (mark, reason, ok) = opt.outlook_line();
    if let Some(mark) = mark {
        let who = if ok {
            loc::t("peace.tip.likely", "受けそうです")
        } else {
            loc::t("peace.tip.unlikely", "受けません")
        };
        tip = tip.colored(loc::tf("peace.tip.outlook", "{mark} 相手は{who}（{reason}）", &[("mark", mark), ("who", &who), ("reason", &reason)]), if ok { theme::POSITIVE } else { theme::DANGER });
    }
    if opt.enabled {
        tip.hint(loc::t("peace.tip.propose_hint", "タップで提案します"))
    } else {
        tip
    }
}

/// 見込みの行 (`相手は受けそう（条件が有利）` / `相手は受けない（まだ戦える）`)。主語を「相手」にして、
/// 自分の状態の説明と取り違えないようにする。印の無い行 (押せない理由・返答待ち) はそのまま。
pub fn outlook_sentence(mark: Option<&str>, reason: &str, ok: bool) -> String {
    match mark {
        Some(_) if ok => loc::tf("peace.sentence.ok", "相手は受けそう（{reason}）", &[("reason", reason)]),
        Some(_) => loc::tf("peace.sentence.ng", "相手は受けない（{reason}）", &[("reason", reason)]),
        None => reason.to_string(),
    }
}

/// 右端の `内訳` ボタンの幅。
pub(super) const INSPECT_STRIP_W: f32 = 12.0 * theme::U;

/// 外交パネルの戦争中の相手 1 つ分: 講和の 2 行 (全幅・高さ `DIV_ROW_H`)。タップされた条件は `ProposePeace`、
/// 内訳の入口は `Inspect` / `Hover` を `actions` に積む。
///
/// 押せる行は `SURFACE_BG` + 1.5 px 黒枠 + 右端の `›` のアクションボタン (①)。押せない行 (移る県が無い) は
/// `SURFACE_SUNK` の静かな非活性行 (④)。1 行目に条件、2 行目に `〇`/`×` と見込みの理由を **常に** 出す (ホバー不要)。
/// 相手が AI の押せる行は、右に `内訳` の分割ボタンを付ける (行のどこかへのホバーでも内訳をプレビューする)。
pub fn paint_option_rows(
    ui: &mut egui::Ui,
    world: &World,
    player: RealmId,
    foe: RealmId,
    mode: UiMode,
    actions: &mut Vec<InspectorAction>,
) {
    let foe_name = realm_display(world, foe, mode);
    let atlas = icons::atlas(ui.ctx());
    for opt in peace_options(world, player, foe) {
        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::DIV_ROW_H));
        let inspectable = opt.enabled && opt.outlook.is_some();
        let strip = Rect::from_min_max(Pos2::new(row.right() - INSPECT_STRIP_W, row.top()), row.max);
        let body = if inspectable { Rect::from_min_max(row.min, Pos2::new(strip.left(), row.bottom())) } else { row };
        let page = InspectPage::Peace { proposer: player, target: foe, terms: opt.terms };
        let tip = option_tip(world, &opt, &foe_name);
        let kind = if opt.enabled { TouchKind::Action } else { TouchKind::Reference };
        let salt = ("peace_opt", foe.0, opt.terms.console_name());
        let t = widgets::touch(ui, body, salt, tip, kind);
        let look = if opt.enabled {
            widgets::cell_look(false, false, t.hovered)
        } else {
            CellLook { fill: theme::SURFACE_SUNK, stroke: theme::HAIRLINE_STROKE, fg: theme::TEXT_SECONDARY }
        };
        widgets::paint_cell(ui.painter(), row, look);
        let mut strip_hot = false;
        if inspectable {
            let st = widgets::touch(
                ui,
                strip,
                ("peace_insp", foe.0, opt.terms.console_name()),
                HoiTooltip::new(loc::t("peace.inspect_tip", "受諾の見込みの内訳")),
                TouchKind::Inspect,
            );
            strip_hot = st.hovered || st.pressed;
            if st.fired {
                actions.push(InspectorAction::Inspect(page.clone()));
            }
            // 行の本体のホバーは「提案する」のツールチップだけ。カードのプレビューは「内訳」の部分だけで出す (重ねない)。
            if strip_hot && !st.pressed {
                actions.push(InspectorAction::Hover(page));
            }
        }
        let painter = ui.painter();
        let right = if opt.enabled {
            let edge = body.right() - theme::SPACE_SM;
            widgets::paint_chevron_right(painter, row, edge, theme::TEXT_PRIMARY);
            edge - widgets::CHEVRON_SLOT
        } else {
            row.right() - theme::SPACE_SM
        };
        if inspectable {
            // 分割ボタンの境目と `内訳` の文字。
            let fill = if strip_hot { theme::SURFACE_BG } else { theme::SURFACE_SUNK };
            let inner = Rect::from_min_max(
                Pos2::new(strip.left() + 1.0, strip.top() + 1.5),
                Pos2::new(strip.right() - 1.5, strip.bottom() - 1.5),
            );
            painter.rect_filled(inner, egui::CornerRadius::ZERO, fill);
            let x = widgets::snap(strip.left()) + 0.5;
            painter.line_segment([Pos2::new(x, strip.top() + 1.5), Pos2::new(x, strip.bottom() - 1.5)], theme::HAIRLINE_STROKE);
            widgets::paint_text_center(painter, inner, &loc::t("peace.inspect_btn", "内訳"), &theme::small(), theme::TEXT_PRIMARY);
        }
        let icon = match opt.terms {
            PeaceTerms::White => Picto::Olive,
            PeaceTerms::CedeOccupied => Picto::MapPol,
        };
        let x0 = widgets::paint_row_icon(painter, &atlas, row, icon, look.fg);
        let title = widgets::layout_truncated(painter, &opt.label, &theme::body(), look.fg, (right - x0).max(1.0));
        painter.galley(widgets::snap_pos(Pos2::new(x0, row.top() + 4.0)), title, look.fg);
        // 2 行目: 印 + 見込みの理由 (残りの幅に収める)。
        let (mark, reason, ok) = opt.outlook_line();
        let line2 = Rect::from_min_size(Pos2::new(row.left(), row.top() + 24.0), Vec2::new(row.width(), 16.0));
        let mut x = x0;
        if let Some(mark) = mark {
            let color = if ok { theme::POSITIVE } else { theme::DANGER };
            x += widgets::paint_text_left(painter, line2, x, mark, &theme::small(), color) + theme::SPACE_XS;
        }
        let sentence = outlook_sentence(mark, &reason, ok);
        let galley = widgets::layout_truncated(painter, &sentence, &theme::small(), theme::TEXT_SECONDARY, (right - x).max(1.0));
        let pos = Pos2::new(x, line2.center().y - galley.size().y * 0.5);
        painter.galley(widgets::snap_pos(pos), galley, theme::TEXT_SECONDARY);
        if t.fired {
            actions.push(InspectorAction::ProposePeace { target: foe, terms: opt.terms });
        }
    }
}

// ---------------------------------------------------------------------------
// 受諾の見込みの内訳 (インスペクトカードのページ)
// ---------------------------------------------------------------------------

/// 受諾の見込みの 1 要因 (コアの [`PeaceFactors`] の項。正 = 相手が戦い続けたい)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PeaceTerm {
    Strength,
    Occupation,
    Capital,
    Duration,
    Stalemate,
    Weariness,
    Cession,
}

impl PeaceTerm {
    pub const ALL: [PeaceTerm; 7] = [
        PeaceTerm::Strength,
        PeaceTerm::Occupation,
        PeaceTerm::Capital,
        PeaceTerm::Duration,
        PeaceTerm::Stalemate,
        PeaceTerm::Weariness,
        PeaceTerm::Cession,
    ];

    fn key(self) -> &'static str {
        match self {
            PeaceTerm::Strength => "strength",
            PeaceTerm::Occupation => "occupation",
            PeaceTerm::Capital => "capital",
            PeaceTerm::Duration => "duration",
            PeaceTerm::Stalemate => "stalemate",
            PeaceTerm::Weariness => "weariness",
            PeaceTerm::Cession => "cession",
        }
    }

    /// 要因の名前 (文言の表 `peace.factor.<名前>`)。
    pub fn label(self) -> String {
        let default = match self {
            PeaceTerm::Strength => "兵力の差",
            PeaceTerm::Occupation => "占領している土地",
            PeaceTerm::Capital => "首都の占領",
            PeaceTerm::Duration => "戦争の長さ",
            PeaceTerm::Stalemate => "戦線の膠着",
            PeaceTerm::Weariness => "厭戦",
            PeaceTerm::Cession => "割譲の大きさ",
        };
        loc::t(&format!("peace.factor.{}", self.key()), default)
    }

    /// 要因の 1 行の決まり (文言の表 `peace.factor.<名前>.rule`)。
    pub fn rule(self) -> String {
        let default = match self {
            PeaceTerm::Strength => "相手の兵力があなたより多いほど、相手は戦い続けたがります。少ないほど和平に傾きます。",
            PeaceTerm::Occupation => {
                "あなたが相手の土地を多く占領しているほど、相手は和平に傾きます。逆に相手があなたの土地を占領していると強気になります。"
            }
            PeaceTerm::Capital => "相手の首都をあなたが占領していると、相手は和平に傾きます。あなたの首都を占領されていると強気になります。",
            PeaceTerm::Duration => "戦争が長引くほど、相手は和平に傾きます（最大で 10 年分）。",
            PeaceTerm::Stalemate => "戦線が動かない日が続くほど、相手は和平に傾きます。",
            PeaceTerm::Weariness => "相手の国内の厭戦が高いほど、相手は和平に傾きます。",
            PeaceTerm::Cession => "占領地の割譲で相手が失う土地が大きいほど、受け入れにくくなります。相手が得る土地があれば受け入れやすくなります。",
        };
        loc::t(&format!("peace.factor.{}.rule", self.key()), default)
    }

    /// 要因の値 (正 = 相手が戦い続けたい)。
    pub fn value(self, f: &PeaceFactors) -> Fixed {
        match self {
            PeaceTerm::Strength => f.strength,
            PeaceTerm::Occupation => f.occupation,
            PeaceTerm::Capital => f.capital,
            PeaceTerm::Duration => f.duration,
            PeaceTerm::Stalemate => f.stalemate,
            PeaceTerm::Weariness => f.weariness,
            PeaceTerm::Cession => f.cession,
        }
    }
}

/// 値の符号の損得 (正 = 相手が戦い続けたい = 講和には不利)。
fn factor_tone(v: Fixed) -> Tone {
    match v.cmp(&Fixed::ZERO) {
        std::cmp::Ordering::Greater => Tone::Bad,
        std::cmp::Ordering::Less => Tone::Good,
        std::cmp::Ordering::Equal => Tone::Neutral,
    }
}

/// 要因の符号の読み方 (内訳のページ・要因のページに添える)。
/// [`SIGN_NOTE`] の表示言語版。
fn sign_note() -> String {
    loc::t("peace.sign_note", "＋は相手が戦い続けたい理由、－は和平に傾く理由")
}

fn totals(f: &PeaceFactors) -> Vec<Line> {
    vec![
        Line::value(loc::t("peace.total_score", "継戦意欲（合計）"), signed(f.score), factor_tone(f.score), false),
        Line::value(loc::t("peace.threshold", "受諾の閾値（未満で受諾）"), num(f.threshold), Tone::Neutral, true),
    ]
}

/// 受諾の見込みの内訳のページ: 見込みの 1 行・要因ごとの値 (押すとその要因のページ)・合計と閾値。
pub fn build_view(world: &World, proposer: RealmId, target: RealmId, terms: PeaceTerms, mode: UiMode) -> CardView {
    let v = peace_acceptance(world, proposer, target, terms);
    let f = v.factors;
    let mark = if v.accept { MARK_OK } else { MARK_NG };
    let sentence = outlook_sentence(Some(mark), &reason_text(v.reason), v.accept);
    let mut body = vec![
        Line::Text { text: format!("{mark} {sentence}"), tone: if v.accept { Tone::Good } else { Tone::Bad }, emphasis: true },
        Line::text(sign_note()),
    ];
    for term in PeaceTerm::ALL {
        if term == PeaceTerm::Cession && terms == PeaceTerms::White {
            continue;
        }
        let value = term.value(&f);
        if value == Fixed::ZERO {
            continue;
        }
        let sub = match term {
            PeaceTerm::Duration => Some(loc::tf("peace.days_since_start", "開戦から {n} 日", &[("n", &f.days.to_string())])),
            PeaceTerm::Stalemate => Some(loc::tf("peace.stalled_days", "戦線が動かない日 {n} 日", &[("n", &f.stalled_days.to_string())])),
            _ => None,
        };
        body.push(Line::Row(RowView {
            name: term.label(),
            sub,
            value: signed(value),
            tone: factor_tone(value),
            remaining_days: None,
            go: Some(InspectPage::PeaceTerm { proposer, target, terms, term }),
        }));
    }
    CardView {
        icon: Picto::Flag,
        title: loc::tf("peace.view_title", "{terms}の見込み", &[("terms", &terms_name(terms))]),
        subtitle: Some(realm_display(world, target, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: totals(&f),
    }
}

/// 受諾の見込みの 1 要因のページ: 値・(日数)・1 行の決まり。
pub fn term_view(
    world: &World,
    proposer: RealmId,
    target: RealmId,
    terms: PeaceTerms,
    term: PeaceTerm,
    mode: UiMode,
) -> CardView {
    let f = peace_acceptance(world, proposer, target, terms).factors;
    let value = term.value(&f);
    let mut body = vec![Line::value(loc::t("peace.factor_value", "この要因の値"), signed(value), factor_tone(value), false)];
    match term {
        PeaceTerm::Duration => body.push(Line::value(loc::t("peace.days_since_label", "開戦からの日数"), loc::tf("peace.days_n", "{n} 日", &[("n", &f.days.to_string())]), Tone::Neutral, false)),
        PeaceTerm::Stalemate => {
            body.push(Line::value(loc::t("peace.stalled_label", "戦線が動かない日数"), loc::tf("peace.days_n", "{n} 日", &[("n", &f.stalled_days.to_string())]), Tone::Neutral, false));
        }
        _ => {}
    }
    body.push(Line::Text { text: term.rule(), tone: Tone::Neutral, emphasis: true });
    body.push(Line::text(sign_note()));
    CardView {
        icon: Picto::Flag,
        title: term.label(),
        subtitle: Some(realm_display(world, target, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: totals(&f),
    }
}

// ---------------------------------------------------------------------------
// AI からの提案カード
// ---------------------------------------------------------------------------

/// 提案カード 1 枚分の表示内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposalView {
    pub from: RealmId,
    pub terms: PeaceTerms,
    pub expires_day: u64,
    /// 期限までの日数 (今日が期限の日なら 0)。
    pub days_left: u64,
    /// 条件を受けたとき自分が得る県 / 失う県 (白紙は 0)。
    pub gain: usize,
    pub lose: usize,
}

impl ProposalView {
    /// 1 行目: 条件 (割譲は県の数つき)。
    pub fn title(&self, world: &World) -> String {
        match self.terms {
            PeaceTerms::White => terms_name(self.terms),
            PeaceTerms::CedeOccupied => loc::tf("peace.label_cede", "{terms}（{n}{province}）", &[("terms", &terms_name(self.terms)), ("n", &(self.gain + self.lose).to_string()), ("province", &loc::label_province(world))]),
        }
    }

    /// 2 行目: 何が起きるか (得る / 失う県)。
    pub fn detail(&self, world: &World) -> String {
        let province = &loc::label_province(world);
        match (self.terms, self.gain, self.lose) {
            (PeaceTerms::White, _, _) => loc::tf("peace.detail.white", "占領している{province}は元の持ち主へ戻ります", &[("province", province)]),
            (PeaceTerms::CedeOccupied, g, 0) => loc::tf("peace.detail.gain", "あなたが{g}{province}を得ます", &[("g", &g.to_string()), ("province", province)]),
            (PeaceTerms::CedeOccupied, 0, l) => loc::tf("peace.detail.lose", "あなたが{l}{province}を失います", &[("l", &l.to_string()), ("province", province)]),
            (PeaceTerms::CedeOccupied, g, l) => loc::tf("peace.detail.both", "あなたが{g}{province}を得て、{l}{province}を失います", &[("g", &g.to_string()), ("l", &l.to_string()), ("province", province)]),
        }
    }

    /// 3 行目: 期限。
    pub fn deadline(&self, world: &World) -> String {
        loc::tf("peace.deadline", "期限 {date}（あと {days} 日）", &[("date", &date_text(world, self.expires_day)), ("days", &self.days_left.to_string())])
    }
}

/// `player` 宛ての保留中の提案 (`from` 昇順)。
pub fn proposal_views(world: &World, player: RealmId) -> Vec<ProposalView> {
    let today = world.clock().day_index();
    world
        .peace_proposals_to(player)
        .into_iter()
        .map(|p: PeaceProposal| {
            let (gain, lose) = match p.terms {
                PeaceTerms::White => (0, 0),
                PeaceTerms::CedeOccupied => {
                    let cessions = world.peace_cessions(player, p.from);
                    let me = world.top_realm(player);
                    let gain = cessions.iter().filter(|c| world.top_realm(c.to) == me).count();
                    (gain, cessions.len() - gain)
                }
            };
            ProposalView {
                from: p.from,
                terms: p.terms,
                expires_day: p.expires_day,
                days_left: p.expires_day.saturating_sub(today),
                gain,
                lose,
            }
        })
        .collect()
}

/// カードの置き場所: 画面下の中央 (左パネル・右下のマップモード帯・開発者帯を避ける)。
/// 戻り値は `(左端, 幅, 下からの余白)`。
pub(super) fn card_slot(ctx: &egui::Context) -> (f32, f32, f32) {
    let screen = ctx.content_rect();
    let rect_of = |id: egui::Id| widgets::visible_rect(ctx, egui::Order::Middle, id);
    let gap = theme::SPACE_XS;
    let left_limit = [super::hud::army_panel_id(), super::hud::province_panel_id()]
        .into_iter()
        .filter_map(rect_of)
        .map(|r| r.right() + gap)
        .fold(gap, f32::max);
    let right_limit = rect_of(super::hud::map_mode_strip_id()).map_or(screen.width() - gap, |r| r.left() - gap);
    let bottom = rect_of(super::hud::dev_strip_id()).map_or(gap, |r| screen.bottom() - r.top() + gap);
    let mut w = widgets::ceil4(CARD_W.min(screen.width() - theme::MODAL_SCREEN_PAD));
    let left = widgets::snap(((screen.width() - w) * 0.5).max(left_limit));
    w = widgets::ceil4(w.min(right_limit - left)).max(theme::MIN_TOUCH * 4.0);
    (left, w, bottom)
}

/// `[アイコン タイトル ... 右の補助文字]` の黒地反転の見出し帯 (閉じるボタン無し)。
pub(super) fn card_header(ui: &mut egui::Ui, atlas: &PictogramAtlas, icon: Picto, title: &str, right: &str) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::ZERO, theme::HEADER_BG);
    let ic = Rect::from_center_size(Pos2::new(rect.left() + theme::SPACE_SM + 8.0, rect.center().y), Vec2::splat(16.0));
    icons::paint_icon(painter, atlas, icon, ic, theme::HEADER_FG);
    let right_w = widgets::text_width(painter, right, &theme::small());
    widgets::paint_text_right(painter, rect, rect.right() - theme::SPACE_SM, right, &theme::small(), theme::HEADER_MUTED);
    let x = ic.right() + theme::SPACE_SM;
    let galley = widgets::layout_truncated(
        painter,
        title,
        &theme::large(),
        theme::HEADER_FG,
        (rect.right() - theme::SPACE_MD - right_w - x).max(20.0),
    );
    let pos = Pos2::new(x, rect.center().y - galley.size().y * 0.5);
    painter.galley(widgets::snap_pos(pos), galley, theme::HEADER_FG);
}

/// AI からの提案カード (非モーダル)。`受諾` / `拒否` の 1 タップで `RespondPeace` を返す。
///
/// 提案が無ければ何も出さない。複数あるときは先頭 (`from` 昇順) を出し、見出しに残りの件数を添える。
pub fn proposal_card(ctx: &egui::Context, world: &World, player: RealmId, mode: UiMode) -> Vec<InspectorAction> {
    let mut actions = Vec::new();
    let views = proposal_views(world, player);
    let Some(view) = views.first() else {
        return actions;
    };
    let atlas = icons::atlas(ctx);
    let (left, w, bottom) = card_slot(ctx);
    let from_name = realm_display(world, view.from, mode);
    let more = if views.len() > 1 {
        loc::tf("peace.card.more", "（ほか {n} 件）", &[("n", &(views.len() - 1).to_string())])
    } else {
        String::new()
    };
    let title = loc::tf("peace.card.title", "{from}が講和を提案{more}", &[("from", &from_name), ("more", &more)]);
    let right = loc::tf("peace.card.days_left", "あと {n} 日", &[("n", &view.days_left.to_string())]);
    let safe = theme::safe_insets(ctx);
    egui::Area::new(proposal_card_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(left + safe.left, -(bottom + safe.bottom)))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(w - 2.0 * theme::PANEL_BORDER_WIDTH);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                card_header(ui, &atlas, Picto::Flag, &title, &right);
                let lines = [
                    (view.title(world), theme::body(), theme::TEXT_PRIMARY, theme::STRIP_H),
                    (view.detail(world), theme::small(), theme::TEXT_PRIMARY, 5.0 * theme::U),
                    (view.deadline(world), theme::small(), theme::TEXT_SECONDARY, 5.0 * theme::U),
                ];
                for (text, font, color, h) in lines {
                    let row = widgets::full_width_rect(ui, h);
                    let g = widgets::layout_truncated(ui.painter(), &text, &font, color, row.width() - 2.0 * theme::SPACE_SM);
                    let pos = Pos2::new(row.left() + theme::SPACE_SM, row.center().y - g.size().y * 0.5);
                    ui.painter().galley(widgets::snap_pos(pos), g, color);
                }
                ui.add_space(theme::SPACE_XS);
                let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::ACTION_H));
                let inner = Rect::from_min_max(
                    Pos2::new(row.left() + theme::SPACE_XS, row.top()),
                    Pos2::new(row.right() - theme::SPACE_XS, row.bottom()),
                );
                let half = widgets::snap((inner.width() - theme::SPACE_XS) * 0.5);
                let yes = Rect::from_min_size(inner.min, Vec2::new(half, inner.height()));
                let no = Rect::from_min_max(Pos2::new(yes.right() + theme::SPACE_XS, inner.top()), inner.max);
                let yes_tip = HoiTooltip::new(loc::t("peace.card.accept_title", "講和を受諾"))
                    .icon(Picto::Flag, theme::TEXT_PRIMARY)
                    .line(view.detail(world))
                    .note(one_line_rule(world))
                    .hint(loc::t("peace.card.accept_hint", "タップで受諾します"));
                if widgets::label_button(ui, "peace_card_yes", &atlas, yes, Some(Glyph::Picto(Picto::Flag)), &loc::t("peace.card.accept", "受諾"), true, false, yes_tip) {
                    actions.push(InspectorAction::RespondPeace { from: view.from, accept: true });
                }
                let no_tip = HoiTooltip::new(loc::t("peace.card.refuse_title", "講和を拒否"))
                    .icon(Picto::Swords, theme::DANGER)
                    .line(loc::t("peace.card.refuse_line", "戦争を続けます"))
                    .hint(loc::t("peace.card.refuse_hint", "タップで拒否します"));
                if widgets::label_button(ui, "peace_card_no", &atlas, no, Some(Glyph::Picto(Picto::Swords)), &loc::t("peace.card.refuse", "拒否"), false, false, no_tip) {
                    actions.push(InspectorAction::RespondPeace { from: view.from, accept: false });
                }
                ui.add_space(theme::SPACE_XS);
            });
        });
    actions
}
