//! Wayland layer-shell click-through overlay backend for partial +18 screen censorship.
//!
//! Creates one transparent, click-through (`empty input region`) `Layer::Overlay`
//! surface per output and renders boxes via [`crate::censor_overlay::draw_boxes_with_hint`].

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        client::{
            globals::registry_queue_init,
            protocol::{wl_output, wl_shm, wl_surface},
            Connection, Dispatch, QueueHandle,
        },
        protocols::wp::{
            fractional_scale::v1::client::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::{self, WpFractionalScaleV1},
            },
            viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};

use crate::censor_overlay::{
    draw_boxes_with_hint, load_font_for, output_local_rects, FontFace,
};
use crate::pill_theme::{self, PillPalette};
use crate::platform::{Overlay, ScreenRect};

pub struct LinuxOverlay;

pub static LINUX_OVERLAY: LinuxOverlay = LinuxOverlay;

#[derive(Default, Clone, PartialEq, Eq)]
struct OverlayCommand {
    rects: Vec<ScreenRect>,
    window_address: String,
    show_hint: bool,
    generation: u64,
}

struct OverlayControl {
    state: Arc<Mutex<OverlayCommand>>,
    wake_tx: Mutex<UnixStream>,
    /// 0 = unknown/probing, 1 = supported, 2 = unavailable (no WAYLAND_DISPLAY / no layer-shell)
    supported: Arc<AtomicU8>,
}

static CONTROL: OnceLock<OverlayControl> = OnceLock::new();

fn control() -> &'static OverlayControl {
    CONTROL.get_or_init(|| {
        let (tx, rx) = UnixStream::pair().expect("unix stream pair");
        let _ = tx.set_nonblocking(true);
        let _ = rx.set_nonblocking(true);
        let state = Arc::new(Mutex::new(OverlayCommand::default()));
        let supported = Arc::new(AtomicU8::new(0));
        let st = Arc::clone(&state);
        let sup = Arc::clone(&supported);
        let _ = std::thread::Builder::new()
            .name("chronos-censor-overlay".into())
            .spawn(move || run_thread(st, rx, sup));
        OverlayControl {
            state,
            wake_tx: Mutex::new(tx),
            supported,
        }
    })
}

fn wake(ctrl: &OverlayControl) {
    use std::io::Write;
    let _ = ctrl.wake_tx.lock().write(&[1u8]);
}

