// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! The seat viewport places WASM frames in the shared transcript image slots.
//! Texture composition adapted from bboxy450-term, crates/bboxy450-term/src/gpu.rs.
//! https://github.com/bboxy450/bboxy450-term/blob/main/ATTRIBUTION.md
use super::{OpenCartridge, bar_label, wake};
use crate::cartridge::{Contact, contact};
use crate::{
    link::Pair,
    relay::{ArtifactLink, ArtifactWatch},
    seat::hit,
};
use bboxy450_harness::frontends::gui::rich::ImagePreparation;
use bbt_doc::{Block, BlockKind, Inline, Markdown};
use bbt_render::chrome::{icons::Image, retained_picture};
use bbt_ui_model::{
    draw::{Color, DrawList, ImageAsset, Prim, RetainedImage},
    layout::Rect,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) const SIZE: [f32; 2] = [960., 600.];

pub(crate) fn preparation(swarm: String, pair: Pair) -> Arc<ImagePreparation> {
    // One fetch per image path for this seat; a refusal is remembered too.
    let fetched: Mutex<HashMap<String, Option<Arc<Image>>>> = Mutex::default();
    ImagePreparation::new(move |md: &mut Markdown| {
        blocks(&mut md.blocks, &swarm);
        let mut rasters = Vec::new();
        local_blocks(&mut md.blocks, &mut |target| {
            let mut cache = fetched.lock().unwrap();
            let image = cache
                .entry(target.to_owned())
                .or_insert_with(|| fetch(&pair, target))
                .clone()?;
            rasters.push(image.clone());
            Some(ImageAsset {
                key: image.name.clone(),
                width: image.width,
                height: image.height,
                retained: None,
                revision: None,
            })
        });
        rasters
    })
}

/// A seat names an image on the Mac by path; the Mac sends the bytes and the
/// phone decodes them, so the chat shows what the desktop shows.
fn fetch(pair: &Pair, target: &str) -> Option<Arc<Image>> {
    let bytes = crate::relay::image(pair, target).ok()?;
    let decoded = bbt_render::image::decode_image(&bytes, 16_000_000).ok()?;
    use sha2::Digest;
    Some(Arc::new(Image {
        name: format!("chat/{:x}", sha2::Sha256::digest(&bytes)),
        width: decoded.width,
        height: decoded.height,
        rgba: decoded.rgba,
    }))
}

/// A path-shaped image target on the Mac.
fn on_mac(target: &str) -> bool {
    target.starts_with("file:///")
        || target.starts_with("file://localhost/")
        || target.starts_with('/')
        || target.starts_with("~/")
}

fn local_blocks(blocks: &mut [Block], load: &mut impl FnMut(&str) -> Option<ImageAsset>) {
    for block in blocks {
        match &mut block.kind {
            BlockKind::Paragraph(items) | BlockKind::Heading { content: items, .. } => {
                local_inline(items, load)
            }
            BlockKind::Quote(items)
            | BlockKind::Callout { blocks: items, .. }
            | BlockKind::Footnote { blocks: items, .. } => local_blocks(items, load),
            BlockKind::List { items, .. } => {
                for item in items {
                    local_blocks(item, load);
                }
            }
            BlockKind::Table { header, rows, .. } => {
                for cell in header.iter_mut().chain(rows.iter_mut().flatten()) {
                    local_inline(cell, load);
                }
            }
            _ => {}
        }
    }
}

fn local_inline(items: &mut [Inline], load: &mut impl FnMut(&str) -> Option<ImageAsset>) {
    for item in items {
        match item {
            Inline::Image { target, asset, .. } if asset.is_none() && on_mac(target) => {
                *asset = load(target);
            }
            Inline::Strong(items)
            | Inline::Emphasis(items)
            | Inline::Strike(items)
            | Inline::Link { content: items, .. } => local_inline(items, load),
            _ => {}
        }
    }
}

fn blocks(blocks: &mut [Block], swarm: &str) {
    for block in blocks {
        match &mut block.kind {
            BlockKind::Paragraph(items) | BlockKind::Heading { content: items, .. } => {
                inline(items, swarm)
            }
            BlockKind::Quote(items)
            | BlockKind::Callout { blocks: items, .. }
            | BlockKind::Footnote { blocks: items, .. } => self::blocks(items, swarm),
            BlockKind::List { items, .. } => {
                for item in items {
                    self::blocks(item, swarm);
                }
            }
            BlockKind::Table { header, rows, .. } => {
                for cell in header.iter_mut().chain(rows.iter_mut().flatten()) {
                    inline(cell, swarm);
                }
            }
            _ => {}
        }
    }
}

