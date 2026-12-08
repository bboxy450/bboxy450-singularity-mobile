// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-Respectful-Slop-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md
//! One seat's harness output on the phone: the harness's own view.
//!
//! `HarnessView` and `Bridge` are bboxy450-harness's GUI frontend, the code the Mac
//! pane runs. Nothing here draws a transcript, a composer or an approval: this file
//! feeds the view touches, keys and its size, and hands its frame to the renderer.
//!
//! Adapted from bboxy450-term `crates/bboxy450-term/src/rich_pane.rs` (the worker loop,
//! pointer routing and `shift_list`), https://github.com/bboxy450/bboxy450-term.
//! Policy: https://github.com/bboxy450/bboxy450-term/blob/main/ATTRIBUTION.md

use crate::link::Pair;
use crate::relay::{self, Relay};
use bboxy450_harness::frontends::gui::{
    anim::Clock,
    attachments::Intake,
    bridge::Bridge,
    view::{Action, HarnessView},
};
use bboxy450_harness::protocol::Op;
use bbt_render::chrome::icons::Image;
use bbt_ui::{self as ui, modules::composer};
use bbt_ui_model::{
    draw::{DrawList, Prim},
    layout::Rect,
};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) enum Input {
    /// The bridge has events, or an animation frame is due.
    Wake,
    Insert(String),
    /// Dictation in progress: replaces the previous partial text.
    Preedit(String),
    Commit(String),
    Backspace,
    Enter,
    Tap([f32; 2]),
    /// A finger moved by `dy` points at `at`.
    Drag([f32; 2], f32),
    Size([f32; 2]),
    Dark(bool),
    Png(Vec<u8>),
    /// A file to put on the Mac; its path there is inserted into the draft.
    File(String, Vec<u8>),
}

/// What the app paints: the view's frame at its own origin.
#[derive(Clone, Default)]
pub(crate) struct Shot {
    pub(crate) list: DrawList,
    pub(crate) over: DrawList,
    pub(crate) images: Vec<Arc<Image>>,
    /// The composer has focus: the system keyboard should be up.
    pub(crate) keyboard: bool,
    pub(crate) size: [f32; 2],
}

pub(crate) struct SeatView {
    pub(crate) seat: String,
    tx: Sender<Input>,
    latest: Arc<Mutex<Option<Shot>>>,
    pub(crate) shot: Shot,
}

struct Signal(Mutex<Sender<Input>>);
impl bbt_rt::Waker for Signal {
    fn wake(&self) {
        let _ = self.0.lock().unwrap().send(Input::Wake);
    }
}

impl SeatView {
    pub(crate) fn open(
        pair: Pair,
        seat: String,
        dir: &Path,
        size: [f32; 2],
        dark: bool,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let relay = Relay::start(pair.clone(), seat.clone(), dir)?;
        let (tx, rx) = channel();
        let latest = Arc::new(Mutex::new(None));
        let (out, own) = (latest.clone(), tx.clone());
        std::thread::Builder::new()
            .name("bboxy-seat".into())
            .spawn(move || run(relay, pair, rx, own, out, size, dark, wake))?;
        Ok(Self {
            seat,
            tx,
            latest,
            shot: Shot::default(),
        })
    }

    pub(crate) fn send(&self, input: Input) {
        let _ = self.tx.send(input);
    }

    /// Take the newest frame; true when there was one.
    pub(crate) fn drain(&mut self) -> bool {
        match self.latest.lock().unwrap().take() {
            Some(shot) => {
                self.shot = shot;
                true
            }
            None => false,
        }
    }
}

fn hit(r: Rect, at: [f32; 2]) -> bool {
    at[0] >= r.x && at[0] < r.right() && at[1] >= r.y && at[1] < r.bottom()
}

fn send_draft(view: &mut HarnessView, bridge: &Bridge) {
    if view.composer.view.text.trim() == "/stop" {
        view.edit(ui::text_edit::Command::SelectAll);
        view.edit(ui::text_edit::Command::Insert("/interrupt".into()));
    }
    view.activate(Action::Send, bridge);
}

