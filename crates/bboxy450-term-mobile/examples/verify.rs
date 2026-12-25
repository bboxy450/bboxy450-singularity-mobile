// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

use bbt_yarn::model::corpus::export;
use std::{fs, path::Path};

macro_rules! inbox_lifecycle {
    ($name:ident, $surface_after_suspend:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                domain Reply { Yes, No }
                state {
                    foreground: bool = false;
                    surface: bool = false;
                    ready: bool = false;
                    answer: Option<Reply> = None;
                }
                events { Resume; Suspend; Redraw; Tap(reply: Reply); }
                on Resume {
                    case create when !foreground => {
                        set foreground = true;
                        set surface = true;
                        set ready = false;
                        preserve answer;
                    }
                    case duplicate when foreground => {
                        preserve foreground, surface, ready, answer;
                        ignore AlreadyForeground;
                    }
                }
                on Suspend {
                    case release when true => {
                        set foreground = false;
                        set surface = $surface_after_suspend;
                        set ready = false;
                        preserve answer;
                    }
                }
                on Redraw {
                    #[fair(weak)]
                    case present when foreground && surface && !ready => {
                        set ready = true;
                        preserve foreground, surface, answer;
                    }
                    case skip when !(foreground && surface && !ready) => {
                        preserve foreground, surface, ready, answer;
                        ignore NoPresentationOwed;
                    }
                }
                on Tap(reply) {
                    case record when foreground && surface && answer.is_none() => {
                        set answer = Some(reply);
                        preserve foreground, surface, ready;
                    }
                    case ignore_tap when !(foreground && surface && answer.is_none()) => {
                        preserve foreground, surface, ready, answer;
                        ignore TapUnavailable;
                    }
                }
                #[invariant(id = "INBOX-SURFACE")]
                fn surface_owned_by_foreground() { foreground == surface }
                #[invariant(id = "INBOX-READY")]
                fn ready_has_surface() { !ready || surface }
                #[predicate]
                fn presentation_owed() { foreground && surface && !ready }
                #[predicate]
                fn presentation_resolved() { ready || !foreground }
                #[property(id = "INBOX-PRESENT", leads_to(presentation_owed, presentation_resolved))];
            }
        }
    }
}

inbox_lifecycle!(InboxLifecycle, false);
inbox_lifecycle!(BrokenSurfaceRetention, surface);

// One paired desktop, routes A and B and one answer originating on A.
// The tap belongs to a particular page, even when selection goes A -> B -> A.
macro_rules! mirror_connection {
    ($name:ident, $replay:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    connected: bool = false;
                    origin: bool = true;
                    live: bool = false;
                    tap: bool = false;
                    sent: bool = false;
                    queried: bool = false;
                    confirmed: bool = false;
                    duplicate: bool = false;
                }
                events { Authenticate; DropLink; Switch; Page; Tap; Dispatch; Status; Unknown; Receipt; }
                on Authenticate {
                    case admitted when true => {
                        set connected = true;
                        set live = false;
                        set tap = false;
                        set queried = false;
                        set duplicate = duplicate || ($replay && sent && !confirmed);
                        preserve origin, sent, confirmed;
                    }
                }
                on DropLink {
                    case offline when true => {
                        set connected = false;
                        set live = false;
                        set tap = false;
                        set queried = false;
                        preserve origin, sent, confirmed, duplicate;
                    }
                }
                on Switch {
                    case select when true => {
                        set origin = !origin;
                        set live = false;
                        set tap = false;
                        preserve connected, sent, queried, confirmed, duplicate;
                    }
                }
                on Page {
                    case refresh when true => {
                        set live = connected;
                        preserve connected, origin, tap, sent, queried, confirmed, duplicate;
                    }
                }
                on Tap {
                    case capture when true => {
                        set tap = live && origin && !sent;
                        preserve connected, origin, live, sent, queried, confirmed, duplicate;
                    }
                }
                on Dispatch {
                    case consume when true => {
                        set sent = sent || tap;
                        set duplicate = duplicate || (tap && (sent || !live || !origin));
                        set tap = false;
                        preserve connected, origin, live, queried, confirmed;
                    }
                }
                on Status {
                    #[fair(weak)]
                    case lookup when connected && sent && !confirmed && !queried => {
                        set queried = true;
                        preserve connected, origin, live, tap, sent, confirmed, duplicate;
                    }
                    case idle when !connected || !sent || confirmed || queried => {
                        preserve connected, origin, live, tap, sent, queried, confirmed, duplicate;
                        ignore NoLookupDue;
                    }
                }
                on Unknown {
                    case retry_later when true => {
                        set queried = false;
                        preserve connected, origin, live, tap, sent, confirmed, duplicate;
                    }
                }
                on Receipt {
                    case matched when true => {
                        set confirmed = confirmed || (connected && sent && queried);
                        preserve connected, origin, live, tap, sent, queried, duplicate;
                    }
                }
                #[invariant(id = "MIRROR-BOUND")]
                fn no_redirect_or_replay() { !duplicate && (!live || connected) && (!confirmed || sent) }
                #[predicate]
                fn lookup_due() { connected && sent && !confirmed && !queried }
                #[predicate]
                fn lookup_done() { !connected || queried || confirmed }
                #[property(id = "MIRROR-STATUS", leads_to(lookup_due, lookup_done))];
            }
        }
    }
}

