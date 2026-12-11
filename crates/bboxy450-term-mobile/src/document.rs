// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md
//! Render task text with the shared Markdown parser. Each document owns its cartridge instances.
use crate::relay::ArtifactLink;
use bbt_doc::{Block, BlockKind, Inline};
use serde_json::{Value, json};

fn references(block: &Block, refs: &mut Vec<String>) {
    fn inline(items: &[Inline], refs: &mut Vec<String>) {
        for item in items {
            match item {
                Inline::Link { target, .. }
                | Inline::Image { target, .. }
                | Inline::WikiLink { target, .. } => {
                    if let Some(key) = target.strip_prefix("artifact:") {
                        refs.push(key.into());
                    }
                }
                Inline::Strong(items) | Inline::Emphasis(items) | Inline::Strike(items) => {
                    inline(items, refs)
                }
                _ => {}
            }
        }
    }
    match &block.kind {
        BlockKind::Paragraph(items) | BlockKind::Heading { content: items, .. } => {
            inline(items, refs)
        }
        BlockKind::Quote(items)
        | BlockKind::Callout { blocks: items, .. }
        | BlockKind::Footnote { blocks: items, .. } => {
            items.iter().for_each(|b| references(b, refs))
        }
        BlockKind::List { items, .. } => items.iter().flatten().for_each(|b| references(b, refs)),
        BlockKind::Table { header, rows, .. } => {
            for cell in header.iter().chain(rows.iter().flatten()) {
                inline(cell, refs);
            }
        }
        _ => {}
    }
}

fn sections(body: &str, swarm: &str) -> (Vec<Value>, Vec<ArtifactLink>) {
    let parsed = bbt_doc::parse(body);
    let mut sections = vec![];
    let mut artifacts = vec![];
    for block in &parsed.blocks {
        sections.push(json!({"text": &body[block.source.clone()]}));
        let mut refs = vec![];
        references(block, &mut refs);
        for key in refs {
            let url = format!("bboxy://artifact/{swarm}/{}", key.replace(':', "/"));
            if let Some(link) = ArtifactLink::parse(&url) {
                sections.push(json!({"artifact": artifacts.len()}));
                artifacts.push(link);
            }
        }
    }
    (sections, artifacts)
}

