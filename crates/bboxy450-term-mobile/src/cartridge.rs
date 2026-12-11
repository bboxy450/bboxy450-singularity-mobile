// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! One worker runs a mobile artifact. The window consumes completed frames.
use bboxy450_wasm::{Cart, Draw, Input, Limits};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

pub(crate) const MAX_BYTES: usize = 16 << 20;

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
                let mut cart = match Cart::new(&bytes, &[], Limits::display_worker()).and_then(|mut cart| {
                    cart.init()?;
                    Ok(cart)
                }) {
                    Ok(cart) => cart,
                    Err(reason) => {
                        let _ = completed.send(Err(reason.to_string()));
                        wake();
                        return;
                    }
                };
                for (dt, input) in requests {
                    let frame = cart
                        .frame(dt, &input)
                        .map(<[Draw]>::to_vec)
                        .map_err(|e| e.to_string());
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
