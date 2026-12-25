// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

use bbt_render::chrome::text;
use bbt_ui::{
    self as ui, Density, Theme,
    components as c,
    modules::{
        accordion::Accordion,
        composer,
        seat_row::{SeatRow, TaskRow, named as name_node},
        stream_dock::{Author, Entry, Message, StreamDock, WorkItem},
        swarm_card::SwarmCard,
    },
};
use bbt_ui_model::{
    Activity, WaitKind,
    usage::{UsageMetric, UsageStrip, UsageWindow},
    draw::{Color, DrawCtx, DrawList, Prim, TextStyle, TypeScale},
    layout::{Axis, Box_, Child, Rect, Size, TextMeasure, TextStyle as MeasureStyle, solve_box},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[path = "mirror.rs"]
mod mirror;
use crate::link::{Incoming, Outgoing, op_id};
use mirror::{Mirror, Route};

#[derive(Deserialize)]
struct Questions {
    items: Vec<Question>,
}

/// A harness question or approval, in the Mac's `InboxQuestion` shape.
#[derive(Deserialize)]
struct Question {
    #[serde(skip)]
    remote: Option<String>,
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
    fn key(&self) -> &str {
        self.remote.as_deref().unwrap_or(&self.item)
    }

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
    pub(crate) swarm: String,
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
    /// The titles of the tasks assigned to the seat, first assigned first.
    #[serde(default)]
    tasks: Vec<String>,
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

    pub(crate) fn is_idle(&self) -> bool {
        matches!(self.activity(), Activity::Idle)
    }

    /// The seat as the desktop sidebar draws it.
    fn row(&self) -> SeatRow {
        let mut row = SeatRow::new(self.id.clone(), self.name.clone(), self.harness.clone());
        row.role = (!self.role.is_empty()).then(|| self.role.clone());
        row.title = self.title.clone();
        row.activity = self.activity();
        row.attention = matches!(row.activity, Activity::Waiting(_));
        // The second line is what the seat is working on: its task, and how many more
        // it holds. Without a task, the detail, only when it adds to the title.
        row.subtitle = match self.tasks.as_slice() {
            [] => self
                .detail
                .clone()
                .filter(|detail| !detail.is_empty() && *detail != self.title),
            [only] => Some(only.clone()),
            [first, more @ ..] => Some(format!("{first} +{}", more.len())),
        };
        // A row a finger can hit; the desktop's is sized for a pointer.
        row.row_height = Some(44.);
        row
    }

    /// The colour of what the seat is doing, for the dot in the seat screen's bar.
    #[cfg(any(target_os = "ios", target_os = "android"))]
    pub(crate) fn tone(&self, dark: bool) -> Color {
        let tone =
            |on_dark: &str, on_light: &str| Color::hex(if dark { on_dark } else { on_light });
        match self.activity.get("kind").and_then(Value::as_str) {
            Some("active") => tone("#8fbaff", "#1f5fbf"),
            Some("waiting") => tone("#f2c66d", "#8a5a00"),
            Some("errored") => tone("#ff8a80", "#c0392b"),
            _ => tone("#7d8899", "#6b7482"),
        }
    }
}

fn local(t: i64) -> libc::tm {
    // SAFETY: localtime_r writes only into the zeroed tm we own.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&(t as libc::time_t), &mut tm);
        tm
    }
}

/// A message's local `HH:MM`, as the desktop's Chat shows it.
fn clock(ms: u64) -> String {
    let at = local((ms / 1000) as i64);
    format!("{:02}:{:02}", at.tm_hour, at.tm_min)
}