#[cfg(target_os = "ios")]
mod ios {
    use super::*;
    use crate::{link::Pair, relay};
    use bboxy450_wasm::{Cart, Input, render::Renderer};
    use std::{
        ffi::{CString, c_char},
        sync::atomic::{AtomicU64, Ordering},
        time::{Duration, Instant},
    };
    static GENERATION: AtomicU64 = AtomicU64::new(0);
    const WIDTH: u32 = 384;
    const HEIGHT: u32 = 240;
    #[repr(C)]
    pub struct DocumentUI {
        open: unsafe extern "C" fn(u64, *const c_char),
        sections: unsafe extern "C" fn(u64, *const c_char),
        input: unsafe extern "C" fn(
            u64,
            usize,
            *mut f32,
            *mut f32,
            *mut bool,
            *mut bool,
            *mut u32,
        ) -> bool,
        frame: unsafe extern "C" fn(u64, usize, *const u8, u32, u32),
        error: unsafe extern "C" fn(u64, usize, *const c_char),
    }
    static UI: std::sync::OnceLock<DocumentUI> = std::sync::OnceLock::new();
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy_doc_register(callbacks: DocumentUI) {
        let _ = UI.set(callbacks);
    }
    fn cstring(s: &str) -> CString {
        CString::new(s.replace('\0', "�")).unwrap()
    }
    fn current(g: u64) -> bool {
        GENERATION.load(Ordering::Acquire) == g
    }
    #[unsafe(no_mangle)]
    extern "C" fn bboxy_doc_closed(g: u64) {
        let _ = GENERATION.compare_exchange(g, g + 1, Ordering::AcqRel, Ordering::Acquire);
    }
    pub(crate) fn open(pair: Pair, swarm: String, id: String, title: String) {
        let Some(ui) = UI.get() else {
            return;
        };
        let g = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        unsafe { (ui.open)(g, cstring(&title).as_ptr()) };
        let work = std::thread::Builder::new()
            .name("task-document".into())
            .spawn(move || {
                let (parts, links) = match relay::task_document(&pair, &swarm, &id) {
                    Ok(body) => sections(&body, &swarm),
                    Err(message) => (vec![json!({"text":message})], vec![]),
                };
                if !current(g) {
                    return;
                }
                unsafe { (ui.sections)(g, cstring(&json!(parts).to_string()).as_ptr()) };
                if !links.is_empty() {
                    run(ui, g, pair, links);
                }
            });
        if let Err(error) = work {
            unsafe {
                (ui.sections)(
                    g,
                    cstring(&json!([{"text":error.to_string()}]).to_string()).as_ptr(),
                )
            };
        }
    }
    fn run(ui: &DocumentUI, g: u64, pair: Pair, links: Vec<ArtifactLink>) {
        let mut renderer = None;
        // Only visible surfaces retain a live VM. Failed loads display their error once.
        let mut carts: Vec<Option<(Cart, u32, u32)>> = links.iter().map(|_| None).collect();
        let mut failed = vec![false; links.len()];
        let start = Instant::now();
        while current(g) {
            let tick = Instant::now();
            for (slot, link) in links.iter().enumerate() {
                if !current(g) {
                    return;
                }
                if failed[slot] {
                    continue;
                }
                let mut input = Input {
                    w: WIDTH as f32,
                    h: HEIGHT as f32,
                    t: start.elapsed().as_secs_f64(),
                    ..Default::default()
                };
                let mut key = 0;
                let visible = unsafe {
                    (ui.input)(
                        g,
                        slot,
                        &mut input.x,
                        &mut input.y,
                        &mut input.down,
                        &mut input.tap,
                        &mut key,
                    )
                };
                if !visible {
                    carts[slot] = None;
                    continue;
                }
                if key != 0 {
                    input.keys.insert(key);
                }
                let result = (|| -> Result<(), String> {
                    if carts[slot].is_none() {
                        let (_, _, bytes) = relay::read_artifact(&pair, link, None, None)?;
                        if !current(g) {
                            return Ok(());
                        }
                        let mut cart = Cart::new(&bytes, &[], crate::cartridge::mobile_limits())
                            .map_err(|e| e.to_string())?;
                        cart.init().map_err(|e| e.to_string())?;
                        let meta = bboxy450_wasm::meta(&bytes);
                        let size = meta
                            .w
                            .zip(meta.h)
                            .filter(|(w, h)| {
                                (1.0..=4096.0).contains(w) && (1.0..=4096.0).contains(h)
                            })
                            .map_or((WIDTH, HEIGHT), |(w, h)| (w as u32, h as u32));
                        carts[slot] = Some((cart, size.0, size.1));
                    }
                    let gpu = match &mut renderer {
                        Some(gpu) => gpu,
                        None => renderer.insert(Renderer::headless()?),
                    };
                    let (cart, w, h) = carts[slot].as_mut().unwrap();
                    input.w = *w as f32;
                    input.h = *h as f32;
                    input.x *= input.w;
                    input.y *= input.h;
                    // Keep the game's coordinates while bounding Metal readback on the phone.
                    let scale = (768. / input.w.max(input.h)).min(1.);
                    let width = (input.w * scale).round().max(1.) as u32;
                    let height = (input.h * scale).round().max(1.) as u32;
                    let frame = cart.frame(1. / 12., &input).map_err(|e| e.to_string())?;
                    let rgba = gpu.snapshot(width, height, frame, scale)?;
                    unsafe { (ui.frame)(g, slot, rgba.as_ptr(), width, height) };
                    Ok(())
                })();
                if let Err(error) = result {
                    failed[slot] = true;
                    carts[slot] = None;
                    unsafe { (ui.error)(g, slot, cstring(&error).as_ptr()) };
                }
            }
            std::thread::sleep(Duration::from_millis(83).saturating_sub(tick.elapsed()));
        }
    }
}
#[cfg(target_os = "ios")]
pub(crate) use ios::open;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_uses_current_swarm_and_ignores_code_examples() {
        let id = "01M9K23ZKD2AYBGBXAH4EJBHJC";
        let source = format!(
            "# Task\n\n[Play](artifact:{id}:1)\n\n![[artifact:{id}]]\n\n```md\n[example](artifact:{id})\n```"
        );
        let (_, links) = sections(&source, id);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].revision, Some(1));
        assert_eq!(links[1].swarm, id);
        assert!(links[1].revision.is_none());
    }
}
