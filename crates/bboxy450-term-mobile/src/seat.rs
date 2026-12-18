// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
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
use crate::scroll::Momentum;
use bboxy450_harness::frontends::gui::{
    anim::Clock,
    attachments::Intake,
    bridge::{Bridge, Retained},
    model::Transcript,
    view::{Action, HarnessView},
};
use bboxy450_harness::protocol::Op;
use bbt_render::chrome::icons::Image;
use bbt_ui::{self as ui, modules::composer};
use bbt_ui_model::{draw::DrawList, layout::Rect};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Normal live attach and the first, bounded read of an idle seat.
const CATCH_UP_ITEMS: u32 = 20;

pub(crate) enum Input {
    /// The bridge has events, or an animation frame is due.
    Wake,
    Insert(String),
    Backspace,
    Enter,
    Tap([f32; 2]),
    /// A finger moved by `dy` points at `at`.
    Drag([f32; 2], f32),
    Fling([f32; 2], Momentum),
    StopScroll,
    Size([f32; 2]),
    Dark(bool),
    Png(Vec<u8>),
    /// A file to put on the Mac; once there it is attached by path, as on the desktop.
    File(String, Vec<u8>),
    /// A file now on the Mac at this path, of this many bytes.
    Uploaded(std::path::PathBuf, u64),
}