mirror_connection!(MirrorConnection, false);
mirror_connection!(BrokenMirrorReplay, true);

macro_rules! scroll_lifecycle {
    ($name:ident, $momentum_after_touch:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    foreground: bool = false;
                    held: bool = false;
                    momentum: bool = false;
                }
                events { Resume; Touch; Lift; Cancel; NextScreen; Suspend; Settle; }
                on Resume {
                    case resume when true => {
                        set foreground = true;
                        preserve held, momentum;
                    }
                }
                on Touch {
                    case grab when foreground => {
                        preserve foreground;
                        set held = true;
                        set momentum = $momentum_after_touch;
                    }
                    case ignore_touch when !foreground => {
                        preserve foreground, held, momentum;
                        ignore Background;
                    }
                }
                on Lift {
                    case release when foreground && held => {
                        preserve foreground;
                        set held = false;
                        set momentum = true;
                    }
                    case ignore_lift when !(foreground && held) => {
                        preserve foreground, held, momentum;
                        ignore NoTouch;
                    }
                }
                on Cancel {
                    case cancel when true => {
                        preserve foreground;
                        set held = false;
                        set momentum = false;
                    }
                }
                on NextScreen {
                    case leave when true => {
                        preserve foreground;
                        set held = false;
                        set momentum = false;
                    }
                }
                on Suspend {
                    case suspend when true => {
                        set foreground = false;
                        set held = false;
                        set momentum = false;
                    }
                }
                on Settle {
                    #[fair(weak)]
                    case stop when momentum => {
                        preserve foreground, held;
                        set momentum = false;
                    }
                    case idle when !momentum => {
                        preserve foreground, held, momentum;
                        ignore NoMomentum;
                    }
                }
                #[invariant(id = "SCROLL-OWNER")]
                fn momentum_is_unheld_and_foreground() { !momentum || (foreground && !held) }
                #[predicate]
                fn moving() { momentum }
                #[predicate]
                fn stopped() { !momentum }
                #[property(id = "SCROLL-STOPS", leads_to(moving, stopped))];
            }
        }
    }
}

scroll_lifecycle!(ScrollLifecycle, false);
scroll_lifecycle!(BrokenScrollTouchCancellation, momentum);

