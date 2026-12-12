// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! One worker runs a mobile artifact. The window consumes completed frames. A new revision
//! is swapped in on the same worker: it keeps the world when its layout matches, and the old
//! revision keeps playing if the new one fails to load or to draw its first frame.
use bboxy450_wasm::{Cart, Draw, Error, Input, Limits, Swap};
use std::time::{Duration, Instant};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

pub(crate) const MAX_BYTES: usize = 16 << 20;

// Pulley builds each new scene on this worker. A cold frame on a phone can
// exceed the desktop display budget, especially when iOS deschedules the app.
const PHONE_CALL_BUDGET: Duration = Duration::from_secs(8);

pub(crate) fn mobile_limits() -> Limits {
    Limits { call: PHONE_CALL_BUDGET, ..Limits::display_worker() }
}

fn call_error(stage: &str, error: Error) -> String {
    match error {
        Error::Timeout => format!("{stage} exceeded {} seconds", PHONE_CALL_BUDGET.as_secs()),
        other => format!("{stage}: {other}"),
    }
}

enum Request {
    Step(f32, Input),
    Replace(u64, Vec<u8>),
}

enum Reply {
    Frame(Result<Vec<Draw>, String>),
    /// A revision now plays; `kept` says whether it took the old world.
    Replaced { revision: u64, kept: bool, picture: Vec<Draw> },
    /// A revision was refused; the old one plays on.
    Refused { revision: u64, reason: String },
}

pub(crate) struct Cartridge {
    requests: SyncSender<Request>,
    frames: Receiver<Reply>,
    busy: bool,
    /// A replace is in flight; the next waits (in the caller's watch) until it answers.
    replacing: bool,
    /// A frame has played. Until then a revision waits in the caller's watch: if the first
    /// load fails, the worker exits and the next revision opens a new one instead of being lost.
    played: bool,
    pub(crate) picture: Vec<Draw>,
    /// The worker has stopped: nothing more will play.
    pub(crate) error: Option<String>,
    /// The revision playing after a replace, and whether it kept the world.
    pub(crate) revision: Option<(u64, bool)>,
    /// Why the last replace was refused, while the old revision plays on.
    pub(crate) refused: Option<String>,
}