fn inline(items: &mut [Inline], swarm: &str) {
    for item in items {
        let target = match item {
            Inline::Image { target, .. }
            | Inline::Link { target, .. }
            | Inline::WikiLink { target, .. } => target,
            Inline::Strong(items) | Inline::Emphasis(items) | Inline::Strike(items) => {
                inline(items, swarm);
                continue;
            }
            _ => continue,
        };
        let Some(key) = target.strip_prefix("artifact:") else {
            continue;
        };
        let Some(link) = ArtifactLink::parse(&format!(
            "bboxy://artifact/{swarm}/{}",
            key.replace(':', "/")
        )) else {
            continue;
        };
        let asset = ImageAsset {
            key: target.clone(),
            width: SIZE[0] as u32,
            height: SIZE[1] as u32,
            retained: Some(RetainedImage::new(SIZE, link).fitting_width()),
            revision: None,
        };
        *item = Inline::Image {
            target: target.clone(),
            alt: "WASM artifact".into(),
            wiki: false,
            asset: Some(asset),
        };
    }
}

#[derive(Default)]
pub(super) struct Cartridges {
    entries: HashMap<ArtifactLink, Entry>,
    visible: Vec<Site>,
    expanded: Option<ArtifactLink>,
    focus: Option<ArtifactLink>,
    /// The cartridge holding a finger, and that touch's id.
    held: Option<(ArtifactLink, u64)>,
    controls: Vec<PlayerSite>,
    reveal: u64,
}
#[derive(Clone)]
struct Site {
    link: ArtifactLink,
    picture: Rect,
    visible: Rect,
}

#[repr(C)]
pub(super) struct PlayerSite {
    player: u64,
    x: f32,
    y: f32,
    expanded: bool,
}

struct Entry {
    player: u64,
    cart: OpenCartridge,
    texture: Arc<Mutex<Option<Texture>>>,
}
struct Texture {
    renderer: bboxy450_wasm::render::Renderer,
    image: wgpu::Texture,
}

impl Entry {
    fn picture(&self) -> Option<ImageAsset> {
        let worker = self.cart.worker.as_ref()?;
        Some(ImageAsset {
            key: "cartridge-frame".into(),
            width: SIZE[0] as u32,
            height: SIZE[1] as u32,
            retained: Some(texture_picture(
                self.texture.clone(),
                worker.picture.clone(),
            )),
            revision: None,
        })
    }
}

impl Cartridges {
    pub(super) fn expanded(&self) -> bool {
        self.expanded.is_some()
    }

    pub(super) fn focused(&self) -> bool {
        self.focus.is_some()
    }

    pub(super) fn input(&mut self) -> Option<&mut OpenCartridge> {
        self.entries
            .get_mut(self.focus.as_ref()?)
            .map(|entry| &mut entry.cart)
    }

    /// A finger landing on the expanded or focused cartridge: it takes the touch (true) as a
    /// press. Elsewhere the document keeps it, to scroll or to focus by tap.
    pub(super) fn press(&mut self, id: u64, at: [f32; 2]) -> bool {
        if self.held.is_some() {
            return false;
        }
        let Some(site) = self.visible.iter().rev().find(|site| hit(site.visible, at)).cloned() else {
            return false;
        };
        let owned = self.expanded.as_ref() == Some(&site.link) || self.focus.as_ref() == Some(&site.link);
        let Some(entry) = self.entries.get_mut(&site.link).filter(|_| owned) else {
            return false;
        };
        self.reveal = entry.player;
        contact(&mut entry.cart.input, Contact::Press, local(&site, at));
        self.held = Some((site.link, id));
        true
    }

    pub(super) fn holds(&self, id: u64) -> bool {
        self.held.as_ref().is_some_and(|(_, held)| *held == id)
    }

    /// The held finger moves, lifts or is cancelled. A cartridge scrolled out of view cancels.
    pub(super) fn follow(&mut self, phase: Contact, at: [f32; 2]) {
        let Some((link, _)) = self.held.clone() else { return };
        let site = self.visible.iter().find(|site| site.link == link).cloned();
        let phase = if site.is_none() { Contact::Cancel } else { phase };
        if let Some(entry) = self.entries.get_mut(&link) {
            let at = site.as_ref().map_or([0., 0.], |site| local(site, at));
            contact(&mut entry.cart.input, phase, at);
        }
        if matches!(phase, Contact::Release | Contact::Cancel) {
            self.held = None;
        }
    }

    /// Focus left the held cartridge: lift its finger and withdraw an undelivered tap.
    fn cancel_held(&mut self) {
        if let Some((link, _)) = self.held.take()
            && let Some(entry) = self.entries.get_mut(&link)
        {
            contact(&mut entry.cart.input, Contact::Cancel, [0., 0.]);
        }
    }