// A delivery races with closing or replacing a sheet. Identity equality is
// abstracted by the current flag on the delivered frame, independent of task ID.
macro_rules! document_frames {
    ($name:ident, $accept_stale:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    open: bool = false;
                    stale_frame: bool = false;
                }
                events { Open; Close; CurrentFrame; PreviousFrame; }
                on Open {
                    case replace when true => { set open = true; set stale_frame = false; }
                }
                on Close {
                    case dismiss when true => { set open = false; set stale_frame = false; }
                }
                on CurrentFrame {
                    case deliver when true => { preserve open, stale_frame; }
                }
                on PreviousFrame {
                    case deliver when true => { preserve open; set stale_frame = $accept_stale; }
                }
                #[invariant(id = "DOCUMENT-IDENTITY")]
                fn visible_frame_belongs_to_sheet() { !stale_frame }
            }
        }
    }
}
document_frames!(DocumentFrames, false);
document_frames!(BrokenDocumentFrames, open);

// A single UIKit item-provider completion may cross any number of draft changes.
macro_rules! draft_paste {
    ($name:ident, $accept_stale:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    focused: bool = false;
                    pending: bool = false;
                    same_generation: bool = false;
                    wrong_draft: bool = false;
                }
                events { Focus; Blur; Request; Complete; Cancel; }
                on Focus {
                    case change when true => {
                        set focused = true;
                        set same_generation = false;
                        preserve pending, wrong_draft;
                    }
                }
                on Blur {
                    case leave when true => {
                        set focused = false;
                        set same_generation = false;
                        preserve pending, wrong_draft;
                    }
                }
                on Request {
                    case start when focused && !pending => {
                        set pending = true;
                        set same_generation = true;
                        preserve focused, wrong_draft;
                    }
                    case ignore_request when !focused || pending => {
                        preserve focused, pending, same_generation, wrong_draft;
                        ignore NoDraftOrPending;
                    }
                }
                on Complete {
                    case insert when pending && focused && (same_generation || $accept_stale) => {
                        set wrong_draft = wrong_draft || !same_generation;
                        set pending = false;
                        set same_generation = false;
                        preserve focused;
                    }
                    case discard when !(pending && focused && (same_generation || $accept_stale)) => {
                        set pending = false;
                        set same_generation = false;
                        preserve focused, wrong_draft;
                    }
                }
                on Cancel {
                    case provider_failed when true => {
                        set pending = false;
                        set same_generation = false;
                        preserve focused, wrong_draft;
                    }
                }
                #[invariant(id = "PASTE-OWNER")]
                fn completion_stays_with_originating_draft() { !wrong_draft }
            }
        }
    }
}
draft_paste!(DraftPaste, false);
draft_paste!(BrokenDraftPaste, true);

// A frame from a scrolled-off or closed seat entry can finish after it is replaced.
macro_rules! inline_frames {
    ($name:ident, $accept_stale:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    visible: bool = false;
                    pending: bool = false;
                    current: bool = false;
                    stale_painted: bool = false;
                }
                events { Appear; Leave; Start; Finish; }
                on Appear {
                    case show when !visible => {
                        set visible = true;
                        preserve pending, current, stale_painted;
                    }
                    case unchanged when visible => {
                        preserve visible, pending, current, stale_painted;
                        ignore AlreadyVisible;
                    }
                }
                on Leave {
                    case drop_entry when true => {
                        set visible = false;
                        set current = false;
                        preserve pending, stale_painted;
                    }
                }
                on Start {
                    case submit when visible && !pending => {
                        set pending = true;
                        set current = true;
                        preserve visible, stale_painted;
                    }
                    case skip when !visible || pending => {
                        preserve visible, pending, current, stale_painted;
                        ignore NoVisibleEntryOrBusy;
                    }
                }
                on Finish {
                    case publish when visible && pending && (current || $accept_stale) => {
                        set stale_painted = stale_painted || !current;
                        set pending = false;
                        set current = false;
                        preserve visible;
                    }
                    case discard when !(visible && pending && (current || $accept_stale)) => {
                        set pending = false;
                        set current = false;
                        preserve visible, stale_painted;
                    }
                }
                #[invariant(id = "INLINE-FRAME-OWNER")]
                fn frame_stays_with_its_viewport_entry() { !stale_painted }
            }
        }
    }
}
inline_frames!(InlineFrames, false);
inline_frames!(BrokenInlineFrames, true);

