// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-Respectful-Slop-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

use bbt_render::chrome::text;
use bbt_ui::{
    self as ui, Density, Theme,
    atoms::{Atom, AtomCtx, Hairline},
    components as c,
    modules::{seat_row::SeatRow, swarm_card::SwarmCard},
};
use bbt_ui_model::{
    Activity, WaitKind,
    usage::{UsageMetric, UsageStrip, UsageWindow},
    draw::{Color, DrawCtx, DrawList, Prim, TextStyle, TypeScale},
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
    /// The seat's process generation; a role change names the one it saw.
    #[serde(default)]
    generation: u64,
    pub(crate) name: String,
    #[serde(default)]
    role: String,
    /// The harness kind, which decides the roles the seat may take.
    #[serde(default)]
    harness: String,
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
    fn activity(&self) -> Activity {
        match self.activity.get("kind").and_then(Value::as_str) {
            Some("active") => Activity::Active,
            Some("waiting") => {
                Activity::Waiting(match self.activity.get("waiting").and_then(Value::as_str) {
                    Some("question") => WaitKind::Question,
                    Some("permission") => WaitKind::Permission,
                    _ => WaitKind::Auth,
                })
            }
            Some("errored") => Activity::Errored,
            _ => Activity::Idle,
        }
    }

    /// The seat as the desktop sidebar draws it.
    fn row(&self) -> SeatRow {
        let mut row = SeatRow::new(self.id.clone(), self.name.clone(), self.harness.clone());
        row.role = (!self.role.is_empty()).then(|| self.role.clone());
        row.title = self.title.clone();
        row.activity = self.activity();
        row.attention = matches!(row.activity, Activity::Waiting(_));
        // The second line only when it adds to the title.
        row.subtitle = self
            .detail
            .clone()
            .filter(|detail| !detail.is_empty() && *detail != self.title);
        // A row a finger can hit; the desktop's is sized for a pointer.
        row.row_height = Some(44.);
        row
    }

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

/// "Resets Fri 8:00 AM", or "Resets at 11:40 AM" on the same local day.
// Copied from bboxy450-term (https://github.com/bboxy450/bboxy450-term),
// crates/bboxy450-usage/src/lib.rs `reset_label`: that crate carries account
// credentials and HTTP, which the phone must not link.
fn reset_label(resets_at: i64, now: i64) -> String {
    fn local(t: i64) -> libc::tm {
        // SAFETY: localtime_r writes only into the zeroed tm we own.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&(t as libc::time_t), &mut tm);
            tm
        }
    }
    let (at, today) = (local(resets_at), local(now));
    let hour = match at.tm_hour % 12 {
        0 => 12,
        h => h,
    };
    let clock = format!("{hour}:{:02} {}", at.tm_min, if at.tm_hour < 12 { "AM" } else { "PM" });
    if (at.tm_year, at.tm_yday) == (today.tm_year, today.tm_yday) {
        format!("Resets at {clock}")
    } else {
        let day = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][at.tm_wday.rem_euclid(7) as usize];
        format!("Resets {day} {clock}")
    }
}

/// The Mac's usage sample in the desktop's own shape: the machine's meters, then
/// every account that reports a reading with its limit windows, worst first as the
/// Mac orders them. The desktop's popover draws it.
fn usage_strip(usage: &Value, now: i64) -> UsageStrip {
    let percent = |v: &Value| v.as_f64().map(|n| n.round().clamp(0., 255.) as u8);
    let projected = |v: &Value| v.as_f64().map(|n| n.round().clamp(0., 65_535.) as u16);
    let mut strip = UsageStrip::default();
    if let Some(machine) = usage.get("machine") {
        for (key, label) in [("cpu", "CPU"), ("memory", "MEM"), ("disk", "DISK")] {
            if let Some(p) = percent(&machine[key]) {
                strip.machine.push(UsageMetric {
                    label: label.into(),
                    percent: Some(p),
                    projected: None,
                    windows: Vec::new(),
                    stale: false,
                    reason: None,
                });
            }
        }
    }
    if let Some(providers) = usage.get("providers").and_then(Value::as_object) {
        for (name, provider) in providers {
            let Some(used) = percent(&provider["used"]) else {
                continue;
            };
            let windows = provider["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| {
                    Some(UsageWindow {
                        label: w["label"].as_str()?.to_owned(),
                        percent: percent(&w["used"])?,
                        projected: projected(&w["projected"]),
                        resets: w["resets_at"].as_i64().map(|at| reset_label(at, now)),
                    })
                })
                .collect();
            strip.providers.push(UsageMetric {
                label: name.clone(),
                percent: Some(used),
                projected: projected(&provider["projected"]),
                windows,
                stale: provider["stale"].as_bool() == Some(true),
                reason: provider["reason"].as_str().map(str::to_owned),
            });
        }
    }
    // The desktop's order.
    strip.providers.sort_by(|a, b| a.label.cmp(&b.label));
    strip
}

/// Padding around the usage breakdown inside its card.
const USAGE_PAD: [f32; 2] = [14., 12.];

/// A card is the usage block, a question, a swarm drawn as the desktop draws it, or
/// the row that starts a new swarm.
enum Card<'a> {
    /// Machine load and AI account limits: the desktop's usage breakdown, laid out
    /// at the origin for the card's inner width.
    Usage(c::Layout),
    Question(&'a Question),
    /// The desktop's swarm card, laid out at the origin for the list's width.
    Swarm {
        id: &'a str,
        name: &'a str,
        seats: Vec<&'a Seat>,
        layout: c::Layout,
    },
    /// The desktop's dashed "new swarm" row.
    NewSwarm(c::Layout),
}

impl Card<'_> {
    fn height(&self) -> f32 {
        match self {
            Card::Usage(layout) => layout.rect.h + 2. * USAGE_PAD[1],
            Card::Swarm { layout, .. } | Card::NewSwarm(layout) => layout.rect.h,
            Card::Question(_) => ROW,
        }
    }
}