/// What the app paints: the view's frame at its own origin.
#[derive(Clone, Default)]
pub(crate) struct Shot {
    pub(crate) list: DrawList,
    pub(crate) over: DrawList,
    pub(crate) images: Vec<Arc<Image>>,
    /// The composer has focus: the system keyboard should be up.
    pub(crate) keyboard: bool,
    pub(crate) mic: Option<Rect>,
    /// The attach button left of the microphone.
    pub(crate) clip: Option<Rect>,
    #[cfg(target_os = "ios")]
    pub(crate) draft: Option<Rect>,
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
        idle: bool,
        dir: &Path,
        size: [f32; 2],
        dark: bool,
        wake: impl Fn() + Send + 'static,
        #[cfg(target_os = "ios")] swarm: String,
    ) -> std::io::Result<Self> {
        let relay = Relay::start(pair.clone(), seat.clone(), dir)?;
        let (tx, rx) = channel();
        let latest = Arc::new(Mutex::new(None));
        let (out, own) = (latest.clone(), tx.clone());
        std::thread::Builder::new()
            .name("bboxy-seat".into())
            .spawn(move || run(relay, pair, idle, rx, own, out, size, dark, wake,
                #[cfg(target_os = "ios")]
                swarm,
            ))?;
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

pub(crate) fn hit(r: Rect, at: [f32; 2]) -> bool {
    at[0] >= r.x && at[0] < r.right() && at[1] >= r.y && at[1] < r.bottom()
}

fn send_draft(view: &mut HarnessView, bridge: &Bridge) {
    if view.composer.view.text.trim() == "/stop" {
        view.edit(ui::text_edit::Command::SelectAll);
        view.edit(ui::text_edit::Command::Insert("/interrupt".into()));
    }
    view.activate(Action::Send, bridge);
}

/// The sparse replay keeps every turn boundary, even when tool items push the
/// conversation out of the tail. Resume before the older of the last two user
/// turns if either contains a gap. The ordinary bridge joins that suffix to live.
async fn recent_history(socket: &Path, start: &mut Option<Transcript>) -> Option<Transcript> {
    use bboxy450_harness::{
        frontends::gui::model::Effect,
        gateway::unix::UnixClient,
        protocol::{Event, TurnOrigin},
    };
    let (_client, mut replay) = UnixClient::discover(socket, None, false, false).await.ok()?;
    let hello = replay.hello();
    let head = hello.head;
    let mut model = Transcript::default();
    model.hello(hello.meta.session, hello.epoch);
    *start = Some(model.clone());
    let mut recent = std::collections::VecDeque::with_capacity(2);
    let mut last_omitted = 0;
    while model.cursor < head {
        let event = replay.recv().await?;
        if let Some(seq) = event.seq
            && seq.0 > model.cursor.0.saturating_add(1)
        {
            last_omitted = seq.0 - 1;
        }
        if matches!(event.event, Event::TurnStarted { origin: None | Some(TurnOrigin::User), .. }) {
            if recent.len() == 2 {
                recent.pop_front();
            }
            recent.push_back(model.clone());
        }
        if model.apply(&event) != Effect::None || model.closed {
            return None;
        }
    }
    let before_turns = recent.pop_front().or_else(|| start.take())?;
    Some(if last_omitted > before_turns.cursor.0 { before_turns } else { model })
}

#[allow(clippy::too_many_arguments)]
fn run(
    relay: Relay,
    pair: Pair,
    idle: bool,
    rx: Receiver<Input>,
    own: Sender<Input>,
    out: Arc<Mutex<Option<Shot>>>,
    mut size: [f32; 2],
    mut dark: bool,
    wake: impl Fn(),
    #[cfg(target_os = "ios")] swarm: String,
) {
    // The bridge spawns its connection on the shared runtime.
    let _runtime = bbt_rt::handle().enter();
    let mut bridge = Bridge::new(Arc::new(Signal(Mutex::new(own.clone()))));
    let mut view = HarnessView::default();
    view.anim = Clock::live(false);
    bboxy450_harness::gateway::unix::UnixClient::set_catch_up(CATCH_UP_ITEMS);
    #[cfg(target_os = "ios")]
    bridge.set_image_preparation(Some(crate::mobile::inline::preparation(swarm, pair.clone())));
    let history = if idle {
        bbt_rt::handle().block_on(async {
            let mut start = None;
            // On a slow link, let the live bridge continue streaming immediately
            // from the known session start instead of accepting an incomplete tail.
            tokio::time::timeout(Duration::from_secs(4), recent_history(&relay.socket, &mut start))
                .await
                .unwrap_or(start)
        })
    } else {
        None
    };
    if let Some(transcript) = history {
        bridge.reattach(relay.socket.clone(), Retained {
            transcript: Arc::new(transcript),
            prepared: None,
        });
    } else {
        bridge.connect(relay.socket.clone(), None);
    }
    view.invalidate();
    let started = Instant::now();
    let mut keyboard = false;
    let mut momentum: Option<([f32; 2], Momentum)> = None;
    let mut stopped_scroll = false;
    loop {
        let wait = [
            view.anim
                .next_frame()
                .map(|ms| Duration::from_secs_f32((ms / 1000.).max(1. / 60.))),
            momentum
                .as_ref()
                .map(|(_, motion)| motion.deadline().saturating_duration_since(Instant::now())),
        ]
        .into_iter()
        .flatten()
        .min();
        let first = match wait {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(input) => Some(input),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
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
                            let input = match relay::upload(&pair, "file", &name, &bytes) {
                                Ok(path) => Input::Uploaded(path.into(), bytes.len() as u64),
                                Err(error) => {
                                    Input::Insert(format!("[{name} not uploaded: {error}] "))
                                }
                            };
                            let _ = own.send(input);
                        });
                }
                Input::Uploaded(path, bytes) => {
                    view.intake(Intake::Remote { path, bytes }, &bridge)
                }
                Input::Drag(at, dy) => {
                    view.wheel(at, dy);
                }
                Input::Fling(at, motion) => momentum = Some((at, motion)),
                Input::StopScroll => stopped_scroll = momentum.take().is_some(),
                Input::Tap(at) => {
                    if std::mem::take(&mut stopped_scroll) {
                        continue;
                    }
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
        if let Some((at, motion)) = &mut momentum
            && let Some(delta) = motion.step(Instant::now())
            && (!view.wheel(*at, delta) || motion.finished())
        {
            momentum = None;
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
            mic: view.frame.layout.as_ref()
                .and_then(|layout| composer::Regions::new(layout).ok())
                .and_then(|regions| regions.mic),
            clip: view.frame.layout.as_ref()
                .and_then(|layout| composer::Regions::new(layout).ok())
                .and_then(|regions| regions.clip),
            #[cfg(target_os = "ios")]
            draft: view.frame.layout.as_ref()
                .and_then(|layout| composer::Regions::new(layout).ok())
                .map(|regions| regions.body),
            size,
        });
        wake();
    }
}