    pub(super) fn tap(&mut self, at: [f32; 2]) -> bool {
        let site = self
            .visible
            .iter()
            .rev()
            .find(|site| hit(site.visible, at))
            .cloned();
        let Some(site) = site else {
            if let Some(entry) = self
                .expanded
                .as_ref()
                .and_then(|link| self.entries.get(link))
            {
                self.reveal = entry.player;
                return true;
            }
            if let Some(cart) = self.input() {
                cart.input.keys.clear();
            }
            self.cancel_held();
            self.focus = None;
            return false;
        };
        if self.focus.as_ref() != Some(&site.link)
            && let Some(cart) = self.input()
        {
            cart.input.keys.clear();
            self.cancel_held();
        }
        self.focus = Some(site.link.clone());
        let entry = self.entries.get_mut(&site.link).expect("visible cartridge");
        self.reveal = entry.player;
        let cart = &mut entry.cart;
        let at = local(&site, at);
        [cart.input.x, cart.input.y] = at;
        cart.input.tap = true;
        true
    }

    pub(super) fn toggle(&mut self, player: u64, was_expanded: bool) {
        if self.expanded() != was_expanded {
            return;
        }
        let Some(site) = self
            .visible
            .iter()
            .find(|site| self.entries[&site.link].player == player)
        else {
            return;
        };
        let link = site.link.clone();
        self.expanded = (!was_expanded).then(|| link.clone());
        self.focus = Some(link);
        // The picture moves and resizes: a held finger no longer points where it did.
        self.cancel_held();
        self.visible.clear();
    }

    pub(super) fn paint(
        &mut self,
        pair: &Pair,
        list: &mut DrawList,
        over: &mut DrawList,
        view: Rect,
        screen: Rect,
        safe: Rect,
    ) {
        self.visible.clear();
        self.controls.clear();
        let reveal = std::mem::take(&mut self.reveal);
        if let Some(link) = self.expanded.as_ref()
            && let Some(entry) = self.entries.get_mut(link)
        {
            list.primitives.clear();
            over.primitives.clear();
            list.rect(screen, 0., Color::hex("#0b0b10"));
            let height = safe.h.max(1.);
            let scale = (safe.w / SIZE[0]).min(height / SIZE[1]);
            let (w, h) = (SIZE[0] * scale, SIZE[1] * scale);
            let picture = Rect::new(safe.x + (safe.w - w) / 2., safe.y + (height - h) / 2., w, h);
            entry.cart.advance(Rect::new(0., 0., SIZE[0], SIZE[1]));
            if let Some(image) = entry.picture() {
                list.push(Prim::Image {
                    rect: picture,
                    image: image.source(),
                    radius: 0.,
                });
            } else {
                bar_label(
                    list,
                    [picture.x + 12., picture.y + 12.],
                    entry
                        .cart
                        .message
                        .as_deref()
                        .unwrap_or("Loading WASM artifact"),
                    13.,
                    500,
                    Color::hex("#a9bad5"),
                );
            }
            self.controls.push(PlayerSite {
                player: entry.player,
                x: safe.right() - 44.,
                y: safe.y,
                expanded: true,
            });
            super::shell::players(&self.controls, reveal);
            self.visible.push(Site {
                link: link.clone(),
                picture,
                visible: picture,
            });
            return;
        }
        let mut painted = HashSet::new();
        for list in [list, over] {
            let mut placeholders = DrawList::default();
            visit(&mut list.primitives, view, &mut |rect, clip, source| {
                let Some((image, opacity)) = source.picture() else {
                    return;
                };
                let Some(link) = image.payload::<ArtifactLink>() else {
                    return;
                };
                let link = link.clone();
                let visible = intersection(rect, clip);
                if visible.w <= 0. || visible.h <= 0. {
                    return;
                }

                let entry = self.entries.entry(link.clone()).or_insert_with(|| {
                    let mut cart = OpenCartridge::new(link.id.clone());
                    match ArtifactWatch::start(pair.clone(), link.clone(), wake) {
                        Ok(watch) => cart.watch = Some(watch),
                        Err(error) => cart.failure = Some(error.to_string()),
                    }
                    static NEXT_PLAYER: AtomicU64 = AtomicU64::new(1);
                    Entry {
                        player: NEXT_PLAYER.fetch_add(1, Ordering::Relaxed),
                        cart,
                        texture: Arc::default(),
                    }
                });
                if painted.insert(link.clone()) {
                    entry.cart.advance(Rect::new(0., 0., SIZE[0], SIZE[1]));
                }
                if let Some(image) = entry.picture() {
                    *source = image.source().with_opacity(opacity);
                } else {
                    placeholders.clip(visible, [0.; 4]);
                    placeholders.rect(rect, 6., Color::hex("#151d2a"));
                    bar_label(
                        &mut placeholders,
                        [rect.x + 12., rect.y + 12.],
                        entry
                            .cart
                            .message
                            .as_deref()
                            .unwrap_or("Loading WASM artifact"),
                        13.,
                        500,
                        Color::hex("#a9bad5"),
                    );
                    placeholders.unclip();
                }
                if visible.w >= 44. && visible.h >= 44. {
                    self.controls.push(PlayerSite {
                        player: entry.player,
                        x: visible.right() - 44.,
                        y: visible.y,
                        expanded: false,
                    });
                }
                self.visible.push(Site {
                    link,
                    picture: rect,
                    visible,
                });
            });
            list.primitives.extend(placeholders.primitives);
        }
        super::shell::players(&self.controls, reveal);
        if self.held.as_ref().is_some_and(|(link, _)| !painted.contains(link)) {
            self.cancel_held();
        }
        self.entries.retain(|link, _| painted.contains(link));
        if self
            .focus
            .as_ref()
            .is_some_and(|link| !painted.contains(link))
        {
            self.focus = None;
        }
    }
}