/// The desktop's swarm colour.
const SWARM: &str = "#2E6BFF";

/// Every named node of a layout, outermost first.
fn named(layout: &c::Layout, out: &mut Vec<(String, Rect)>) {
    if let c::LayoutKind::Named(name) = &layout.kind {
        out.push((name.clone(), layout.rect));
    }
    for child in &layout.children {
        named(child, out);
    }
}

/// Paint a desktop layout into the phone's one draw list, moved to `at`.
fn paint_at(layout: &c::Layout, ctx: ui::Context, at: [f32; 2], draw: &mut DrawList) {
    fn flatten(paint: c::Paint, out: &mut DrawList) {
        match paint {
            c::Paint::Draw(list) | c::Paint::Underlay(list) => {
                out.primitives.extend(list.primitives);
            }
            c::Paint::Group { ops, .. } => ops.into_iter().for_each(|op| flatten(op, out)),
            // The phone has no blur behind its cards: a material is its colour.
            c::Paint::Material {
                rect,
                radii,
                color,
                clips,
                ..
            } => {
                for clip in &clips {
                    out.clip(clip.rect, clip.radii);
                }
                out.push(Prim::Rect {
                    rect,
                    radii,
                    fill: color,
                    stroke: None,
                    inner_highlight: None,
                    shadow: None,
                });
                clips.iter().for_each(|_| out.unclip());
            }
        }
    }
    let mut local = DrawList::default();
    for paint in c::paint(layout, ctx) {
        flatten(paint, &mut local);
    }
    shift_list(&local, at, draw);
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
    /// The seat a message is being written to.
    compose: Option<String>,
    /// The list's width at the last layout; swarm cards are laid out for it.
    width: std::cell::Cell<f32>,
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
    /// What this Mac can spawn; absent until it says, and then nothing can be created.
    catalog: Option<Value>,
    /// The open control sheet.
    sheet: Option<Step>,
    /// Control requests sent and not yet finished, by operation ID → label.
    ops: HashMap<String, String>,
    /// A control request running (`false`) or refused (`true`); it replaces the status line.
    notice: Option<(String, bool)>,
}

#[derive(Clone)]
pub(crate) enum Action {
    Answer(usize, Value),
    Edit(usize),
    Submit(usize),
    /// A tap on a seat: a harness seat opens, any other shows its menu.
    Seat(String),
    /// Send the message being written to a seat.
    Send,
    /// Open a sheet at this step.
    Menu(Step),
    /// Take a row of the open sheet.
    Pick(usize),
    /// Close the open sheet.
    Dismiss,
}

/// One step of a control sheet: what is being decided, and for what.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Step {
    Swarm {
        swarm: String,
        name: String,
    },
    Seat {
        seat: String,
    },
    /// A new swarm: the folder it works in.
    Folder,
    Harness {
        swarm: Option<String>,
        cwd: Option<String>,
    },
    SpawnRole {
        swarm: Option<String>,
        cwd: Option<String>,
        harness: String,
    },
    SeatRole {
        seat: String,
    },
    CloseSeat {
        seat: String,
    },
    DeleteSwarm {
        swarm: String,
        name: String,
    },
}

/// What taking a sheet row does.
enum Pick {
    Step(Step),
    /// Write a message to this seat.
    Compose(String),
    /// Send this request; the label names it while it runs and if it is refused.
    Send(String, Value),
}

/// One row of a sheet.
struct Choice {
    title: String,
    note: String,
    danger: bool,
    pick: Pick,
}

/// The last two parts of a folder path: enough to tell folders apart on a phone.
fn short_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.len() {
        0 => "/".into(),
        1 | 2 => parts.join("/"),
        n => parts[n - 2..].join("/"),
    }
}

pub(crate) struct Frame {
    pub(crate) draw: DrawList,
    pub(crate) max_scroll: f32,
    clip: Rect,
    controls: Vec<(Rect, Action)>,
    /// What a long press does, where it differs from a tap.
    holds: Vec<(Rect, Action)>,
    /// Controls above the scrolling list: the message being written.
    bar: Vec<(Rect, Action)>,
}

impl Frame {
    /// A long press: a seat's menu. Elsewhere it is a tap.
    pub(crate) fn hold(&self, point: [f32; 2]) -> Option<Action> {
        let contains = |r: Rect| {
            point[0] >= r.x && point[0] < r.right() && point[1] >= r.y && point[1] < r.bottom()
        };
        if !contains(self.clip) {
            return None;
        }
        self.holds
            .iter()
            .find(|(r, _)| contains(*r))
            .map(|(_, action)| action.clone())
            .or_else(|| self.hit(point))
    }

    pub(crate) fn hit(&self, point: [f32; 2]) -> Option<Action> {
        let contains = |r: Rect| {
            point[0] >= r.x && point[0] < r.right() && point[1] >= r.y && point[1] < r.bottom()
        };
        if let Some((_, action)) = self.bar.iter().find(|(r, _)| contains(*r)) {
            return Some(action.clone());
        }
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
impl c::Measure for Metrics {
    fn font_metrics(&self, style: &MeasureStyle) -> [f32; 2] {
        let m = text::measure(
            "Hg",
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
        .expect("native font");
        [m.ascent, m.descent]
    }
}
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
            compose: None,
            width: std::cell::Cell::new(350.),
            pending: HashMap::new(),
            answers: HashMap::new(),
            drafts: HashMap::new(),
            focus: None,
            scroll: 0.,
            dark: true,
            open: None,
            catalog: None,
            sheet: None,
            ops: HashMap::new(),
            notice: None,
        }
    }

    fn ui_ctx(&self) -> ui::Context {
        ui::Context::new(Palette::of(self.dark).theme, Density::Comfortable)
    }