// Each turn boundary advances the two-turn window. A resumed suffix covers
// both turns only if its cursor precedes every omitted item in that window.
macro_rules! recent_chat {
    ($name:ident, $skip_repair:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    previous_gap: bool = false;
                    current_gap: bool = false;
                    missing: bool = false;
                }
                events { UserTurn; OmitItems; Open; }
                on UserTurn {
                    case advance when true => {
                        set previous_gap = current_gap;
                        set current_gap = false;
                        preserve missing;
                    }
                }
                on OmitItems {
                    case omitted when true => {
                        set current_gap = true;
                        preserve previous_gap, missing;
                    }
                }
                on Open {
                    case rewind when (previous_gap || current_gap) && !$skip_repair => {
                        set previous_gap = false;
                        set current_gap = false;
                        preserve missing;
                    }
                    case resume when !(previous_gap || current_gap) || $skip_repair => {
                        set missing = missing || previous_gap || current_gap;
                        preserve previous_gap, current_gap;
                    }
                }
                #[invariant(id = "RECENT-CHAT")]
                fn attach_includes_both_recent_turns() { !missing }
            }
        }
    }
}
recent_chat!(RecentChat, false);
recent_chat!(BrokenRecentChat, true);

macro_rules! fullscreen_player {
    ($name:ident, $restart:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    expanded: bool = false;
                    progressed: bool = false;
                    lost_progress: bool = false;
                }
                events { Play; Toggle; }
                on Play {
                    case input when true => {
                        set progressed = true;
                        preserve expanded, lost_progress;
                    }
                }
                on Toggle {
                    case present when true => {
                        set expanded = !expanded;
                        set lost_progress = lost_progress || (progressed && $restart);
                        set progressed = progressed && !$restart;
                    }
                }
                #[invariant(id = "FULLSCREEN-PLAYER")]
                fn resizing_preserves_gameplay() { !lost_progress }
            }
        }
    }
}
fullscreen_player!(FullscreenPlayer, false);
fullscreen_player!(BrokenFullscreenPlayer, true);