impl Overlay for LinuxOverlay {
    fn is_supported(&self) -> bool {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return false;
        }
        let ctrl = control();
        let deadline = Instant::now() + Duration::from_millis(200);
        loop {
            match ctrl.supported.load(Ordering::SeqCst) {
                1 => return true,
                2 => return false,
                _ => {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    fn spawn(&self) -> Result<(), String> {
        let _ = control();
        Ok(())
    }

    fn show_boxes(&self, rects: &[ScreenRect], window_address: &str, show_hint: bool) -> Result<(), String> {
        if rects.is_empty() {
            return self.clear();
        }
        let ctrl = control();
        {
            let mut st = ctrl.state.lock();
            st.rects = rects.to_vec();
            st.window_address = window_address.to_string();
            st.show_hint = show_hint;
            st.generation = st.generation.wrapping_add(1);
        }
        wake(ctrl);
        Ok(())
    }

    fn clear(&self) -> Result<(), String> {
        let Some(ctrl) = CONTROL.get() else {
            return Ok(());
        };
        {
            let mut st = ctrl.state.lock();
            if st.rects.is_empty() && st.window_address.is_empty() && !st.show_hint {
                return Ok(());
            }
            st.rects.clear();
            st.window_address.clear();
            st.show_hint = false;
            st.generation = st.generation.wrapping_add(1);
        }
        wake(ctrl);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BufferGeometry {
    pub pw: u32,
    pub ph: u32,
    pub wl_buffer_scale: u32,
    pub draw_scale: f32,
    pub use_viewport: bool,
}

/// Computes the physical buffer size, `wl_surface.set_buffer_scale`, draw scale, and
/// whether `wp_viewport.set_destination(lw, lh)` is active. With `wp_fractional_scale`
/// (`scale_120`, e.g. `192` for `1.6x`) + `wp_viewporter`, renders at native physical
/// resolution; otherwise falls back to integer `buffer_scale`.
pub(crate) fn surface_buffer_geometry(
    lw: u32,
    lh: u32,
    buffer_scale: u32,
    fractional_120: Option<u32>,
    has_viewport: bool,
) -> BufferGeometry {
    if has_viewport {
        if let Some(s120) = fractional_120.filter(|&s| s > 0) {
            let scale = s120 as f64 / 120.0;
            let pw = ((lw as f64 * scale).round() as u32).max(1);
            let ph = ((lh as f64 * scale).round() as u32).max(1);
            return BufferGeometry {
                pw,
                ph,
                wl_buffer_scale: 1,
                draw_scale: scale as f32,
                use_viewport: true,
            };
        }
    }
    let bs = buffer_scale.max(1);
    BufferGeometry {
        pw: lw.saturating_mul(bs).max(1),
        ph: lh.saturating_mul(bs).max(1),
        wl_buffer_scale: bs,
        draw_scale: bs as f32,
        use_viewport: false,
    }
}

struct OutputOverlay {
    output: wl_output::WlOutput,
    layer: LayerSurface,
    fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    pool: Option<SlotPool>,
    configured: bool,
    logical_size: (u32, u32),
    logical_pos: (i32, i32),
    buffer_scale: u32,
    fractional_scale_120: Option<u32>,
    drawn_key: Option<String>,
}

impl Drop for OutputOverlay {
    fn drop(&mut self) {
        if let Some(fs) = self.fractional_scale.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
    }
}

struct OverlayApp {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    fractional_scale_mgr: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    palette: PillPalette,
    font_family: &'static str,
    font: Option<FontFace>,
    overlays: HashMap<u32, OutputOverlay>,
    cmd: OverlayCommand,
    needs_update: bool,
}

impl OverlayApp {
    fn refresh_theme(&mut self) {
        let next = pill_theme::current();
        if next != self.palette {
            self.palette = next;
            if next.font_body != self.font_family {
                self.font_family = next.font_body;
                self.font = load_font_for(self.font_family);
            }
            for ov in self.overlays.values_mut() {
                ov.drawn_key = None;
            }
            self.needs_update = true;
        }
    }

    fn sync_surfaces(&mut self, qh: &QueueHandle<Self>) {
        let mut active_ids = Vec::new();
        for wl_out in self.output_state.outputs() {
            let Some(info) = self.output_state.info(&wl_out) else { continue };
            let oid = info.id;
            active_ids.push(oid);
            let pos = info.logical_position.unwrap_or((0, 0));
            let size = info.logical_size.unwrap_or((1920, 1080));
            let scale = info.scale_factor.max(1) as u32;

            if let Some(ov) = self.overlays.get_mut(&oid) {
                if ov.logical_pos != pos {
                    ov.logical_pos = pos;
                    ov.drawn_key = None;
                }
                if ov.buffer_scale != scale && ov.fractional_scale_120.is_none() {
                    ov.buffer_scale = scale;
                    ov.drawn_key = None;
                }
                if !ov.configured && size.0 > 0 && size.1 > 0 {
                    ov.logical_size = (size.0 as u32, size.1 as u32);
                }
                continue;
            }

            let surface = self.compositor.create_surface(qh);
            if let Ok(region) = Region::new(&self.compositor) {
                surface.set_input_region(Some(region.wl_region()));
            }
            let (fractional_scale, viewport) = match (&self.fractional_scale_mgr, &self.viewporter) {
                (Some(mgr), Some(vp)) => (
                    Some(mgr.get_fractional_scale(&surface, qh, oid)),
                    Some(vp.get_viewport(&surface, qh, ())),
                ),
                _ => (None, None),
            };
            let layer = self.layer_shell.create_layer_surface(
                qh,
                surface,
                Layer::Overlay,
                Some("chronos-censor"),
                Some(&wl_out),
            );
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.commit();

            self.overlays.insert(
                oid,
                OutputOverlay {
                    output: wl_out,
                    layer,
                    fractional_scale,
                    viewport,
                    pool: None,
                    configured: false,
                    logical_size: (size.0.max(1) as u32, size.1.max(1) as u32),
                    logical_pos: pos,
                    buffer_scale: scale,
                    fractional_scale_120: None,
                    drawn_key: None,
                },
            );
        }

        self.overlays.retain(|id, _| active_ids.contains(id));

        let label = crate::i18n::tr_msg("Conteúdo ocultado");
        let hint = if self.cmd.show_hint {
            Some(crate::i18n::tr_msg("Super+Q fecha a janela · Alt+Tab troca"))
        } else {
            None
        };
        for ov in self.overlays.values_mut() {
            if !ov.configured {
                continue;
            }
            let (lw, lh) = ov.logical_size;
            if lw == 0 || lh == 0 {
                continue;
            }
            let local_rects = output_local_rects(
                &self.cmd.rects,
                ov.logical_pos.0,
                ov.logical_pos.1,
                lw as i32,
                lh as i32,
            );
            let geom = surface_buffer_geometry(
                lw,
                lh,
                ov.buffer_scale,
                ov.fractional_scale_120,
                ov.viewport.is_some(),
            );
            let key = format!(
                "{}:{}:{}:{}:{}:{}:{}:{:?}:{:?}",
                lw,
                lh,
                geom.pw,
                geom.ph,
                geom.wl_buffer_scale,
                label,
                if local_rects.is_empty() { "" } else { hint.as_deref().unwrap_or("") },
                self.palette.card,
                local_rects
            );
            if ov.drawn_key.as_deref() == Some(key.as_str()) {
                continue;
            }
            let stride = geom.pw as i32 * 4;
            let needed = (geom.pw * geom.ph * 4) as usize;
            if ov.pool.as_ref().is_none_or(|p| p.len() < needed * 2) {
                ov.pool = SlotPool::new(needed * 2, &self.shm).ok();
            }
            let Some(pool) = ov.pool.as_mut() else { continue };
            let Ok((buffer, buf)) = pool.create_buffer(geom.pw as i32, geom.ph as i32, stride, wl_shm::Format::Argb8888) else {
                continue;
            };
            draw_boxes_with_hint(
                buf,
                geom.pw,
                geom.ph,
                geom.draw_scale,
                &local_rects,
                &self.palette,
                &label,
                hint.as_deref(),
                self.font.as_ref(),
            );
            let surface = ov.layer.wl_surface();
            let _ = ov.layer.set_buffer_scale(geom.wl_buffer_scale);
            if let Some(vp) = &ov.viewport {
                if geom.use_viewport {
                    vp.set_destination(lw as i32, lh as i32);
                } else {
                    vp.set_destination(-1, -1);
                }
            }
            surface.damage_buffer(0, 0, geom.pw as i32, geom.ph as i32);
            if buffer.attach_to(surface).is_ok() {
                ov.layer.commit();
                ov.drawn_key = Some(key);
            }
        }
    }
}

impl CompositorHandler for OverlayApp {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, f: i32) {
        let bs = f.max(1) as u32;
        for ov in self.overlays.values_mut() {
            if ov.layer.wl_surface() == surface {
                ov.buffer_scale = bs;
                ov.drawn_key = None;
                self.needs_update = true;
            }
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for OverlayApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.needs_update = true;
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.needs_update = true;
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, out: wl_output::WlOutput) {
        self.overlays.retain(|_, ov| ov.output != out);
        self.needs_update = true;
    }
}

impl LayerShellHandler for OverlayApp {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.overlays.retain(|_, ov| &ov.layer != layer);
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        for ov in self.overlays.values_mut() {
            if &ov.layer == layer {
                ov.configured = true;
                if configure.new_size.0 > 0 && configure.new_size.1 > 0 {
                    ov.logical_size = configure.new_size;
                }
                ov.drawn_key = None;
                self.needs_update = true;
            }
        }
    }
}

impl ShmHandler for OverlayApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for OverlayApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_compositor!(OverlayApp);
delegate_output!(OverlayApp);
delegate_shm!(OverlayApp);
delegate_layer!(OverlayApp);
delegate_registry!(OverlayApp);

impl Dispatch<WpFractionalScaleManagerV1, ()> for OverlayApp {
    fn event(
        _: &mut Self,
        _: &WpFractionalScaleManagerV1,
        _: <WpFractionalScaleManagerV1 as smithay_client_toolkit::reexports::client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpViewporter, ()> for OverlayApp {
    fn event(
        _: &mut Self,
        _: &WpViewporter,
        _: <WpViewporter as smithay_client_toolkit::reexports::client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpViewport, ()> for OverlayApp {
    fn event(
        _: &mut Self,
        _: &WpViewport,
        _: <WpViewport as smithay_client_toolkit::reexports::client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpFractionalScaleV1, u32> for OverlayApp {
    fn event(
        state: &mut Self,
        proxy: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        oid: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            if let Some(ov) = state.overlays.get_mut(oid) {
                if ov.fractional_scale.as_ref() == Some(proxy) && ov.fractional_scale_120 != Some(scale) {
                    ov.fractional_scale_120 = Some(scale);
                    ov.drawn_key = None;
                    state.needs_update = true;
                }
            }
        }
    }
}

fn apply_compositor_rules() {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let run = |args: &[&str]| {
        std::process::Command::new("hyprctl")
            .args(args)
            .output()
            .map(|o| {
                let out = String::from_utf8_lossy(&o.stdout).to_lowercase();
                o.status.success() && !out.contains("error") && !out.contains("can't") && !out.contains("invalid")
            })
            .unwrap_or(false)
    };
    let _ = run(&[
        "eval",
        r#"hl.layer_rule({ match = { namespace = "^chronos-censor$" }, no_anim = true, animation = "none", no_screen_share = true })"#,
    ]) || run(&[
        "eval",
        r#"hl.layer_rule({ match = { namespace = "^chronos-censor$" }, no_anim = true, animation = "none" })"#,
    ]) || run(&["keyword", "layerrule", "no_anim on, match:namespace ^(chronos-censor)$"])
        || run(&["keyword", "layerrule", "noanim, ^(chronos-censor)$"]);
    let _ = run(&[
        "keyword",
        "layerrule",
        "no_screen_share on, match:namespace ^(chronos-censor)$",
    ]) || run(&["keyword", "layerrule", "noscreenshare, ^(chronos-censor)$"]);
}

fn run_session(state: &Arc<Mutex<OverlayCommand>>, wake_rx: &mut UnixStream, supported: &Arc<AtomicU8>) -> Result<(), String> {
    use std::io::Read;
    use std::os::fd::AsRawFd;

    let conn = Connection::connect_to_env().map_err(|e| format!("wayland: {e}"))?;
    let (globals, mut queue) = registry_queue_init(&conn).map_err(|e| format!("registry: {e}"))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| format!("compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|_| "no layer-shell".to_string())?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("shm: {e}"))?;
    let fractional_scale_mgr = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ()).ok();
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
    supported.store(1, Ordering::SeqCst);

    let palette = pill_theme::current();
    let font_family = palette.font_body;
    let font = load_font_for(font_family);

    let mut app = OverlayApp {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        fractional_scale_mgr,
        viewporter,
        palette,
        font_family,
        font,
        overlays: HashMap::new(),
        cmd: OverlayCommand::default(),
        needs_update: true,
    };

    apply_compositor_rules();
    queue.roundtrip(&mut app).map_err(|e| format!("roundtrip: {e}"))?;
    app.sync_surfaces(&qh);
    queue.roundtrip(&mut app).map_err(|e| format!("roundtrip: {e}"))?;

    let wl_fd = conn.backend().poll_fd().as_raw_fd();
    let wake_fd = wake_rx.as_raw_fd();
    let mut last_rules = Instant::now();
    let mut drain = [0u8; 64];

    loop {
        if last_rules.elapsed() >= Duration::from_secs(60) {
            last_rules = Instant::now();
            apply_compositor_rules();
        }
        {
            let latest = state.lock().clone();
            if latest.generation != app.cmd.generation {
                app.cmd = latest;
                app.needs_update = true;
            }
        }
        app.refresh_theme();
        if app.needs_update {
            app.needs_update = false;
            app.sync_surfaces(&qh);
        }

        queue.dispatch_pending(&mut app).map_err(|e| format!("dispatch: {e}"))?;
        queue.flush().map_err(|e| format!("flush: {e}"))?;

        if let Some(guard) = queue.prepare_read() {
            let mut pfds = [
                libc::pollfd {
                    fd: wl_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: valid 2-element pollfd array for the duration of the call.
            let ready = unsafe { libc::poll(pfds.as_mut_ptr(), 2, 1000) };
            if ready > 0 && (pfds[0].revents & libc::POLLIN) != 0 {
                match guard.read() {
                    Ok(_) => {}
                    Err(smithay_client_toolkit::reexports::client::backend::WaylandError::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(format!("read: {e}")),
                }
            } else {
                drop(guard);
            }
            if pfds[1].revents & libc::POLLIN != 0 {
                while wake_rx.read(&mut drain).is_ok() {}
            }
        }
        queue.dispatch_pending(&mut app).map_err(|e| format!("dispatch: {e}"))?;
    }
}

fn run_thread(state: Arc<Mutex<OverlayCommand>>, mut wake_rx: UnixStream, supported: Arc<AtomicU8>) {
    loop {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            match run_session(&state, &mut wake_rx, &supported) {
                Ok(()) => {}
                Err(e) if e.contains("no layer-shell") => {
                    supported.store(2, Ordering::SeqCst);
                    eprintln!("chronos censor overlay: {e}; falling back to full-screen cover");
                    return;
                }
                Err(e) => {
                    eprintln!("chronos censor overlay: {e}; retrying");
                }
            }
        } else {
            supported.store(2, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::censor_overlay::draw_boxes;

    #[test]
    fn surface_buffer_geometry_handles_fractional_160_and_integer_scales() {
        // 1920x1080 @ 1.6x => logical 1200x675, scale_120 = 192
        let g16 = surface_buffer_geometry(1200, 675, 2, Some(192), true);
        assert_eq!(g16.pw, 1920);
        assert_eq!(g16.ph, 1080);
        assert_eq!(g16.wl_buffer_scale, 1);
        assert!((g16.draw_scale - 1.6).abs() < 1e-4);
        assert!(g16.use_viewport);

        // 1.0x with fractional protocol (scale_120 = 120)
        let g10 = surface_buffer_geometry(1920, 1080, 1, Some(120), true);
        assert_eq!((g10.pw, g10.ph, g10.wl_buffer_scale, g10.use_viewport), (1920, 1080, 1, true));
        assert!((g10.draw_scale - 1.0).abs() < 1e-4);

        // 2.0x with fractional protocol (scale_120 = 240)
        let g20 = surface_buffer_geometry(960, 540, 2, Some(240), true);
        assert_eq!((g20.pw, g20.ph, g20.wl_buffer_scale, g20.use_viewport), (1920, 1080, 1, true));
        assert!((g20.draw_scale - 2.0).abs() < 1e-4);

        // Fallback when wp_viewporter/wp_fractional_scale is absent (uses integer buffer_scale)
        let g_fb = surface_buffer_geometry(1200, 675, 2, Some(192), false);
        assert_eq!((g_fb.pw, g_fb.ph, g_fb.wl_buffer_scale, g_fb.use_viewport), (2400, 1350, 2, false));
        assert!((g_fb.draw_scale - 2.0).abs() < 1e-4);
    }

    #[test]
    fn draw_boxes_at_fractional_160_places_pixels_at_physical_coords() {
        let pal = pill_theme::palette("minimalSlate", true);
        // Logical monitor 1200x675 at 1.6x => 1920x1080 physical buffer
        let geom = surface_buffer_geometry(1200, 675, 2, Some(192), true);
        let mut buf = vec![0u8; (geom.pw * geom.ph * 4) as usize];
        // Box at logical (100, 50) 200x100 => physical (160, 80) 320x160
        let rects = vec![ScreenRect { x: 100, y: 50, w: 200, h: 100 }];
        draw_boxes(&mut buf, geom.pw, geom.ph, geom.draw_scale, &rects, &pal, "Conteúdo ocultado", None);

        let alpha_at = |px: u32, py: u32| buf[((py * geom.pw + px) * 4 + 3) as usize];
        // Just outside top-left (155, 75) is transparent; inside (170, 90) and (470, 230) is opaque; outside bottom-right (485, 245) is transparent.
        assert_eq!(alpha_at(155, 75), 0);
        assert_eq!(alpha_at(170, 90), 255);
        assert_eq!(alpha_at(470, 230), 255);
        assert_eq!(alpha_at(485, 245), 0);
    }

    /// Live visual check on Wayland/Hyprland desktop (shows a box at logical (100,50) 400x250 for 3 s):
    /// `cargo test --manifest-path rust/Cargo.toml --lib -- --ignored live_censor_box --nocapture`
    #[test]
    #[ignore]
    fn live_censor_box() {
        assert!(crate::censor_overlay::available(), "needs Wayland layer-shell");
        crate::censor_overlay::show(
            vec![ScreenRect { x: 100, y: 50, w: 400, h: 250 }],
            "live-test".to_string(),
        );
        std::thread::sleep(Duration::from_secs(3));
        crate::censor_overlay::clear();
        std::thread::sleep(Duration::from_millis(100));
    }
}
