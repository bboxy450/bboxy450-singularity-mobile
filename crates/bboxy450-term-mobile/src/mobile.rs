// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

#[cfg(target_os = "ios")]
#[path = "mobile_inline.rs"]
pub(crate) mod inline;

use crate::inbox::{Inbox, Palette};
use crate::link::{Link, Pair};
use crate::scroll::{DragSpeed, Momentum};
use crate::seat::{self, SeatView};
use bbt_render::{
    chrome::{ChromeRenderer, ChromeTarget, icons::Image},
    device::DeviceContext,
};
use bbt_ui::Density;
use bbt_ui_model::{
    draw::{DrawCtx, DrawList, TextStyle, TypeScale},
    layout::Rect,
};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wgpu::CurrentSurfaceTexture;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, Ime, Touch, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

/// Wakes the event loop from the link thread and from the URL handler.
static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
/// A `bboxy://pair?...` link the system opened the app with, not yet applied.
static PAIR_URL: Mutex<Option<String>> = Mutex::new(None);

/// What the platform shell (apps/ios/main.m) reports between frames.
enum Native {
    Cartridge(String, Vec<u8>),
    Png(Vec<u8>),
    File(String, Vec<u8>),
    /// A finished recording: 16 kHz mono 16-bit WAV for the Mac to transcribe.
    VoiceWav(Vec<u8>),
    Level(f32),
    /// What the Mac heard in the recording.
    Voice(String),
    /// Recording or transcription stopped; `Some` says why it could not run.
    VoiceEnded(Option<String>),
    Keyboard(f32),
    #[cfg(target_os = "ios")]
    Paste(u64, String),
    #[cfg(target_os = "ios")]
    Player(u64, bool),
}
static NATIVE: Mutex<Vec<Native>> = Mutex::new(Vec::new());

fn native(event: Native) {
    NATIVE.lock().unwrap().push(event);
    wake();
}

#[cfg(target_os = "ios")]
mod shell {
    use super::{Native, native};
    use std::ffi::{CStr, c_char};