// One worker owns the running cartridge. Steps (one in flight), taps and arriving revisions
// interleave; a revision applies in arrival order on the worker. A good revision of the same
// layout keeps the world; a bad one (load or first frame fails) leaves the running one as it was.
macro_rules! player_revision {
    ($name:ident, $restart:expr, $drop_busy:expr, $early:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    busy: bool = false;
                    tap: bool = false;
                    queued: bool = false;
                    good: bool = false;
                    progressed: bool = false;
                    lost: bool = false;
                    dropped: bool = false;
                    // The worker has answered its first load or frame; `dead` if that failed.
                    answered: bool = false;
                    dead: bool = false;
                    // A revision was handed to a worker that had not answered yet.
                    early: bool = false;
                    // That worker then died and took the revision with it.
                    swallowed: bool = false;
                }
                events { Tap; Step; Done; Good; Bad; Apply; FirstOk; FirstFail; Reopen; }
                on Tap {
                    case touch when true => {
                        set tap = true;
                        preserve busy, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on Step {
                    case run when !busy && answered && !dead => {
                        set busy = true;
                        set tap = false;
                        set progressed = true;
                        preserve queued, good, lost, dropped, answered, dead, early, swallowed;
                    }
                    case wait when busy || !answered || dead => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on Done {
                    case finish when busy => {
                        set busy = false;
                        preserve tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                    case idle when !busy => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on Good {
                    case arrive when true => {
                        set queued = queued || !(busy && $drop_busy);
                        set good = true;
                        set dropped = dropped || (busy && $drop_busy);
                        preserve busy, tap, progressed, lost, answered, dead, early, swallowed;
                    }
                }
                on Bad {
                    case arrive when !queued => {
                        set queued = !(busy && $drop_busy);
                        set good = false;
                        preserve busy, tap, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                    case behind when queued => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on Apply {
                    // The worker takes a revision only once it has answered and is alive.
                    case swap when queued && good && !dead && (answered || $early) => {
                        set queued = false;
                        set lost = lost || (progressed && $restart);
                        set progressed = progressed && !$restart;
                        set early = early || !answered;
                        preserve busy, tap, good, dropped, answered, dead, swallowed;
                    }
                    case refuse when queued && !good && !dead && (answered || $early) => {
                        set queued = false;
                        preserve busy, tap, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                    case nothing when !queued || dead || (!answered && !$early) => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on FirstOk {
                    case play when !answered => {
                        set answered = true;
                        set early = false;
                        preserve busy, tap, queued, good, progressed, lost, dropped, dead, swallowed;
                    }
                    case later when answered => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on FirstFail {
                    case fail when !answered => {
                        set answered = true;
                        set dead = true;
                        set swallowed = swallowed || early;
                        set early = false;
                        preserve busy, tap, queued, good, progressed, lost, dropped;
                    }
                    case later when answered => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                on Reopen {
                    // Recovery: the waiting good revision opens a fresh worker.
                    #[fair(weak)]
                    case open when dead && queued && good => {
                        set dead = false;
                        set answered = false;
                        set queued = false;
                        preserve busy, tap, good, progressed, lost, dropped, early, swallowed;
                    }
                    case refuse when dead && queued && !good => {
                        set queued = false;
                        preserve busy, tap, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                    case nothing when !dead || !queued => {
                        preserve busy, tap, queued, good, progressed, lost, dropped, answered, dead, early, swallowed;
                    }
                }
                #[invariant(id = "PLAYER-REVISION")]
                fn revisions_keep_the_world_and_are_never_dropped() { !lost && !dropped && !swallowed }
                #[predicate]
                fn stranded() { dead && queued && good }
                #[predicate]
                fn recovered() { !dead }
                #[property(id = "PLAYER-RECOVERS", leads_to(stranded, recovered))];
            }
        }
    }
}
player_revision!(PlayerRevision, false, false, false);
// The old player: every revision opened a fresh worker, so a compatible one lost the world.
player_revision!(BrokenPlayerRevisionRestart, true, false, false);
// A revision arriving during a step is discarded instead of waiting for the worker.
player_revision!(BrokenPlayerRevisionDrop, false, true, false);
// A revision is handed to a worker before its first answer; a failed first load takes it along.
player_revision!(BrokenPlayerRevisionEarly, false, false, true);

// The inline player on the main thread: a tap focuses a cartridge; a finger landing on the
// focused one is held by it until it lifts or is cancelled. Focus leaving (a tap elsewhere,
// scrolling it away, expanding or restoring) must lift the finger.
macro_rules! inline_hold {
    ($name:ident, $keep:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    focused: bool = false;
                    down: bool = false;
                }
                events { Focus; Press; Lift; Blur; }
                on Focus {
                    case focus when true => {
                        set focused = true;
                        preserve down;
                    }
                }
                on Press {
                    case hold when focused && !down => {
                        set down = true;
                        preserve focused;
                    }
                    case scroll when !(focused && !down) => {
                        preserve focused, down;
                    }
                }
                on Lift {
                    case lift when true => {
                        set down = false;
                        preserve focused;
                    }
                }
                on Blur {
                    case blur when true => {
                        set focused = false;
                        set down = down && $keep;
                    }
                }
                #[invariant(id = "INLINE-HOLD")]
                fn a_held_finger_never_outlives_focus() { !down || focused }
            }
        }
    }
}
inline_hold!(InlineHold, false);
// Focus moves on but the finger stays down: the game keeps steering with nobody touching it.
inline_hold!(BrokenInlineHold, true);

// UIKit serializes taps, accessibility changes and the hide deadline.
macro_rules! player_controls {
    ($name:ident, $stale_hit:expr) => {
        bbt_yarn::protocol! {
            pub mod $name {
                state {
                    visible: bool = true;
                    assistive: bool = false;
                    swallowed: bool = false;
                }
                events { Timeout; TouchGame; RapidTap; EnableAssistive; DisableAssistive; }
                on Timeout {
                    case idle when true => {
                        set visible = assistive;
                        preserve assistive, swallowed;
                    }
                }
                on TouchGame {
                    case reveal when true => {
                        set swallowed = swallowed || (!visible && $stale_hit);
                        set visible = true;
                        preserve assistive;
                    }
                }
                on RapidTap {
                    case play when true => {
                        set swallowed = swallowed || (!visible && $stale_hit);
                        preserve visible, assistive;
                    }
                }
                on EnableAssistive {
                    case enable when true => {
                        set assistive = true;
                        set visible = true;
                        preserve swallowed;
                    }
                }
                on DisableAssistive {
                    case disable when true => {
                        set assistive = false;
                        preserve visible, swallowed;
                    }
                }
                #[invariant(id = "PLAYER-CONTROLS")]
                fn hidden_control_releases_input() { !swallowed && (!assistive || visible) }
            }
        }
    }
}
player_controls!(PlayerControls, false);
player_controls!(BrokenPlayerControls, true);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args()
        .nth(1)
        .ok_or("usage: verify OUTPUT_DIRECTORY")?;
    let root = Path::new(&output);
    fs::create_dir_all(root)?;
    let mut manifest = String::new();
    export(InboxLifecycle::model(), "pass", root, &mut manifest)?;
    export(
        BrokenSurfaceRetention::model(),
        "safety",
        root,
        &mut manifest,
    )?;
    export(MirrorConnection::model(), "pass", root, &mut manifest)?;
    export(BrokenMirrorReplay::model(), "safety", root, &mut manifest)?;
    export(ScrollLifecycle::model(), "pass", root, &mut manifest)?;
    export(BrokenScrollTouchCancellation::model(), "safety", root, &mut manifest)?;
    export(DocumentFrames::model(), "pass", root, &mut manifest)?;
    export(BrokenDocumentFrames::model(), "safety", root, &mut manifest)?;
    export(DraftPaste::model(), "pass", root, &mut manifest)?;
    export(BrokenDraftPaste::model(), "safety", root, &mut manifest)?;
    export(InlineFrames::model(), "pass", root, &mut manifest)?;
    export(BrokenInlineFrames::model(), "safety", root, &mut manifest)?;
    export(RecentChat::model(), "pass", root, &mut manifest)?;
    export(BrokenRecentChat::model(), "safety", root, &mut manifest)?;
    export(FullscreenPlayer::model(), "pass", root, &mut manifest)?;
    export(BrokenFullscreenPlayer::model(), "safety", root, &mut manifest)?;
    export(PlayerRevision::model(), "pass", root, &mut manifest)?;
    export(BrokenPlayerRevisionRestart::model(), "safety", root, &mut manifest)?;
    export(BrokenPlayerRevisionDrop::model(), "safety", root, &mut manifest)?;
    export(BrokenPlayerRevisionEarly::model(), "safety", root, &mut manifest)?;
    export(InlineHold::model(), "pass", root, &mut manifest)?;
    export(BrokenInlineHold::model(), "safety", root, &mut manifest)?;
    export(PlayerControls::model(), "pass", root, &mut manifest)?;
    export(BrokenPlayerControls::model(), "safety", root, &mut manifest)?;
    fs::write(root.join("manifest.tsv"), manifest)?;
    Ok(())
}