    /// Usage, questions, then each swarm (in the Mac's order) as the desktop's card.
    fn cards(&self) -> impl Iterator<Item = Card<'_>> {
        let ctx = self.ui_ctx();
        let bounds = Rect::new(0., 0., self.width.get(), 0.);
        let mut swarms: Vec<&str> = Vec::new();
        for seat in &self.seats {
            if !swarms.contains(&seat.swarm.as_str()) {
                swarms.push(&seat.swarm);
            }
        }
        let can_create = self.catalog.is_some();
        let cards = swarms.into_iter().filter_map(move |swarm| {
            let seats: Vec<&Seat> = self.seats.iter().filter(|s| s.swarm == swarm).collect();
            let name = seats
                .first()
                .map(|s| s.swarm_name.as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or("Swarm");
            let rows: Vec<SeatRow> = seats.iter().map(|seat| seat.row()).collect();
            let card = SwarmCard {
                key: swarm.to_owned(),
                name: name.to_owned(),
                color: Color::hex(SWARM).0,
                extra: rows.iter().map(|row| row.element_in_swarm(ctx)).collect(),
                seats: rows,
                expanded: true,
                closed: false,
                unfocused: false,
                tabs: Vec::new(),
                body: true,
                new_seat: can_create,
                shadows: Vec::new(),
            };
            let layout = card.element(ctx).layout(bounds, ctx, &Metrics).ok()?;
            Some(Card::Swarm {
                id: swarm,
                name,
                seats,
                layout,
            })
        });
        let creator = can_create
            .then(|| {
                let mut row = c::Box::new(
                    ui::Style::new(ui::Preset::NewSwarm),
                    vec![
                        c::Element::Spacer.into(),
                        ui::modules::question_form::text("+  new swarm").into(),
                        c::Element::Spacer.into(),
                    ],
                );
                row.direction = Axis::Row;
                row.align = c::Alignment::Center;
                c::Element::Box(row).layout(bounds, ctx, &Metrics).ok()
            })
            .flatten()
            .map(Card::NewSwarm);
        let usage = self
            .usage
            .as_ref()
            .map(|usage| usage_strip(usage, self.now))
            .filter(|strip| !strip.machine.is_empty() || !strip.providers.is_empty())
            .and_then(|strip| {
                let inner = (self.width.get() - 2. * USAGE_PAD[0]).max(0.);
                ui::modules::title_bar::usage_card(&strip, inner)
                    .layout(Rect::new(0., 0., inner, 0.), ctx, &Metrics)
                    .ok()
            })
            .map(Card::Usage);
        usage
            .into_iter()
            .chain(self.questions.items.iter().map(Card::Question))
            .chain(cards)
            .chain(creator)
    }

    fn seat(&self, id: &str) -> Option<&Seat> {
        self.seats.iter().find(|s| s.id == id)
    }