    /// The shell's side, registered by apps/ios/main.m before the event loop starts.
    #[derive(Clone, Copy)]
    struct Shell {
        is_dark: extern "C" fn() -> bool,
        attach: extern "C" fn(),
        voice: extern "C" fn(bool),
        paste_focus: extern "C" fn(u64),
        paste_menu: extern "C" fn(f32, f32),
        players: extern "C" fn(*const super::inline::PlayerSite, usize, u64),
    }
    static SHELL: std::sync::OnceLock<Shell> = std::sync::OnceLock::new();

    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_shell(
        is_dark: extern "C" fn() -> bool,
        attach: extern "C" fn(),
        voice: extern "C" fn(bool),
        paste_focus: extern "C" fn(u64),
        paste_menu: extern "C" fn(f32, f32),
        players: extern "C" fn(*const super::inline::PlayerSite, usize, u64),
    ) {
        let _ = SHELL.set(Shell {
            is_dark,
            attach,
            voice,
            paste_focus,
            paste_menu,
            players,
        });
    }
    pub(super) fn players(sites: &[super::inline::PlayerSite], reveal: u64) {
        if let Some(shell) = SHELL.get() {
            (shell.players)(sites.as_ptr(), sites.len(), reveal);
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_toggle_player(player: u64, expanded: bool) {
        native(Native::Player(player, expanded));
    }
    // Each runs UIKit work on the main thread, the thread winit runs this loop on.
    pub(super) fn is_dark() -> bool {
        SHELL.get().is_none_or(|shell| (shell.is_dark)())
    }
    pub(super) fn attach() {
        if let Some(shell) = SHELL.get() {
            (shell.attach)();
        }
    }
    pub(super) fn voice(start: bool) {
        if let Some(shell) = SHELL.get() {
            (shell.voice)(start);
        }
    }

    /// # Safety
    /// `text` is NUL-terminated UTF-8 or null, valid for the call.
    unsafe fn string(text: *const c_char) -> Option<String> {
        (!text.is_null()).then(|| {
            // SAFETY: the caller's contract.
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        })
    }
    /// # Safety
    /// `bytes` points at `len` readable bytes, valid for the call.
    unsafe fn bytes(bytes: *const u8, len: usize) -> Vec<u8> {
        if bytes.is_null() {
            return Vec::new();
        }
        // SAFETY: the caller's contract.
        unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec()
    }

    pub(super) fn paste_focus(focus: u64) {
        if let Some(shell) = SHELL.get() {
            (shell.paste_focus)(focus);
        }
    }

    pub(super) fn paste_menu([x, y]: [f32; 2]) {
        if let Some(shell) = SHELL.get() {
            (shell.paste_menu)(x, y);
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_paste(focus: u64, data: *const u8, len: usize) {
        // The shell holds the UTF-8 NSData for the duration of this call.
        if let Ok(text) = String::from_utf8(unsafe { bytes(data, len) }) {
            native(Native::Paste(focus, text));
        }
    }

    /// Bytes delivered by Files when the operator opens a WASM document.
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_cartridge(name: *const c_char, data: *const u8, len: usize) {
        // SAFETY: the scene delegate owns the name and file buffer through this call.
        let name = unsafe { string(name) }.unwrap_or_else(|| "Artifact".into());
        if len <= crate::cartridge::MAX_BYTES {
            native(Native::Cartridge(name, unsafe { bytes(data, len) }));
        }
    }

    /// A picked image, as PNG.
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_image(data: *const u8, len: usize) {
        // SAFETY: main.m passes an NSData's bytes and length.
        native(Native::Png(unsafe { bytes(data, len) }));
    }
    /// A picked file and its name.
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_file(name: *const c_char, data: *const u8, len: usize) {
        // SAFETY: main.m passes a UTF8String and an NSData's bytes and length.
        let name = unsafe { string(name) }.unwrap_or_default();
        native(Native::File(name, unsafe { bytes(data, len) }));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_level(db:f32) {
        native(Native::Level(db));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_voice_wav(data: *const u8, len: usize) {
        // SAFETY: main.m passes an NSData's bytes and length.
        native(Native::VoiceWav(unsafe { bytes(data, len) }));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_voice_ended(error: *const c_char) {
        // SAFETY: main.m passes a UTF8String or NULL.
        native(Native::VoiceEnded(unsafe { string(error) }));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_keyboard(height: f32) {
        native(Native::Keyboard(height));
    }
    /// The system appearance changed; the next pump reads it.
    #[unsafe(no_mangle)]
    pub extern "C" fn bboxy450_ios_changed() {
        super::wake();
    }
}

#[cfg(target_os = "android")]
mod shell {
    pub(super) fn is_dark() -> bool {
        true
    }
    pub(super) fn attach() {}
    pub(super) fn voice(_start: bool) {}
}

fn wake() {
    if let Some(proxy) = PROXY.get() {
        let _ = proxy.send_event(());
    }
}

/// Called by the scene delegate in apps/ios/main.m when iOS opens a `bboxy://` link.
#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn bboxy450_ios_open_url(url: *const std::ffi::c_char) {
    if url.is_null() {
        return;
    }
    // SAFETY: the delegate passes a NUL-terminated UTF-8 string that outlives this call.
    let url = unsafe { std::ffi::CStr::from_ptr(url) }
        .to_string_lossy()
        .into_owned();
    *PAIR_URL.lock().unwrap() = Some(url);
    wake();
}

#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn bboxy450_ios_main() {
    run(EventLoop::new().expect("iOS event loop"));
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;

    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("bboxy450-mobile")
            .with_max_level(log::LevelFilter::Info)
            .with_filter(
                android_logger::FilterBuilder::new()
                    .filter_level(log::LevelFilter::Warn)
                    .filter_module(module_path!(), log::LevelFilter::Info)
                    .build(),
            ),
    );
    run(EventLoop::builder()
        .with_android_app(app)
        .build()
        .expect("Android event loop"));
}

fn report(message: &str) {
    #[cfg(target_os = "ios")]
    println!("{message}");
    #[cfg(target_os = "android")]
    log::info!("{message}");
}

fn run(event_loop: EventLoop<()>) {
    let _ = PROXY.set(event_loop.create_proxy());
    // A relay socket is bound by a short relative name; see `Relay::start`.
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let mut app = App {
        window: None,
        cartridge: None,
        display: None,
        inbox: Inbox::unpaired(),
        gesture: None,
        momentum: None,
        link: None,
        pair: None,
        parked: Vec::new(),
        chosen: false,
        loaded: false,
        auto_open: std::env::var("BBOXY_OPEN_SEAT").ok(),
        scroll_end: std::env::var_os("BBOXY_SCROLL_END").is_some(),
        seat: None,
        #[cfg(target_os = "ios")]
        inline: inline::Cartridges::default(),
        keyboard: 0.,
        recording: false,
        voice_target: None,
        voice_busy: false,
        meter: Default::default(),
        notice: None,
        ime: false,
        #[cfg(target_os = "ios")]
        paste_target: None,
        #[cfg(target_os = "ios")]
        paste_generation: 0,
        sent_size: [0.; 2],
    };
    event_loop.run_app(&mut app).expect("mobile event loop");
}

struct Display {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    chrome: ChromeRenderer,
    cartridge: Option<bboxy450_wasm::render::Renderer>,
    /// The full-screen player draws here at its stage's size, then copies into the stage.
    stage: Option<wgpu::Texture>,
    ready: bool,
}

impl Display {
    async fn new(window: Arc<Window>) -> Result<Self, Box<dyn std::error::Error>> {
        let size = surface_size(&window);
        let backends = if cfg!(target_os = "ios") {
            wgpu::Backends::METAL
        } else {
            wgpu::Backends::VULKAN | wgpu::Backends::GL
        };
        let mut instance_desc = wgpu::InstanceDescriptor::new_without_display_handle();
        instance_desc.backends = backends;
        // Older emulator SPIR-V consumers reject the newer WGSL source-language debug tag.
        if cfg!(target_os = "android") {
            instance_desc.flags.remove(wgpu::InstanceFlags::DEBUG);
        }
        let instance = wgpu::Instance::new(instance_desc);
        let surface = instance.create_surface(window)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::None,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits())
                    .using_alignment(adapter.limits()),
                ..Default::default()
            })
            .await?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface has no default configuration")?;
        // The shared chrome shader composites in display space.
        let formats = surface.get_capabilities(&adapter).formats;
        let gamma = config.format.remove_srgb_suffix();
        if formats.contains(&gamma) {
            config.format = gamma;
        } else if config.format.is_srgb() {
            config.view_formats.push(gamma);
        }
        let context = DeviceContext {
            device,
            queue,
            adapter_info: adapter.get_info(),
        };
        // The cartridge's stage is copied into the frame.
        if surface.get_capabilities(&adapter).usages.contains(wgpu::TextureUsages::COPY_DST) {
            config.usage |= wgpu::TextureUsages::COPY_DST;
        }
        surface.configure(&context.device, &config);
        // The harness view's icons; the Inbox draws none of its own.
        let chrome = ChromeRenderer::with_context(
            context,
            bboxy450_harness::frontends::gui::assets::icons(),
        )?;
        Ok(Self {
            surface,
            config,
            chrome,
            cartridge: None,
            stage: None,
            ready: false,
        })
    }

    /// Whether the cartridge's picture can be copied into this surface (its stage).
    fn copies(&self) -> bool {
        self.config.usage.contains(wgpu::TextureUsages::COPY_DST)
    }

    fn draw(
        &mut self,
        window: &Window,
        list: &DrawList,
        over: Option<&DrawList>,
        images: &[Arc<Image>],
        cartridge: Option<(&[bboxy450_wasm::Draw], Rect)>,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let size = surface_size(window);
        if size.width == 0 || size.height == 0 {
            return Ok(true);
        }
        let device = self.chrome.context.device.clone();
        if self.config.width != size.width || self.config.height != size.height {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&device, &self.config);
        }
        let texture = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(texture) => texture,
            CurrentSurfaceTexture::Suboptimal(texture) => {
                drop(texture);
                self.surface.configure(&device, &self.config);
                window.request_redraw();
                return Ok(true);
            }
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&device, &self.config);
                window.request_redraw();
                return Ok(true);
            }
            CurrentSurfaceTexture::Lost => return Ok(false),
            CurrentSurfaceTexture::Timeout => {
                window.request_redraw();
                return Ok(true);
            }
            CurrentSurfaceTexture::Occluded => return Ok(true),
            CurrentSurfaceTexture::Validation => {
                return Err("surface texture validation failed".into());
            }
        };
        let view = texture.texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        for image in images {
            self.chrome.add_image(image)?;
        }
        let target = || ChromeTarget {
            width: self.config.width,
            height: self.config.height,
            scale: window.scale_factor() as f32,
            view: &view,
            format: self.config.format,
        };
        self.chrome.begin_frame();
        if let Some((draws, stage)) = cartridge {
            let copies = self.copies();
            let renderer = self.cartridge.get_or_insert_with(|| bboxy450_wasm::render::Renderer::new(
                device.clone(), self.chrome.context.queue.clone(), self.config.format));
            let scale = window.scale_factor() as f32;
            if copies {
                // The guest renders at its stage's size and aspect, then lands in the stage;
                // the cleared frame and the bar take the rest of the screen.
                let [x, y, w, h] = crate::cartridge::stage_pixels(stage, scale, [size.width, size.height]);
                let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
                if self.stage.as_ref().is_none_or(|t| t.size() != extent) {
                    self.stage = Some(device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("cartridge stage"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: self.config.format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    }));
                }
                let staged = self.stage.as_ref().unwrap();
                self.chrome.draw(list, target(), &mut encoder)?;
                renderer.encode(&mut encoder, &staged.create_view(&Default::default()), [w, h], draws, scale);
                encoder.copy_texture_to_texture(
                    staged.as_image_copy(),
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x, y, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    extent,
                );
            } else {
                // No copy into this surface: the guest takes the whole frame under the bar, and
                // `player_rect` gives it the whole screen for its size and touch to match.
                renderer.draw(&view, size.width, size.height, draws, scale);
                self.chrome.draw_overlay(list, target(), &mut encoder)?;
            }
        } else {
            self.chrome.draw(list, target(), &mut encoder)?;
        }
        if let Some(over) = over.filter(|over| !over.primitives.is_empty()) {
            self.chrome.draw_overlay(over, target(), &mut encoder)?;
        }
        self.chrome.flush();
        let queue = &self.chrome.context.queue;
        queue.submit([encoder.finish()]);
        window.pre_present_notify();
        queue.present(texture);
        if !self.ready {
            report(&format!(
                "BBOXY_INBOX_READY backend={:?}",
                self.chrome.context.adapter_info.backend
            ));
            self.ready = true;
        }
        Ok(true)
    }
}