impl Cartridge {
    pub(crate) fn open(bytes: Vec<u8>, wake: fn()) -> std::io::Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(std::io::Error::other("WASM artifact exceeds 16 MiB"));
        }
        // At most one step (`busy`) and one replace (`replacing`) are in flight: two slots.
        let (send, requests) = sync_channel::<Request>(2);
        let (completed, frames): (SyncSender<Reply>, _) = sync_channel(1);
        std::thread::Builder::new()
            .name("artifact-frame".into())
            .spawn(move || {
                let limits = mobile_limits();
                let start = Instant::now();
                let mut cart = match Cart::new(&bytes, &[], limits)
                    .map_err(|error| call_error("Loading cartridge", error))
                    .and_then(|mut cart| {
                        cart.init().map_err(|error| call_error("Initialization", error))?;
                        Ok(cart)
                    }) {
                    Ok(cart) => cart,
                    Err(reason) => {
                        let _ = completed.send(Reply::Frame(Err(reason)));
                        wake();
                        return;
                    }
                };
                let mut first = true;
                let mut last = Input::default();
                for request in requests {
                    let (dt, input) = match request {
                        Request::Step(dt, input) => (dt, input),
                        Request::Replace(revision, bytes) => {
                            let reply = match replace(&cart, &bytes, &last) {
                                Ok((next, kept, picture)) => {
                                    cart = next;
                                    Reply::Replaced { revision, kept, picture }
                                }
                                Err(reason) => Reply::Refused { revision, reason },
                            };
                            if completed.send(reply).is_err() {
                                break;
                            }
                            wake();
                            continue;
                        }
                    };
                    // A replace redraws with the last held input, never its tap: a tap
                    // counts once, in the step that carried it.
                    last = Input { tap: false, ..input.clone() };
                    let stage = if first { "First frame" } else { "Frame" };
                    let frame_start = Instant::now();
                    if first && std::env::var_os("BBOXY_TRACE_CARTRIDGE").is_some() {
                        eprintln!("BBOXY_FIRST_FRAME pid={}", std::process::id());
                    }
                    let frame = cart
                        .frame(dt, &input)
                        .map(<[Draw]>::to_vec)
                        .map_err(|error| call_error(stage, error));
                    if first && std::env::var_os("BBOXY_TRACE_CARTRIDGE").is_some() && frame.is_ok() {
                        eprintln!("BBOXY_CARTRIDGE_READY startup_ms={} first_frame_ms={}",
                            start.elapsed().as_millis(), frame_start.elapsed().as_millis());
                    }
                    first = false;
                    let failed = frame.is_err();
                    if completed.send(Reply::Frame(frame)).is_err() {
                        break;
                    }
                    wake();
                    if failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests: send,
            frames,
            busy: false,
            replacing: false,
            played: false,
            picture: Vec::new(),
            error: None,
            revision: None,
            refused: None,
        })
    }

    pub(crate) fn receive(&mut self) -> bool {
        let Ok(reply) = self.frames.try_recv() else {
            return false;
        };
        match reply {
            Reply::Frame(Ok(draws)) => {
                self.busy = false;
                self.played = true;
                self.picture = draws;
            }
            Reply::Frame(Err(reason)) => {
                self.busy = false;
                self.error = Some(reason);
            }
            Reply::Replaced { revision, kept, picture } => {
                self.replacing = false;
                self.revision = Some((revision, kept));
                self.refused = None;
                self.picture = picture;
            }
            Reply::Refused { revision, reason } => {
                self.replacing = false;
                self.refused = Some(format!("Revision {revision}: {reason}"));
            }
        }
        true
    }

    pub(crate) fn step(&mut self, dt: f32, input: &Input) -> bool {
        if self.busy || self.error.is_some() {
            return false;
        }
        if self.requests.try_send(Request::Step(dt, input.clone())).is_err() {
            return false;
        }
        self.busy = true;
        true
    }

    /// Whether this worker can take a revision now: it has played a frame, is running and
    /// has none in flight.
    pub(crate) fn ready_for_revision(&self) -> bool {
        self.played && self.error.is_none() && !self.replacing
    }

    /// Play `bytes` as `revision` on this worker; the answer arrives through `receive`.
    /// Refused (false) while another replace is in flight: the caller keeps the revision.
    pub(crate) fn replace(&mut self, revision: u64, bytes: Vec<u8>) -> bool {
        if !self.ready_for_revision() {
            return false;
        }
        if bytes.len() > MAX_BYTES {
            self.refused = Some(format!("Revision {revision}: WASM artifact exceeds 16 MiB"));
            return true;
        }
        if self.requests.try_send(Request::Replace(revision, bytes)).is_err() {
            return false;
        }
        self.replacing = true;
        true
    }
}

/// The full-screen player's stage, in points: the safe area below the Back bar. The guest's
/// width and height, its picture and its touch all use this one rectangle, so nothing it draws
/// sits under the status bar, the notch, the home indicator or the bar, in either orientation.
pub(crate) fn stage(safe: bbt_ui_model::layout::Rect, bar: f32) -> bbt_ui_model::layout::Rect {
    bbt_ui_model::layout::Rect::new(safe.x, safe.y + bar, safe.w.max(1.), (safe.h - bar).max(1.))
}

/// The rectangle the full-screen player uses for the guest's size, its picture and its
/// touch: the `stage` when the surface takes a copied picture, else the whole `screen`
/// (an older surface renders the guest over the full frame, so its input must match).
pub(crate) fn player_rect(
    screen: bbt_ui_model::layout::Rect,
    safe: bbt_ui_model::layout::Rect,
    bar: f32,
    copies: bool,
) -> bbt_ui_model::layout::Rect {
    if copies { stage(safe, bar) } else { screen }
}