#[allow(clippy::too_many_arguments)]
fn run(
    relay: Relay,
    pair: Pair,
    rx: Receiver<Input>,
    own: Sender<Input>,
    out: Arc<Mutex<Option<Shot>>>,
    mut size: [f32; 2],
    mut dark: bool,
    wake: impl Fn(),
) {
    // The bridge spawns its connection on the shared runtime.
    let _runtime = bbt_rt::handle().enter();
    let mut bridge = Bridge::new(Arc::new(Signal(Mutex::new(own.clone()))));
    let mut view = HarnessView::default();
    view.anim = Clock::live(false);
    bridge.connect(relay.socket.clone(), None);
    view.invalidate();
    let started = Instant::now();
    let mut keyboard = false;
    loop {
        let first = match view.anim.next_frame() {
            Some(ms) => {
                match rx.recv_timeout(Duration::from_secs_f32((ms / 1000.).max(1. / 60.))) {
                    Ok(input) => Some(input),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            None => match rx.recv() {
                Ok(input) => Some(input),
                Err(_) => return,
            },
        };
        let mut batch: Vec<Input> = first.into_iter().collect();
        while batch.len() < 64 {
            match rx.try_recv() {
                Ok(input) => batch.push(input),
                Err(_) => break,
            }
        }
        view.anim.tick(started.elapsed().as_secs_f32() * 1000.);
        let theme = if dark {
            ui::Theme::Dark
        } else {
            ui::Theme::Light
        };
        view.set_theme(theme);
        bridge.set_appearance(theme, view.theme_revision());
        bridge.drain(Duration::from_micros(300));
        view.update_inputs(&bridge);
        for input in batch {
            match input {
                Input::Wake => {}
                Input::Size(next) => size = next,
                Input::Dark(next) => dark = next,
                Input::Insert(text) => view.edit(ui::text_edit::Command::Insert(text)),
                Input::Preedit(text) => {
                    view.edit(ui::text_edit::Command::Preedit { text, caret: None })
                }
                Input::Commit(text) => view.edit(ui::text_edit::Command::Commit(text)),
                Input::Backspace => view.edit(ui::text_edit::Command::Delete { backwards: true }),
                Input::Enter => {
                    if !view.approval_key(ui::modules::approval::Key::Enter, &bridge)
                        && !view.run_completion(&bridge)
                    {
                        view.edit(ui::text_edit::Command::Insert("\n".into()));
                    }
                }
                Input::Png(bytes) => view.intake(Intake::Png(bytes), &bridge),
                Input::File(name, bytes) => {
                    // Off this thread: an upload may take as long as the network does.
                    let (pair, own) = (pair.clone(), own.clone());
                    let _ = std::thread::Builder::new()
                        .name("bboxy-upload".into())
                        .spawn(move || {
                            let text = match relay::upload(&pair, "file", &name, &bytes) {
                                Ok(path) => format!("{path} "),
                                Err(error) => format!("[{name} not uploaded: {error}] "),
                            };
                            let _ = own.send(Input::Insert(text));
                        });
                }
                Input::Drag(at, dy) => {
                    view.wheel(at, dy);
                }
                Input::Tap(at) => {
                    if let Some((_, action)) = view
                        .frame
                        .actions
                        .iter()
                        .find(|(r, _)| hit(*r, at))
                        .cloned()
                    {
                        if matches!(action, Action::Stop | Action::StopAt(_)) {
                            if matches!(action, Action::StopAt(epoch) if epoch != bridge.state.transcript.epoch)
                            {
                                view.notice = Some("Session replaced".into());
                                view.invalidate();
                            } else {
                                let _ = bridge.send(Op::Interrupt { turn: None });
                            }
                        } else {
                            view.activate(action, &bridge);
                        }
                    } else if let Some(layout) = &view.frame.layout
                        && let Ok(regions) = composer::Regions::new(layout)
                    {
                        match regions.hit(at) {
                            Some(composer::Hit::Send) => {
                                if view.send_stops(&bridge.state) {
                                    view.activate(Action::Interrupt, &bridge);
                                } else {
                                    send_draft(&mut view, &bridge);
                                }
                            }
                            Some(composer::Hit::Body) => {
                                view.composer
                                    .handle(composer::Command::Focus(composer::Field::Body));
                                view.invalidate();
                                keyboard = true;
                            }
                            _ => keyboard = false,
                        }
                    } else {
                        keyboard = false;
                    }
                }
            }
        }
        view.focused = true;
        bridge.set_width(size[0]);
        let frame = match view.render(&bridge.state, size) {
            Ok(frame) => Some((frame.list.clone(), frame.over.clone())),
            Err(_) => None,
        };
        view.request_visible_rows(&bridge);
        let Some((list, over)) = frame else { continue };
        let mut images = view.attachment_images();
        images.extend(view.transcript_images());
        *out.lock().unwrap() = Some(Shot {
            list,
            over,
            images,
            keyboard,
            size,
        });
        wake();
    }
}

fn shift_rect(r: &mut Rect, at: [f32; 2]) {
    r.x += at[0];
    r.y += at[1];
}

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