fn surface_size(window: &Window) -> PhysicalSize<u32> {
    #[cfg(target_os = "ios")]
    {
        window.outer_size()
    }
    #[cfg(target_os = "android")]
    {
        window.inner_size()
    }
}

fn viewport(window: &Window) -> (Rect, Rect, f32) {
    let scale = window.scale_factor() as f32;
    let size = surface_size(window);
    let screen = Rect::new(
        0.,
        0.,
        size.width as f32 / scale,
        size.height as f32 / scale,
    );
    #[cfg(target_os = "ios")]
    let safe = {
        let origin = window.outer_position().unwrap_or_default();
        let inset = window.inner_position().unwrap_or(origin);
        let inner = window.inner_size();
        Rect::new(
            (inset.x - origin.x) as f32 / scale,
            (inset.y - origin.y) as f32 / scale,
            inner.width as f32 / scale,
            inner.height as f32 / scale,
        )
    };
    #[cfg(target_os = "android")]
    let safe = {
        use winit::platform::android::WindowExtAndroid;
        let r = window.content_rect();
        if r.right <= r.left || r.bottom <= r.top {
            screen
        } else {
            let left = (r.left as f32 / scale).clamp(0., screen.w);
            let top = (r.top as f32 / scale).clamp(0., screen.h);
            let right = (r.right as f32 / scale).clamp(left, screen.w);
            let bottom = (r.bottom as f32 / scale).clamp(top, screen.h);
            Rect::new(left, top, right - left, bottom - top)
        }
    };
    (screen, safe, scale)
}

struct Gesture {
    id: u64,
    origin: [f32; 2],
    last: [f32; 2],
    scroll: f32,
    dragging: bool,
    /// Decided at the first eight points of travel: sideways steps between seats.
    sideways: bool,
    /// When the finger went down: a still press of 450 ms is a long press.
    started: Instant,
    speed: DragSpeed,
    stopped_scroll: bool,
}

impl Gesture {
    fn new(id: u64, point: [f32; 2], scroll: f32, stopped_scroll: bool) -> Self {
        let now = Instant::now();
        Self {
            id,
            origin: point,
            last: point,
            scroll,
            dragging: false,
            sideways: false,
            started: now,
            speed: DragSpeed::new(now),
            stopped_scroll,
        }
    }

    fn scroll_step(&mut self, point: [f32; 2], phase: TouchPhase, now: Instant) -> f32 {
        let step = self.last[1] - point[1];
        self.last = point;
        // Lift often repeats the last move's coordinates.
        if phase == TouchPhase::Moved || step != 0. {
            self.speed.sample(step, now);
        }
        step
    }
}

/// A paired Mac that is not the open one.
struct Parked {
    pair: Pair,
    link: Link,
    inbox: Inbox,
}

impl Parked {
    fn start(pair: Pair) -> Self {
        Self {
            inbox: Inbox::paired(&pair.label()),
            link: Link::start(pair.clone(), wake),
            pair,
        }
    }
}

fn contact_of(phase: TouchPhase) -> crate::cartridge::Contact {
    use crate::cartridge::Contact;
    match phase {
        TouchPhase::Started => Contact::Press,
        TouchPhase::Moved => Contact::Move,
        TouchPhase::Ended => Contact::Release,
        TouchPhase::Cancelled => Contact::Cancel,
    }
}

struct OpenCartridge {
    name: String,
    worker: Option<crate::cartridge::Cartridge>,
    watch: Option<crate::relay::ArtifactWatch>,
    revision: Option<u64>,
    message: Option<String>,
    /// The watch's last error or a revision that could not open, shown until a revision plays.
    failure: Option<String>,
    input: bboxy450_wasm::Input,
    opened: Instant,
    previous: Instant,
    finger: Option<u64>,
}

impl OpenCartridge {
    fn new(name: String) -> Self {
        let now = Instant::now();
        Self {
            name,
            worker: None,
            watch: None,
            revision: None,
            message: None,
            failure: None,
            input: Default::default(),
            opened: now,
            previous: now,
            finger: None,
        }
    }

    fn key(&mut self, logical_key: Key, state: ElementState) {
        use bboxy450_wasm::key;
        let code = match logical_key {
            Key::Named(NamedKey::Enter) => Some(key::ENTER),
            Key::Named(NamedKey::ArrowLeft) => Some(key::LEFT),
            Key::Named(NamedKey::ArrowRight) => Some(key::RIGHT),
            Key::Named(NamedKey::ArrowUp) => Some(key::UP),
            Key::Named(NamedKey::ArrowDown) => Some(key::DOWN),
            Key::Named(NamedKey::Escape) => Some(key::ESCAPE),
            Key::Character(ref ch) if ch.len()==1 && ch.is_ascii() => Some(ch.as_bytes()[0].to_ascii_lowercase() as u32),
            _ => None,
        };
        if let Some(code)=code {
            if state == ElementState::Pressed { self.input.keys.insert(code); }
            else { self.input.keys.remove(&code); }
        }
    }

    /// A new revision plays on the running worker, keeping the world when its layout
    /// matches; the first revision, or one after the worker stopped, opens a new worker.
    fn replace(&mut self, revision: u64, bytes: Vec<u8>) {
        if let Some(worker) = self.worker.as_mut().filter(|worker| worker.error.is_none()) {
            worker.replace(revision, bytes);
            return;
        }
        match crate::cartridge::Cartridge::open(bytes, wake) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.revision = Some(revision);
                self.failure = None;
            }
            Err(error) => self.failure = Some(format!("Revision {revision}: {error}")),
        }
    }

    /// One frame for the guest, whose width and height are its `stage`'s.
    fn advance(&mut self, stage: Rect) {
        // Completions first, so a finished replace frees the worker for the next revision.
        if let Some(active) = self.worker.as_mut() {
            while active.receive() {}
            if let Some((revision, _)) = active.revision
                && self.revision != Some(revision)
            {
                self.revision = Some(revision);
                self.failure = None;
            }
        }
        // One revision in flight: the rest wait in the watch's one-slot channel.
        let ready = self.worker.as_ref().is_none_or(|w| w.error.is_some() || w.ready_for_revision());
        let update = self
            .watch
            .as_ref()
            .filter(|_| ready)
            .and_then(|watch| watch.rx.try_recv().ok());
        match update {
            Some(Ok((revision, bytes))) => self.replace(revision, bytes),
            Some(Err(error)) => self.failure = Some(error),
            None => {}
        }
        let now = Instant::now();
        self.input.w = stage.w;
        self.input.h = stage.h;
        self.input.t = (now - self.opened).as_secs_f64();
        self.message = self.failure.clone();
        if let Some(active) = self.worker.as_mut() {
            self.message = active.error.clone().or_else(|| active.refused.clone()).or(self.message.take());
            if active.step((now - self.previous).as_secs_f32().min(0.1), &self.input) {
                self.previous = now;
                self.input.tap = false;
            }
        }
    }
}

