// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! The seat viewport places WASM frames in the shared transcript image slots.
//! Texture composition adapted from bboxy450-term, crates/bboxy450-term/src/gpu.rs.
//! https://github.com/bboxy450/bboxy450-term/blob/main/ATTRIBUTION.md
use super::{OpenCartridge, bar_label, wake};
use crate::{
    link::Pair,
    relay::{ArtifactLink, ArtifactWatch},
    seat::hit,
};
use bboxy450_harness::frontends::gui::rich::ImagePreparation;
use bbt_doc::{Block, BlockKind, Inline, Markdown};
use bbt_render::chrome::retained_picture;
use bbt_ui_model::{
    draw::{Color, DrawList, ImageAsset, Prim, RetainedImage},
    layout::Rect,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

pub(super) const SIZE: [f32; 2] = [960., 600.];

pub(crate) fn preparation(swarm: String) -> Arc<ImagePreparation> {
    ImagePreparation::new(move |md: &mut Markdown| {
        blocks(&mut md.blocks, &swarm);
        Vec::new()
    })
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
}
#[derive(Clone)]
struct Site {
    link: ArtifactLink,
    picture: Rect,
    visible: Rect,
    button: Rect,
}

struct Entry {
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

    pub(super) fn tap(&mut self, at: [f32; 2]) -> bool {
        if let Some(site) = self.visible.iter().rev().find(|site| hit(site.button, at)) {
            let link = site.link.clone();
            self.expanded = self.expanded.is_none().then(|| link.clone());
            self.focus = Some(link);
            self.visible.clear();
            return true;
        }
        let site = self
            .visible
            .iter()
            .rev()
            .find(|site| hit(site.visible, at))
            .cloned();
        let Some(site) = site else {
            if self.expanded() {
                return true;
            }
            if let Some(cart) = self.input() {
                cart.input.keys.clear();
            }
            self.focus = None;
            return false;
        };
        if self.focus.as_ref() != Some(&site.link)
            && let Some(cart) = self.input()
        {
            cart.input.keys.clear();
        }
        self.focus = Some(site.link.clone());
        let cart = &mut self
            .entries
            .get_mut(&site.link)
            .expect("visible cartridge")
            .cart;
        cart.input.x = (at[0] - site.picture.x) * SIZE[0] / site.picture.w;
        cart.input.y = (at[1] - site.picture.y) * SIZE[1] / site.picture.h;
        cart.input.tap = true;
        true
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
        if let Some(link) = self.expanded.as_ref()
            && let Some(entry) = self.entries.get_mut(link)
        {
            list.primitives.clear();
            over.primitives.clear();
            list.rect(screen, 0., Color::hex("#0b0b10"));
            let bar = Rect::new(safe.x, safe.y, safe.w, 44.);
            let height = (safe.h - bar.h).max(1.);
            let scale = (safe.w / SIZE[0]).min(height / SIZE[1]);
            let (w, h) = (SIZE[0] * scale, SIZE[1] * scale);
            let picture = Rect::new(
                safe.x + (safe.w - w) / 2.,
                bar.bottom() + (height - h) / 2.,
                w,
                h,
            );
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
            let button = fullscreen_button(over, bar, true);
            self.visible.push(Site {
                link: link.clone(),
                picture,
                visible: picture,
                button,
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
                        Err(error) => cart.message = Some(error.to_string()),
                    }
                    Entry {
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
                let button = fullscreen_button(&mut placeholders, visible, false);
                self.visible.push(Site {
                    link,
                    picture: rect,
                    visible,
                    button,
                });
            });
            list.primitives.extend(placeholders.primitives);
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

fn fullscreen_button(list: &mut DrawList, visible: Rect, expanded: bool) -> Rect {
    let width = visible.w.min(if expanded { 138. } else { 102. });
    let button = Rect::new(
        visible.right() - width,
        visible.y,
        width,
        visible.h.min(44.),
    );
    list.clip(button, [0.; 4]);
    list.rect(button, 5., Color::hex("#262932"));
    bar_label(
        list,
        [button.x + 12., button.y + 12.],
        if expanded {
            "Exit Fullscreen"
        } else {
            "Fullscreen"
        },
        14.,
        600,
        Color::hex("#f2f3f6"),
    );
    list.unclip();
    button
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