/// Whether a finger pressed at `at` belongs to the guest: only inside its rectangle.
/// A finger it took keeps reporting its move, lift and cancel after it leaves.
pub(crate) fn takes_press(rect: bbt_ui_model::layout::Rect, at: [f32; 2]) -> bool {
    at[0] >= rect.x && at[0] < rect.right() && at[1] >= rect.y && at[1] < rect.bottom()
}

/// `stage` in whole pixels `[x, y, w, h]` of a `surface` that many pixels big, at `scale`
/// pixels per point; never empty and never past the surface's edge.
pub(crate) fn stage_pixels(stage: bbt_ui_model::layout::Rect, scale: f32, surface: [u32; 2]) -> [u32; 4] {
    let [sw, sh] = [surface[0].max(1), surface[1].max(1)];
    let x = ((stage.x * scale).round().max(0.) as u32).min(sw - 1);
    let y = ((stage.y * scale).round().max(0.) as u32).min(sh - 1);
    let w = ((stage.w * scale).round().max(1.) as u32).min(sw - x);
    let h = ((stage.h * scale).round().max(1.) as u32).min(sh - y);
    [x, y, w, h]
}

/// A screen point (in points) in the stage's own top-left coordinates.
pub(crate) fn on_stage(stage: bbt_ui_model::layout::Rect, at: [f32; 2]) -> [f32; 2] {
    [at[0] - stage.x, at[1] - stage.y]
}

/// What one finger does on a cartridge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Contact {
    Press,
    Move,
    Release,
    /// The system took the touch, or the cartridge lost focus.
    Cancel,
}

/// One finger on a cartridge, at `at` in its logical top-left coordinates. A press is one tap
/// and holds `down`; moves follow the finger; a release lifts it; a cancel lifts it and
/// withdraws a tap no frame has delivered yet. The full-screen and inline players both use this.
pub(crate) fn contact(input: &mut Input, contact: Contact, at: [f32; 2]) {
    match contact {
        Contact::Press => {
            input.down = true;
            input.tap = true;
        }
        Contact::Move => {}
        Contact::Release => input.down = false,
        Contact::Cancel => {
            input.down = false;
            input.tap = false;
            return;
        }
    }
    [input.x, input.y] = at;
}