struct App {
    cartridge: Option<OpenCartridge>,
    window: Option<Arc<Window>>,
    display: Option<Display>,
    inbox: Inbox,
    gesture: Option<Gesture>,
    momentum: Option<Momentum>,
    /// The open Mac: its link and pairing. `inbox` is its list.
    link: Option<Link>,
    pair: Option<Pair>,
    /// The other paired Macs, each with its link up and its own list filling.
    parked: Vec<Parked>,
    /// The person opened the open Mac themselves; it stays open while unreachable.
    chosen: bool,
    /// The stored pairs have been read.
    loaded: bool,
    /// `BBOXY_OPEN_SEAT=<name>`: open this harness seat once the Mac lists it, so a
    /// script can check the seat screen without a tap.
    auto_open: Option<String>,
    /// `BBOXY_SCROLL_END=1`: hold the list at its bottom, so a script can check the
    /// cards below the fold without a swipe.
    scroll_end: bool,
    /// The open harness seat; `None` shows the list.
    seat: Option<SeatView>,
    #[cfg(target_os = "ios")]
    inline: inline::Cartridges,
    /// The system keyboard's height in points, 0 when it is down.
    keyboard: f32,
    recording: bool,
    voice_target: Option<(bool,String)>,
    voice_busy: bool,
    meter: bbt_ui::modules::composer::voice::Meter,
    /// One line in the seat bar: why dictation or an upload did not happen.
    notice: Option<String>,
    ime: bool,
    #[cfg(target_os = "ios")]
    paste_target: Option<(bool, String)>,
    #[cfg(target_os = "ios")]
    paste_generation: u64,
    sent_size: [f32; 2],
}

const BAR: f32 = 40.;

/// The seat screen's own controls, above the harness view.
#[derive(Clone, Copy)]
enum Bar {
    Back,
    Attach,
    Mic,
}

struct SeatScreen {
    list: DrawList,
    over: DrawList,
    /// Where the harness view sits; its frame is drawn from this origin.
    view: Rect,
    controls: [(Rect, Bar); 3],
}

fn bar_label(
    draw: &mut DrawList,
    at: [f32; 2],
    text: &str,
    size: f32,
    weight: u16,
    color: bbt_ui_model::draw::Color,
) {
    draw.text(
        Rect::new(at[0], at[1], 400., size * 1.4),
        text,
        TextStyle {
            scale: TypeScale::Custom(size),
            weight,
            ..Default::default()
        },
        color,
    );
}

impl App {
    fn voice_field(&self) -> Option<(bool,String)> {
        if self.cartridge.is_some() {return None;}
        #[cfg(target_os="ios")]
        if self.inline.focused() {return None;}
        if let Some(seat)=&self.seat {
            return seat.shot.mic.map(|_|(true,seat.seat.clone()));
        }
        self.inbox.draft_key().map(|key|(false,key))
    }

    fn cancel_voice(&mut self) {
        self.voice_target=None;
        if std::mem::take(&mut self.recording) {shell::voice(false);}
    }

    fn toggle_voice(&mut self) {
        if self.recording {
            self.recording=false;
            shell::voice(false);
        } else if !self.voice_busy && self.pair.is_some() && let Some(field)=self.voice_field() {
            self.voice_target=Some(field);
            self.voice_busy=true;
            self.recording=true;
            self.meter=Default::default();
            self.voice_status(None,false);
            shell::voice(true);
        }
    }

    fn voice_status(&mut self, text:Option<String>, error:bool) {
        if self.seat.is_some(){self.notice=text;}else{self.inbox.voice_status(text,error);}
    }

    fn end_voice(&mut self, error:Option<String>) -> bool {
        self.recording=false;
        self.voice_busy=false;
        if self.voice_target.is_some() && self.voice_target.take()==self.voice_field() {
            self.voice_status(error,true);
            return true;
        }
        false
    }

    fn stop_scrolling(&mut self) {
        self.gesture = None;
        self.momentum = None;
        if let Some(seat) = &self.seat {
            seat.send(seat::Input::StopScroll);
        }
    }