    /// A harness kind's roles from the catalog, its default first.
    fn roles(&self, harness: &str) -> Vec<(String, bool)> {
        let Some(entry) = self
            .catalog
            .as_ref()
            .and_then(|c| c["harnesses"].as_array())
            .and_then(|all| all.iter().find(|h| h["kind"] == harness))
        else {
            return Vec::new();
        };
        let default = entry["default_role"].as_str().unwrap_or_default();
        let mut roles: Vec<(String, bool)> = entry["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|role| (role.to_owned(), role == default))
            .collect();
        roles.sort_by_key(|(_, default)| !default);
        roles
    }

    /// The open sheet's title and rows.
    fn sheet_rows(&self, step: &Step) -> (String, Vec<Choice>) {
        let row = |title: &str, note: &str, danger: bool, pick: Pick| Choice {
            title: title.into(),
            note: note.into(),
            danger,
            pick,
        };
        let name_of = |seat: &str| {
            self.seat(seat)
                .map_or("seat", |s| s.name.as_str())
                .to_owned()
        };
        match step {
            Step::Swarm { swarm, name } => (
                name.clone(),
                vec![
                    row(
                        "New seat",
                        "",
                        false,
                        Pick::Step(Step::Harness {
                            swarm: Some(swarm.clone()),
                            cwd: None,
                        }),
                    ),
                    row(
                        "Delete swarm",
                        "",
                        true,
                        Pick::Step(Step::DeleteSwarm {
                            swarm: swarm.clone(),
                            name: name.clone(),
                        }),
                    ),
                ],
            ),
            Step::Seat { seat } => (
                self.seat(seat)
                    .map_or_else(String::new, |s| format!("{} · {}", s.name, s.role)),
                vec![
                    row("Message", "", false, Pick::Compose(seat.clone())),
                    row(
                        "Change role",
                        "",
                        false,
                        Pick::Step(Step::SeatRole { seat: seat.clone() }),
                    ),
                    row(
                        "Close seat",
                        "",
                        true,
                        Pick::Step(Step::CloseSeat { seat: seat.clone() }),
                    ),
                ],
            ),
            Step::Folder => (
                "New swarm in".into(),
                self.catalog
                    .as_ref()
                    .and_then(|c| c["folders"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|folder| {
                        row(
                            &short_path(folder),
                            "",
                            false,
                            Pick::Step(Step::Harness {
                                swarm: None,
                                cwd: Some(folder.to_owned()),
                            }),
                        )
                    })
                    .collect(),
            ),
            Step::Harness { swarm, cwd } => (
                "Harness".into(),
                self.catalog
                    .as_ref()
                    .and_then(|c| c["harnesses"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h["kind"].as_str())
                    .map(|kind| {
                        row(
                            kind,
                            "",
                            false,
                            Pick::Step(Step::SpawnRole {
                                swarm: swarm.clone(),
                                cwd: cwd.clone(),
                                harness: kind.to_owned(),
                            }),
                        )
                    })
                    .collect(),
            ),
            Step::SpawnRole {
                swarm,
                cwd,
                harness,
            } => (
                format!("Role for the new {harness} seat"),
                self.roles(harness)
                    .into_iter()
                    .map(|(role, default)| {
                        let mut spawn = json!({"harness": harness, "role": role});
                        if let Some(swarm) = swarm {
                            spawn["swarm"] = json!(swarm);
                        }
                        if let Some(cwd) = cwd {
                            spawn["cwd"] = json!(cwd);
                        }
                        row(
                            &role,
                            if default { "default" } else { "" },
                            false,
                            Pick::Send(format!("Starting {harness}"), json!({"spawn": spawn})),
                        )
                    })
                    .collect(),
            ),
            Step::SeatRole { seat } => {
                let current = self.seat(seat);
                let rows = current
                    .map(|s| self.roles(&s.harness))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(role, _)| current.is_some_and(|s| s.role != *role))
                    .map(|(role, _)| {
                        let request = json!({"role": {
                            "seat": seat,
                            "generation": current.map_or(0, |s| s.generation),
                            "role": role,
                        }});
                        row(
                            &role,
                            "",
                            false,
                            Pick::Send(format!("Changing {} to {role}", name_of(seat)), request),
                        )
                    })
                    .collect();
                (format!("Role for {}", name_of(seat)), rows)
            }
            Step::CloseSeat { seat } => (
                format!("Close {}?", name_of(seat)),
                vec![row(
                    "Close seat",
                    "undo on the Mac",
                    true,
                    Pick::Send(
                        format!("Closing {}", name_of(seat)),
                        json!({"close": {"seat": seat}}),
                    ),
                )],
            ),
            Step::DeleteSwarm { swarm, name } => {
                let seats = self.seats.iter().filter(|s| s.swarm == *swarm).count();
                let title = match seats {
                    0 => "Delete swarm".to_owned(),
                    1 => "Close 1 seat and delete".to_owned(),
                    n => format!("Close {n} seats and delete"),
                };
                (
                    format!("Delete {name}?"),
                    vec![row(
                        &title,
                        "",
                        true,
                        Pick::Send(
                            format!("Deleting {name}"),
                            json!({"archive": {"swarm": swarm}}),
                        ),
                    )],
                )
            }
        }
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
            Card::Swarm { .. } | Card::Usage(_) | Card::NewSwarm(_) => return None,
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
            Incoming::Catalog(catalog) => self.catalog = Some(catalog),
            Incoming::Done { op_id, error } => {
                if let Some(label) = self.ops.remove(&op_id) {
                    self.notice = error.map(|error| (format!("{label}: {error}"), true));
                }
            }
            Incoming::Steered { error } => {
                self.notice = Some(match error {
                    Some(error) => (format!("Not sent: {error}"), true),
                    None => ("Sent".into(), false),
                });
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
        self.focus.is_some() || self.compose.is_some()
    }

    /// The draft being typed into: a message to a seat, or a question's answer.
    fn draft_key(&self) -> Option<String> {
        match &self.compose {
            Some(seat) => Some(format!("seat:{seat}")),
            None => self.focus.and_then(|index| self.key(index)),
        }
    }

    pub(crate) fn type_text(&mut self, text: &str) {
        let Some(key) = self.draft_key() else {
            return;
        };
        let draft = self.drafts.entry(key).or_default();
        draft.extend(text.chars().filter(|ch| !ch.is_control()));
    }

    pub(crate) fn backspace(&mut self) {
        if let Some(key) = self.draft_key() {
            self.drafts.entry(key).or_default().pop();
        }
    }

    pub(crate) fn submit(&mut self) {
        if self.compose.is_some() {
            self.act(Action::Send);
        } else if let Some(index) = self.focus {
            self.act(Action::Submit(index));
        }
    }

    pub(crate) fn act(&mut self, action: Action) {
        let index = match &action {
            Action::Answer(index, _) | Action::Edit(index) | Action::Submit(index) => *index,
            Action::Seat(id) => {
                self.compose = None;
                self.focus = None;
                if self.seat(id).is_some_and(|seat| seat.rich) {
                    self.open = Some(id.clone());
                } else {
                    self.sheet = Some(Step::Seat { seat: id.clone() });
                }
                return;
            }
            Action::Send => {
                let Some(seat) = self.compose.take() else {
                    return;
                };
                let text = self
                    .drafts
                    .remove(&format!("seat:{seat}"))
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                if !text.is_empty() {
                    self.notice = Some(("Sending…".into(), false));
                    self.outbox.push(Outgoing::Steer { seat, text });
                }
                return;
            }
            Action::Menu(step) => {
                self.sheet = Some(step.clone());
                self.focus = None;
                self.compose = None;
                return;
            }
            Action::Dismiss => {
                self.sheet = None;
                return;
            }
            Action::Pick(row) => {
                let Some(step) = self.sheet.take() else {
                    return;
                };
                let Some(choice) = self.sheet_rows(&step).1.into_iter().nth(*row) else {
                    return;
                };
                match choice.pick {
                    Pick::Step(next) => self.sheet = Some(next),
                    Pick::Compose(seat) => self.compose = Some(seat),
                    Pick::Send(label, mut request) => {
                        let op_id = op_id();
                        if let Some(body) =
                            request.as_object_mut().and_then(|o| o.values_mut().next())
                        {
                            body["op_id"] = json!(op_id);
                        }
                        self.outbox.push(Outgoing::Control(request));
                        self.notice = Some((format!("{label}…"), false));
                        self.ops.insert(op_id, label);
                    }
                }
                return;
            }
        };
        let Some(key) = self.key(index) else { return };
        if let Action::Edit(_) = action {
            self.focus = Some(index);
            // Leave room to move the field above the system keyboard.
            self.scroll = self.top(index);
            return;
        }
        let draft = self.drafts.get(&key).cloned().unwrap_or_default();
        let question = match self.card(index) {
            Some(Card::Question(question)) => question,
            Some(Card::Swarm { .. } | Card::Usage(_) | Card::NewSwarm(_)) | None => return,
        };
        if self.answers.contains_key(&question.item) {
            return;
        }
        let answer = match action {
            Action::Answer(_, value) => value,
            Action::Edit(_)
            | Action::Seat(_)
            | Action::Send
            | Action::Menu(_)
            | Action::Pick(_)
            | Action::Dismiss => return,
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
        let danger = Color::hex(if self.dark { "#ff8a80" } else { "#c0392b" });
        let (head, head_color) = match &self.notice {
            Some((text, true)) => (text.as_str(), danger),
            Some((text, false)) => (text.as_str(), accent),
            None => (self.status.as_str(), ctx.muted()),
        };
        label(
            &mut draw,
            Rect::new(x + 2., head_y, width, 20.),
            head,
            14.,
            650,
            head_color,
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
        let mut y = rule.y + 10.;
        self.width.set(width);
        let ui_ctx = self.ui_ctx();
        let mut controls = Vec::new();
        let mut holds = Vec::new();
        let mut above = Vec::new();
        // A message to a seat is written at the top, clear of the keyboard.
        if let Some(seat) = &self.compose {
            let bar = Rect::new(x, y, width, CONTROL);
            let send = Rect::new(bar.right() - 68., bar.y, 68., bar.h);
            let input = Rect::new(bar.x, bar.y, (bar.w - 76.).max(0.), bar.h);
            let draft = self
                .drafts
                .get(&format!("seat:{seat}"))
                .filter(|draft| !draft.is_empty());
            let name = self.seat(seat).map_or("seat", |s| s.name.as_str());
            let field = draft.cloned().unwrap_or_else(|| format!("Message {name}"));
            for (bounds, title, fill) in [
                (input, field.as_str(), palette.focus),
                (send, "Send", choice),
            ] {
                draw.rect(bounds, 8., fill);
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
            }
            above.push((send, Action::Send));
            y += CONTROL + GAP;
        }
        let clip = Rect::new(x, y, width, (safe.bottom() - y - 8.).max(0.));
        let total: f32 = self.cards().map(|c| c.height() + GAP).sum();
        let max_scroll = (total - GAP - clip.h).max(self.focus.map_or(0., |index| self.top(index)));
        let scroll = self.scroll.clamp(0., max_scroll);
        if clip.w <= 0. || clip.h <= 0. {
            return Frame {
                draw,
                max_scroll,
                clip,
                controls,
                holds,
                bar: above,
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
            if let Card::NewSwarm(layout) = &card {
                paint_at(layout, ui_ctx, [x, top], &mut draw);
                controls.push((Rect::new(x, top, width, height), Action::Menu(Step::Folder)));
                continue;
            }
            if let Card::Swarm {
                id,
                name,
                seats,
                layout,
            } = &card
            {
                paint_at(layout, ui_ctx, [x, top], &mut draw);
                let mut nodes = Vec::new();
                named(layout, &mut nodes);
                let placed = |r: Rect| Rect::new(x, top + r.y, width, r.h);
                // Each seat row is everything named under its slot in the card body.
                for (slot, seat) in seats.iter().enumerate() {
                    let prefix = format!("body/extra{slot}/");
                    let rows = nodes.iter().filter(|(key, _)| key.starts_with(&prefix));
                    let Some((first, last)) =
                        rows.fold(None, |span: Option<(f32, f32)>, (_, r)| {
                            Some(span.map_or((r.y, r.bottom()), |(a, b)| {
                                (a.min(r.y), b.max(r.bottom()))
                            }))
                        })
                    else {
                        continue;
                    };
                    let bounds = Rect::new(x, top + first, width, last - first);
                    controls.push((bounds, Action::Seat(seat.id.clone())));
                    if self.catalog.is_some() {
                        holds.push((
                            bounds,
                            Action::Menu(Step::Seat {
                                seat: seat.id.clone(),
                            }),
                        ));
                    }
                }
                if self.catalog.is_some() {
                    for (key, r) in &nodes {
                        let action = match key.as_str() {
                            "head" => Action::Menu(Step::Swarm {
                                swarm: (*id).to_owned(),
                                name: (*name).to_owned(),
                            }),
                            "body/newseat" => Action::Menu(Step::Harness {
                                swarm: Some((*id).to_owned()),
                                cwd: None,
                            }),
                            _ => continue,
                        };
                        controls.push((placed(*r), action));
                    }
                }
                continue;
            }
            draw.rect(Rect::new(x, top, width, height), 12., surface);
            let inner = Rect::new(x + 14., top + 10., (width - 28.).max(0.), height - 20.);
            let question = match card {
                Card::Question(question) => question,
                Card::Swarm { .. } | Card::NewSwarm(_) => continue,
                Card::Usage(layout) => {
                    paint_at(&layout, ui_ctx, [x + USAGE_PAD[0], top + USAGE_PAD[1]], &mut draw);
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
        let Some(step) = &self.sheet else {
            return Frame {
                draw,
                max_scroll,
                clip,
                controls,
                holds,
                bar: above,
            };
        };
        // A sheet takes every tap: its rows, then anywhere else closes it.
        let (title, rows) = self.sheet_rows(step);
        const LINE: f32 = 50.;
        draw.rect(screen, 0., Color([0., 0., 0., 0.55]));
        let body = 44. + LINE * (rows.len() + 1) as f32 + 10.;
        let panel = Rect::new(
            safe.x + 8.,
            (safe.bottom() - body - 8.).max(safe.y),
            (safe.w - 16.).max(0.),
            body,
        );
        draw.rect(panel, 16., surface);
        label(
            &mut draw,
            Rect::new(panel.x + 18., panel.y + 15., panel.w - 36., 20.),
            &title,
            13.,
            700,
            ctx.muted(),
        );
        let mut controls = Vec::new();
        let (holds, above) = (Vec::new(), Vec::new());
        let mut y = panel.y + 44.;
        let cancel = Choice {
            title: "Cancel".into(),
            note: String::new(),
            danger: false,
            pick: Pick::Step(step.clone()),
        };
        let count = rows.len();
        for (index, choice) in rows.into_iter().chain(std::iter::once(cancel)).enumerate() {
            let bounds = Rect::new(panel.x, y, panel.w, LINE);
            draw.rect(
                Rect::new(panel.x + 18., y, panel.w - 36., 1.),
                0.,
                choice_line(self.dark),
            );
            let last = index == count;
            label(
                &mut draw,
                Rect::new(panel.x + 18., y + 14., panel.w - 36., 22.),
                &choice.title,
                17.,
                if last { 500 } else { 600 },
                if choice.danger {
                    danger
                } else if last {
                    ctx.muted()
                } else {
                    accent
                },
            );
            if !choice.note.is_empty() {
                let wide = choice.note.chars().count() as f32 * 7.4;
                label(
                    &mut draw,
                    Rect::new(panel.right() - 18. - wide, y + 17., wide, 18.),
                    &choice.note,
                    13.,
                    500,
                    ctx.muted(),
                );
            }
            controls.push((
                bounds,
                if last {
                    Action::Dismiss
                } else {
                    Action::Pick(index)
                },
            ));
            y += LINE;
        }
        controls.push((screen, Action::Dismiss));
        Frame {
            draw,
            max_scroll,
            clip: screen,
            controls,
            holds,
            bar: above,
        }
    }
}

/// The hairline between sheet rows.
fn choice_line(dark: bool) -> Color {
    Color::hex(if dark { "#26303f" } else { "#e3e6ec" })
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

fn shift_rect(r: &mut Rect, at: [f32; 2]) {
    r.x += at[0];
    r.y += at[1];
}

// Adapted from bboxy450-term (`shift_list` in the harness seat host), https://github.com/bboxy450/bboxy450-term.
/// Move a frame's primitives to where the app places the view.
pub(crate) fn shift_list(list: &DrawList, at: [f32; 2], into: &mut DrawList) {
    fn shift(p: &mut Prim, at: [f32; 2]) {
        match p {
            Prim::Path { origin, .. } | Prim::PathShadow { origin, .. } => {
                origin[0] += at[0];
                origin[1] += at[1];
            }
            Prim::Text {
                origin, baseline, ..
            }
            | Prim::TextShadow {
                origin, baseline, ..
            } => {
                origin[0] += at[0];
                origin[1] += at[1];
                if let Some(y) = baseline {
                    *y += at[1];
                }
            }
            Prim::Rect { rect, .. }
            | Prim::Gloss { rect, .. }
            | Prim::Icon { rect, .. }
            | Prim::Image { rect, .. }
            | Prim::Clip { rect, .. } => shift_rect(rect, at),
            Prim::Hairline { from, to, .. } => {
                for p in [from, to] {
                    p[0] += at[0];
                    p[1] += at[1];
                }
            }
            Prim::Group {
                primitives, mask, ..
            } => {
                for p in primitives {
                    shift(p, at);
                }
                if let Some(mask) = mask {
                    *mask = mask.translated(at);
                }
            }
            Prim::Unclip => {}
        }
    }
    for p in &list.primitives {
        let mut p = p.clone();
        shift(&mut p, at);
        into.primitives.push(p);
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

    /// The centre of the first control that does `want`.
    fn centre(frame: &Frame, want: impl Fn(&Action) -> bool) -> [f32; 2] {
        let (r, _) = frame
            .controls
            .iter()
            .find(|(_, action)| want(action))
            .expect("the control is on screen");
        [r.x + r.w / 2., r.y + r.h / 2.]
    }

    #[test]
    fn swarms_are_the_desktop_cards_and_a_harness_seat_opens() {
        let mut inbox = Inbox::unpaired();
        inbox.receive(Incoming::Seats(vec![
            json!({"id":"A1","name":"vesper","role":"solo","harness":"bboxy450-harness","swarm":"W1","swarm_name":"term","rich":true,"activity":{"kind":"active"},"title":"t","detail":"cargo test"}),
            json!({"id":"B1","name":"shell","role":"executor","harness":"zsh","swarm":"W2","swarm_name":"docs","activity":{"kind":"idle"},"title":""}),
            json!({"id":"A2","name":"corvin","role":"architect","harness":"bboxy450-harness","swarm":"W1","swarm_name":"term","rich":true,"activity":{"kind":"waiting","waiting":"question"},"title":""}),
        ]));
        inbox.dark = false;
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        frame.draw.validate().unwrap();
        let text = labels(&frame);
        let at = |label: &str| text.iter().position(|t| *t == label).expect(label);
        // The desktop card sets swarm names and roles in capitals.
        assert!(at("TERM") < at("vesper") && at("vesper") < at("corvin"));
        assert!(at("corvin") < at("DOCS") && at("DOCS") < at("shell"));
        assert!(text.contains(&"SOLO") && text.contains(&"ARCHITECT"));
        // Two cards, each one desktop swarm card as wide as the list.
        let cards: Vec<_> = inbox
            .cards()
            .filter_map(|card| match card {
                Card::Swarm { layout, seats, .. } => Some((layout.rect.w, seats.len())),
                _ => None,
            })
            .collect();
        assert_eq!(cards, [(frame.clip.w, 2), (frame.clip.w, 1)]);
        // A row is tall enough for a finger.
        let (row, _) = frame
            .controls
            .iter()
            .find(|(_, a)| matches!(a, Action::Seat(id) if id == "A1"))
            .unwrap();
        assert_eq!(row.h, 44.);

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

        // A harness seat opens; a plain seat shows its menu.
        let tap = centre(&frame, |a| matches!(a, Action::Seat(id) if id == "A1"));
        let Some(action) = frame.hit(tap) else {
            panic!("a seat row is hit")
        };
        inbox.act(action);
        assert_eq!(inbox.open.take().as_deref(), Some("A1"));
        let tap = centre(&frame, |a| matches!(a, Action::Seat(id) if id == "B1"));
        inbox.act(frame.hit(tap).unwrap());
        assert_eq!(inbox.open, None);
        assert_eq!(inbox.sheet, Some(Step::Seat { seat: "B1".into() }));
        // The light palette paints a light page.
        let Some(Prim::Rect { fill, .. }) = frame.draw.primitives.first() else {
            panic!("page fill")
        };
        assert_eq!(*fill, Palette::of(false).back);
    }

    #[test]
    fn a_message_to_a_seat_is_written_at_the_top_and_sent_through_the_outbox() {
        let mut inbox = control_inbox();
        inbox.act(Action::Menu(Step::Seat { seat: "A2".into() }));
        assert!(pick(&mut inbox, "Message").is_none());
        assert!(inbox.editing() && inbox.sheet.is_none());
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(labels(&frame).contains(&"Message corvin"));
        inbox.type_text("stop and summarise");
        inbox.type_text("!");
        inbox.backspace();
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        frame.draw.validate().unwrap();
        assert!(labels(&frame).contains(&"stop and summarise"));
        let (send, _) = frame.bar.first().expect("a send button");
        inbox.act(frame.hit([send.x + 4., send.y + 4.]).unwrap());
        assert!(matches!(
            inbox.outbox.pop(),
            Some(Outgoing::Steer { seat, text }) if seat == "A2" && text == "stop and summarise"
        ));
        assert!(!inbox.editing());
        inbox.receive(Incoming::Steered { error: None });
        assert!(labels(&inbox.layout(SCREEN, SAFE, 1.)).contains(&"Sent"));
        inbox.receive(Incoming::Steered {
            error: Some("closed".into()),
        });
        assert!(labels(&inbox.layout(SCREEN, SAFE, 1.)).contains(&"Not sent: closed"));
        // An empty message sends nothing; the return key sends like the button.
        inbox.act(Action::Menu(Step::Seat { seat: "A2".into() }));
        pick(&mut inbox, "Message");
        inbox.submit();
        assert!(inbox.outbox.is_empty() && !inbox.editing());
    }

    fn control_inbox() -> Inbox {
        let mut inbox = Inbox::unpaired();
        inbox.receive(Incoming::Seats(vec![
            json!({"id":"A1","generation":4,"name":"vesper","role":"solo","harness":"bboxy450-harness","swarm":"W1","swarm_name":"term","rich":true,"activity":{"kind":"active"}}),
            json!({"id":"A2","generation":1,"name":"corvin","role":"oracle","harness":"claude","swarm":"W1","swarm_name":"term","activity":{"kind":"idle"}}),
        ]));
        inbox
    }

    const CATALOG: &str = r#"{"harnesses":[
        {"kind":"bboxy450-harness","default_role":"solo","roles":["oracle","executor","solo"]},
        {"kind":"claude","default_role":"oracle","roles":["oracle","architect"]}],
        "folders":["/Users/me/mydev/bboxy450-term","/Users/me"]}"#;

    /// Take the sheet row with this title and return what the link was asked to send.
    fn pick(inbox: &mut Inbox, title: &str) -> Option<Value> {
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        frame.draw.validate().unwrap();
        let step = inbox.sheet.clone().expect("a sheet is open");
        let row = inbox
            .sheet_rows(&step)
            .1
            .iter()
            .position(|c| c.title == title)
            .unwrap_or_else(|| panic!("no row {title}"));
        assert!(labels(&frame).contains(&title), "{title} is drawn");
        inbox.act(Action::Pick(row));
        match inbox.outbox.pop() {
            Some(Outgoing::Control(request)) => Some(request),
            _ => None,
        }
    }

    #[test]
    fn nothing_can_be_created_until_the_mac_says_what_it_offers() {
        let mut inbox = control_inbox();
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(
            frame.holds.is_empty()
                && !frame
                    .controls
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Menu(_))),
            "no menus before the catalog"
        );
        inbox.receive(Incoming::Catalog(serde_json::from_str(CATALOG).unwrap()));
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        frame.draw.validate().unwrap();
        // A long press on a seat is its menu; a tap still opens it.
        let row = centre(&frame, |a| matches!(a, Action::Seat(id) if id == "A1"));
        assert!(matches!(
            frame.hold(row),
            Some(Action::Menu(Step::Seat { seat })) if seat == "A1"
        ));
        assert!(matches!(frame.hit(row), Some(Action::Seat(id)) if id == "A1"));
        // The card's head is the swarm's menu, its last row a new seat, and the
        // dashed row under the cards a new swarm.
        let head = centre(&frame, |a| matches!(a, Action::Menu(Step::Swarm { .. })));
        assert!(matches!(
            frame.hit(head),
            Some(Action::Menu(Step::Swarm { swarm, name })) if swarm == "W1" && name == "term"
        ));
        let seat = centre(&frame, |a| matches!(a, Action::Menu(Step::Harness { .. })));
        assert!(matches!(
            frame.hold(seat),
            Some(Action::Menu(Step::Harness { swarm: Some(swarm), cwd: None })) if swarm == "W1"
        ));
        let swarm = centre(&frame, |a| matches!(a, Action::Menu(Step::Folder)));
        assert!(matches!(frame.hit(swarm), Some(Action::Menu(Step::Folder))));
    }

    #[test]
    fn a_new_swarm_asks_folder_harness_and_role_then_spawns_without_a_swarm() {
        let mut inbox = control_inbox();
        inbox.receive(Incoming::Catalog(serde_json::from_str(CATALOG).unwrap()));
        inbox.act(Action::Menu(Step::Folder));
        assert!(pick(&mut inbox, "mydev/bboxy450-term").is_none());
        assert!(pick(&mut inbox, "bboxy450-harness").is_none());
        // The default role leads and says so.
        let step = inbox.sheet.clone().unwrap();
        let rows = inbox.sheet_rows(&step).1;
        assert_eq!(
            (rows[0].title.as_str(), rows[0].note.as_str()),
            ("solo", "default")
        );
        let request = pick(&mut inbox, "solo").expect("a spawn is sent");
        let spawn = &request["spawn"];
        assert_eq!(spawn["harness"], "bboxy450-harness");
        assert_eq!(spawn["role"], "solo");
        assert_eq!(spawn["cwd"], "/Users/me/mydev/bboxy450-term");
        assert!(spawn.get("swarm").is_none(), "no swarm: the Mac starts one");
        let op = spawn["op_id"].as_str().unwrap().to_owned();
        assert_eq!(op.len(), 26);
        assert!(inbox.sheet.is_none());

        // The request shows while it runs; a refusal stays, in the Mac's words.
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(labels(&frame).contains(&"Starting bboxy450-harness…"));
        inbox.receive(Incoming::Done {
            op_id: op,
            error: Some("no folder".into()),
        });
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(labels(&frame).contains(&"Starting bboxy450-harness: no folder"));
    }

    #[test]
    fn a_swarm_menu_adds_a_seat_or_deletes_the_swarm() {
        let mut inbox = control_inbox();
        inbox.receive(Incoming::Catalog(serde_json::from_str(CATALOG).unwrap()));
        let swarm = Step::Swarm {
            swarm: "W1".into(),
            name: "term".into(),
        };
        inbox.act(Action::Menu(swarm.clone()));
        assert!(pick(&mut inbox, "New seat").is_none());
        assert!(pick(&mut inbox, "claude").is_none());
        let request = pick(&mut inbox, "architect").unwrap();
        assert_eq!(request["spawn"]["swarm"], "W1");
        assert!(
            request["spawn"].get("cwd").is_none(),
            "the swarm's own folder"
        );
        let op = request["spawn"]["op_id"].as_str().unwrap().to_owned();
        inbox.receive(Incoming::Done {
            op_id: op,
            error: None,
        });
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(
            labels(&frame).contains(&"Not paired · scan the QR code on your Mac"),
            "the status line returns"
        );

        inbox.act(Action::Menu(swarm));
        assert!(
            pick(&mut inbox, "Delete swarm").is_none(),
            "deleting asks first"
        );
        let request = pick(&mut inbox, "Close 2 seats and delete").unwrap();
        assert_eq!(request["archive"]["swarm"], "W1");
    }

    #[test]
    fn a_seat_menu_changes_its_role_or_closes_it_and_cancel_sends_nothing() {
        let mut inbox = control_inbox();
        inbox.receive(Incoming::Catalog(serde_json::from_str(CATALOG).unwrap()));
        let seat = Step::Seat { seat: "A1".into() };
        inbox.act(Action::Menu(seat.clone()));
        assert!(pick(&mut inbox, "Change role").is_none());
        let step = inbox.sheet.clone().unwrap();
        let roles: Vec<_> = inbox
            .sheet_rows(&step)
            .1
            .into_iter()
            .map(|c| c.title)
            .collect();
        assert_eq!(
            roles,
            ["oracle", "executor"],
            "every role but the one it has"
        );
        let request = pick(&mut inbox, "executor").unwrap();
        assert_eq!(request["role"]["seat"], "A1");
        assert_eq!(request["role"]["generation"], 4);
        assert_eq!(request["role"]["role"], "executor");

        inbox.act(Action::Menu(seat.clone()));
        assert!(
            pick(&mut inbox, "Close seat").is_none(),
            "closing asks first"
        );
        // A tap outside the rows, or on Cancel, closes the sheet and sends nothing.
        let frame = inbox.layout(SCREEN, SAFE, 1.);
        assert!(matches!(
            frame.hit([10., SAFE.y + 4.]),
            Some(Action::Dismiss)
        ));
        inbox.act(Action::Dismiss);
        assert!(inbox.sheet.is_none() && inbox.outbox.is_empty());

        inbox.act(Action::Menu(Step::CloseSeat { seat: "A1".into() }));
        let request = pick(&mut inbox, "Close seat").unwrap();
        assert_eq!(request["close"]["seat"], "A1");
        assert!(request["close"]["op_id"].is_string());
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
        let strip = usage_strip(&usage, 1_000_000);
        let machine: Vec<_> = strip.machine.iter().map(|m| (m.label.as_str(), m.percent)).collect();
        assert_eq!(machine, [("CPU", Some(32)), ("MEM", Some(60)), ("DISK", Some(93))]);
        let accounts: Vec<_> = strip
            .providers
            .iter()
            .map(|p| (p.label.as_str(), p.percent, p.windows.len(), p.pace_hot()))
            .collect();
        assert_eq!(
            accounts,
            [("claude", Some(77), 2, true), ("codex", Some(19), 1, false)],
            "an account with no reading is left out; every window of the others is kept"
        );
        assert!(strip.providers[0].windows[0].resets.as_deref().is_some_and(|r| r.starts_with("Resets ")));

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
        for want in ["CPU", "93%", "Claude", "Weekly (Fable)", "77% Used", "At this pace, limit before reset", "Codex"] {
            assert!(text.contains(&want), "{want}: {text:?}");
        }
        assert!(!text.iter().any(|t| t.contains("Click to refresh")), "nothing to click on the phone");
    }
}