/// The next revision with the old world carried over when its layout matches, drawn once
/// with the last input. Nothing changes for the running revision if either step fails.
fn replace(cart: &Cart, bytes: &[u8], input: &Input) -> Result<(Cart, bool, Vec<Draw>), String> {
    let (mut next, swap) = cart
        .replacement(bytes)
        .map_err(|error| call_error("Loading revision", error))?;
    let picture = next
        .frame(0., input)
        .map_err(|error| call_error("First frame", error))?
        .to_vec();
    Ok((next, swap == Swap::Kept, picture))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_mobile_artifact_draws_its_first_frame() {
        let mut view =
            Cartridge::open(include_bytes!("../tests/sky.wasm").to_vec(), || {}).unwrap();
        assert!(view.step(0., &Input::default()));
        assert!(!view.step(0., &Input::default()));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while view.busy {
            view.receive();
            assert!(std::time::Instant::now() < end, "frame deadline");
            std::thread::yield_now();
        }
        assert_eq!(view.error, None);
        assert!(view.picture.contains(&Draw::Sky { rgb: 0xff0000 }));
    }

    /// A cartridge whose world is `taps, frames` at 64 (`size` bytes of state). Each frame
    /// adds the input's tap to `taps` and draws `sky(version << 20 | frames << 8 | taps)`
    /// and `sky(x)`, so the picture shows the world, the code and the touch it saw.
    fn counter(version: u32, size: u32, frame_tail: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
              (import "bboxy" "input" (func $input (param i32)))
              (import "bboxy" "sky" (func $sky (param i32)))
              (memory (export "memory") 1)
              (func (export "state") (result i32) i32.const 64)
              (func (export "state_size") (result i32) i32.const {size})
              (func (export "frame") (param f32)
                (call $input (i32.const 0))
                (i32.store (i32.const 64) (i32.add (i32.load (i32.const 64)) (i32.load (i32.const 28))))
                (i32.store (i32.const 68) (i32.add (i32.load (i32.const 68)) (i32.const 1)))
                {frame_tail}
                (call $sky (i32.or (i32.const {shifted})
                  (i32.or (i32.shl (i32.load (i32.const 68)) (i32.const 8)) (i32.load (i32.const 64)))))
                (call $sky (i32.trunc_f32_s (f32.load (i32.const 16))))))"#,
            shifted = version << 20,
        ))
        .unwrap()
    }

    /// `(version, frames, taps, x)` from the last picture.
    fn seen(view: &Cartridge) -> (u32, u32, u32, u32) {
        let skies: Vec<u32> = view
            .picture
            .iter()
            .filter_map(|draw| if let Draw::Sky { rgb } = draw { Some(*rgb) } else { None })
            .collect();
        assert_eq!(skies.len(), 2, "{:?}", view.picture);
        (skies[0] >> 20, (skies[0] >> 8) & 0xfff, skies[0] & 0xff, skies[1])
    }

    fn settle(view: &mut Cartridge) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while view.busy || view.receive() {
            view.receive();
            assert!(std::time::Instant::now() < end, "worker deadline");
            std::thread::yield_now();
        }
    }

    fn frame(view: &mut Cartridge, input: &Input) {
        assert!(view.step(1. / 60., input));
        settle(view);
        assert_eq!(view.error, None);
    }

    /// Wait for the worker's answer to a replace.
    fn answered(view: &mut Cartridge, revision: u64) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while view.revision.map(|(r, _)| r) != Some(revision)
            && !view.refused.as_deref().is_some_and(|r| r.starts_with(&format!("Revision {revision}:")))
        {
            view.receive();
            assert!(std::time::Instant::now() < end, "replace deadline");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_new_revision_keeps_the_world_and_a_bad_one_leaves_the_running_one_alone() {
        let mut view = Cartridge::open(counter(1, 8, ""), || {}).unwrap();
        // A tap at logical top-left coordinates, as the full-screen player sends it.
        let tap = Input { w: 390., h: 844., x: 120., y: 300., down: true, tap: true, ..Input::default() };
        let held = Input { tap: false, ..tap.clone() };
        frame(&mut view, &tap);
        frame(&mut view, &held);
        assert_eq!(seen(&view), (1, 2, 1, 120));

        // Revision 2 arrives while a step is in flight: it is queued, not dropped, and takes
        // the world. Its first frame redraws with the held input and never replays the tap.
        assert!(view.step(1. / 60., &tap));
        assert!(view.replace(2, counter(2, 8, "")));
        answered(&mut view, 2);
        settle(&mut view);
        assert_eq!(view.revision, Some((2, true)));
        frame(&mut view, &held);
        let (version, frames, taps, x) = seen(&view);
        assert_eq!((version, taps, x), (2, 2, 120), "two taps, each counted once");
        assert_eq!(frames, 5, "3 steps plus the new revision's first frame");

        // A load failure and a trapping first frame are refused; the world does not move.
        for (revision, bytes) in [(3, b"not wasm".to_vec()), (4, counter(9, 8, "unreachable"))] {
            assert!(view.replace(revision, bytes));
            answered(&mut view, revision);
            assert_eq!(view.revision, Some((2, true)));
            assert!(view.refused.as_deref().unwrap().starts_with(&format!("Revision {revision}:")));
            assert_eq!(view.error, None, "the running revision plays on");
        }
        frame(&mut view, &held);
        assert_eq!(seen(&view), (2, 6, 2, 120), "refusals neither advanced nor reset the world");

        // A later good revision recovers and clears the refusal.
        assert!(view.replace(5, counter(3, 8, "")));
        answered(&mut view, 5);
        assert_eq!((view.revision, view.refused.as_deref()), (Some((5, true)), None));
        frame(&mut view, &Input { x: 7., ..held.clone() });
        assert_eq!(seen(&view), (3, 8, 2, 7));

        // A revision with another world layout starts fresh.
        assert!(view.replace(6, counter(4, 12, "")));
        answered(&mut view, 6);
        assert_eq!(view.revision, Some((6, false)));
        frame(&mut view, &held);
        assert_eq!(seen(&view), (4, 2, 0, 120));
    }

    #[test]
    fn a_finger_presses_once_follows_and_lifts_and_a_cancel_withdraws_its_tap() {
        let mut input = Input::default();
        contact(&mut input, Contact::Press, [10., 20.]);
        assert!(input.down && input.tap && (input.x, input.y) == (10., 20.));
        input.tap = false; // a frame delivered the tap
        contact(&mut input, Contact::Move, [30., 40.]);
        assert!(input.down && !input.tap && (input.x, input.y) == (30., 40.));
        contact(&mut input, Contact::Release, [31., 41.]);
        assert!(!input.down && !input.tap && (input.x, input.y) == (31., 41.));

        // Cancelled before any frame ran: no tap, nothing held, the last real point kept.
        contact(&mut input, Contact::Press, [5., 6.]);
        contact(&mut input, Contact::Cancel, [-1., -1.]);
        assert!(!input.down && !input.tap && (input.x, input.y) == (5., 6.));

        // On the real worker: a held press steers, a cancelled press never counts as a tap.
        let mut view = Cartridge::open(counter(1, 8, ""), || {}).unwrap();
        let mut input = Input::default();
        contact(&mut input, Contact::Press, [12., 0.]);
        contact(&mut input, Contact::Cancel, [0., 0.]);
        frame(&mut view, &input);
        assert_eq!(seen(&view), (1, 1, 0, 12));
        contact(&mut input, Contact::Press, [40., 0.]);
        frame(&mut view, &input);
        input.tap = false;
        contact(&mut input, Contact::Move, [80., 0.]);
        frame(&mut view, &input);
        assert_eq!(seen(&view), (1, 3, 1, 80));
    }

    #[test]
    fn one_revision_at_a_time_while_steps_and_taps_go_on() {
        let mut view = Cartridge::open(counter(1, 8, ""), || {}).unwrap();
        let tap = Input { x: 5., tap: true, down: true, ..Input::default() };
        let held = Input { tap: false, ..tap.clone() };
        frame(&mut view, &held);

        // A burst while a step is in flight: the first revision (bad) is taken; the next waits
        // with its sender until the first answers.
        assert!(view.step(1. / 60., &tap));
        assert!(view.replace(2, counter(9, 8, "unreachable")));
        assert!(!view.ready_for_revision());
        assert!(!view.replace(3, counter(3, 8, "")), "a second replace waits");
        answered(&mut view, 2);
        settle(&mut view);
        assert!(view.refused.is_some() && view.ready_for_revision());
        // Steps and taps went on: the tap that rode the in-flight step counted once.
        frame(&mut view, &held);
        assert_eq!(seen(&view), (1, 3, 1, 5));

        // The waiting good revision now goes through and keeps the world.
        assert!(view.replace(3, counter(3, 8, "")));
        answered(&mut view, 3);
        assert_eq!((view.revision, view.refused.as_deref()), (Some((3, true)), None));
        frame(&mut view, &held);
        assert_eq!(seen(&view), (3, 5, 1, 5));
    }

    #[test]
    fn the_stage_is_the_safe_area_below_the_bar_in_portrait_and_landscape() {
        use bbt_ui_model::layout::Rect;
        // Portrait 390 x 844 at 3x: 47 points of status bar, 34 of home indicator.
        let portrait = stage(Rect::new(0., 47., 390., 763.), 40.);
        assert_eq!((portrait.x, portrait.y, portrait.w, portrait.h), (0., 87., 390., 723.));
        assert_eq!(stage_pixels(portrait, 3., [1170, 2532]), [0, 261, 1170, 2169]);
        assert_eq!(on_stage(portrait, [195., 87.]), [195., 0.]);
        assert_eq!(on_stage(portrait, [10., 810.]), [10., 723.], "the stage's bottom edge");
        // Landscape 844 x 390: the notch and the rounded corners inset both sides.
        let landscape = stage(Rect::new(47., 0., 750., 369.), 40.);
        assert_eq!((landscape.x, landscape.y, landscape.w, landscape.h), (47., 40., 750., 329.));
        assert_eq!(stage_pixels(landscape, 3., [2532, 1170]), [141, 120, 2250, 987]);
        assert_eq!(on_stage(landscape, [47., 40.]), [0., 0.]);
        // The guest's aspect is the stage's, not the screen's.
        assert!((landscape.w / landscape.h - 2250. / 987.).abs() < 0.01);
        // A stage that would spill past the surface is clipped, and never empty.
        assert_eq!(stage_pixels(Rect::new(380., 830., 50., 50.), 3., [1170, 2532]), [1140, 2490, 30, 42]);
        assert_eq!(stage_pixels(stage(Rect::new(0., 0., 10., 20.), 40.), 2., [20, 40]), [0, 39, 20, 1]);
    }

    #[test]
    fn the_player_uses_one_rect_chosen_by_the_surface() {
        use bbt_ui_model::layout::Rect;
        let screen = Rect::new(0., 0., 390., 844.);
        let safe = Rect::new(0., 47., 390., 763.);
        // A surface that takes a copy: the stage, below the bar.
        let staged = player_rect(screen, safe, 40., true);
        assert_eq!((staged.y, staged.h), (87., 723.));
        assert!(takes_press(staged, [10., 87.]));
        assert!(!takes_press(staged, [10., 60.]), "the bar and the status bar are not the guest's");
        assert!(!takes_press(staged, [10., 810.]), "nor is the home indicator");
        assert_eq!(on_stage(staged, [10., 87.]), [10., 0.]);
        // A legacy surface without copy: the guest has the whole frame, and input agrees.
        let full = player_rect(screen, safe, 40., false);
        assert_eq!((full.x, full.y, full.w, full.h), (0., 0., 390., 844.));
        assert!(takes_press(full, [10., 60.]) && takes_press(full, [389., 843.]));
        assert_eq!(on_stage(full, [10., 60.]), [10., 60.]);
        assert!(!takes_press(full, [390., 10.]), "right and bottom edges are outside");
    }

    #[test]
    fn a_revision_waits_for_the_first_answer_and_never_rides_a_dying_worker() {
        // A broken first load: until its answer, the worker takes no revision, so a good one
        // stays with the caller and opens a fresh worker once the failure is seen.
        let mut broken = Cartridge::open(b"not wasm".to_vec(), || {}).unwrap();
        assert!(!broken.ready_for_revision());
        assert!(!broken.replace(2, counter(2, 8, "")), "no revision before the first answer");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while broken.error.is_none() {
            broken.receive();
            assert!(std::time::Instant::now() < end, "load deadline");
            std::thread::yield_now();
        }
        assert!(!broken.ready_for_revision());
        let mut next = Cartridge::open(counter(2, 8, ""), || {}).unwrap();
        frame(&mut next, &Input::default());
        assert_eq!(seen(&next).0, 2);

        // A good first load becomes ready only after its first frame plays.
        let mut good = Cartridge::open(counter(1, 8, ""), || {}).unwrap();
        assert!(!good.ready_for_revision());
        frame(&mut good, &Input::default());
        assert!(good.ready_for_revision());
    }

    /// The number a generated kit shows on screen (`SCORE n`, `POINTS n`, `TAPPED n`, `COUNT n`).
    fn shown(view: &Cartridge) -> u32 {
        view.picture
            .iter()
            .find_map(|draw| match draw {
                Draw::Text { text, .. } => text.rsplit(' ').next()?.parse().ok(),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no number on screen: {:?}", view.picture))
    }

    /// The generated game (orbit) and screen (agenda) kits on the phone's worker: touch at
    /// logical top-left coordinates plays them, and revision 2 (same world, changed colours)
    /// keeps their worlds. Set BBOXY_SERVITOR_KITS to a directory with orbit-1.wasm,
    /// orbit-2.wasm, agenda-1.wasm and agenda-2.wasm; without it the test says so and stops.
    #[test]
    #[ignore = "needs generated kits: BBOXY_SERVITOR_KITS=DIR cargo nextest run --run-ignored only -E 'test(generated_)'"]
    fn generated_game_and_screen_play_by_touch_and_keep_their_worlds_on_a_new_revision() {
        let dir = std::env::var_os("BBOXY_SERVITOR_KITS")
            .map(std::path::PathBuf::from)
            .expect("BBOXY_SERVITOR_KITS must name the generated kit directory");
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();

        // Game: hold a finger below and right of the middle; it steers to the first coin.
        let mut game = Cartridge::open(read("orbit-1.wasm"), || {}).unwrap();
        let (w, h) = (390., 844.);
        let hold = Input { w, h, x: w / 2. + 0.3 * w, y: h / 2. + 0.3 * w, down: true, ..Input::default() };
        let first = Input { tap: true, ..hold.clone() };
        frame(&mut game, &first);
        assert_eq!(shown(&game), 0);
        for _ in 0..27 {
            frame(&mut game, &hold);
        }
        assert_eq!(shown(&game), 1, "touch steered the game to its first coin");
        let still = Input { w, h, ..Input::default() };
        frame(&mut game, &still);
        let before = game.picture.clone();
        assert!(game.replace(2, read("orbit-2.wasm")));
        answered(&mut game, 2);
        assert_eq!(game.revision, Some((2, true)));
        frame(&mut game, &still);
        assert_eq!(shown(&game), 1, "revision 2 kept the score");
        assert_ne!(game.picture, before, "revision 2's code is the one drawing");
        let boxes = |picture: &[Draw]| -> Vec<[f32; 3]> {
            picture.iter().filter_map(|d| if let Draw::Box { pos, .. } = d { Some(*pos) } else { None }).collect()
        };
        assert_eq!(boxes(&game.picture), boxes(&before), "same world: floor, coin and player where they were");

        // Screen: tap a row, then the button; the count survives revision 2.
        let mut screen = Cartridge::open(read("agenda-1.wasm"), || {}).unwrap();
        let mut tap = Input { w: 390., h: 700., x: 80., y: 155., down: true, tap: true, ..Input::default() };
        frame(&mut screen, &tap);
        assert_eq!(shown(&screen), 0);
        tap.y = 650.;
        frame(&mut screen, &tap);
        assert_eq!(shown(&screen), 1, "a tap at logical top-left coordinates pressed the button");
        let idle = Input { tap: false, down: false, ..tap.clone() };
        frame(&mut screen, &idle);
        let texts = |view: &Cartridge| -> Vec<String> {
            view.picture.iter().filter_map(|d| if let Draw::Text { text, .. } = d { Some(text.clone()) } else { None }).collect()
        };
        let labels = texts(&screen);
        assert!(screen.replace(2, read("agenda-2.wasm")));
        answered(&mut screen, 2);
        assert_eq!(screen.revision, Some((2, true)));
        frame(&mut screen, &idle);
        assert_eq!(shown(&screen), 1, "revision 2 kept the count");
        assert_ne!(texts(&screen), labels, "revision 2's labels are on screen: {labels:?}");
    }
}