    fn open_seat(&mut self, id: String) {
        let Some(pair) = self.pair.clone() else {
            return;
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        self.stop_scrolling();
        let (screen, safe, _) = viewport(&window);
        let size = [screen.w, (safe.bottom() - safe.y - BAR).max(1.)];
        self.sent_size = size;
        self.cancel_voice();
        self.notice = None;
        #[cfg(target_os = "ios")]
        let swarm = self.inbox.seat(&id).map_or_else(String::new, |seat| seat.swarm.clone());
        let idle = self.inbox.seat(&id).is_some_and(|seat| seat.is_idle());
        match SeatView::open(pair, id, idle, &std::env::temp_dir(), size, self.inbox.dark, wake,
            #[cfg(target_os = "ios")]
            swarm,
        ) {
            Ok(view) => {
                #[cfg(target_os = "ios")]
                self.clear_paste_focus();
                #[cfg(target_os = "ios")]
                { self.inline = inline::Cartridges::default(); }
                self.seat = Some(view);
            }
            Err(error) => report(&format!("BBOXY_SEAT_ERROR {error}")),
        }
        window.request_redraw();
    }

    fn close_seat(&mut self) {
        #[cfg(target_os = "ios")]
        self.clear_paste_focus();
        self.stop_scrolling();
        self.cancel_voice();
        #[cfg(target_os = "ios")]
        { self.inline = inline::Cartridges::default(); }
        self.seat = None;
        self.keyboard = 0.;
    }

    /// Step to the neighbouring harness seat; `forward` is a swipe to the left.
    fn step_seat(&mut self, forward: bool) {
        let Some(current) = self.seat.as_ref().map(|s| s.seat.clone()) else {
            return;
        };
        let seats = self.inbox.rich_seats(&current);
        let Some(at) = seats.iter().position(|s| s.id == current) else {
            return;
        };
        let next = if forward { at + 1 } else { at.wrapping_sub(1) };
        if let Some(id) = seats.get(next).map(|s| s.id.clone()) {
            self.open_seat(id);
        }
    }

    /// The seat screen: a bar of the phone's own controls over the harness view.
    fn seat_screen(&self, screen: Rect, safe: Rect) -> Option<SeatScreen> {
        let seat = self.seat.as_ref()?;
        let palette = Palette::of(self.inbox.dark);
        let ctx = DrawCtx::new(palette.theme, Density::Comfortable);
        let mut list = DrawList::default();
        list.rect(screen, 0., palette.back);
        let top = safe.y;
        let seats = self.inbox.rich_seats(&seat.seat);
        let place = seats.iter().position(|s| s.id == seat.seat);
        let row = place.map(|at| seats[at]);
        let back = Rect::new(0., top, 52., BAR);
        bar_label(&mut list, [16., top + 5.], "‹", 24., 500, palette.accent);
        let mut x = back.right();
        if let Some(row) = row {
            list.rect(Rect::new(x, top + 16., 8., 8.), 4., row.tone(self.inbox.dark));
            x += 14.;
            bar_label(&mut list, [x, top + 10.], &row.name, 15., 700, ctx.fg());
        }
        // The swarm and this seat's place among its tabs; a notice replaces it.
        let line = self.notice.clone().or_else(|| {
            let row = row?;
            Some(format!(
                "{} · {}/{}",
                row.swarm_name,
                place? + 1,
                seats.len()
            ))
        });
        if let Some(line) = line {
            bar_label(&mut list, [x, top + 27.], &line, 10., 500, ctx.muted());
        }
        let view_top = top + BAR;
        let bottom = if self.keyboard > 0. {
            screen.h - self.keyboard
        } else {
            safe.bottom()
        };
        let view = Rect::new(0., view_top, screen.w, (bottom - view_top).max(1.));
        let mut over = DrawList::default();
        // Paint a frame only at the size it was laid out for; the next one follows.
        if (seat.shot.size[0] - view.w).abs() < 1. {
            list.clip(view, [0.; 4]);
            crate::inbox::shift_list(&seat.shot.list, [view.x, view.y], &mut list);
            list.unclip();
            over.clip(view, [0.; 4]);
            crate::inbox::shift_list(&seat.shot.over, [view.x, view.y], &mut over);
            over.unclip();
        }
        let mut mic=Rect::new(0.,0.,0.,0.);
        if cfg!(target_os="ios") && let Some(mut r)=seat.shot.mic {
            r.x+=view.x;
            r.y+=view.y;
            mic=r;
            self.meter.paint(&mut over,r,self.recording,self.voice_busy);
        }
        // The paperclip sits in the composer just left of the microphone, at its size.
        let mut attach=Rect::new(0.,0.,0.,0.);
        if let Some(mut r)=seat.shot.clip {
            r.x+=view.x;
            r.y+=view.y;
            if mic.w>0. {
                // Icon centres 38 pt apart: the recording pill reaches 20 pt left
                // of the mic's centre, so the clip stays clear of it.
                r.x=mic.x+mic.w/2.-38.-r.w/2.;
            }
            attach=r;
            bbt_ui::modules::composer::voice::paint_clip(&mut over,r);
        }
        Some(SeatScreen {
            list,
            over,
            view,
            controls: [(back, Bar::Back), (attach, Bar::Attach), (mic, Bar::Mic)],
        })
    }

    fn seat_touch(&mut self, window: &Window, touch: Touch) {
        let (screen, safe, scale) = viewport(window);
        let point = [
            touch.location.x as f32 / scale,
            touch.location.y as f32 / scale,
        ];
        // A finger on the focused (or expanded) inline cartridge is the cartridge's: held,
        // moved, released or cancelled, and the document does not scroll under it. Anywhere
        // else the document keeps the touch: it scrolls, and a tap focuses a cartridge.
        #[cfg(target_os = "ios")]
        {
            if touch.phase == TouchPhase::Started
                && self.gesture.is_none()
                && self.inline.press(touch.id, point)
            {
                // The hold takes the finger: stop any fling still carrying the document.
                self.momentum = None;
                if let Some(seat) = &self.seat {
                    seat.send(seat::Input::StopScroll);
                }
                window.request_redraw();
                return;
            }
            if self.inline.holds(touch.id) {
                self.inline.follow(contact_of(touch.phase), point);
                window.request_redraw();
                return;
            }
        }
        let Some(layout) = self.seat_screen(screen, safe) else {
            return;
        };
        if touch.phase == TouchPhase::Started && self.gesture.is_none() {
            if let Some(seat) = &self.seat {
                seat.send(seat::Input::StopScroll);
            }
            self.gesture = Some(Gesture::new(touch.id, point, 0., false));
        }
        let Some(gesture) = &mut self.gesture else {
            return;
        };
        if gesture.id != touch.id {
            return;
        }
        let dx = point[0] - gesture.origin[0];
        let dy = point[1] - gesture.origin[1];
        if !gesture.dragging && dx.hypot(dy) >= 8. {
            gesture.dragging = true;
            gesture.sideways = dx.abs() > dy.abs() * 1.5;
        }
        let (dragging, sideways) = (gesture.dragging, gesture.sideways);
        #[cfg(target_os = "ios")]
        if self.inline.expanded() {
            if touch.phase == TouchPhase::Ended && !dragging {
                self.inline.tap(point);
            }
            if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                self.gesture = None;
            }
            window.request_redraw();
            return;
        }
        let local = [point[0] - layout.view.x, point[1] - layout.view.y];
        match touch.phase {
            TouchPhase::Moved | TouchPhase::Ended if dragging && !sideways => {
                let now = Instant::now();
                let step = gesture.scroll_step(point, touch.phase, now);
                if let Some(seat) = &self.seat {
                    if step != 0. {
                        seat.send(seat::Input::Drag(local, step));
                    }
                    if touch.phase == TouchPhase::Ended
                        && let Some(momentum) = gesture.speed.release(now)
                    {
                        seat.send(seat::Input::Fling(local, momentum));
                    }
                }
            }
            TouchPhase::Ended if dragging && sideways && dx.abs() >= 70. => {
                let from_edge = gesture.origin[0] < 28.;
                self.gesture = None;
                if from_edge && dx > 0. {
                    // From the left edge: back up the tree, to the swarm's seats.
                    self.close_seat();
                } else {
                    self.step_seat(dx < 0.);
                }
                window.request_redraw();
                return;
            }
            TouchPhase::Ended if !dragging => {
                #[cfg(target_os = "ios")]
                if gesture.started.elapsed() >= Duration::from_millis(450)
                    && let Some(seat) = &self.seat
                    && seat.shot.keyboard
                    && seat.shot.draft.is_some_and(|r| seat::hit(r, local))
                {
                    shell::paste_menu(point);
                    self.gesture = None;
                    return;
                }
                #[cfg(target_os = "ios")]
                if self.inline.tap(point) {
                    self.gesture = None;
                    self.pump();
                    return;
                }
                let hit = layout.controls.iter().find(|(r, _)| {
                    point[0] >= r.x
                        && point[0] < r.right()
                        && point[1] >= r.y
                        && point[1] < r.bottom()
                });
                match hit.map(|(_, bar)| *bar) {
                    Some(Bar::Back) => self.close_seat(),
                    Some(Bar::Attach) => shell::attach(),
                    Some(Bar::Mic) => self.toggle_voice(),
                    None => {
                        if let Some(seat) = &self.seat {
                            seat.send(seat::Input::Tap(local));
                        }
                    }
                }
            }
            _ => {}
        }
        if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.gesture = None;
        }
        window.request_redraw();
    }

    #[cfg(target_os = "ios")]
    fn draft_target(&self) -> Option<(bool, String)> {
        if self.cartridge.is_some() || self.inline.focused() {
            return None;
        }
        if let Some(seat) = &self.seat {
            return seat.shot.keyboard.then(|| (true, seat.seat.clone()));
        }
        self.inbox.draft_key().map(|draft| (false, draft))
    }

    #[cfg(target_os = "ios")]
    fn clear_paste_focus(&mut self) {
        if self.paste_target.take().is_some() {
            shell::paste_focus(0);
        }
    }

    /// Platform events, the seat's frames and the keyboard it wants.
    fn pump_seat(&mut self) {
        if self.voice_target.is_some() && self.voice_target!=self.voice_field(){self.cancel_voice();}
        let events: Vec<Native> = std::mem::take(&mut *NATIVE.lock().unwrap());
        for event in events {
            match event {
                Native::Cartridge(name, bytes) => {
                    self.stop_scrolling();
                    let mut cart=OpenCartridge::new(name);
                    cart.replace(1, bytes);
                    self.cartridge=Some(cart);
                }
                #[cfg(target_os = "ios")]
                Native::Player(player, expanded) => self.inline.toggle(player, expanded),
                #[cfg(target_os = "ios")]
                Native::Paste(generation, text) => {
                    if generation == self.paste_generation
                        && self.paste_target.is_some()
                        && self.draft_target() == self.paste_target
                    {
                        if let Some(seat) = &self.seat {
                            seat.send(seat::Input::Insert(text));
                        } else {
                            self.inbox.paste_text(&text);
                        }
                    }
                }
                Native::Keyboard(height) => self.keyboard = height,
                Native::Level(db) => if self.recording {self.meter.sample(db);},
                Native::VoiceEnded(error) => {self.end_voice(error);}
                Native::Png(bytes) => {
                    if let Some(seat) = &self.seat {
                        seat.send(seat::Input::Png(bytes));
                    }
                }
                Native::File(name, bytes) => {
                    if let Some(seat) = &self.seat {
                        seat.send(seat::Input::File(name, bytes));
                    }
                }
                Native::VoiceWav(wav) => {
                    self.recording = false;
                    let Some(pair) = self.pair.clone().filter(|_|self.voice_target.is_some()) else {
                        self.end_voice(None);
                        continue;
                    };
                    // A WAV header alone is 44 bytes: nothing was recorded.
                    if wav.len() <= 44 {
                        self.end_voice(Some("Nothing was recorded".into()));
                        continue;
                    }
                    self.voice_status(Some("Transcribing on your Mac…".into()),false);
                    let spawned = std::thread::Builder::new()
                        .name("bboxy-voice".into())
                        .spawn(move || {
                            native(match crate::relay::transcribe(&pair, &wav) {
                                Ok(text) => Native::Voice(text),
                                Err(error) => Native::VoiceEnded(Some(error)),
                            });
                        });
                    if spawned.is_err() {
                        self.end_voice(Some("Voice could not start".into()));
                    }
                }
                Native::Voice(text) => {
                    let text=text.trim();
                    if self.end_voice(text.is_empty().then(||"No speech heard".into())) && !text.is_empty() {
                        if let Some(seat)=&self.seat {seat.send(seat::Input::Insert(text.into()));}
                        else {self.inbox.type_text(text);}
                    }
                }
            }
        }
        self.inbox.now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let dark = shell::is_dark();
        if dark != self.inbox.dark {
            self.inbox.dark = dark;
            if let Some(seat) = &self.seat {
                seat.send(seat::Input::Dark(dark));
            }
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        #[cfg(target_os = "ios")]
        if let Some((swarm, id, title)) = self.inbox.open_task.take()
            && let Some(pair) = self.pair.clone()
        {
            self.stop_scrolling();
            crate::document::open(pair, swarm, id, title);
        }
        if let Some(id) = self.inbox.open.take()
            && !self.inbox.view_only
        {
            self.inbox.hide_follow();
            self.open_seat(id);
        }
        let want_ime = self.cartridge.is_none() && match &mut self.seat {
            Some(seat) => {
                seat.drain();
                seat.shot.keyboard
            }
            None => self.inbox.editing(),
        };
        #[cfg(target_os = "ios")]
        {
            let target = self.draft_target();
            if self.paste_target != target {
                self.clear_paste_focus();
                if target.is_some() {
                    self.paste_generation += 1;
                    shell::paste_focus(self.paste_generation);
                    self.paste_target = target;
                }
            }
        }
        #[cfg(target_os = "ios")]
        let want_ime = want_ime && !self.inline.focused();
        if want_ime != self.ime {
            self.ime = want_ime;
            window.set_ime_allowed(want_ime);
            if !want_ime {
                self.keyboard = 0.;
            }
        }
        if self.seat.is_some() {
            let (screen, safe, _) = viewport(&window);
            if let Some(layout) = self.seat_screen(screen, safe) {
                let size = [layout.view.w, layout.view.h];
                if size != self.sent_size {
                    self.sent_size = size;
                    if let Some(seat) = &self.seat {
                        seat.send(seat::Input::Size(size));
                    }
                }
            }
        }
        window.request_redraw();
    }

    /// Keep the paired Macs, the open one first.
    fn save_pairs(&self) {
        let pairs: Vec<Pair> = self
            .pair
            .iter()
            .chain(self.parked.iter().map(|p| &p.pair))
            .cloned()
            .collect();
        if let Err(error) = Pair::save_all(&pairs) {
            report(&format!("BBOXY_PAIR_ERROR {error}"));
        }
    }

    /// Make `mac` the open Mac; the one that was open is parked first in the list.
    fn open_mac(&mut self, mac: Parked) {
        if self.cartridge.as_ref().is_some_and(|cart|cart.watch.is_some()) {self.cartridge=None;}
        self.close_seat();
        let dark = self.inbox.dark;
        self.inbox.hide_follow();
        let before = std::mem::replace(&mut self.inbox, mac.inbox);
        self.inbox.dark = dark;
        if let (Some(pair), Some(link)) =
            (self.pair.replace(mac.pair), self.link.replace(mac.link))
        {
            let mut inbox = before;
            inbox.peers.clear();
            self.parked.insert(0, Parked { pair, link, inbox });
        }
    }

    /// Pair with a Mac: a new one opens beside the others, a known one is dialed
    /// again with its new token.
    fn pair_with(&mut self, mut pair: Pair) {
        let known = self.pair.iter().chain(self.parked.iter().map(|m| &m.pair));
        for old in known {
            if old.host == pair.host && old.desktop.is_some() && pair.desktop.is_none() {
                report("BBOXY_PAIR_ERROR pinned Mac needs a pinned pairing link");
                return;
            }
            if old.desktop.is_some() && old.desktop == pair.desktop {
                pair.slot = old.slot.clone();
            }
        }
        let same = |old: &Pair| {
            old.host == pair.host || (pair.desktop.is_some() && old.desktop == pair.desktop)
        };
        if self.pair.as_ref().is_some_and(same) {
            self.pair = None;
            self.link = None;
        }
        self.parked.retain(|mac| !same(&mac.pair));
        self.chosen = false;
        report(&format!("BBOXY_PAIRED {}", pair.host));
        self.open_mac(Parked::start(pair));
        self.save_pairs();
    }

    /// Forget a parked Mac, or the open one (`None`): the next Mac opens in its place.
    fn forget(&mut self, peer: Option<usize>) {
        match peer {
            Some(index) if index < self.parked.len() => drop(self.parked.remove(index)),
            Some(_) => return,
            None => {
                self.pair = None;
                self.link = None;
                if self.parked.is_empty() {
                    self.close_seat();
                    let dark = self.inbox.dark;
                    self.inbox = Inbox::unpaired();
                    self.inbox.dark = dark;
                } else {
                    let next = self.parked.remove(0);
                    self.open_mac(next);
                    self.inbox.preview();
                }
            }
        }
        self.save_pairs();
    }

    /// Apply a pairing link, start the saved links, and move messages both ways.
    fn pump(&mut self) {
        if self.scroll_end {
            self.inbox.scroll = f32::MAX;
        }
        if !self.inbox.view_only
            && let Some(id) = self
                .auto_open
                .as_deref()
                .and_then(|name| self.inbox.rich_named(name))
        {
            report(&format!("BBOXY_OPEN_SEAT {id}"));
            self.auto_open = None;
            self.inbox.open = Some(id);
        }
        self.pump_seat();
        if !self.loaded {
            self.loaded = true;
            // Stored last-open first: park them in reverse so the first ends up open.
            for pair in Pair::load_all().into_iter().rev() {
                self.open_mac(Parked::start(pair));
            }
        }
        if let Some(url) = PAIR_URL.lock().unwrap().take() {
            if let Some(address)=crate::relay::ArtifactLink::parse(&url) {
                self.inbox.hide_follow();
                let mut cart=OpenCartridge::new(address.id.clone());
                self.stop_scrolling();
                match self.pair.clone() {
                    Some(pair) => match crate::relay::ArtifactWatch::start(pair,address,wake) {
                        Ok(watch) => cart.watch=Some(watch),
                        Err(reason) => cart.failure=Some(reason.to_string()),
                    },
                    None => cart.failure=Some("Pair with the Mac that owns this artifact".into()),
                }
                self.cartridge=Some(cart);
                if let Some(window)=&self.window {window.request_redraw();}
            } else {match Pair::from_url(&url) {
                Some(pair) => {
                    self.pair_with(pair);
                }
                None => report("BBOXY_PAIR_ERROR not a bboxy pairing link"),
            }}
        }
        let mut changed = false;
        if let Some(index) = self.inbox.switch.take()
            && index < self.parked.len()
        {
            let mac = self.parked.remove(index);
            self.open_mac(mac);
            self.inbox.view_only = false;
            self.chosen = true;
            self.save_pairs();
            changed = true;
        }
        if let Some(peer) = self.inbox.forget.take() {
            self.forget(peer);
            changed = true;
        }
        if let Some(link) = &self.link {
            changed |= self.inbox.pump(link);
        }
        for mac in &mut self.parked {
            changed |= mac.inbox.pump(&mac.link);
        }
        if changed
            && let Some(index) = crate::inbox::reachable_instead(
                self.inbox.unreachable(),
                self.chosen,
                self.parked.iter().map(|mac| mac.inbox.online()),
            )
        {
            let mac = self.parked.remove(index);
            self.open_mac(mac);
            self.inbox.preview();
        }
        if changed {
            self.inbox.peers = self.parked.iter().map(|mac| mac.inbox.peer()).collect();
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn open_display(&mut self, event_loop: &ActiveEventLoop, window: Arc<Window>) {
        match pollster::block_on(Display::new(window.clone())) {
            Ok(display) => {
                self.display = Some(display);
                window.request_redraw();
            }
            Err(error) => {
                report(&format!("BBOXY_INBOX_ERROR {error}"));
                event_loop.exit();
            }
        }
    }

    fn touch(&mut self, window: &Window, touch: Touch) {
        if let Some(cart) = self.cartridge.as_mut() {
            let (screen,safe,scale) = viewport(window);
            let x = touch.location.x as f32 / scale;
            let y = touch.location.y as f32 / scale;
            let copies = self.display.as_ref().is_some_and(Display::copies);
            let stage = crate::cartridge::player_rect(screen, safe, BAR, copies);
            if touch.phase == TouchPhase::Started {
                if cart.finger.is_some() { return; }
                if x < safe.x + 80. && y >= safe.y && y < safe.y + BAR {
                    self.cartridge = None;
                    self.pump();
                    return;
                }
                if !crate::cartridge::takes_press(stage, [x, y]) {
                    return;
                }
                cart.finger = Some(touch.id);
            }
            if cart.finger != Some(touch.id) { return; }
            crate::cartridge::contact(&mut cart.input, contact_of(touch.phase), crate::cartridge::on_stage(stage, [x, y]));
            if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                cart.finger = None;
            }
            window.request_redraw();
            return;
        }
        if self.seat.is_some() {
            return self.seat_touch(window, touch);
        }
        let scale = window.scale_factor() as f32;
        let point = [
            touch.location.x as f32 / scale,
            touch.location.y as f32 / scale,
        ];
        if touch.phase == TouchPhase::Started && self.gesture.is_none() {
            let stopped = self.momentum.take().is_some();
            self.gesture = Some(Gesture::new(
                touch.id,
                point,
                self.inbox.scroll_position(),
                stopped,
            ));
        }
        let Some(gesture) = &mut self.gesture else {
            return;
        };
        if gesture.id != touch.id {
            return;
        }
        let dx = point[0] - gesture.origin[0];
        let dy = point[1] - gesture.origin[1];
        gesture.dragging |= dx.hypot(dy) >= 8.;
        match touch.phase {
            TouchPhase::Moved | TouchPhase::Ended if gesture.dragging => {
                let now = Instant::now();
                gesture.scroll_step(point, touch.phase, now);
                if self.inbox.scroll_to(gesture.scroll - dy) {
                    window.request_redraw();
                }
                if touch.phase == TouchPhase::Ended {
                    self.momentum = gesture.speed.release(now);
                }
            }
            TouchPhase::Ended if !gesture.stopped_scroll => {
                let (screen, safe, _) = viewport(window);
                let frame = self.inbox.layout(screen, safe);
                if cfg!(target_os="ios") && frame.mic.is_some_and(|r|seat::hit(r,point)) {
                    self.toggle_voice();
                    self.gesture=None;
                    window.request_redraw();
                    return;
                }
                let held = gesture.started.elapsed() >= Duration::from_millis(450);
                #[cfg(target_os = "ios")]
                if held && frame.draft.is_some_and(|r| seat::hit(r, point)) {
                    shell::paste_menu(point);
                    self.gesture = None;
                    return;
                }
                let action = if held {
                    frame.hold(point)
                } else {
                    frame.hit(point)
                };
                if let Some(action) = action {
                    let before = self.inbox.view_only;
                    self.inbox.act(action);
                    if before && !self.inbox.view_only {
                        self.chosen = true;
                        self.save_pairs();
                    }
                    self.pump();
                }
            }
            _ => {}
        }
        if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.gesture = None;
        }
    }
}