/// A chat message as the phone shows it: its first four lines and at most 280
/// characters, then "…". The phone is for a glance; the Mac keeps the full text.
fn glance(text: &str) -> String {
    const LINES: usize = 4;
    const CHARS: usize = 280;
    let text = text.trim();
    let mut out: String = text.lines().take(LINES).collect::<Vec<_>>().join("\n");
    if out.chars().count() > CHARS {
        out = out.chars().take(CHARS).collect::<String>().trim_end().to_owned();
    }
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// "Resets Fri 8:00 AM", or "Resets at 11:40 AM" on the same local day.
// Copied from bboxy450-term (https://github.com/bboxy450/bboxy450-term),
// crates/bboxy450-usage/src/lib.rs `reset_label`: that crate carries account
// credentials and HTTP, which the phone must not link.
fn reset_label(resets_at: i64, now: i64) -> String {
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

/// A live swarm on the Mac: its name and the folder its seats start in.
#[derive(Deserialize)]
struct Swarm {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

/// The active swarm's tasks and recent chat, as the Mac's `board` sends them.
#[derive(Deserialize, Default)]
struct Board {
    swarm: String,
    #[serde(default)]
    tasks: Vec<Value>,
    #[serde(default)]
    messages: Vec<Value>,
    #[serde(default)]
    notes: Vec<String>,
}

/// Where the message being written goes.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Compose {
    Seat(String),
    /// Every open seat of the swarm.
    Swarm(String),
    RenameSwarm(String),
}

impl Compose {
    fn key(&self) -> String {
        match self {
            Compose::Seat(id) => format!("seat:{id}"),
            Compose::Swarm(id) => format!("swarm:{id}"),
            Compose::RenameSwarm(id) => format!("rename:{id}"),
        }
    }
}

/// Another paired Mac, as the list shows it under the open one.
pub(crate) struct Peer {
    pub(crate) name: String,
    pub(crate) online: bool,
    pub(crate) seats: usize,
    pub(crate) usage: Option<Value>,
}

/// Which parked Mac to open in place of the open one: the first reachable Mac,
/// once the open one has failed to answer and the person did not pick it. One
/// Mac out of reach never leaves the phone without the others' seats and tasks.
pub(crate) fn reachable_instead(
    open_unreachable: bool,
    chosen: bool,
    parked_online: impl IntoIterator<Item = bool>,
) -> Option<usize> {
    if !open_unreachable || chosen {
        return None;
    }
    parked_online.into_iter().position(|online| online)
}

/// The band colour of a machine card: the desktop's Hosts section.
const MACHINE: &str = bbt_ui_model::TOKENS.color.section.hosts;

/// A card is the usage block, a question, a swarm drawn as the desktop draws it, or
/// the row that starts a new swarm.
enum Card<'a> {
    /// A paired Mac in the desktop's card: its name and seat count on the band and
    /// its usage breakdown inside. `peer` is its place among the other Macs; `None`
    /// is the open one, whose swarms follow.
    Machine {
        peer: Option<usize>,
        layout: Rc<c::Layout>,
    },
    Question(&'a Question),
    /// The desktop's swarm card, laid out at the origin for the list's width.
    Swarm {
        id: &'a str,
        name: &'a str,
        seats: Vec<&'a Seat>,
        layout: c::Layout,
    },
    /// A single action using the desktop’s dashed row.
    Button(c::Layout, Action),
    /// The desktop's Tasks (`chat` false) or Chat panel for the active swarm.
    Panel { chat: bool, layout: Rc<c::Layout> },
}

impl Card<'_> {
    fn height(&self) -> f32 {
        match self {
            Card::Swarm { layout, .. } | Card::Button(layout, _) => layout.rect.h,
            Card::Machine { layout, .. } | Card::Panel { layout, .. } => layout.rect.h,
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

// StreamDock lays out its entries as direct children of a column. Preserve the
// panel's chrome and its measured height, and keep a neighbor on each edge for
// row decorations that extend beyond the row's bounds.
fn panel_view(node: &c::Layout, top: f32, bottom: f32) -> c::Layout {
    let children = if matches!(&node.kind, c::LayoutKind::Named(key) if key == "dock/rows") {
        node.children
            .iter()
            .map(|column| {
                let rows = &column.children;
                let start = rows
                    .partition_point(|row| row.rect.bottom() <= top)
                    .saturating_sub(1);
                let end = (rows.partition_point(|row| row.rect.y < bottom) + 1).min(rows.len());
                c::Layout {
                    rect: column.rect,
                    baseline: column.baseline,
                    kind: column.kind.clone(),
                    children: rows[start..end].to_vec(),
                }
            })
            .collect()
    } else {
        node.children
            .iter()
            .map(|child| panel_view(child, top, bottom))
            .collect()
    };
    c::Layout {
        rect: node.rect,
        baseline: node.baseline,
        kind: node.kind.clone(),
        children,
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

#[derive(PartialEq)]
struct MachineLayoutKey {
    width: f32,
    dark: bool,
    online: bool,
    seats: usize,
    year: i32,
    day: i32,
    utc_offset: libc::c_long,
}

struct PanelLayout {
    swarm: String,
    name: String,
    width: f32,
    dark: bool,
    open: bool,
    layout: Rc<c::Layout>,
}

pub(crate) struct Inbox {
    writer: Option<std::sync::mpsc::Sender<Outgoing>>,
    mirror: Mirror,
    pub(crate) view_only: bool,
    questions: Questions,
    seats: Vec<Seat>,
    /// The Mac's live swarms; absent from a Mac that does not send them, and then
    /// the seats name their swarms.
    swarms: Option<Vec<Swarm>>,
    usage: Option<Value>,
    machine_layout: RefCell<Option<(MachineLayoutKey, Rc<c::Layout>)>>,
    /// This Mac's name; empty until one is paired.
    pub(crate) machine: String,
    /// The other paired Macs; the app sets them before layout.
    pub(crate) peers: Vec<Peer>,
    /// A peer the operator tapped; the app takes it and opens that Mac.
    pub(crate) switch: Option<usize>,
    /// A Mac to forget (`None` inside is this one); the app takes it.
    pub(crate) forget: Option<Option<usize>>,
    /// Seconds since the epoch, for reset countdowns; the app sets it before layout.
    pub(crate) now: i64,
    /// The connection line under the title.
    status: String,
    /// The test fixture's cards are showing; the first live message clears them.
    demo: bool,
    /// What the link must send; the app drains it after every action.
    pub(crate) outbox: Vec<Outgoing>,
    /// Where the message being written goes.
    compose: Option<Compose>,
    /// The swarm a tap on its name made active; Tasks and Chat show it.
    active: Option<String>,
    board: Option<Board>,
    /// Tasks and Chat open or folded, in that order.
    panels: [bool; 2],
    panel_layouts: [RefCell<Option<PanelLayout>>; 2],
    /// The list's width at the last layout; swarm cards are laid out for it.
    width: std::cell::Cell<f32>,
    metrics: Metrics,
    /// Answers sent but not yet acknowledged, by operation ID → item.
    pending: HashMap<String, String>,
    answers: HashMap<String, Value>,
    drafts: HashMap<String, String>,
    focus: Option<usize>,
    pub(crate) scroll: f32,
    scroll_limit: std::cell::Cell<f32>,
    /// The system appearance; the app sets it before each layout.
    pub(crate) dark: bool,
    /// A harness seat the operator tapped; the app takes it and opens the seat.
    pub(crate) open: Option<String>,
    pub(crate) open_task: Option<(String, String, String)>,
    /// What this Mac can spawn; absent until it says, and then nothing can be created.
    catalog: Option<Value>,
    /// The open control sheet.
    sheet: Option<Step>,
    sheet_scroll: f32,
    sheet_scroll_limit: std::cell::Cell<f32>,
    /// Control requests sent and not yet finished, by operation ID → label.
    ops: HashMap<String, String>,
    /// A control request running (`false`) or refused (`true`); it replaces the status line.
    notice: Option<(String, bool)>,
}

#[derive(Clone)]
pub(crate) enum Action {
    Select(Option<Route>),
    Confirm,
    Bound(String, String, Box<Action>),
    Answer(usize, Value),
    Edit(usize),
    Submit(usize),
    /// A tap on a seat: a harness seat opens, any other shows its menu.
    Seat(String),
    /// Submit the field above the list.
    Send,
    CancelDraft,
    /// A tap on another Mac: open it.
    Machine(usize),
    /// Open a sheet at this step.
    Menu(Step),
    /// Take a row of the open sheet.
    Pick(usize),
    /// Close the open sheet.
    Dismiss,
    /// A tap on a swarm's name: Tasks and Chat show it.
    Activate(String),
    /// Fold or open Tasks (0) or Chat (1).
    Panel(usize),
    Task(String, String, String),
    /// Write a message to every seat of this swarm.
    Write(String),
}

/// One step of a control sheet: what is being decided, and for what.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Step {
    Follow(String, u64, String),
    /// A paired Mac; `peer` is `None` for the open one.
    Machine {
        peer: Option<usize>,
        name: String,
    },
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
    SpawnProfile {
        spawn: Value,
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
    Compose(Compose),
    /// Send this request; the label names it while it runs and if it is refused.
    Send(String, Value),
    /// Forget a paired Mac.
    Forget(Option<usize>),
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
    clip: Rect,
    controls: Vec<(Rect, Action)>,
    /// What a long press does, where it differs from a tap.
    holds: Vec<(Rect, Action)>,
    /// Controls above the scrolling list: the message being written.
    bar: Vec<(Rect, Action)>,
    #[cfg_attr(not(target_os = "ios"), allow(dead_code))]
    pub(crate) draft: Option<Rect>,
    pub(crate) mic: Option<Rect>,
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

// Adapted from bboxy450-term's desktop scene Metrics (crates/bboxy450-term/src/scene.rs).
// https://github.com/bboxy450/bboxy450-term/blob/main/ATTRIBUTION.md
type FontKey = (u32, u16, bool, bool, u32);

#[derive(Default)]
struct Metrics(RefCell<HashMap<FontKey, HashMap<String, text::TextMetrics>>>);

impl Metrics {
    fn measure(&self, label: &str, style: &MeasureStyle) -> Option<text::TextMetrics> {
        let key = (
            style.size.to_bits(),
            style.weight,
            style.mono,
            style.italic,
            style.tracking_em.to_bits(),
        );
        let font = TextStyle {
            scale: TypeScale::Custom(style.size),
            weight: style.weight,
            mono: style.mono,
            italic: style.italic,
            tracking_em: style.tracking_em,
            ..Default::default()
        };
        // Keep long or frequently changing labels from growing the cache indefinitely.
        if label.len() > 1024 {
            return text::measure(label, font, None).ok();
        }
        let mut cache = self.0.borrow_mut();
        let labels = cache.entry(key).or_default();
        if let Some(metrics) = labels.get(label) {
            return Some(*metrics);
        }
        let metrics = text::measure(label, font, None).ok()?;
        if labels.len() >= 4096 {
            labels.clear();
        }
        labels.insert(label.to_owned(), metrics);
        Some(metrics)
    }
}

impl c::Measure for Metrics {
    fn font_metrics(&self, style: &MeasureStyle) -> [f32; 2] {
        let m = self.measure("Hg", style).expect("native font");
        [m.ascent, m.descent]
    }
}

impl TextMeasure for Metrics {
    fn width(&self, label: &str, style: &MeasureStyle) -> f32 {
        self.measure(label, style).map_or_else(
            || label.chars().count() as f32 * style.size * 0.55,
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

    /// A paired Mac's list before its first message.
    #[cfg(any(test, target_os = "ios", target_os = "android"))]
    pub(crate) fn paired(machine: &str) -> Self {
        Self {
            machine: machine.to_owned(),
            status: format!("Connecting to {machine}…"),
            ..Self::unpaired()
        }
    }

    /// Sample questions for the layout and answer tests; the app never shows them.
    pub(crate) fn fixture() -> Self {
        Self {
            writer: None,
            mirror: Mirror::default(),
            view_only: false,
            questions: serde_json::from_str(FIXTURE).expect("valid Questions fixture"),
            seats: Vec::new(),
            swarms: None,
            usage: None,
            machine_layout: RefCell::new(None),
            machine: String::new(),
            peers: Vec::new(),
            switch: None,
            forget: None,
            now: 0,
            status: "Demo".into(),
            demo: true,
            outbox: Vec::new(),
            compose: None,
            active: None,
            board: None,
            panels: [true, true],
            panel_layouts: Default::default(),
            width: std::cell::Cell::new(350.),
            metrics: Metrics::default(),
            pending: HashMap::new(),
            answers: HashMap::new(),
            drafts: HashMap::new(),
            focus: None,
            scroll: 0.,
            scroll_limit: std::cell::Cell::new(0.),
            dark: true,
            open: None,
            open_task: None,
            catalog: None,
            sheet: None,
            sheet_scroll: 0.,
            sheet_scroll_limit: std::cell::Cell::new(0.),
            ops: HashMap::new(),
            notice: None,
        }
    }

    fn ui_ctx(&self) -> ui::Context {
        ui::Context::new(Palette::of(self.dark).theme, Density::Comfortable)
    }

    /// Whether the link to this Mac is up.
    pub(crate) fn online(&self) -> bool {
        self.status.starts_with("Connected")
    }

    /// Whether the last attempt to reach this Mac failed (the link says so).
    pub(crate) fn unreachable(&self) -> bool {
        self.status.contains(" unreachable · ")
    }

    /// This Mac as another Mac's list shows it.
    pub(crate) fn peer(&self) -> Peer {
        Peer {
            name: self.machine.clone(),
            online: self.online(),
            seats: self.seats.len(),
            usage: self.usage.clone(),
        }
    }

    /// A Mac in the desktop's card. The open Mac (`full`) carries the whole usage
    /// breakdown; another shows its machine meters alone and is washed out while
    /// its link is down.
    fn machine_card(
        &self,
        name: &str,
        online: bool,
        seats: usize,
        usage: Option<&Value>,
        full: bool,
    ) -> Option<c::Layout> {
        let ctx = self.ui_ctx();
        let bounds = Rect::new(0., 0., self.width.get(), 0.);
        let mut strip = usage.map(|usage| usage_strip(usage, self.now)).unwrap_or_default();
        if !full {
            strip.providers.clear();
        }
        let shown = !strip.machine.is_empty() || !strip.providers.is_empty();
        let build = |inner: f32| {
            let pad = |h: f32| c::Item {
                element: c::Element::Spacer,
                extent: c::Extent::Fixed(h),
            };
            let body = c::Element::Stack(c::Stack {
                direction: Axis::Column,
                gap: ui::Length::Px(0.),
                align: c::Alignment::Start,
                children: vec![
                    pad(8.),
                    c::Item {
                        element: ui::modules::title_bar::usage_card(&strip, inner),
                        extent: c::Extent::Auto,
                    },
                    pad(10.),
                ],
            });
            SwarmCard {
                key: format!("machine/{name}"),
                name: name.to_owned(),
                color: Color::hex(MACHINE).0,
                // The band counts this Mac's seats; the rows themselves are its swarms'.
                seats: (0..seats)
                    .map(|i| SeatRow::new(i.to_string(), String::new(), String::new()))
                    .collect(),
                expanded: true,
                closed: false,
                unfocused: !online,
                tabs: Vec::new(),
                body: shown,
                new_seat: false,
                new_seat_key: false,
                extra: if shown { vec![body] } else { Vec::new() },
                shadows: Vec::new(),
            }
            .element(ctx)
            .layout(bounds, ctx, &self.metrics)
            .ok()
        };
        // The breakdown is drawn for a fixed width: lay the card out once to learn
        // how far its body is inset, then again at the width that fills it.
        let guess = (bounds.w - 40.).max(0.);
        let first = build(guess)?;
        let mut nodes = Vec::new();
        named(&first, &mut nodes);
        let inset = nodes
            .iter()
            .find(|(key, _)| key.ends_with("usage/breakdown"))
            .map(|(_, r)| r.x);
        match inset {
            Some(inset) if (bounds.w - 2. * inset - guess).abs() > 0.5 => {
                build((bounds.w - 2. * inset).max(0.))
            }
            _ => Some(first),
        }
    }

    fn open_machine_layout(&self) -> Option<Rc<c::Layout>> {
        if self.machine.is_empty() {
            return None;
        }
        let now = local(self.now);
        let key = MachineLayoutKey {
            width: self.width.get(),
            dark: self.dark,
            online: self.online(),
            seats: self.seats.len(),
            year: now.tm_year,
            day: now.tm_yday,
            utc_offset: now.tm_gmtoff,
        };
        let mut cached = self.machine_layout.borrow_mut();
        if let Some((previous, layout)) = cached.as_ref()
            && *previous == key
        {
            return Some(Rc::clone(layout));
        }
        let layout = Rc::new(self.machine_card(
            &self.machine,
            key.online,
            key.seats,
            self.usage.as_ref(),
            true,
        )?);
        *cached = Some((key, Rc::clone(&layout)));
        Some(layout)
    }

    /// This Mac, its questions, each of its swarms (in the Mac's order) as the
    /// desktop's card, the row that starts a swarm, then the other paired Macs.
    fn cards(&self) -> impl Iterator<Item = Card<'_>> {
        let ctx = self.ui_ctx();
        let bounds = Rect::new(0., 0., self.width.get(), 0.);
        // (id, name, cwd): the Mac's own list when it sends one, and any swarm a
        // seat names that the list does not hold yet.
        let mut swarms: Vec<(&str, &str, Option<&str>)> = self
            .swarms
            .iter()
            .flatten()
            .map(|s| (s.id.as_str(), s.name.as_deref().unwrap_or(""), s.cwd.as_deref()))
            .collect();
        for seat in &self.seats {
            if !swarms.iter().any(|(id, ..)| *id == seat.swarm) {
                swarms.push((&seat.swarm, &seat.swarm_name, None));
            }
        }
        let can_create = self.catalog.is_some();
        let cards = swarms.into_iter().filter_map(move |(swarm, name, cwd)| {
            let seats: Vec<&Seat> = self.seats.iter().filter(|s| s.swarm == swarm).collect();
            let folder = cwd.and_then(|cwd| std::path::Path::new(cwd).file_name()?.to_str());
            let name = [name, seats.first().map_or("", |s| s.swarm_name.as_str())]
                .into_iter()
                .chain(folder)
                .find(|name| !name.is_empty())
                .unwrap_or("Swarm");
            let rows: Vec<SeatRow> = seats.iter().map(|seat| seat.row()).collect();
            let mut extra = Vec::new();
            let board = self.board.as_ref().filter(|board| board.swarm == swarm);
            for (seat, row) in seats.iter().zip(&rows) {
                extra.push(name_node(format!("phone-seat/{}", seat.id), row.element_in_swarm(ctx)));
                if cfg!(any(test, target_os = "ios")) && let Some(board) = board {
                    for (index, task) in board.tasks.iter().enumerate() {
                        let assigned = match task["assignee_id"].as_str() {
                            Some(id) => id == seat.id,
                            None => task["assignee"].as_str() == Some(seat.name.as_str())
                                && seats.iter().filter(|other| other.name == seat.name).count() == 1,
                        };
                        let state = task["status"].as_str().unwrap_or("open");
                        if !assigned || matches!(state, "done" | "closed" | "cancelled")
                            || task["id"].as_str().is_none()
                        {
                            continue;
                        }
                        let task_row = TaskRow {
                            title: task["title"].as_str().unwrap_or("Task").into(),
                            state: state.into(),
                            bug: false,
                            violates: None,
                            constrains: None,
                            waits: None,
                            may_accept: false,
                        };
                        extra.push(name_node(format!("phone-task/{index}"), task_row.element(ctx)));
                    }
                }
            }
            if cwd.is_some() {
                extra.push(ui::modules::swarm_card::workdir_row(swarm, cwd, false, ctx));
            }
            let card = SwarmCard {
                key: swarm.to_owned(),
                name: name.to_owned(),
                color: Color::hex(SWARM).0,
                extra,
                // Only the active swarm stands forward, as the desktop's focused one does.
                unfocused: self.active.as_deref() != Some(swarm),
                seats: rows,
                expanded: true,
                closed: false,
                tabs: Vec::new(),
                body: true,
                new_seat: can_create,
                new_seat_key: false,
                shadows: Vec::new(),
            };
            let layout = card.element(ctx).layout(bounds, ctx, &self.metrics).ok()?;
            Some(Card::Swarm {
                id: swarm,
                name,
                seats,
                layout,
            })
        });
        let button = move |title: &str, action: Action| {
            let mut row = c::Box::new(
                ui::Style::new(ui::Preset::NewSwarm),
                vec![
                    c::Element::Spacer.into(),
                    ui::modules::question_form::text(title).into(),
                    c::Element::Spacer.into(),
                ],
            );
            row.direction = Axis::Row;
            row.align = c::Alignment::Center;
            c::Element::Box(row)
                .layout(bounds, ctx, &self.metrics)
                .ok()
                .map(|layout| Card::Button(layout, action))
        };
        let creator = can_create
            .then(|| button("+  new swarm", Action::Menu(Step::Folder)))
            .flatten();
        let m = &self.mirror;
        let confirm = self
            .view_only
            .then(|| button(&format!("Select {}", self.machine), Action::Confirm))
            .flatten();
        let routes = m.routes.iter().filter_map(move |route| {
            let active = m.selected.as_ref() == Some(route);
            if active {
                return None;
            }
            let short = route
                .swarm
                .get(route.swarm.len().saturating_sub(6)..)
                .unwrap_or(&route.swarm);
            button(
                &format!("{} · {short} · mirror", route.machine),
                Action::Select(Some(route.clone())),
            )
        });
        let host = m.selected.as_ref().and_then(|route| {
            let age = m
                .updated
                .map(|at| format!(" · {}s", at.elapsed().as_secs()))
                .unwrap_or_default();
            button(
                &format!(
                    "{} · {}{age} · {} · {}",
                    route.machine,
                    m.state,
                    m.node.chars().take(8).collect::<String>(),
                    m.swarm_name
                ),
                Action::Select(None),
            )
        });
        let remote = m
            .seats
            .iter()
            .filter(move |_| m.live)
            .filter_map(move |seat| {
                let label = format!("{} · {}", m.selected.as_ref()?.machine, seat.name);
                button(
                    &format!("Follow {label}"),
                    Action::Menu(Step::Follow(seat.id.clone(), seat.generation, label)),
                )
            });
        let machine = self
            .open_machine_layout()
            .map(|layout| Card::Machine { peer: None, layout });
        let peers = self.peers.iter().enumerate().filter_map(|(index, peer)| {
            let layout =
                self.machine_card(&peer.name, peer.online, peer.seats, peer.usage.as_ref(), false)?;
            Some(Card::Machine {
                peer: Some(index),
                layout: Rc::new(layout),
            })
        });
        let panels = [false, true]
            .into_iter()
            .filter_map(move |chat| Some(Card::Panel { chat, layout: self.panel(chat)? }));
        machine
            .into_iter()
            .chain(confirm)
            .chain(self.questions.items.iter().map(Card::Question))
            .chain(host)
            .chain(m.questions.iter().map(Card::Question))
            .chain(remote)
            .chain(routes)
            .chain(cards)
            .chain(creator)
            .chain(panels)
            .chain(peers)
    }

    /// The active swarm's name, as its card shows it.
    fn active_name(&self) -> Option<String> {
        self.active
            .as_deref()
            .map(|id| self.swarm_name(id).to_owned())
    }

    fn swarm_name(&self, id: &str) -> &str {
        let listed = self.swarms.iter().flatten().find(|s| s.id == id);
        let folder = listed
            .and_then(|s| s.cwd.as_deref())
            .and_then(|cwd| std::path::Path::new(cwd).file_name()?.to_str());
        [
            listed.and_then(|s| s.name.as_deref()),
            self.seats.iter().find(|s| s.swarm == id).map(|s| s.swarm_name.as_str()),
            folder,
        ]
        .into_iter()
        .flatten()
        .find(|name| !name.is_empty())
        .unwrap_or("Swarm")
    }

    /// Keep an active swarm while there is one: the first with seats, else the first.
    /// A new choice asks the Mac for its board.
    fn keep_active(&mut self) {
        let mut ids: Vec<(&str, bool)> = self
            .swarms
            .iter()
            .flatten()
            .map(|s| (s.id.as_str(), self.seats.iter().any(|seat| seat.swarm == s.id)))
            .collect();
        for seat in &self.seats {
            if !ids.iter().any(|(id, _)| *id == seat.swarm) {
                ids.push((&seat.swarm, true));
            }
        }
        if self.active.as_deref().is_some_and(|a| ids.iter().any(|(id, _)| *id == a)) {
            return;
        }
        let next = ids
            .iter()
            .find(|(_, seated)| *seated)
            .or(ids.first())
            .map(|(id, _)| (*id).to_owned());
        if next != self.active {
            self.active = next;
            self.watch();
        }
    }

    fn watch(&mut self) {
        if let (Some(swarm), false) = (&self.active, self.demo) {
            self.outbox.push(Outgoing::Board { swarm: swarm.clone() });
        }
    }

    /// The desktop's Tasks or Chat panel for the active swarm, laid out at the list's width.
    fn panel(&self, chat: bool) -> Option<Rc<c::Layout>> {
        let swarm = self.active.as_ref()?;
        let name = self.active_name()?;
        let index = usize::from(chat);
        let open = self.panels[index];
        let width = self.width.get();
        let mut cached = self.panel_layouts[index].borrow_mut();
        if let Some(panel) = cached.as_ref()
            && panel.swarm == *swarm
            && panel.name == name
            && panel.width == width
            && panel.dark == self.dark
            && panel.open == open
        {
            return Some(Rc::clone(&panel.layout));
        }

        let layout = Rc::new(self.build_panel(chat, &name, open)?);
        *cached = Some(PanelLayout {
            swarm: swarm.clone(),
            name,
            width,
            dark: self.dark,
            open,
            layout: Rc::clone(&layout),
        });
        Some(layout)
    }

    fn build_panel(&self, chat: bool, name: &str, open: bool) -> Option<c::Layout> {
        let ctx = self.ui_ctx();
        let width = self.width.get();
        let board = self
            .board
            .as_ref()
            .filter(|b| Some(&b.swarm) == self.active.as_ref());
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
        let entries: Vec<Entry> = match (board, chat) {
            (None, _) => Vec::new(),
            (Some(board), false) => board
                .tasks
                .iter()
                .map(|task| Entry::Task {
                    data: WorkItem {
                        id: text(task, "id"),
                        path: text(task, "path"),
                        title: text(task, "title"),
                        state: text(task, "status"),
                        assignee: text(task, "assignee"),
                        kind: "task".into(),
                        ..Default::default()
                    },
                    delegate: false,
                })
                .collect(),
            (Some(board), true) => board
                .messages
                .iter()
                .map(|row| {
                    let operator = row.get("operator").and_then(Value::as_bool).unwrap_or(false);
                    let from = text(row, "from");
                    let ts = row.get("ts_ms").and_then(Value::as_u64);
                    Entry::Message {
                        data: Box::new(Message {
                            message_ids: vec![text(row, "id")],
                            author: Some(Author {
                                kind: if operator { "operator" } else { "seat" }.into(),
                                id: String::new(),
                                name: from.clone(),
                            }),
                            from,
                            role: if operator { "operator".into() } else { text(row, "role") },
                            text: glance(&text(row, "text")),
                            ts,
                            time: ts.map(clock).unwrap_or_default(),
                            kind: Some("text".into()),
                            ..Default::default()
                        }),
                        show_channel: None,
                    }
                })
                .collect(),
        };
        let count = entries.len().to_string();
        let body = open.then(|| {
            let mut items: Vec<c::Item> = Vec::new();
            if entries.is_empty() {
                let note = match board {
                    None => "Loading…".to_owned(),
                    Some(board) if !board.notes.is_empty() => board.notes.join(" · "),
                    Some(_) if chat => "No messages yet".into(),
                    Some(_) => "No tasks".into(),
                };
                let mut row = c::Box::new(
                    ui::Style::new(ui::Preset::Row),
                    vec![ui::modules::question_form::text(note).into()],
                );
                row.direction = Axis::Row;
                row.align = c::Alignment::Center;
                items.push(c::Element::Box(row).into());
            } else {
                let dock = StreamDock {
                    dock: false,
                    framed: false,
                    entries,
                };
                items.push(dock.content(ctx, &self.metrics).into());
            }
            if chat {
                let mut row = c::Box::new(
                    ui::Style::new(ui::Preset::NewSwarm),
                    vec![
                        c::Element::Spacer.into(),
                        ui::modules::question_form::text(format!("Message {name}")).into(),
                        c::Element::Spacer.into(),
                    ],
                );
                row.direction = Axis::Row;
                row.align = c::Alignment::Center;
                items.push(name_node("write", c::Element::Box(row)).into());
            }
            // Adapted from bboxy450-term `swarm_card::plain` (crate-private there):
            // a card with no fill, border or fixed height, so the rows set it.
            let mut style = ui::Style::new(ui::Preset::Card);
            style.overrides.padding = Some([ui::Length::Px(0.); 4]);
            style.overrides.material = Some(ui::Material::Flat);
            style.overrides.fill = Some(ui::Paint::solid(ui::Color::Transparent));
            style.overrides.border = Some(ui::Border {
                width: ui::Length::Px(0.),
                paint: ui::Paint::solid(ui::Color::Transparent),
                outside: false,
            });
            let mut column = c::Box::new(style, items);
            column.direction = Axis::Column;
            column.align = c::Alignment::Stretch;
            column.gap = ui::Length::Px(8.);
            c::Element::Box(column)
        });
        let body_w = Accordion::body_size(ctx, [width, 0.], open)[0];
        let body_h = match &body {
            Some(body) => body
                .layout(Rect::new(0., 0., body_w, 0.), ctx, &self.metrics)
                .ok()?
                .rect
                .h,
            None => 0.,
        };
        let (key, title, color) = if chat {
            ("chat", "Chat", bbt_ui_model::TOKENS.color.section.chat)
        } else {
            ("tasks", "Tasks", bbt_ui_model::TOKENS.color.section.tasks)
        };
        Accordion {
            key,
            title,
            color: Color::hex(color).0,
            count: &count,
            note: Some(name),
            open,
        }
        .element(ctx, [width, Accordion::chrome_height(ctx, open) + body_h], body)
        .layout(Rect::new(0., 0., width, 0.), ctx, &self.metrics)
        .ok()
    }

    /// The first harness seat with this name, for the launch hook that opens one.
    #[cfg(any(target_os = "ios", target_os = "android"))]
    pub(crate) fn rich_named(&self, name: &str) -> Option<String> {
        let seat = self.seats.iter().find(|s| s.rich && s.name == name)?;
        Some(seat.id.clone())
    }

    pub(crate) fn seat(&self, id: &str) -> Option<&Seat> {
        self.seats.iter().find(|s| s.id == id)
    }

    fn launch_profiles(&self) -> impl Iterator<Item = &str> {
        self.catalog
            .as_ref()
            .and_then(|catalog| catalog["profiles"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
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
            Step::Follow(_, _, label) => (
                format!("{label} · read only"),
                self.mirror
                    .lines
                    .iter()
                    .rev()
                    .map(|line| row(line, "", false, Pick::Step(step.clone())))
                    .collect(),
            ),
            Step::Machine { peer, name } => (
                name.clone(),
                vec![row(
                    "Forget this Mac",
                    "pair again from its QR code",
                    true,
                    Pick::Forget(*peer),
                )],
            ),
            Step::Swarm { swarm, name } => {
                let mut choices = vec![row(
                    "New seat",
                    "",
                    false,
                    Pick::Step(Step::Harness {
                        swarm: Some(swarm.clone()),
                        cwd: None,
                    }),
                )];
                if self
                    .catalog
                    .as_ref()
                    .is_some_and(|catalog| catalog["rename_swarm"] == true)
                {
                    choices.push(row(
                        "Rename swarm",
                        "",
                        false,
                        Pick::Compose(Compose::RenameSwarm(swarm.clone())),
                    ));
                }
                choices.push(row(
                    "Delete swarm",
                    "",
                    true,
                    Pick::Step(Step::DeleteSwarm {
                        swarm: swarm.clone(),
                        name: name.clone(),
                    }),
                ));
                (name.clone(), choices)
            }
            Step::Seat { seat } => (
                self.seat(seat)
                    .map_or_else(String::new, |s| format!("{} · {}", s.name, s.role)),
                vec![
                    row("Message", "", false, Pick::Compose(Compose::Seat(seat.clone()))),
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
                        let pick = if harness == "bboxy450-harness"
                            && self.launch_profiles().next().is_some()
                        {
                            Pick::Step(Step::SpawnProfile { spawn })
                        } else {
                            Pick::Send(format!("Starting {harness}"), json!({"spawn": spawn}))
                        };
                        row(&role, if default { "default" } else { "" }, false, pick)
                    })
                    .collect(),
            ),
            Step::SpawnProfile { spawn } => {
                let default = self
                    .catalog
                    .as_ref()
                    .and_then(|catalog| catalog["default_profile"].as_str());
                let mut choices = vec![row(
                    "Mac default",
                    default.unwrap_or(""),
                    false,
                    Pick::Send("Starting bboxy450-harness".into(), json!({"spawn": spawn})),
                )];
                choices.extend(self.launch_profiles().map(|profile| {
                    let mut spawn = spawn.clone();
                    spawn["profile"] = json!(profile);
                    row(
                        profile,
                        "",
                        false,
                        Pick::Send(format!("Starting {profile}"), json!({"spawn": spawn})),
                    )
                }));
                ("Profile for the new seat".into(), choices)
            }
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
            Card::Question(q) => q.key().to_owned(),
            Card::Swarm { .. } | Card::Machine { .. } | Card::Button(..) | Card::Panel { .. } => {
                return None;
            }
        })
    }

    pub(crate) fn pump(&mut self, link: &crate::link::Link) -> bool {
        let mut changed = false;
        while let Ok(message) = link.rx.try_recv() {
            self.receive(message);
            changed = true;
        }
        for request in self.outbox.drain(..) {
            if let Some(writer) = &self.writer {
                let _ = writer.send(request);
            }
        }
        changed
    }

    pub(crate) fn preview(&mut self) {
        self.view_only = true;
        self.focus = None;
        self.compose = None;
        self.sheet = None;
        self.open = None;
        self.open_task = None;
        self.scroll = 0.;
    }

    pub(crate) fn hide_follow(&mut self) {
        if matches!(self.sheet, Some(Step::Follow(..))) {
            self.mirror.stop();
            self.sheet = None;
        }
    }

    /// Apply one message from the Mac.
    pub(crate) fn receive(&mut self, message: Incoming) {
        let focused = self.focus.and_then(|i| self.key(i));
        match message {
            Incoming::Ready(tx) => self.writer = Some(tx),
            Incoming::Attached(session, desktop) => self.attach(session, desktop),
            Incoming::Tick => self.refresh(),
            Incoming::Mirror(v) => self.mirrored(v),
            Incoming::Status(status) => {
                // A new connection forgets what the Mac was watching; ask again.
                if status.starts_with("Connected") {
                    self.watch();
                } else {
                    self.writer = None;
                    self.focus = None;
                    self.sheet = None;
                    self.compose = None;
                    self.outbox.clear();
                    self.mirror.disconnect();
                    for key in self.pending.values() {
                        self.answers.insert(key.clone(), json!("unknown"));
                    }
                    self.pending
                        .retain(|op, _| self.mirror.outstanding.contains_key(op));
                }
                self.status = status;
            }
            Incoming::Board(board) => {
                if let Ok(board) = serde_json::from_value::<Board>(board) {
                    self.board = Some(board);
                    for layout in &mut self.panel_layouts {
                        *layout.get_mut() = None;
                    }
                }
            }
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
                    .chain(self.mirror.questions.iter())
                    .map(|q| q.key().to_owned())
                    .collect();
                self.answers.retain(|item, _| {
                    open.contains(item) || self.pending.values().any(|key| key == item)
                });
            }
            Incoming::Seats(rows) => {
                self.leave_demo();
                self.seats = rows
                    .into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
                    .collect();
                self.keep_active();
            }
            Incoming::Swarms(rows) => {
                // The seats follow in the same message; the active swarm is chosen then.
                self.swarms = Some(
                    rows.into_iter()
                        .filter_map(|v| serde_json::from_value(v).ok())
                        .collect(),
                );
            }
            Incoming::Usage(usage) => {
                self.usage = Some(usage);
                *self.machine_layout.get_mut() = None;
            }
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
                if !self.mirror.outstanding.contains_key(&op_id)
                    && let Some(item) = self.pending.remove(&op_id)
                {
                    let outcome = match error {
                        None => "answered".to_string(),
                        Some(reason) if reason == "unknown" => reason,
                        Some(reason) => format!("not applied: {reason}"),
                    };
                    self.answers.insert(item, Value::String(outcome));
                }
            }
        }
        if self.focus.and_then(|i| self.key(i)) != focused {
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
    pub(crate) fn draft_key(&self) -> Option<String> {
        match &self.compose {
            Some(to) => Some(to.key()),
            None => self.focus.and_then(|index| self.key(index)),
        }
    }

    pub(crate) fn voice_status(&mut self, text: Option<String>, error: bool) {
        self.notice=text.map(|value|(value,error));
    }

    pub(crate) fn type_text(&mut self, text: &str) {
        let Some(key) = self.draft_key() else {
            return;
        };
        let draft = self.drafts.entry(key).or_default();
        draft.extend(text.chars().filter(|ch| !ch.is_control()));
    }

    #[cfg(any(target_os = "ios", test))]
    pub(crate) fn paste_text(&mut self, text: &str) {
        if let Some(key) = self.draft_key() {
            self.drafts.entry(key).or_default().push_str(text);
        }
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

    fn send_control(&mut self, label: String, mut request: Value) {
        let op_id = op_id();
        if let Some(body) = request.as_object_mut().and_then(|o| o.values_mut().next()) {
            body["op_id"] = json!(op_id);
        }
        self.outbox.push(Outgoing::Control(request));
        self.notice = Some((format!("{label}…"), false));
        self.ops.insert(op_id, label);
    }

    // A refreshed page can put another question at the exact same screen index.
    fn bound(&self, question: &Question, action: Action) -> Action {
        if self.mirror.desktop.is_empty() {
            action
        } else {
            Action::Bound(self.mirror.session.clone(), question.key().into(), Box::new(action))
        }
    }

    pub(crate) fn act(&mut self, action: Action) {
        if self.unreachable()
            && !matches!(
                action,
                Action::Machine(_)
                    | Action::Dismiss
                    | Action::Menu(Step::Machine { .. })
                    | Action::Pick(_)
            )
        {
            return;
        }
        if self.view_only
            && !matches!(
                action,
                Action::Confirm
                    | Action::Machine(_)
                    | Action::Select(_)
                    | Action::Dismiss
                    | Action::Menu(Step::Follow(..))
            )
        {
            return;
        }
        let index = match &action {
            Action::Confirm => {
                self.view_only = false;
                return;
            }
            Action::Select(route) => {
                self.select(route.clone());
                return;
            }
            Action::Bound(session, key, inner) => {
                if let Action::Answer(i, _) | Action::Submit(i) | Action::Edit(i) = **inner
                    && session == &self.mirror.session
                    && self.key(i).as_ref() == Some(key)
                {
                    self.act(*inner.clone());
                }
                return;
            }
            Action::Answer(index, _) | Action::Edit(index) | Action::Submit(index) => *index,
            Action::Seat(id) => {
                self.compose = None;
                self.focus = None;
                if self.seat(id).is_some_and(|seat| seat.rich) {
                    self.open = Some(id.clone());
                } else {
                    self.sheet_scroll = 0.;
                    self.sheet = Some(Step::Seat { seat: id.clone() });
                }
                return;
            }
            Action::Send => {
                let Some(to) = self.compose.take() else {
                    return;
                };
                let key = to.key();
                let text = self.drafts.get(&key).map_or("", |draft| draft.trim());
                if matches!(to, Compose::RenameSwarm(_)) && text.is_empty() {
                    self.compose = Some(to);
                    return;
                }
                let text = text.to_owned();
                self.drafts.remove(&key);
                if !text.is_empty() {
                    let message = match to {
                        Compose::Seat(seat) => Outgoing::Steer { seat, text },
                        Compose::Swarm(swarm) => Outgoing::Say { swarm, text },
                        Compose::RenameSwarm(swarm) => {
                            self.send_control(
                                "Renaming swarm".into(),
                                json!({"rename": {"swarm": swarm, "name": text}}),
                            );
                            return;
                        }
                    };
                    self.notice = Some(("Sending…".into(), false));
                    self.outbox.push(message);
                }
                return;
            }
            Action::CancelDraft => {
                self.focus = None;
                if let Some(to) = self.compose.take() {
                    self.drafts.remove(&to.key());
                }
                return;
            }
            Action::Activate(swarm) => {
                if self.active.as_ref() != Some(swarm) {
                    self.active = Some(swarm.clone());
                    self.watch();
                }
                return;
            }
            Action::Panel(which) => {
                if let Some(open) = self.panels.get_mut(*which) {
                    *open = !*open;
                }
                return;
            }
            Action::Task(swarm, id, title) => {
                self.open_task = Some((swarm.clone(), id.clone(), title.clone()));
                return;
            }
            Action::Write(swarm) => {
                self.focus = None;
                self.compose = Some(Compose::Swarm(swarm.clone()));
                return;
            }
            Action::Machine(peer) => {
                self.switch = Some(*peer);
                return;
            }
            Action::Menu(step) => {
                if let Step::Follow(id, generation, _) = step {
                    if !self.mirror.live
                        || !self
                            .mirror
                            .seats
                            .iter()
                            .any(|s| s.id == *id && s.generation == *generation)
                    {
                        return;
                    }
                    self.mirror.stop();
                }
                self.sheet_scroll = 0.;
                self.sheet = Some(step.clone());
                if matches!(step, Step::Follow(..)) {
                    self.refresh();
                }
                self.focus = None;
                self.compose = None;
                return;
            }
            Action::Dismiss => {
                self.mirror.stop();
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
                self.sheet_scroll = 0.;
                match choice.pick {
                    Pick::Step(next) => self.sheet = Some(next),
                    Pick::Compose(to) => self.compose = Some(to),
                    Pick::Forget(peer) => self.forget = Some(peer),
                    Pick::Send(label, request) => self.send_control(label, request),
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
            Some(
                Card::Swarm { .. } | Card::Machine { .. } | Card::Button(..) | Card::Panel { .. },
            )
            | None => return,
        };
        if self.answers.contains_key(&key) || self.pending.values().any(|k| k == &key) {
            return;
        }
        let answer = match action {
            Action::Answer(_, value) => value,
            Action::Bound(..)
            | Action::Confirm
            | Action::Select(_)
            | Action::Edit(_)
            | Action::Seat(_)
            | Action::Send
            | Action::CancelDraft
            | Action::Machine(_)
            | Action::Menu(_)
            | Action::Pick(_)
            | Action::Dismiss
            | Action::Activate(_)
            | Action::Panel(_)
            | Action::Task(..)
            | Action::Write(_) => return,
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
        let remote = question.remote.is_some();
        if !self.demo && (!self.online() || (remote && !self.mirror.live)) {
            return;
        }
        if !self.demo {
            let op_id = op_id();
            self.pending.insert(op_id.clone(), key.clone());
            if remote {
                self.mirror.answer(
                    json!({"seat":seat, "generation":generation, "item":item,
                           "op_id":op_id, "reply":answer}),
                    &mut self.outbox,
                );
            } else {
                self.outbox.push(Outgoing::Answer {
                    seat,
                    generation,
                    item,
                    op_id,
                    reply: answer.clone(),
                });
            }
        }
        self.answers.insert(
            key.clone(),
            if self.demo { answer } else { json!("pending") },
        );
        self.drafts.remove(&key);
        self.focus = None;
    }

    pub(crate) fn scroll_position(&self) -> f32 {
        if self.sheet.is_some() {
            self.sheet_scroll.min(self.sheet_scroll_limit.get())
        } else {
            self.scroll.min(self.scroll_limit.get())
        }
    }

    pub(crate) fn scroll_to(&mut self, position: f32) -> bool {
        let previous = self.scroll_position();
        let next = if self.sheet.is_some() {
            self.sheet_scroll = position.clamp(0., self.sheet_scroll_limit.get());
            self.sheet_scroll
        } else {
            self.scroll = position.clamp(0., self.scroll_limit.get());
            self.scroll
        };
        next != previous
    }

    pub(crate) fn layout(&self, screen: Rect, safe: Rect) -> Frame {
        let palette = Palette::of(self.dark);
        let ctx = DrawCtx::new(palette.theme, Density::Comfortable);
        let (surface, choice, accent, status) =
            (palette.surface, palette.choice, palette.accent, palette.ok);
        let mut draw = DrawList::default();
        draw.rect(screen, 0., palette.back);

        let margin = GUTTER.min(safe.w * 0.1);
        let x = safe.x + margin;
        let width = (safe.w - margin * 2.).max(0.);
        // The open Mac's card says which Mac this is. A line above it appears only
        // with something to say: a request running or refused, or a link that is not up.
        let danger = Color::hex(if self.dark { "#ff8a80" } else { "#c0392b" });
        let head = match &self.notice {
            Some((text, true)) => Some((text.as_str(), danger)),
            Some((text, false)) => Some((text.as_str(), accent)),
            None if self.mirror.state.starts_with("stale ·") => {
                Some((self.mirror.state.as_str(), danger))
            }
            None if self.machine.is_empty() || !self.online() => {
                Some((self.status.as_str(), ctx.muted()))
            }
            None => None,
        };
        let mut y = safe.y + 8.;
        if let Some((head, head_color)) = head {
            self.label(
                &mut draw,
                Rect::new(x + 2., y - 2., width, 20.),
                head,
                14.,
                650,
                head_color,
            );
            y += 28.;
        }
        self.width.set(width);
        let ui_ctx = self.ui_ctx();
        let mut controls = Vec::new();
        let mut holds = Vec::new();
        let mut above = Vec::new();
        let mut draft = None;
        // The composer is outside the scrolling list and stays above the keyboard.
        let mut mic = None;
        let target = match &self.compose {
            Some(Compose::RenameSwarm(_)) => Some(("rename","New swarm name",Action::Send)),
            Some(Compose::Seat(id)) => Some(("seat",self.seat(id).map_or("seat",|s|s.name.as_str()),Action::Send)),
            Some(Compose::Swarm(id)) => Some(("swarm",self.swarm_name(id),Action::Send)),
            None => self.focus.and_then(|i| {
                let Card::Question(q)=self.card(i)? else { return None };
                Some(("answer",if matches!(q.form(),Form::Number) {"Enter a number"} else {"Enter an answer"},self.bound(q,Action::Submit(i))))
            }),
        };
        if let Some((kind,label,send))=target {
                let text = self.draft_key().and_then(|k|self.drafts.get(&k)).cloned().unwrap_or_default();
                let caret = text.encode_utf16().count();
                let composer = composer::Composer {
                    to: vec![composer::Address {
                        kind: kind.into(),
                        label: label.into(),
                        ..Default::default()
                    }],
                    text,
                    focus: true,
                    edit: Some(c::Edit {
                        caret: Some(caret),
                        ..Default::default()
                    }),
                    body_height: Some(CONTROL),
                    ..Default::default()
                };
                if let Ok(layout) = bboxy450_harness::frontends::gui::face::message_input(
                    &composer,
                    ui_ctx,
                    width,
                    &self.metrics,
                )
                .and_then(|view| {
                    view.layout(Rect::new(x, y, width, 0.), ui_ctx, &self.metrics)
                        .map_err(str::to_owned)
                }) && let Ok(regions) = composer::Regions::new(&layout)
                {
                    paint_at(&layout, ui_ctx, [0., 0.], &mut draw);
                    draft = Some(regions.body);
                    mic = regions.mic;
                    above.push((regions.send_rect(), send));
                    if let Some(cancel) = regions.cancel_rect() {
                        above.push((cancel, Action::CancelDraft));
                    }
                    y += layout.rect.h + GAP;
                }
        }
        let clip = Rect::new(x, y, width, (safe.bottom() - y - 8.).max(0.));
        // The same geometry sets the scroll range, paint and hit targets.
        let cards: Vec<_> = self.cards().collect();
        let total: f32 = cards.iter().map(|c| c.height() + GAP).sum();
        let focus_top = self.focus.map_or(0., |index| {
            cards.iter().take(index).map(|c| c.height() + GAP).sum()
        });
        let max_scroll = (total - GAP - clip.h).max(focus_top);
        self.scroll_limit.set(max_scroll);
        let scroll = self.scroll.min(self.scroll_limit.get());
        if clip.w <= 0. || clip.h <= 0. {
            return Frame {
                draw,
                clip,
                controls,
                holds,
                bar: above,
                draft,
                mic,
            };
        }
        draw.clip(clip, [0.; 4]);
        let mut next_top = y - scroll;
        for (index, card) in cards.into_iter().enumerate() {
            let top = next_top;
            let height = card.height();
            next_top += height + GAP;
            if top >= clip.bottom() {
                break;
            }
            if top + height <= clip.y {
                continue;
            }
            if let Card::Machine { peer, layout } = &card {
                paint_at(layout, ui_ctx, [x, top], &mut draw);
                let bounds = Rect::new(x, top, width, height);
                let name = peer.map_or(&self.machine, |index| &self.peers[index].name);
                if let Some(index) = peer {
                    controls.push((bounds, Action::Machine(*index)));
                }
                holds.push((
                    bounds,
                    Action::Menu(Step::Machine {
                        peer: *peer,
                        name: name.clone(),
                    }),
                ));
                continue;
            }
            if let Card::Button(layout, action) = &card {
                paint_at(layout, ui_ctx, [x, top], &mut draw);
                controls.push((Rect::new(x, top, width, height), action.clone()));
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
                for (key, bounds) in &nodes {
                    if let Some((_, seat_id)) = key.rsplit_once("/phone-seat/")
                        && let Some(seat) = seats.iter().find(|seat| seat.id == seat_id)
                    {
                        let bounds = placed(*bounds);
                        controls.push((bounds, Action::Seat(seat.id.clone())));
                        if self.catalog.is_some() {
                            holds.push((bounds, Action::Menu(Step::Seat { seat: seat.id.clone() })));
                        }
                    }
                    if let Some((_, index)) = key.rsplit_once("/phone-task/")
                        && let Ok(index) = index.parse::<usize>()
                        && let Some(board) = self.board.as_ref().filter(|board| board.swarm == *id)
                        && let Some(task) = board.tasks.get(index)
                        && let Some(task_id) = task["id"].as_str()
                    {
                        controls.push((placed(*bounds), Action::Task(
                            (*id).to_owned(), task_id.to_owned(),
                            task["title"].as_str().unwrap_or("Task").to_owned(),
                        )));
                    }
                }
                // A tap on the name makes the swarm active; holding it opens its menu.
                for (key, r) in &nodes {
                    match key.as_str() {
                        "head" => {
                            controls.push((placed(*r), Action::Activate((*id).to_owned())));
                            if self.catalog.is_some() {
                                holds.push((
                                    placed(*r),
                                    Action::Menu(Step::Swarm {
                                        swarm: (*id).to_owned(),
                                        name: (*name).to_owned(),
                                    }),
                                ));
                            }
                        }
                        "body/newseat" if self.catalog.is_some() => controls.push((
                            placed(*r),
                            Action::Menu(Step::Harness {
                                swarm: Some((*id).to_owned()),
                                cwd: None,
                            }),
                        )),
                        _ => {}
                    }
                }
                continue;
            }
            if let Card::Panel { chat, layout } = &card {
                let visible = panel_view(layout, clip.y - top, clip.bottom() - top);
                paint_at(&visible, ui_ctx, [x, top], &mut draw);
                let mut nodes = Vec::new();
                named(&visible, &mut nodes);
                for (key, r) in &nodes {
                    let placed = Rect::new(x, top + r.y, width, r.h);
                    if key.ends_with("/head") {
                        controls.push((placed, Action::Panel(usize::from(*chat))));
                    } else if cfg!(any(test, target_os = "ios")) && !*chat
                        && let Some(index) = key.strip_prefix('e').and_then(|n| n.parse::<usize>().ok())
                        && let Some(board) = self.board.as_ref().filter(|b| Some(&b.swarm) == self.active.as_ref())
                        && let Some(task) = board.tasks.get(index)
                        && let Some(id) = task["id"].as_str()
                    {
                        controls.push((placed, Action::Task(board.swarm.clone(), id.to_owned(), task["title"].as_str().unwrap_or("Task").to_owned())));
                    } else if key == "write"
                        && let Some(swarm) = &self.active
                    {
                        controls.push((placed, Action::Write(swarm.clone())));
                    }
                }
                continue;
            }
            draw.rect(Rect::new(x, top, width, height), 12., surface);
            let inner = Rect::new(x + 14., top + 10., (width - 28.).max(0.), height - 20.);
            let question = match card {
                Card::Question(question) => question,
                Card::Swarm { .. }
                | Card::Machine { .. }
                | Card::Button(..)
                | Card::Panel { .. } => {
                    continue;
                }
            };
            self.label(&mut draw, inner, question.who(), 19., 700, ctx.fg());
            let meta = [question.role.as_str(), question.node.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  ");
            self.label(
                &mut draw,
                Rect::new(inner.x, top + 36., inner.w, 20.),
                &meta,
                13.,
                500,
                ctx.muted(),
            );
            self.label(
                &mut draw,
                Rect::new(inner.x, top + 64., inner.w, 25.),
                &question.message,
                16.,
                500,
                ctx.fg(),
            );

            let bar = Rect::new(inner.x, top + 94., inner.w, CONTROL);
            if let Some(answer) = self.answers.get(question.key()) {
                let note = match answer {
                    Value::String(s) if !self.demo => s.as_str(),
                    _ => "answered",
                };
                self.label(&mut draw, bar, note, 14., 650, status);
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
                    let draft = self.drafts.get(question.key()).filter(|s| !s.is_empty());
                    let title = draft.map_or_else(|| placeholder.into(), String::clone);
                    buttons.push((title, Action::Edit(index)));
                    buttons.push(("Send".into(), Action::Submit(index)));
                }
                Form::Desktop => {
                    self.label(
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
            for (bounds, (title, action)) in solve_box(&row, bar, &self.metrics)
                .into_iter()
                .zip(buttons)
            {
                let fill = if matches!(action, Action::Edit(i) if self.focus == Some(i)) {
                    palette.focus
                } else {
                    choice
                };
                draw.rect(bounds, 8., fill);
                self.label(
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
                controls.push((bounds, self.bound(question, action)));
            }
        }
        draw.unclip();
        let Some(step) = &self.sheet else {
            return Frame {
                draw,
                clip,
                controls,
                holds,
                bar: above,
                draft,
                mic,
            };
        };
        // A sheet takes every tap: its rows, then anywhere else closes it.
        let (title, rows) = self.sheet_rows(step);
        const LINE: f32 = 50.;
        draw.rect(screen, 0., Color([0., 0., 0., 0.55]));
        let row_height = LINE * rows.len() as f32;
        let available = (safe.h - 16.).max(0.);
        let list_height = row_height.min((available - 44. - LINE - 10.).max(0.));
        let body = 44. + list_height + LINE + 10.;
        let panel = Rect::new(
            safe.x + 8.,
            (safe.bottom() - body - 8.).max(safe.y),
            (safe.w - 16.).max(0.),
            body,
        );
        draw.rect(panel, 16., surface);
        self.label(
            &mut draw,
            Rect::new(panel.x + 18., panel.y + 15., panel.w - 36., 20.),
            &title,
            13.,
            700,
            ctx.muted(),
        );
        let mut controls = Vec::new();
        let (holds, above) = (Vec::new(), Vec::new());
        let list = Rect::new(panel.x, panel.y + 44., panel.w, list_height);
        self.sheet_scroll_limit.set(row_height - list_height);
        let offset = self.scroll_position();
        let paint_row = |draw: &mut DrawList, y, title: &str, note: &str, tint, weight| {
            draw.rect(
                Rect::new(panel.x + 18., y, panel.w - 36., 1.),
                0.,
                choice_line(self.dark),
            );
            let note_width = if note.is_empty() {
                0.
            } else {
                (note.chars().count() as f32 * 7.4).min(panel.w / 3.)
            };
            let title_width = (panel.w - 36. - note_width).max(0.);
            self.label(
                draw,
                Rect::new(panel.x + 18., y + 14., title_width, 22.),
                title,
                17.,
                weight,
                tint,
            );
            if note_width > 0. {
                self.label(
                    draw,
                    Rect::new(panel.right() - 18. - note_width, y + 17., note_width, 18.),
                    note,
                    13.,
                    500,
                    ctx.muted(),
                );
            }
        };
        draw.clip(list, [0.; 4]);
        for (index, choice) in rows.into_iter().enumerate() {
            let y = list.y + LINE * index as f32 - offset;
            let top = y.max(list.y);
            let bottom = (y + LINE).min(list.bottom());
            if bottom <= top {
                continue;
            }
            let tint = if choice.danger { danger } else { accent };
            paint_row(&mut draw, y, &choice.title, &choice.note, tint, 600);
            controls.push((
                Rect::new(list.x, top, list.w, bottom - top),
                Action::Pick(index),
            ));
        }
        draw.unclip();
        paint_row(&mut draw, list.bottom(), "Cancel", "", ctx.muted(), 500);
        controls.push((
            Rect::new(panel.x, list.bottom(), panel.w, LINE),
            Action::Dismiss,
        ));
        controls.push((screen, Action::Dismiss));
        Frame {
            draw,
            clip: screen,
            controls,
            holds,
            bar: above,
            draft: None,
            mic: None,
        }
    }

    fn label(
        &self,
        draw: &mut DrawList,
        bounds: Rect,
        text: &str,
        size: f32,
        weight: u16,
        color: Color,
    ) {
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
        let measured = solve_box(&row, bounds, &self.metrics)[0];
        if measured.w > 0. {
            draw.text(
                Rect::new(measured.x, measured.y, measured.w + 2., measured.h),
                text,
                style,
                color,
            );
        }
    }
}

/// The hairline between sheet rows.
fn choice_line(dark: bool) -> Color {
    Color::hex(if dark { "#26303f" } else { "#e3e6ec" })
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
        let frame = Inbox::fixture().layout(SCREEN, SAFE);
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
        let frame = inbox.layout(SCREEN, SAFE);
        assert!(inbox.scroll_limit.get() > 0.);
        let hit = frame
            .hit([80., frame.clip.y + 110.])
            .expect("the first answer button");
        inbox.act(hit);
        inbox.act(Action::Answer(0, json!("Full suite")));
        assert_eq!(inbox.answers["q1"], "Smoke");
        let updated = inbox.layout(SCREEN, SAFE);
        assert!(labels(&updated).contains(&"answered"));
        assert!(updated.hit([80., updated.clip.y + 110.]).is_none());
        assert!(labels(&updated).contains(&"Yes"));
        assert!(labels(&updated).contains(&"No"));
        assert!(labels(&updated).contains(&"Approve"));
        inbox.scroll = 10_000.;
        let bottom = inbox.layout(SCREEN, SAFE);
        assert!(labels(&bottom).contains(&"Answer on the desktop"));
        assert!(bottom.hit([80., bottom.clip.y - 1.]).is_none());
    }

    #[test]
    fn records_text_and_numbers_as_typed_values() {
        let mut inbox = Inbox::fixture();
        inbox.act(Action::Edit(3));
        let editing = inbox.layout(SCREEN, SAFE);
        assert!(editing.draft.is_some());
        #[cfg(target_os="macos")]
        assert!(editing.mic.is_some());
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
            json!({"id":"A2","name":"corvin","role":"architect","harness":"bboxy450-harness","swarm":"W1","swarm_name":"term","rich":true,"activity":{"kind":"waiting","waiting":"question"},"title":"","tasks":["Fix the header","Write the spec"]}),
        ]));
        inbox.dark = false;
        let frame = inbox.layout(SCREEN, SAFE);
        frame.draw.validate().unwrap();
        let text = labels(&frame);
        let at = |label: &str| text.iter().position(|t| *t == label).expect(label);
        // A seat says what it is working on: its task, and how many more it holds.
        assert!(text.contains(&"Fix the header +1"), "{text:?}");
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
        let frame = inbox.layout(SCREEN, SAFE);
        let composer_text = |frame: &Frame| {
            frame
                .draw
                .primitives
                .iter()
                .filter_map(|primitive| match primitive {
                    Prim::Text { text, origin, .. } if origin[1] < frame.clip.y => {
                        Some(text.as_ref())
                    }
                    _ => None,
                })
                .collect::<String>()
        };
        assert!(composer_text(&frame).contains("Message corvin"));
        assert!(labels(&frame).contains(&"To"));
        for (rect, _) in &frame.bar {
            assert!(rect.y >= SAFE.y && rect.bottom() <= frame.clip.y);
            assert!(rect.h >= 44., "composer touch target is at least 44pt");
        }
        assert_eq!(frame.bar.len(), 2, "Send and Cancel");
        let short_field_height = frame.clip.y;
        inbox.type_text(&"keeps the same composer height ".repeat(24));
        let wrapped = inbox.layout(SCREEN, SAFE);
        wrapped.draw.validate().unwrap();
        assert_eq!(wrapped.clip.y, short_field_height);
        let (cancel, _) = wrapped
            .bar
            .iter()
            .find(|(_, action)| matches!(action, Action::CancelDraft))
            .unwrap();
        inbox.act(wrapped.hit([cancel.x + 4., cancel.y + 4.]).unwrap());
        assert!(!inbox.editing());
        assert!(inbox.outbox.is_empty());
        inbox.act(Action::Menu(Step::Seat { seat: "A2".into() }));
        assert!(pick(&mut inbox, "Message").is_none());
        inbox.type_text("stop and summarise");
        inbox.type_text("!");
        inbox.backspace();
        let frame = inbox.layout(SCREEN, SAFE);
        frame.draw.validate().unwrap();
        assert!(composer_text(&frame).contains("stop and summarise"));
        let (send, _) = frame.bar.first().expect("a send button");
        inbox.act(frame.hit([send.x + 4., send.y + 4.]).unwrap());
        assert!(matches!(
            inbox.outbox.pop(),
            Some(Outgoing::Steer { seat, text }) if seat == "A2" && text == "stop and summarise"
        ));
        assert!(!inbox.editing());
        inbox.receive(Incoming::Steered { error: None });
        assert!(labels(&inbox.layout(SCREEN, SAFE)).contains(&"Sent"));
        inbox.receive(Incoming::Steered {
            error: Some("closed".into()),
        });
        assert!(labels(&inbox.layout(SCREEN, SAFE)).contains(&"Not sent: closed"));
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

    const CATALOG: &str = r#"{"rename_swarm":true,"harnesses":[
        {"kind":"bboxy450-harness","default_role":"solo","roles":["oracle","executor","solo"]},
        {"kind":"claude","default_role":"oracle","roles":["oracle","architect"]}],
        "folders":["/Users/me/mydev/bboxy450-term","/Users/me"]}"#;

    /// Take the sheet row with this title and return what the link was asked to send.
    fn pick(inbox: &mut Inbox, title: &str) -> Option<Value> {
        let frame = inbox.layout(SCREEN, SAFE);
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
        let frame = inbox.layout(SCREEN, SAFE);
        assert!(
            frame.holds.is_empty()
                && !frame
                    .controls
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Menu(_))),
            "no menus before the catalog"
        );
        inbox.receive(Incoming::Catalog(serde_json::from_str(CATALOG).unwrap()));
        let frame = inbox.layout(SCREEN, SAFE);
        frame.draw.validate().unwrap();
        // A long press on a seat is its menu; a tap still opens it.
        let row = centre(&frame, |a| matches!(a, Action::Seat(id) if id == "A1"));
        assert!(matches!(
            frame.hold(row),
            Some(Action::Menu(Step::Seat { seat })) if seat == "A1"
        ));
        assert!(matches!(frame.hit(row), Some(Action::Seat(id)) if id == "A1"));
        // A tap on the card's head makes the swarm active and holding it is its
        // menu; its last row is a new seat, and the dashed row under the cards a
        // new swarm.
        let head = centre(&frame, |a| matches!(a, Action::Activate(id) if id == "W1"));
        assert!(matches!(frame.hit(head), Some(Action::Activate(id)) if id == "W1"));
        assert!(matches!(
            frame.hold(head),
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
    fn a_long_chat_message_shows_its_first_lines() {
        assert_eq!(glance("landed it"), "landed it");
        assert_eq!(glance("a\nb\nc\nd\ne\nf"), "a\nb\nc\nd…");
        let long = "x".repeat(1000);
        assert_eq!(glance(&long).chars().count(), 281);
        assert!(glance(&long).ends_with('…'));
        assert_eq!(glance("  é  "), "é");
    }

    #[test]
    fn pasted_text_stays_in_the_focused_draft_until_send() {
        let mut inbox = control_inbox();
        inbox.outbox.clear();
        inbox.paste_text("no focus");
        inbox.act(Action::Write("W1".into()));
        inbox.type_text("before ");
        let pasted = "café 🦊\nsecond\tline";
        inbox.paste_text(pasted);
        assert!(inbox.outbox.is_empty());
        inbox.submit();
        assert!(matches!(inbox.outbox.as_slice(), [Outgoing::Say { swarm, text }] if swarm == "W1" && text == &format!("before {pasted}")));
    }

    #[test]
    fn tasks_and_chat_follow_the_active_swarm_and_a_message_goes_to_it() {
        let mut inbox = control_inbox();
        let watched = |inbox: &mut Inbox| -> Vec<String> {
            inbox
                .outbox
                .drain(..)
                .filter_map(|m| match m {
                    Outgoing::Board { swarm } => Some(swarm),
                    _ => None,
                })
                .collect()
        };
        // The first swarm with seats is active from the start, and the Mac is asked.
        assert_eq!(watched(&mut inbox), ["W1"]);
        inbox.receive(Incoming::Board(json!({
            "swarm": "W1",
            "tasks": [{"id": "T1", "title": "Fix the header", "status": "open", "assignee": "Vesper"}],
            "messages": [{"id": "M1", "from": "Vesper", "role": "oracle", "operator": false, "text": "landed it", "ts_ms": 0}],
        })));
        let frame = inbox.layout(SCREEN, Rect::new(0., 0., 390., 4000.));
        frame.draw.validate().unwrap();
        let texts: String = frame
            .draw
            .primitives
            .iter()
            .filter_map(|p| match p {
                Prim::Text { text, .. } => Some(text.as_ref()),
                _ => None,
            })
            .collect::<Vec<&str>>()
            .join("")
            .to_lowercase();
        for want in ["tasks", "chat", "fix the header", "landed it", "message term", "oracle"] {
            assert!(texts.contains(want), "{want} missing from {texts}");
        }
        assert!(!texts.contains("unknown"), "every author has a role: {texts}");
        let row = centre(&frame, |a| matches!(a, Action::Task(_, id, _) if id == "T1"));
        inbox.act(frame.hit(row).unwrap());
        assert_eq!(inbox.open_task.take(), Some(("W1".into(), "T1".into(), "Fix the header".into())));
        // Folding Tasks hides its rows.
        let fold = centre(&frame, |a| matches!(a, Action::Panel(0)));
        inbox.act(frame.hit(fold).unwrap());
        let frame = inbox.layout(SCREEN, Rect::new(0., 0., 390., 4000.));
        assert!(!frame.draw.primitives.iter().any(
            |p| matches!(p, Prim::Text { text, .. } if text.contains("Fix the header"))
        ));
        // A message written from Chat goes to the swarm.
        let write = centre(&frame, |a| matches!(a, Action::Write(id) if id == "W1"));
        inbox.act(frame.hit(write).unwrap());
        inbox.type_text("status?");
        inbox.submit();
        assert!(inbox.outbox.iter().any(
            |m| matches!(m, Outgoing::Say { swarm, text } if swarm == "W1" && text == "status?")
        ));
        // A tap on another swarm's name makes it active and asks for its board; the
        // old board is not shown for it.
        inbox.outbox.clear();
        inbox.act(Action::Activate("W2".into()));
        assert_eq!(watched(&mut inbox), ["W2"]);
        let frame = inbox.layout(SCREEN, Rect::new(0., 0., 390., 4000.));
        assert!(!frame.draw.primitives.iter().any(
            |p| matches!(p, Prim::Text { text, .. } if text.contains("landed it"))
        ));
    }

    #[test]
    fn assigned_task_row_opens_document_from_under_its_seat() {
        let mut inbox = control_inbox();
        inbox.receive(Incoming::Board(json!({
            "swarm": "W1",
            "tasks": [
                {"id":"T1","title":"Task under Vesper","status":"claimed","assignee":"vesper"},
                {"id":"T2","title":"Task under Corvin","status":"open","assignee_id":"A2"},
                {"id":"T3","title":"Finished task","status":"done","assignee":"vesper"}
            ]
        })));
        let frame = inbox.layout(SCREEN, Rect::new(0., 0., 390., 4000.));
        let first = centre(&frame, |a| matches!(a, Action::Seat(id) if id == "A1"));
        let task = centre(&frame, |a| matches!(a, Action::Task(_, id, _) if id == "T1"));
        let second = centre(&frame, |a| matches!(a, Action::Seat(id) if id == "A2"));
        let second_task = centre(&frame, |a| matches!(a, Action::Task(_, id, _) if id == "T2"));
        assert!(first[1] < task[1] && task[1] < second[1] && second[1] < second_task[1]);
        inbox.act(frame.hit(task).unwrap());
        assert_eq!(inbox.open_task.take(), Some(("W1".into(), "T1".into(), "Task under Vesper".into())));
    }

    #[test]
    fn chat_paints_near_the_viewport_and_refreshes_when_the_board_changes() {
        let mut inbox = control_inbox();
        let swarm = inbox.active.clone().unwrap();
        let body = "The desktop sent a long update for this swarm. ".repeat(12);
        let board = |tag: &str| {
            let messages: Vec<_> = (0..30)
                .map(|i| json!({
                    "id": format!("m{i}"),
                    "from": "oracle",
                    "role": "oracle",
                    "text": format!("{tag}{i:02}. {body}"),
                }))
                .collect();
            Incoming::Board(json!({"swarm":swarm, "messages":messages}))
        };
        inbox.receive(board("old"));
        inbox.layout(SCREEN, SAFE);
        assert!(inbox.scroll_to(f32::MAX));
        assert!(!inbox.scroll_to(f32::MAX));
        let bottom = inbox.layout(SCREEN, SAFE);
        let has = |frame: &Frame, text: &str| labels(frame).iter().any(|label| label.contains(text));
        assert!(has(&bottom, "old29"), "{:?}", labels(&bottom));
        assert!(!has(&bottom, "old00"));
        assert!(bottom.controls.iter().any(|(_, action)| matches!(action, Action::Write(_))));
        bottom.draw.validate().unwrap();

        inbox.receive(board("new"));
        let updated = inbox.layout(SCREEN, SAFE);
        assert!(has(&updated, "new29"));
        assert!(!has(&updated, "old29"));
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
        let frame = inbox.layout(SCREEN, SAFE);
        assert!(labels(&frame).contains(&"Starting bboxy450-harness…"));
        inbox.receive(Incoming::Done {
            op_id: op,
            error: Some("no folder".into()),
        });
        let frame = inbox.layout(SCREEN, SAFE);
        assert!(labels(&frame).contains(&"Starting bboxy450-harness: no folder"));
    }

    #[test]
    fn long_profile_catalog_keeps_cancel_visible_and_spawns_the_selected_profile() {
        let mut inbox = control_inbox();
        let mut catalog: Value = serde_json::from_str(CATALOG).unwrap();
        catalog["profiles"] = json!((1..=30).map(|n| format!("profile-{n:02}")).collect::<Vec<_>>());
        catalog["default_profile"] = json!("profile-01");
        inbox.receive(Incoming::Catalog(catalog));
        inbox.act(Action::Menu(Step::Harness {
            swarm: Some("W1".into()),
            cwd: None,
        }));
        assert!(pick(&mut inbox, "bboxy450-harness").is_none());
        assert!(pick(&mut inbox, "executor").is_none());
        let top = inbox.layout(SCREEN, SAFE);
        assert!(labels(&top).contains(&"Mac default"));
        assert!(labels(&top).contains(&"Cancel"));
        assert!(!labels(&top).contains(&"profile-30"));
        assert!(inbox.scroll_to(f32::MAX));
        let bottom = inbox.layout(SCREEN, SAFE);
        bottom.draw.validate().unwrap();
        assert!(labels(&bottom).contains(&"Cancel"));
        let point = centre(&bottom, |action| matches!(action, Action::Pick(30)));
        let action = bottom.hit(point).expect("the last profile is on screen");
        inbox.act(action);
        let Some(Outgoing::Control(request)) = inbox.outbox.pop() else {
            panic!("spawn request");
        };
        assert_eq!(request["spawn"]["profile"], "profile-30");
        assert_eq!(request["spawn"]["role"], "executor");
        assert_eq!(request["spawn"]["swarm"], "W1");
        assert_eq!(inbox.scroll_position(), 0.);
    }

    #[test]
    fn a_swarm_rename_uses_the_mac_capability_and_control_result() {
        let mut inbox = control_inbox();
        let swarm = Step::Swarm {
            swarm: "W1".into(),
            name: "term".into(),
        };
        inbox.receive(Incoming::Catalog(json!({"harnesses": []})));
        inbox.act(Action::Menu(swarm.clone()));
        assert!(!labels(&inbox.layout(SCREEN, SAFE)).contains(&"Rename swarm"));

        inbox.receive(Incoming::Catalog(serde_json::from_str(CATALOG).unwrap()));
        inbox.act(Action::Menu(swarm.clone()));
        assert!(pick(&mut inbox, "Rename swarm").is_none());
        inbox.submit();
        assert!(inbox.editing());
        inbox.type_text("Discarded");
        inbox.act(Action::CancelDraft);
        assert!(!inbox.editing() && inbox.outbox.is_empty());

        inbox.act(Action::Menu(swarm));
        assert!(pick(&mut inbox, "Rename swarm").is_none());
        assert!(labels(&inbox.layout(SCREEN, SAFE)).contains(&"New swarm name"));
        inbox.type_text("  Builds 🐝  ");
        inbox.submit();
        let Some(Outgoing::Control(request)) = inbox.outbox.pop() else {
            panic!("rename request");
        };
        assert_eq!(request["rename"]["swarm"], "W1");
        assert_eq!(request["rename"]["name"], "Builds 🐝");
        let op_id = request["rename"]["op_id"].as_str().unwrap();
        assert_eq!(op_id.len(), 26);
        inbox.receive(Incoming::Done {
            op_id: op_id.into(),
            error: Some("swarm is archived".into()),
        });
        assert!(labels(&inbox.layout(SCREEN, SAFE)).contains(&"Renaming swarm: swarm is archived"));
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
        let frame = inbox.layout(SCREEN, SAFE);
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
        let frame = inbox.layout(SCREEN, SAFE);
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
        let before = inbox.layout(SCREEN, SAFE);
        assert_eq!(
            labels(&before),
            ["Not paired · scan the QR code on your Mac"],
            "an unpaired app shows what to do and nothing else"
        );

        let mut inbox = Inbox::paired("Studio");
        inbox.now = 1_000_000;
        inbox.receive(Incoming::Usage(usage.clone()));
        let dialing = inbox.layout(SCREEN, SAFE);
        assert!(
            labels(&dialing).contains(&"Connecting to Studio…"),
            "a link that is not up says so above the card"
        );
        inbox.receive(Incoming::Status("Connected to Studio".into()));
        let frame = inbox.layout(SCREEN, SAFE);
        let text = labels(&frame);
        for want in ["STUDIO", "CPU", "93%", "Claude", "Weekly (Fable)", "77% Used", "At this pace, limit before reset", "Codex"] {
            assert!(text.contains(&want), "{want}: {text:?}");
        }
        assert!(
            !text.iter().any(|t| t.contains("Connected to") || t.contains("Click to refresh")),
            "the card names the Mac; nothing repeats it and nothing asks for a click: {text:?}"
        );
    }

    #[test]
    fn every_swarm_and_every_mac_has_a_card() {
        let mut inbox = Inbox::paired("Studio");
        inbox.receive(Incoming::Status("Connected to Studio".into()));
        inbox.receive(Incoming::Swarms(vec![
            json!({"id": "W1", "name": "term", "cwd": "/Users/me/dev/bboxy450-term"}),
            json!({"id": "W2", "name": null, "cwd": "/Users/me/dev/games"}),
        ]));
        inbox.receive(Incoming::Seats(vec![json!({
            "id": "S1", "generation": 1, "name": "Vesper", "role": "solo", "swarm": "W1",
            "swarm_name": "term", "harness": "bboxy450-harness", "rich": true,
        })]));
        inbox.peers = vec![Peer {
            name: "Laptop".into(),
            online: false,
            seats: 3,
            usage: Some(json!({"machine": {"cpu": 4, "memory": 30, "disk": 50}})),
        }];
        let frame = inbox.layout(SCREEN, SAFE);
        let text = labels(&frame);
        for want in ["TERM", "cwd: bboxy450-term", "GAMES", "cwd: games", "LAPTOP", "DISK"] {
            assert!(text.contains(&want), "{want}: {text:?}");
        }
        assert!(
            !text.iter().any(|t| t.contains('⌘') || *t == "Default"),
            "no keyboard badge and no folder reset on a phone: {text:?}"
        );
        assert!(
            !text.contains(&"Claude"),
            "another Mac shows its machine meters, not its accounts"
        );

        // A tap on the other Mac asks the app to open it; a hold offers to forget it.
        let peer = frame
            .controls
            .iter()
            .find(|(_, action)| matches!(action, Action::Machine(0)))
            .map(|(_, action)| action.clone())
            .expect("the other Mac is a control");
        inbox.act(peer);
        assert_eq!(inbox.switch.take(), Some(0));
        let menu = frame
            .holds
            .iter()
            .find(|(_, a)| matches!(a, Action::Menu(Step::Machine { peer: Some(0), .. })))
            .map(|(_, action)| action.clone())
            .expect("the other Mac has a menu");
        inbox.act(menu);
        inbox.act(Action::Pick(0));
        assert_eq!(inbox.forget.take(), Some(Some(0)));
        assert_eq!(inbox.peer().seats, 1);
    }

    // A laptop on another network, paired last, opens first and cannot be
    // reached: the phone opens the first reachable Mac instead. Not while the
    // open Mac is still connecting, not when the person opened it on purpose,
    // and not when no other Mac is up.
    #[test]
    fn an_unreachable_mac_yields_to_a_reachable_one_unless_chosen() {
        for (open_down, chosen, parked, want) in [
            (true, false, vec![false, true, true], Some(1)),
            (false, false, vec![true], None),
            (true, true, vec![true], None),
            (true, false, vec![false, false], None),
            (true, false, vec![], None),
        ] {
            assert_eq!(reachable_instead(open_down, chosen, parked.clone()), want, "{open_down} {chosen} {parked:?}");
        }
        let mut inbox = Inbox::paired("laptop");
        assert!(!inbox.unreachable(), "connecting is not unreachable");
        inbox.receive(Incoming::Status("laptop unreachable · timed out".into()));
        assert!(inbox.unreachable());
        inbox.receive(Incoming::Status("Connected to laptop".into()));
        assert!(!inbox.unreachable() && inbox.online());
    }
}
