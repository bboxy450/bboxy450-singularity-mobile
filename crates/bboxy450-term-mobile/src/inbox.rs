// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-Respectful-Slop-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

use bbt_render::chrome::text;
use bbt_ui::{
    Density, Theme,
    atoms::{Atom, AtomCtx, Hairline},
};
use bbt_ui_model::{
    draw::{Color, DrawCtx, DrawList, TextStyle, TypeScale},
    layout::{Axis, Box_, Child, Rect, Size, TextMeasure, TextStyle as MeasureStyle, solve_box},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

use crate::link::{Incoming, Outgoing, op_id};

#[derive(Deserialize)]
struct Questions {
    items: Vec<Question>,
}

/// A harness question or approval, in the Mac's `InboxQuestion` shape.
#[derive(Deserialize)]
struct Question {
    seat: String,
    #[serde(default)]
    seat_name: String,
    role: String,
    #[serde(default)]
    node: String,
    generation: u64,
    item: String,
    message: String,
    #[serde(flatten)]
    kind: Kind,
}

impl Question {
    fn who(&self) -> &str {
        if self.seat_name.is_empty() {
            &self.seat
        } else {
            &self.seat_name
        }
    }
}

/// One open seat on the Mac, with its live activity (`{"kind":"active"}`, …).
#[derive(Deserialize)]
pub(crate) struct Seat {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    role: String,
    /// The swarm's ID and, when it has one, its name.
    #[serde(default)]
    swarm: String,
    #[serde(default)]
    pub(crate) swarm_name: String,
    /// A bboxy harness seat: its output opens in the harness's own view.
    #[serde(default)]
    pub(crate) rich: bool,
    #[serde(default)]
    activity: Value,
    #[serde(default)]
    title: String,
    #[serde(default)]
    detail: Option<String>,
}

impl Seat {
    /// What the seat is doing, and the colour it is drawn in.
    pub(crate) fn status(&self, dark: bool) -> (&'static str, Color) {
        let tone =
            |on_dark: &str, on_light: &str| Color::hex(if dark { on_dark } else { on_light });
        let wait = tone("#f2c66d", "#8a5a00");
        match self.activity.get("kind").and_then(Value::as_str) {
            Some("active") => ("working", tone("#8fbaff", "#1f5fbf")),
            Some("waiting") => match self.activity.get("waiting").and_then(Value::as_str) {
                Some("question") => ("asks you", wait),
                Some("permission") => ("needs approval", wait),
                _ => ("needs sign-in", wait),
            },
            Some("errored") => ("failed", tone("#ff8a80", "#c0392b")),
            _ => ("idle", tone("#7d8899", "#6b7482")),
        }
    }
}

/// One line of the usage block: a label, its figures, and whether it needs attention.
struct UsageLine {
    name: String,
    figures: String,
    hot: bool,
}

/// "3d 4h", "5h", "12m": how long until a limit window resets.
fn until(seconds: i64) -> String {
    let s = seconds.max(0);
    match (s / 86_400, s % 86_400 / 3_600, s % 3_600 / 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, _) => format!("{h}h"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

/// The Mac's usage sample as lines: every tool that reports a limit window (its worst
/// window first, as the Mac orders them), then the machine's own load.
fn usage_lines(usage: &Value, now: i64) -> Vec<UsageLine> {
    let mut lines = Vec::new();
    let number = |v: &Value| v.as_f64().map(|n| n.round() as i64);
    if let Some(providers) = usage.get("providers").and_then(Value::as_object) {
        for (name, provider) in providers {
            let Some(window) = provider
                .get("windows")
                .and_then(Value::as_array)
                .and_then(|w| w.first())
            else {
                continue;
            };
            let Some(used) = number(&window["used"]) else {
                continue;
            };
            let projected = number(&window["projected"]);
            let mut figures = format!("{used}%");
            if let Some(projected) = projected.filter(|p| *p > used) {
                figures.push_str(&format!(" → {projected}%"));
            }
            if let Some(at) = window["resets_at"].as_i64() {
                figures.push_str(&format!(" · {}", until(at - now)));
            }
            if provider["stale"].as_bool() == Some(true) {
                figures.push_str(" · stale");
            }
            lines.push(UsageLine {
                name: name.clone(),
                figures,
                hot: used >= 90 || projected.is_some_and(|p| p > 100),
            });
        }
    }
    if let Some(machine) = usage.get("machine") {
        let part = |key: &'static str| number(&machine[key]).map(|n| (key, n));
        let parts: Vec<_> = ["cpu", "memory", "disk"]
            .into_iter()
            .filter_map(part)
            .collect();
        if !parts.is_empty() {
            lines.push(UsageLine {
                name: "mac".into(),
                figures: parts
                    .iter()
                    .map(|(key, n)| format!("{} {n}%", if *key == "memory" { "mem" } else { key }))
                    .collect::<Vec<_>>()
                    .join(" · "),
                hot: parts.iter().any(|(_, n)| *n >= 90),
            });
        }
    }
    lines
}

/// A card is the usage block, a question, a swarm heading, or one of that swarm's seats.
enum Card<'a> {
    /// AI tool limits and machine load, one line each.
    Usage(Vec<UsageLine>),
    Question(&'a Question),
    Swarm(&'a str),
    Seat(&'a Seat),
}

impl Card<'_> {
    fn height(&self) -> f32 {
        match self {
            Card::Usage(lines) => 16. + 20. * lines.len() as f32,
            Card::Swarm(_) => 30.,
            Card::Seat(seat) if seat.rich => 62.,
            _ => ROW,
        }
    }
}

/// Screen colours for one appearance.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) theme: Theme,
    pub(crate) back: Color,
    pub(crate) surface: Color,
    pub(crate) choice: Color,
    pub(crate) focus: Color,
    pub(crate) accent: Color,
    pub(crate) ok: Color,
}

impl Palette {
    pub(crate) fn of(dark: bool) -> Self {
        if dark {
            Self {
                theme: Theme::Dark,
                back: Color::hex("#0c111b"),
                surface: Color::hex("#151d2a"),
                choice: Color::hex("#263a58"),
                focus: Color::hex("#30486b"),
                accent: Color::hex("#8fbaff"),
                ok: Color::hex("#8edbbb"),
            }
        } else {
            Self {
                theme: Theme::Light,
                back: Color::hex("#f4f5f8"),
                surface: Color::hex("#ffffff"),
                choice: Color::hex("#e3ebf8"),
                focus: Color::hex("#cddcf3"),
                accent: Color::hex("#1f5fbf"),
                ok: Color::hex("#1c7a55"),
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Kind {
    Question { schema: Value },
    Approval { options: Vec<String> },
}

enum Form {
    Choices(Vec<Value>),
    Text,
    Number,
    Desktop,
}

impl Question {
    fn form(&self) -> Form {
        let schema = match &self.kind {
            Kind::Question { schema } => schema,
            Kind::Approval { options } => {
                return Form::Choices(options.iter().cloned().map(Value::String).collect());
            }
        };
        if let Some(choices) = schema
            .get("enum")
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
        {
            return Form::Choices(choices.clone());
        }
        match schema.get("type").and_then(Value::as_str) {
            Some("boolean") => Form::Choices(vec![json!(true), json!(false)]),
            Some("string") => Form::Text,
            Some("number") => Form::Number,
            _ => Form::Desktop,
        }
    }
}

const FIXTURE: &str = r#"{
  "items": [
    {"seat":"atlas","role":"Executor","swarm":"Mobile","node":"dory","generation":1,
     "item":"q1","kind":"question","message":"Which test suite should I run?",
     "schema":{"type":"string","enum":["Smoke","Full suite"]},"asked_at":1},
    {"seat":"relay","role":"Executor","swarm":"Nodes","node":"mac","generation":1,
     "item":"q2","kind":"question","message":"Keep the emulator running?",
     "schema":{"type":"boolean"},"asked_at":2},
    {"seat":"iris","role":"Oracle","swarm":"Mobile","node":"dory","generation":1,
     "item":"q3","kind":"approval","message":"Approve the local fixture run?",
     "options":["Approve","Decline"],"asked_at":3},
    {"seat":"scribe","role":"Executor","swarm":"Mobile","node":"mac","generation":1,
     "item":"q4","kind":"question","message":"What should the report be called?",
     "schema":{"type":"string"},"asked_at":4},
    {"seat":"meter","role":"Executor","swarm":"Nodes","node":"dory","generation":1,
     "item":"q5","kind":"question","message":"How many samples should I take?",
     "schema":{"type":"number"},"asked_at":5},
    {"seat":"cedar","role":"Architect","swarm":"Mobile","node":"mac","generation":1,
     "item":"q6","kind":"question","message":"Supply the check configuration.",
     "schema":{"type":"object"},"asked_at":6}
  ],
  "cursor":"fixture"
}"#;

pub(crate) struct Inbox {
    questions: Questions,
    seats: Vec<Seat>,
    usage: Option<Value>,
    /// Seconds since the epoch, for reset countdowns; the app sets it before layout.
    pub(crate) now: i64,
    /// The connection line under the title.
    status: String,
    /// The test fixture's cards are showing; the first live message clears them.
    demo: bool,
    /// What the link must send; the app drains it after every action.
    pub(crate) outbox: Vec<Outgoing>,
    /// Per seat: the last steering result ("sent", or why not).
    notes: HashMap<String, String>,
    /// Answers sent but not yet acknowledged, by operation ID → item.
    pending: HashMap<String, String>,
    answers: HashMap<String, Value>,
    drafts: HashMap<String, String>,
    focus: Option<usize>,
    pub(crate) scroll: f32,
    /// The system appearance; the app sets it before each layout.
    pub(crate) dark: bool,
    /// A harness seat the operator tapped; the app takes it and opens the seat.
    pub(crate) open: Option<String>,
}

#[derive(Clone)]
pub(crate) enum Action {
    Answer(usize, Value),
    Edit(usize),
    Submit(usize),
    Open(usize),
}

pub(crate) struct Frame {
    pub(crate) draw: DrawList,
    pub(crate) max_scroll: f32,
    clip: Rect,
    controls: Vec<(Rect, Action)>,
}

impl Frame {
    pub(crate) fn hit(&self, point: [f32; 2]) -> Option<Action> {
        let contains = |r: Rect| {
            point[0] >= r.x && point[0] < r.right() && point[1] >= r.y && point[1] < r.bottom()
        };
        if !contains(self.clip) {
            return None;
        }
        self.controls
            .iter()
            .find(|(r, _)| contains(*r))
            .map(|(_, action)| action.clone())
    }
}

struct Metrics;
impl TextMeasure for Metrics {
    fn width(&self, label: &str, style: &MeasureStyle) -> f32 {
        text::measure(
            label,
            TextStyle {
                scale: TypeScale::Custom(style.size),
                weight: style.weight,
                mono: style.mono,
                italic: style.italic,
                tracking_em: style.tracking_em,
                ..Default::default()
            },
            None,
        )
        .map_or_else(
            |_| label.chars().count() as f32 * style.size * 0.55,
            |m| m.advance,
        )
    }
}

const GUTTER: f32 = 20.;
const GAP: f32 = 12.;
const ROW: f32 = 152.;
const CONTROL: f32 = 44.;

impl Inbox {
    /// What the app starts with: nothing but the line that says what to do.
    pub(crate) fn unpaired() -> Self {
        Self {
            questions: Questions { items: Vec::new() },
            status: "Not paired · scan the QR code on your Mac".into(),
            demo: false,
            ..Self::fixture()
        }
    }

    /// Sample questions for the layout and answer tests; the app never shows them.
    pub(crate) fn fixture() -> Self {
        Self {
            questions: serde_json::from_str(FIXTURE).expect("valid Questions fixture"),
            seats: Vec::new(),
            usage: None,
            now: 0,
            status: "Demo".into(),
            demo: true,
            outbox: Vec::new(),
            notes: HashMap::new(),
            pending: HashMap::new(),
            answers: HashMap::new(),
            drafts: HashMap::new(),
            focus: None,
            scroll: 0.,
            dark: true,
            open: None,
        }
    }

    /// Questions, then each swarm (in the Mac's order) above its seats.
    fn cards(&self) -> impl Iterator<Item = Card<'_>> {
        let mut swarms: Vec<&str> = Vec::new();
        for seat in &self.seats {
            if !swarms.contains(&seat.swarm.as_str()) {
                swarms.push(&seat.swarm);
            }
        }
        let seats = swarms.into_iter().flat_map(|swarm| {
            let mut members = self
                .seats
                .iter()
                .filter(move |s| s.swarm == swarm)
                .peekable();
            let name = members.peek().map_or("", |s| {
                if s.swarm_name.is_empty() {
                    "Swarm"
                } else {
                    s.swarm_name.as_str()
                }
            });
            std::iter::once(Card::Swarm(name)).chain(members.map(Card::Seat))
        });
        let usage = self
            .usage
            .as_ref()
            .map(|usage| usage_lines(usage, self.now))
            .filter(|lines| !lines.is_empty())
            .map(Card::Usage);
        usage
            .into_iter()
            .chain(self.questions.items.iter().map(Card::Question))
            .chain(seats)
    }

    /// The harness seats of one seat's swarm, in list order: the tabs a sideways
    /// swipe steps through.
    pub(crate) fn rich_seats(&self, beside: &str) -> Vec<&Seat> {
        let swarm = self.seats.iter().find(|s| s.id == beside).map(|s| &s.swarm);
        self.seats
            .iter()
            .filter(|s| s.rich && Some(&s.swarm) == swarm)
            .collect()
    }

    fn top(&self, index: usize) -> f32 {
        self.cards().take(index).map(|c| c.height() + GAP).sum()
    }

    fn card(&self, index: usize) -> Option<Card<'_>> {
        self.cards().nth(index)
    }

    fn key(&self, index: usize) -> Option<String> {
        Some(match self.card(index)? {
            Card::Question(q) => q.item.clone(),
            Card::Seat(s) => format!("seat:{}", s.id),
            Card::Swarm(_) | Card::Usage(_) => return None,
        })
    }

    /// Apply one message from the Mac.
    pub(crate) fn receive(&mut self, message: Incoming) {
        match message {
            Incoming::Status(status) => self.status = status,
            Incoming::Questions(items) => {
                self.leave_demo();
                self.questions.items = items
                    .into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
                    .collect();
                let open: std::collections::HashSet<_> = self
                    .questions
                    .items
                    .iter()
                    .map(|q| q.item.clone())
                    .collect();
                self.answers.retain(|item, _| open.contains(item));
            }
            Incoming::Seats(rows) => {
                self.leave_demo();
                self.seats = rows
                    .into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
                    .collect();
            }
            Incoming::Usage(usage) => self.usage = Some(usage),
            Incoming::Steered { seat, error } => {
                self.notes.insert(
                    seat,
                    error.map_or_else(|| "sent".into(), |e| format!("not sent: {e}")),
                );
            }
            Incoming::Answered { op_id, error } => {
                if let (Some(item), Some(error)) = (self.pending.remove(&op_id), error) {
                    self.answers
                        .insert(item, Value::String(format!("not applied: {error}")));
                }
            }
        }
        if self.focus.is_some_and(|index| self.card(index).is_none()) {
            self.focus = None;
        }
    }

    fn leave_demo(&mut self) {
        if self.demo {
            self.demo = false;
            self.questions.items.clear();
            self.answers.clear();
            self.drafts.clear();
            self.focus = None;
            self.scroll = 0.;
        }
    }

    pub(crate) fn editing(&self) -> bool {
        self.focus.is_some()
    }

    pub(crate) fn type_text(&mut self, text: &str) {
        let Some(key) = self.focus.and_then(|index| self.key(index)) else {
            return;
        };
        let draft = self.drafts.entry(key).or_default();
        draft.extend(text.chars().filter(|ch| !ch.is_control()));
    }

    pub(crate) fn backspace(&mut self) {
        if let Some(key) = self.focus.and_then(|index| self.key(index)) {
            self.drafts.entry(key).or_default().pop();
        }
    }

    pub(crate) fn submit(&mut self) {
        if let Some(index) = self.focus {
            self.act(Action::Submit(index));
        }
    }

    pub(crate) fn act(&mut self, action: Action) {
        let index = match &action {
            Action::Answer(index, _)
            | Action::Edit(index)
            | Action::Submit(index)
            | Action::Open(index) => *index,
        };
        if let Action::Open(_) = action {
            if let Some(Card::Seat(seat)) = self.card(index) {
                self.open = Some(seat.id.clone());
                self.focus = None;
            }
            return;
        }
        let Some(key) = self.key(index) else { return };
        if let Action::Edit(_) = action {
            self.focus = Some(index);
            // Leave room to move the field above the system keyboard.
            self.scroll = self.top(index);
            return;
        }
        let draft = self.drafts.get(&key).cloned().unwrap_or_default();
        let question = match self.card(index) {
            Some(Card::Seat(seat)) => {
                let text = draft.trim().to_string();
                if let Action::Submit(_) = action
                    && !text.is_empty()
                {
                    let seat = seat.id.clone();
                    self.notes.insert(seat.clone(), "sending…".into());
                    self.outbox.push(Outgoing::Steer { seat, text });
                    self.drafts.remove(&key);
                    self.focus = None;
                }
                return;
            }
            Some(Card::Question(question)) => question,
            Some(Card::Swarm(_) | Card::Usage(_)) | None => return,
        };
        if self.answers.contains_key(&question.item) {
            return;
        }
        let answer = match action {
            Action::Answer(_, value) => value,
            Action::Edit(_) | Action::Open(_) => return,
            Action::Submit(_) => match question.form() {
                Form::Text => json!(draft),
                Form::Number => match serde_json::from_str::<serde_json::Number>(&draft) {
                    Ok(number) => Value::Number(number),
                    Err(_) => return,
                },
                _ => return,
            },
        };
        let (seat, generation, item) = (
            question.seat.clone(),
            question.generation,
            question.item.clone(),
        );
        if !self.demo {
            let op_id = op_id();
            self.pending.insert(op_id.clone(), item.clone());
            self.outbox.push(Outgoing::Answer {
                seat,
                generation,
                item: item.clone(),
                op_id,
                reply: answer.clone(),
            });
        }
        self.answers.insert(item, answer);
        self.drafts.remove(&key);
        self.focus = None;
    }

    pub(crate) fn layout(&self, screen: Rect, safe: Rect, scale: f32) -> Frame {
        let palette = Palette::of(self.dark);
        let ctx = DrawCtx::new(palette.theme, Density::Comfortable);
        let (surface, choice, accent, status) =
            (palette.surface, palette.choice, palette.accent, palette.ok);
        let mut draw = DrawList::default();
        draw.rect(screen, 0., palette.back);

        let margin = GUTTER.min(safe.w * 0.1);
        let x = safe.x + margin;
        let width = (safe.w - margin * 2.).max(0.);
        // One line: which Mac, and whether it is reachable. Nothing else earns the space.
        let head_y = safe.y + 6.;
        label(
            &mut draw,
            Rect::new(x + 2., head_y, width, 20.),
            &self.status,
            14.,
            650,
            ctx.muted(),
        );
        let rule = Rect::new(x, head_y + 28., width, 1.);
        Hairline.paint(
            rule,
            &AtomCtx {
                draw: ctx,
                measure: &Metrics,
                scale,
            },
            &mut draw,
        );
        let y = rule.y + 10.;
        let clip = Rect::new(x, y, width, (safe.bottom() - y - 8.).max(0.));
        let total: f32 = self.cards().map(|c| c.height() + GAP).sum();
        let max_scroll = (total - GAP - clip.h).max(self.focus.map_or(0., |index| self.top(index)));
        let scroll = self.scroll.clamp(0., max_scroll);
        let mut controls = Vec::new();
        if clip.w <= 0. || clip.h <= 0. {
            return Frame {
                draw,
                max_scroll,
                clip,
                controls,
            };
        }
        draw.clip(clip, [0.; 4]);
        let mut next_top = y - scroll;
        for (index, card) in self.cards().enumerate() {
            let top = next_top;
            let height = card.height();
            next_top += height + GAP;
            if top + height <= clip.y || top >= clip.bottom() {
                continue;
            }
            if let Card::Swarm(name) = card {
                label(
                    &mut draw,
                    Rect::new(x + 2., top + 10., width, 18.),
                    name,
                    13.,
                    700,
                    ctx.muted(),
                );
                continue;
            }
            draw.rect(Rect::new(x, top, width, height), 12., surface);
            let inner = Rect::new(x + 14., top + 10., (width - 28.).max(0.), height - 20.);
            let question = match card {
                Card::Question(question) => question,
                Card::Swarm(_) => continue,
                Card::Usage(lines) => {
                    let warn = Color::hex(if self.dark { "#ff8a80" } else { "#c0392b" });
                    for (row, line) in lines.iter().enumerate() {
                        let y = top + 8. + 20. * row as f32;
                        label(
                            &mut draw,
                            Rect::new(inner.x, y, 96., 18.),
                            &line.name,
                            13.,
                            650,
                            ctx.muted(),
                        );
                        label(
                            &mut draw,
                            Rect::new(inner.x + 96., y, (inner.w - 96.).max(0.), 18.),
                            &line.figures,
                            13.,
                            650,
                            if line.hot { warn } else { ctx.fg() },
                        );
                    }
                    continue;
                }
                Card::Seat(seat) => {
                    let (state, color) = seat.status(self.dark);
                    label(&mut draw, inner, &seat.name, 19., 700, ctx.fg());
                    if seat.rich {
                        // A harness seat: one tight row; its output is a tap away.
                        let dot = Rect::new(inner.right() - 118., top + 18., 9., 9.);
                        draw.rect(dot, 4.5, color);
                        label(
                            &mut draw,
                            Rect::new(dot.right() + 7., top + 12., 104., 20.),
                            state,
                            14.,
                            650,
                            color,
                        );
                        let line = seat
                            .detail
                            .clone()
                            .filter(|d| !d.is_empty())
                            .unwrap_or_else(|| seat.role.clone());
                        label(
                            &mut draw,
                            Rect::new(inner.x, top + 36., inner.w, 18.),
                            &line,
                            13.,
                            500,
                            ctx.muted(),
                        );
                        controls.push((Rect::new(x, top, width, height), Action::Open(index)));
                        continue;
                    }
                    let dot = Rect::new(inner.right() - 118., top + 18., 9., 9.);
                    draw.rect(dot, 4.5, color);
                    label(
                        &mut draw,
                        Rect::new(dot.right() + 7., top + 12., 104., 20.),
                        state,
                        14.,
                        650,
                        color,
                    );
                    let meta = if seat.title.is_empty() {
                        seat.role.clone()
                    } else {
                        format!("{}  ·  {}", seat.role, seat.title)
                    };
                    label(
                        &mut draw,
                        Rect::new(inner.x, top + 36., inner.w, 20.),
                        &meta,
                        13.,
                        500,
                        ctx.muted(),
                    );
                    let line = self
                        .notes
                        .get(&seat.id)
                        .cloned()
                        .or_else(|| seat.detail.clone())
                        .unwrap_or_default();
                    label(
                        &mut draw,
                        Rect::new(inner.x, top + 64., inner.w, 25.),
                        &line,
                        15.,
                        500,
                        ctx.muted(),
                    );
                    let bar = Rect::new(inner.x, top + 94., inner.w, CONTROL);
                    let key = format!("seat:{}", seat.id);
                    let draft = self.drafts.get(&key).filter(|s| !s.is_empty());
                    let field = draft
                        .cloned()
                        .unwrap_or_else(|| format!("Message {}", seat.name));
                    let send = Rect::new(bar.right() - 68., bar.y, 68., bar.h);
                    let input = Rect::new(bar.x, bar.y, (bar.w - 76.).max(0.), bar.h);
                    let fill = if self.focus == Some(index) {
                        palette.focus
                    } else {
                        choice
                    };
                    for (bounds, title, action) in [
                        (input, field.as_str(), Action::Edit(index)),
                        (send, "Send", Action::Submit(index)),
                    ] {
                        draw.rect(
                            bounds,
                            8.,
                            if matches!(action, Action::Edit(_)) {
                                fill
                            } else {
                                choice
                            },
                        );
                        label(
                            &mut draw,
                            Rect::new(
                                bounds.x + 12.,
                                bounds.y + 11.,
                                (bounds.w - 24.).max(0.),
                                22.,
                            ),
                            title,
                            15.,
                            600,
                            accent,
                        );
                        controls.push((bounds, action));
                    }
                    continue;
                }
            };
            label(&mut draw, inner, question.who(), 19., 700, ctx.fg());
            let meta = [question.role.as_str(), question.node.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  ");
            label(
                &mut draw,
                Rect::new(inner.x, top + 36., inner.w, 20.),
                &meta,
                13.,
                500,
                ctx.muted(),
            );
            label(
                &mut draw,
                Rect::new(inner.x, top + 64., inner.w, 25.),
                &question.message,
                16.,
                500,
                ctx.fg(),
            );

            let bar = Rect::new(inner.x, top + 94., inner.w, CONTROL);
            if let Some(answer) = self.answers.get(&question.item) {
                let note = match answer {
                    Value::String(s) if s.starts_with("not applied") => s.as_str(),
                    _ => "answered",
                };
                label(&mut draw, bar, note, 14., 650, status);
                continue;
            }
            let mut buttons = Vec::new();
            match question.form() {
                Form::Choices(values) => {
                    for value in values {
                        let title = match &value {
                            Value::Bool(true) => "Yes".to_owned(),
                            Value::Bool(false) => "No".to_owned(),
                            Value::String(label) => match label.as_str() {
                                "allow" => "Allow".to_owned(),
                                "allow_always" => "Always".to_owned(),
                                "deny" => "Deny".to_owned(),
                                other => other.to_owned(),
                            },
                            _ => value.to_string(),
                        };
                        buttons.push((title, Action::Answer(index, value)));
                    }
                }
                form @ (Form::Text | Form::Number) => {
                    let placeholder = if matches!(form, Form::Number) {
                        "Enter a number"
                    } else {
                        "Enter an answer"
                    };
                    let draft = self.drafts.get(&question.item).filter(|s| !s.is_empty());
                    let title = draft.map_or_else(|| placeholder.into(), String::clone);
                    buttons.push((title, Action::Edit(index)));
                    buttons.push(("Send".into(), Action::Submit(index)));
                }
                Form::Desktop => {
                    label(
                        &mut draw,
                        bar,
                        "Answer on the desktop",
                        14.,
                        500,
                        ctx.muted(),
                    );
                }
            }
            let mut row = Box_::new(
                Axis::Row,
                ctx.density,
                buttons
                    .iter()
                    .map(|(_, action)| {
                        let size = if matches!(action, Action::Submit(_)) {
                            Size::Fixed(68.)
                        } else {
                            Size::Fill
                        };
                        (size, Child::default())
                    })
                    .collect(),
            );
            row.gap = 8.;
            for (bounds, (title, action)) in solve_box(&row, bar, &Metrics).into_iter().zip(buttons)
            {
                let fill = if matches!(action, Action::Edit(i) if self.focus == Some(i)) {
                    palette.focus
                } else {
                    choice
                };
                draw.rect(bounds, 8., fill);
                label(
                    &mut draw,
                    Rect::new(
                        bounds.x + 12.,
                        bounds.y + 11.,
                        (bounds.w - 24.).max(0.),
                        22.,
                    ),
                    &title,
                    15.,
                    600,
                    accent,
                );
                controls.push((bounds, action));
            }
        }
        draw.unclip();
        Frame {
            draw,
            max_scroll,
            clip,
            controls,
        }
    }
}

fn label(draw: &mut DrawList, bounds: Rect, text: &str, size: f32, weight: u16, color: Color) {
    let style = TextStyle {
        scale: TypeScale::Custom(size),
        weight,
        ..Default::default()
    };
    let row = Box_ {
        gap: 0.,
        ..Box_::new(
            Axis::Row,
            Density::Comfortable,
            vec![
                (
                    Size::Text,
                    Child {
                        text: Some((
                            text.to_owned(),
                            MeasureStyle {
                                size,
                                weight,
                                mono: style.mono,
                                italic: style.italic,
                                tracking_em: style.tracking_em,
                            },
                        )),
                        cross: None,
                    },
                ),
                (Size::Fixed(2.), Child::default()),
            ],
        )
    };
    let measured = solve_box(&row, bounds, &Metrics)[0];
    if measured.w > 0. {
        draw.text(
            Rect::new(measured.x, measured.y, measured.w + 2., measured.h),
            text,
            style,
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bbt_render::chrome::{ChromeRenderer, icons::Assets};
    use bbt_ui_model::draw::Prim;
    use std::path::PathBuf;

    const SCREEN: Rect = Rect::new(0., 0., 390., 844.);
    const SAFE: Rect = Rect::new(0., 47., 390., 763.);
    const QUESTION: &str = "Which test suite should I run?";

    fn labels(frame: &Frame) -> Vec<&str> {
        frame
            .draw
            .primitives
            .iter()
            .filter_map(|p| match p {
                Prim::Text { text, .. } => Some(text.as_ref()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn lays_out_and_paints_inbox_question() {
        let frame = Inbox::fixture().layout(SCREEN, SAFE, 1.);
        frame.draw.validate().unwrap();
        let question = frame
            .draw
            .primitives
            .iter()
            .find_map(|p| match p {
                Prim::Text {
                    origin,
                    text,
                    style,
                    max_width: Some(width),
                    ..
                } if text.as_ref() == QUESTION => Some((*origin, *style, *width)),
                _ => None,
            })
            .expect("question emitted by the kit layout");
        let (origin, style, width) = question;
        let metrics = text::measure(QUESTION, style, None).unwrap();
        assert!(metrics.advance > 180. && width >= metrics.advance);
        assert!(origin[1] >= SAFE.y && origin[1] + style.pixels() <= SAFE.bottom());

        let mut renderer = ChromeRenderer::new(Assets::default()).unwrap();
        let rgba = renderer.render_to_rgba(&frame.draw, 390, 844, 1.).unwrap();
        let mut without_question = frame.draw;
        without_question
            .primitives
            .retain(|p| !matches!(p, Prim::Text { text, .. } if text.as_ref() == QUESTION));
        let reference = renderer
            .render_to_rgba(&without_question, 390, 844, 1.)
            .unwrap();
        let changed = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.as_chunks::<4>().0)
            .enumerate()
            .filter(|(_, (painted, empty))| painted != empty)
            .map(|(i, _)| i);
        let mut glyph_pixels = 0;
        for pixel in changed {
            let x = (pixel % 390) as f32;
            let y = (pixel / 390) as f32;
            assert!(x >= origin[0] && x <= origin[0] + width + 1.);
            assert!(y >= origin[1] && y <= origin[1] + style.pixels() * 1.4 + 1.);
            glyph_pixels += 1;
        }
        assert!(
            glyph_pixels > 200,
            "no visible question glyphs: {glyph_pixels}"
        );
        let background = rgba.as_chunks::<4>().0[0];
        assert!(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .filter(|px| **px != background)
                .count()
                > 50_000
        );

        let output = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/smoke/host.png");
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        bbt_render::write_png(&output, &rgba, 390, 844).unwrap();
        println!(
            "host Inbox: {glyph_pixels} question glyph pixels at {origin:?}; {}",
            output.display()
        );
    }

    #[test]
    fn accepts_visible_choices_once_and_clips_scroll_hits() {
        let mut inbox = Inbox::fixture();
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(frame.max_scroll > 0.);
        let hit = frame
            .hit([80., frame.clip.y + 110.])
            .expect("the first answer button");
        inbox.act(hit);
        inbox.act(Action::Answer(0, json!("Full suite")));
        assert_eq!(inbox.answers["q1"], "Smoke");
        let updated = inbox.layout(SCREEN, SAFE, 1.);
        assert!(labels(&updated).contains(&"answered"));
        assert!(updated.hit([80., updated.clip.y + 110.]).is_none());
        assert!(labels(&updated).contains(&"Yes"));
        assert!(labels(&updated).contains(&"No"));
        assert!(labels(&updated).contains(&"Approve"));
        inbox.scroll = 10_000.;
        let bottom = inbox.layout(SCREEN, SAFE, 1.);
        assert!(labels(&bottom).contains(&"Answer on the desktop"));
        assert!(bottom.hit([80., bottom.clip.y - 1.]).is_none());
    }

    #[test]
    fn records_text_and_numbers_as_typed_values() {
        let mut inbox = Inbox::fixture();
        inbox.act(Action::Edit(3));
        let editing = inbox.layout(SCREEN, SAFE, 1.);
        assert!(matches!(
            editing.hit([80., editing.clip.y + 110.]),
            Some(Action::Edit(3))
        ));
        inbox.type_text("Inbox e2e!");
        inbox.backspace();
        inbox.submit();
        assert_eq!(inbox.answers["q4"], "Inbox e2e");
        inbox.act(Action::Edit(4));
        inbox.type_text("invalid");
        inbox.submit();
        assert!(!inbox.answers.contains_key("q5") && inbox.editing());
        for _ in 0.."invalid".len() {
            inbox.backspace();
        }
        inbox.type_text("-2.5");
        inbox.submit();
        assert_eq!(inbox.answers["q5"], json!(-2.5));
        assert!(!inbox.editing());
    }

    #[test]
    fn live_seats_replace_the_demo_and_steer_through_the_outbox() {
        let mut inbox = Inbox::fixture();
        inbox.receive(Incoming::Status("Connected to mini".into()));
        inbox.receive(Incoming::Questions(vec![json!({
            "seat":"01J0000000000000000000SEAT","seat_name":"atlas","swarm":"01J0000000000000000000SWRM",
            "role":"executor","generation":3,"item":"01J0000000000000000000ITEM",
            "message":"Allow cargo test?","asked_at":1,"kind":"approval","options":["allow","deny"]
        })]));
        inbox.receive(Incoming::Seats(vec![
            json!({"id":"S1","name":"atlas","role":"executor","activity":{"kind":"waiting","waiting":"permission"},"title":"tests"}),
            json!({"id":"S2","name":"relay","role":"oracle","activity":{"kind":"active"},"title":""}),
        ]));
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        let text = labels(&frame);
        for expected in [
            "Connected to mini",
            "Allow cargo test?",
            "Allow",
            "Deny",
            "needs approval",
            "working",
            "Message relay",
        ] {
            assert!(text.contains(&expected), "missing {expected}: {text:?}");
        }
        assert!(
            !text.contains(&"Which test suite should I run?"),
            "demo cards are gone"
        );

        inbox.act(Action::Answer(0, json!("allow")));
        let Some(Outgoing::Answer {
            generation, reply, ..
        }) = inbox.outbox.pop()
        else {
            panic!("answer queued")
        };
        assert_eq!((generation, reply), (3, json!("allow")));

        // Cards: the question, the swarm heading, atlas, relay.
        inbox.act(Action::Edit(3));
        inbox.type_text("  wrap up and report  ");
        inbox.submit();
        let Some(Outgoing::Steer { seat, text }) = inbox.outbox.pop() else {
            panic!("steer queued")
        };
        assert_eq!((seat.as_str(), text.as_str()), ("S2", "wrap up and report"));
        inbox.receive(Incoming::Steered {
            seat: "S2".into(),
            error: None,
        });
        assert!(labels(&inbox.layout(SCREEN, SAFE, 1.)).contains(&"sent"));
    }

    #[test]
    fn swarms_head_their_seats_and_a_harness_seat_opens() {
        let mut inbox = Inbox::fixture();
        inbox.receive(Incoming::Seats(vec![
            json!({"id":"A1","name":"vesper","role":"solo","swarm":"W1","swarm_name":"term","rich":true,"activity":{"kind":"active"},"title":"t","detail":"cargo test"}),
            json!({"id":"B1","name":"shell","role":"executor","swarm":"W2","swarm_name":"docs","activity":{"kind":"idle"},"title":""}),
            json!({"id":"A2","name":"corvin","role":"architect","swarm":"W1","swarm_name":"term","rich":true,"activity":{"kind":"idle"},"title":""}),
        ]));
        inbox.dark = false;
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        frame.draw.validate().unwrap();
        let text = labels(&frame);
        let at = |label: &str| text.iter().position(|t| *t == label).expect(label);
        assert!(at("term") < at("vesper") && at("vesper") < at("corvin"));
        assert!(at("corvin") < at("docs") && at("docs") < at("shell"));
        assert!(text.contains(&"cargo test") && text.contains(&"Message shell"));
        assert!(
            !text.contains(&"Message vesper"),
            "a harness seat opens instead"
        );
        let names: Vec<_> = inbox
            .rich_seats("A2")
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(
            names,
            ["A1", "A2"],
            "a swipe steps through the seat's own swarm"
        );
        assert!(
            inbox.rich_seats("B1").is_empty(),
            "a plain seat is not a tab"
        );

        let Some(Action::Open(index)) = frame.hit([80., frame.clip.y + 60.]) else {
            panic!("the first seat row opens")
        };
        inbox.act(Action::Open(index));
        assert_eq!(inbox.open.take().as_deref(), Some("A1"));
        // The light palette paints a light page.
        let Some(Prim::Rect { fill, .. }) = frame.draw.primitives.first() else {
            panic!("page fill")
        };
        assert_eq!(*fill, Palette::of(false).back);
    }

    #[test]
    fn usage_shows_each_tool_with_a_limit_and_the_machine() {
        let usage = json!({
            "machine": {"cpu": 32, "memory": 60, "disk": 93, "reason": null},
            "providers": {
                "grok": {"used": null, "windows": [], "reason": "Run `grok` to sign in"},
                "claude": {"used": 77, "projected": 159, "stale": false, "windows": [
                    {"label": "Weekly (Fable)", "used": 77, "projected": 159, "resets_at": 1_000_000 + 3 * 86_400 + 2 * 3_600},
                    {"label": "Weekly", "used": 45, "projected": 93, "resets_at": 1_000_000}]},
                "codex": {"used": 19, "projected": 19, "stale": true, "windows": [
                    {"label": "Weekly", "used": 19, "projected": 19, "resets_at": 1_000_000 + 600}]}
            },
            "sampled_at": 1_000_000
        });
        let lines = usage_lines(&usage, 1_000_000);
        let shown: Vec<_> = lines
            .iter()
            .map(|l| (l.name.as_str(), l.figures.as_str(), l.hot))
            .collect();
        assert_eq!(
            shown,
            [
                ("claude", "77% → 159% · 3d 2h", true),
                ("codex", "19% · 10m · stale", false),
                ("mac", "cpu 32% · mem 60% · disk 93%", true),
            ],
            "a tool with no limit window is left out; the worst window speaks for a tool"
        );
        assert_eq!(until(5 * 3_600 + 59), "5h");
        assert_eq!(until(-4), "0m");

        let mut inbox = Inbox::unpaired();
        inbox.now = 1_000_000;
        let before = inbox.layout(SCREEN, SAFE, 1.);
        assert_eq!(
            labels(&before),
            ["Not paired · scan the QR code on your Mac"],
            "an unpaired app shows what to do and nothing else"
        );
        inbox.receive(Incoming::Usage(usage));
        let text_owned = inbox.layout(SCREEN, SAFE, 1.);
        let text = labels(&text_owned);
        assert!(
            text.contains(&"claude") && text.contains(&"77% → 159% · 3d 2h"),
            "{text:?}"
        );
        assert!(text.contains(&"cpu 32% · mem 60% · disk 93%"));
    }
}