impl ApplicationHandler for App {
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(momentum) = &mut self.momentum
            && let Some(delta) = momentum.step(Instant::now())
        {
            let target = self.inbox.scroll_position() + delta;
            let moved = self.inbox.scroll_to(target);
            if moved && let Some(window) = &self.window {
                window.request_redraw();
            }
            if !moved || self.inbox.scroll_position() != target || momentum.finished() {
                self.momentum = None;
            }
        }
        event_loop.set_control_flow(
            self.momentum
                .as_ref()
                .map_or(ControlFlow::Wait, |motion| ControlFlow::WaitUntil(motion.deadline())),
        );
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        self.pump();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            match event_loop.create_window(Window::default_attributes().with_title("Singularity")) {
                Ok(window) => self.window = Some(Arc::new(window)),
                Err(error) => {
                    report(&format!("BBOXY_INBOX_ERROR {error}"));
                    event_loop.exit();
                    return;
                }
            }
        }
        let window = self.window.as_ref().unwrap().clone();
        for link in self.link.iter().chain(self.parked.iter().map(|mac| &mac.link)) {
            link.foreground();
        }
        self.pump();
        if self.display.is_none() {
            self.open_display(event_loop, window);
        } else {
            window.request_redraw();
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        #[cfg(target_os = "ios")]
        {
            self.clear_paste_focus();
            self.inline = inline::Cartridges::default();
        }
        self.display = None;
        for link in self.link.iter().chain(self.parked.iter().map(|mac| &mac.link)) {
            link.background();
        }
        self.inbox.hide_follow();
        self.stop_scrolling();
        report("BBOXY_INBOX_SUSPENDED");
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.clone().filter(|w| w.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => {
                self.inbox.hide_follow();
                self.stop_scrolling();
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                window.request_redraw()
            }
            WindowEvent::Touch(touch) if self.display.is_some() => self.touch(&window, touch),
            WindowEvent::KeyboardInput { event, .. } if self.cartridge.is_some() => {
                let cart = self.cartridge.as_mut().unwrap();
                cart.key(event.logical_key, event.state);
            }
            #[cfg(target_os = "ios")]
            WindowEvent::KeyboardInput { event, .. } if self.inline.focused() => {
                if let Some(cart) = self.inline.input() {
                    cart.key(event.logical_key, event.state);
                }
                window.request_redraw();
            }
            #[cfg(target_os = "ios")]
            WindowEvent::Ime(Ime::Commit(_)) if self.inline.focused() => {}
            WindowEvent::Ime(Ime::Commit(_)) if self.cartridge.is_some() => {}
            WindowEvent::Ime(Ime::Commit(text)) => {
                match &self.seat {
                    Some(seat) => seat.send(seat::Input::Insert(text)),
                    None => self.inbox.type_text(&text),
                }
                window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && self.seat.is_some() =>
            {
                let Some(seat) = &self.seat else { return };
                match event.logical_key {
                    Key::Named(NamedKey::Backspace) => seat.send(seat::Input::Backspace),
                    Key::Named(NamedKey::Enter) => seat.send(seat::Input::Enter),
                    _ => {
                        if let Some(text) = event.text {
                            seat.send(seat::Input::Insert(text.to_string()));
                        }
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && self.inbox.editing() =>
            {
                match event.logical_key {
                    Key::Named(NamedKey::Backspace) => self.inbox.backspace(),
                    Key::Named(NamedKey::Enter) => {
                        self.inbox.submit();
                        self.pump();
                    }
                    _ => {
                        if let Some(text) = event.text {
                            self.inbox.type_text(&text);
                        }
                    }
                }
                self.pump();
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if self.display.is_none() {
                    return;
                }
                let (screen, safe, _) = viewport(&window);
                let drawn = if let Some(cart) = self.cartridge.as_mut() {
                    #[cfg(target_os = "ios")]
                    shell::players(&[], 0);
                    let copies = self.display.as_ref().is_some_and(Display::copies);
                    let stage = crate::cartridge::player_rect(screen, safe, BAR, copies);
                    cart.advance(stage);
                    let palette=Palette::of(self.inbox.dark);
                    let mut bar=DrawList::default();
                    bar.rect(Rect::new(safe.x,safe.y,safe.w,BAR), 0., palette.back);
                    bar_label(&mut bar,[safe.x+12.,safe.y+8.],"‹ Back",16.,600,palette.accent);
                    let label=cart.message.as_deref().unwrap_or(&cart.name);
                    bar_label(&mut bar,[safe.x+84.,safe.y+8.],label,15.,500,palette.accent);
                    self.display.as_mut().unwrap().draw(&window,&bar,None,&[],Some((cart.worker.as_ref().map_or(&[],|w| w.picture.as_slice()), stage)))
                } else { match self.seat_screen(screen, safe) {
                    Some(mut layout) => {
                        #[cfg(target_os = "ios")]
                        if let Some(pair) = &self.pair {
                            self.inline.paint(pair, &mut layout.list, &mut layout.over, layout.view, screen, safe);
                        }
                        let images = self.seat.as_ref().map_or(&[][..], |s| &s.shot.images[..]);
                        let Some(display) = &mut self.display else {
                            return;
                        };
                        display.draw(&window, &layout.list, Some(&layout.over), images, None)
                    }
                    None => {
                        let mut frame = self.inbox.layout(screen, safe);
                        if cfg!(target_os="ios") && let Some(r)=frame.mic {
                            self.meter.paint(&mut frame.draw,r,self.recording,self.voice_busy);
                        }
                        #[cfg(target_os = "ios")]
                        shell::players(&[], 0);
                        let Some(display) = &mut self.display else {
                            return;
                        };
                        display.draw(&window, &frame.draw, None, &[], None)
                    }
                }};
                match drawn {
                    Ok(true) => {}
                    Ok(false) => {
                        self.stop_scrolling();
                        self.display = None;
                        self.open_display(event_loop, window);
                    }
                    Err(error) => {
                        report(&format!("BBOXY_INBOX_ERROR {error}"));
                        event_loop.exit();
                    }
                }
            }
            _ => {}
        }
    }
}
