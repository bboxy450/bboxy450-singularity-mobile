// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! One worker runs a mobile artifact. The window consumes completed frames.
use bboxy450_wasm::{Cart, Draw, Error, Input, Limits};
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

pub(crate) struct Cartridge {
    step: SyncSender<(f32, Input)>,
    frames: Receiver<Result<Vec<Draw>, String>>,
    busy: bool,
    pub(crate) picture: Vec<Draw>,
    pub(crate) error: Option<String>,
}

impl Cartridge {
    pub(crate) fn open(bytes: Vec<u8>, wake: fn()) -> std::io::Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(std::io::Error::other("WASM artifact exceeds 16 MiB"));
        }
        let (step, requests) = sync_channel::<(f32, Input)>(1);
        let (completed, frames) = sync_channel(1);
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
                        let _ = completed.send(Err(reason));
                        wake();
                        return;
                    }
                };
                let mut first = true;
                for (dt, input) in requests {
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
                    if completed.send(frame).is_err() {
                        break;
                    }
                    wake();
                    if failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            step,
            frames,
            busy: false,
            picture: Vec::new(),
            error: None,
        })
    }

    pub(crate) fn receive(&mut self) -> bool {
        if let Ok(frame) = self.frames.try_recv() {
            self.busy = false;
            match frame {
                Ok(draws) => self.picture = draws,
                Err(reason) => self.error = Some(reason),
            }
            return true;
        }
        false
    }

    pub(crate) fn step(&mut self, dt: f32, input: &Input) -> bool {
        if self.busy || self.error.is_some() {
            return false;
        }
        if self.step.try_send((dt, input.clone())).is_err() {
            return false;
        }
        self.busy = true;
        true
    }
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
}