impl Drop for Cartridges {
    fn drop(&mut self) {
        super::shell::players(&[], 0);
    }
}

/// A point on screen in the cartridge's own logical coordinates.
fn local(site: &Site, at: [f32; 2]) -> [f32; 2] {
    [
        (at[0] - site.picture.x) * SIZE[0] / site.picture.w,
        (at[1] - site.picture.y) * SIZE[1] / site.picture.h,
    ]
}

fn intersection(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect::new(
        x,
        y,
        (a.right().min(b.right()) - x).max(0.),
        (a.bottom().min(b.bottom()) - y).max(0.),
    )
}

fn visit(
    primitives: &mut [Prim],
    viewport: Rect,
    call: &mut impl FnMut(Rect, Rect, &mut bbt_ui_model::draw::ImageSource),
) {
    let mut stack = vec![viewport];
    for primitive in primitives {
        let current = *stack.last().expect("viewport");
        match primitive {
            Prim::Image { rect, image, .. } => call(*rect, current, image),
            Prim::Clip { rect, .. } => stack.push(intersection(*rect, current)),
            Prim::Unclip if stack.len() > 1 => {
                stack.pop();
            }
            Prim::Group { primitives, .. } => visit(primitives, current, call),
            _ => {}
        }
    }
}

fn texture_picture(
    cache: Arc<Mutex<Option<Texture>>>,
    draws: Vec<bboxy450_wasm::Draw>,
) -> RetainedImage {
    retained_picture(SIZE, move |chrome, target, encoder, placement| {
        let bounds = placement.bounds;
        let [w, h] = [bounds.w, bounds.h].map(|n| (n * target.scale).ceil().max(1.) as u32);
        if w > 4096 || h > 4096 || u64::from(w) * u64::from(h) > 4_000_000 {
            return Err("cartridge exceeds its visible image budget".into());
        }
        let [x, y, width, height] = placement.region.pixels;
        let sx = (x as f32 - (bounds.x * target.scale).floor()).max(0.) as u32;
        let sy = (y as f32 - (bounds.y * target.scale).floor()).max(0.) as u32;
        let extent = wgpu::Extent3d {
            width: width.min(w.saturating_sub(sx)),
            height: height.min(h.saturating_sub(sy)),
            depth_or_array_layers: 1,
        };
        if extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        let Ok(mut cache) = cache.try_lock() else {
            return Ok(());
        };
        chrome.paint_image_region(
            placement.region,
            placement.opacity,
            target,
            encoder,
            |chrome, layer, encoder| {
                const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
                if cache
                    .as_ref()
                    .is_none_or(|old| old.image.width() != w || old.image.height() != h)
                {
                    let device = &chrome.context.device;
                    *cache = Some(Texture {
                        renderer: bboxy450_wasm::render::Renderer::new(
                            device.clone(),
                            chrome.context.queue.clone(),
                            FORMAT,
                        ),
                        image: device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("mobile transcript cartridge"),
                            size: wgpu::Extent3d {
                                width: w,
                                height: h,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: FORMAT,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::COPY_SRC,
                            view_formats: &[],
                        }),
                    });
                }
                let entry = cache.as_mut().expect("prepared texture");
                let view = entry.image.create_view(&Default::default());
                let scale = (w as f32 / SIZE[0]).min(h as f32 / SIZE[1]);
                entry.renderer.encode(encoder, &view, [w, h], &draws, scale);
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        origin: wgpu::Origin3d { x: sx, y: sy, z: 0 },
                        ..entry.image.as_image_copy()
                    },
                    layer.view.texture().as_image_copy(),
                    extent,
                );
                Ok(())
            },
        )
    })
}
