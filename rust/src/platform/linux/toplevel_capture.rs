//! Per-window Wayland toplevel buffer capture via `hyprland_toplevel_export_v1`.
//!
//! Captures the target window's surface buffer directly from Hyprland by window address
//! without compositing layer-shell overlays (`chronos-censor`), so provisional or partial
//! censor overlays can remain continuously visible on screen before and during capture.

use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use smithay_client_toolkit::{
    delegate_registry, delegate_shm,
    reexports::client::{
        backend::{
            protocol::{
                same_interface, AllowNull, Argument, ArgumentType, Interface, Message, MessageDesc,
            },
            smallvec, InvalidId, ObjectData, ObjectId, WaylandError, WeakBackend,
        },
        globals::registry_queue_init,
        protocol::{__interfaces::WL_BUFFER_INTERFACE, wl_buffer::WlBuffer, wl_shm},
        Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shm::{slot::SlotPool, Shm, ShmHandler},
};

use crate::platform::RgbFrame;

pub static HYPRLAND_TOPLEVEL_EXPORT_MANAGER_V1_INTERFACE: Interface = Interface {
    name: "hyprland_toplevel_export_manager_v1",
    version: 2,
    requests: &[
        MessageDesc {
            name: "capture_toplevel",
            signature: &[ArgumentType::NewId, ArgumentType::Int, ArgumentType::Uint],
            since: 1,
            is_destructor: false,
            child_interface: Some(&HYPRLAND_TOPLEVEL_EXPORT_FRAME_V1_INTERFACE),
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "destroy",
            signature: &[],
            since: 1,
            is_destructor: true,
            child_interface: None,
            arg_interfaces: &[],
        },
    ],
    events: &[],
    c_ptr: None,
};

pub static HYPRLAND_TOPLEVEL_EXPORT_FRAME_V1_INTERFACE: Interface = Interface {
    name: "hyprland_toplevel_export_frame_v1",
    version: 2,
    requests: &[
        MessageDesc {
            name: "copy",
            signature: &[ArgumentType::Object(AllowNull::No), ArgumentType::Int],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[&WL_BUFFER_INTERFACE],
        },
        MessageDesc {
            name: "destroy",
            signature: &[],
            since: 1,
            is_destructor: true,
            child_interface: None,
            arg_interfaces: &[],
        },
    ],
    events: &[
        MessageDesc {
            name: "buffer",
            signature: &[
                ArgumentType::Uint,
                ArgumentType::Uint,
                ArgumentType::Uint,
                ArgumentType::Uint,
            ],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "damage",
            signature: &[
                ArgumentType::Uint,
                ArgumentType::Uint,
                ArgumentType::Uint,
                ArgumentType::Uint,
            ],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "flags",
            signature: &[ArgumentType::Uint],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "ready",
            signature: &[
                ArgumentType::Uint,
                ArgumentType::Uint,
                ArgumentType::Uint,
            ],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "failed",
            signature: &[],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "linux_dmabuf",
            signature: &[
                ArgumentType::Uint,
                ArgumentType::Uint,
                ArgumentType::Uint,
            ],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
        MessageDesc {
            name: "buffer_done",
            signature: &[],
            since: 1,
            is_destructor: false,
            child_interface: None,
            arg_interfaces: &[],
        },
    ],
    c_ptr: None,
};

#[derive(Debug)]
pub enum ManagerRequest {
    CaptureToplevel {
        overlay_cursor: i32,
        handle: u32,
    },
    Destroy,
}

#[derive(Debug)]
pub enum ManagerEvent {}

#[derive(Debug, Clone)]
pub struct HyprlandToplevelExportManagerV1 {
    id: ObjectId,
    version: u32,
    data: Option<Arc<dyn ObjectData>>,
    backend: WeakBackend,
}

impl PartialEq for HyprlandToplevelExportManagerV1 {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for HyprlandToplevelExportManagerV1 {}

impl Proxy for HyprlandToplevelExportManagerV1 {
    type Request<'a> = ManagerRequest;
    type Event = ManagerEvent;

    #[inline]
    fn interface() -> &'static Interface {
        &HYPRLAND_TOPLEVEL_EXPORT_MANAGER_V1_INTERFACE
    }

    #[inline]
    fn id(&self) -> ObjectId {
        self.id.clone()
    }

    #[inline]
    fn version(&self) -> u32 {
        self.version
    }

    #[inline]
    fn data<U: Send + Sync + 'static>(&self) -> Option<&U> {
        self.data
            .as_ref()
            .and_then(|arc| arc.data_as_any().downcast_ref::<U>())
    }

    fn object_data(&self) -> Option<&Arc<dyn ObjectData>> {
        self.data.as_ref()
    }

    fn backend(&self) -> &WeakBackend {
        &self.backend
    }

    fn send_request(&self, req: Self::Request<'_>) -> Result<(), InvalidId> {
        let conn = Connection::from_backend(self.backend.upgrade().ok_or(InvalidId)?);
        let id = conn.send_request(self, req, None)?;
        debug_assert!(id.is_null());
        Ok(())
    }

    fn send_constructor<I: Proxy>(
        &self,
        req: Self::Request<'_>,
        data: Arc<dyn ObjectData>,
    ) -> Result<I, InvalidId> {
        let conn = Connection::from_backend(self.backend.upgrade().ok_or(InvalidId)?);
        let id = conn.send_request(self, req, Some(data))?;
        Proxy::from_id(&conn, id)
    }

    #[inline]
    fn from_id(conn: &Connection, id: ObjectId) -> Result<Self, InvalidId> {
        if !same_interface(id.interface(), Self::interface()) && !id.is_null() {
            return Err(InvalidId);
        }
        let version = conn
            .object_info(id.clone())
            .map(|info| info.version)
            .unwrap_or(0);
        let data = conn.get_object_data(id.clone()).ok();
        let backend = conn.backend().downgrade();
        Ok(Self {
            id,
            data,
            version,
            backend,
        })
    }

    #[inline]
    fn inert(backend: WeakBackend) -> Self {
        Self {
            id: ObjectId::null(),
            data: None,
            version: 0,
            backend,
        }
    }

    fn parse_event(
        _conn: &Connection,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Result<(Self, Self::Event), DispatchError> {
        Err(DispatchError::BadMessage {
            sender_id: msg.sender_id,
            interface: Self::interface().name,
            opcode: msg.opcode,
        })
    }

    fn write_request<'a>(
        &self,
        conn: &Connection,
        msg: Self::Request<'a>,
    ) -> Result<(Message<ObjectId, BorrowedFd<'a>>, Option<(&'static Interface, u32)>), InvalidId>
    {
        match msg {
            ManagerRequest::CaptureToplevel {
                overlay_cursor,
                handle,
            } => {
                let my_info = conn.object_info(self.id())?;
                let mut args = smallvec::SmallVec::new();
                args.push(Argument::NewId(ObjectId::null()));
                args.push(Argument::Int(overlay_cursor));
                args.push(Argument::Uint(handle));
                Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args,
                    },
                    Some((
                        HyprlandToplevelExportFrameV1::interface(),
                        my_info.version,
                    )),
                ))
            }
            ManagerRequest::Destroy => Ok((
                Message {
                    sender_id: self.id.clone(),
                    opcode: 1,
                    args: smallvec::SmallVec::new(),
                },
                None,
            )),
        }
    }
}

impl HyprlandToplevelExportManagerV1 {
    pub fn capture_toplevel<U: Send + Sync + 'static, D: Dispatch<HyprlandToplevelExportFrameV1, U> + 'static>(
        &self,
        overlay_cursor: i32,
        handle: u32,
        qh: &QueueHandle<D>,
        udata: U,
    ) -> HyprlandToplevelExportFrameV1 {
        self.send_constructor(
            ManagerRequest::CaptureToplevel {
                overlay_cursor,
                handle,
            },
            qh.make_data::<HyprlandToplevelExportFrameV1, U>(udata),
        )
        .unwrap_or_else(|_| Proxy::inert(self.backend.clone()))
    }
}

#[derive(Debug)]
pub enum FrameRequest {
    Copy {
        buffer: WlBuffer,
        ignore_damage: i32,
    },
    Destroy,
}

#[derive(Debug, Clone)]
pub enum FrameEvent {
    Buffer {
        format: u32,
        width: u32,
        height: u32,
        stride: u32,
    },
    Damage {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    Flags {
        flags: u32,
    },
    Ready {
        tv_sec_hi: u32,
        tv_sec_lo: u32,
        tv_nsec: u32,
    },
    Failed,
    LinuxDmabuf {
        format: u32,
        width: u32,
        height: u32,
    },
    BufferDone,
}

#[derive(Debug, Clone)]
pub struct HyprlandToplevelExportFrameV1 {
    id: ObjectId,
    version: u32,
    data: Option<Arc<dyn ObjectData>>,
    backend: WeakBackend,
}

impl PartialEq for HyprlandToplevelExportFrameV1 {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for HyprlandToplevelExportFrameV1 {}

impl Proxy for HyprlandToplevelExportFrameV1 {
    type Request<'a> = FrameRequest;
    type Event = FrameEvent;

    #[inline]
    fn interface() -> &'static Interface {
        &HYPRLAND_TOPLEVEL_EXPORT_FRAME_V1_INTERFACE
    }

    #[inline]
    fn id(&self) -> ObjectId {
        self.id.clone()
    }

    #[inline]
    fn version(&self) -> u32 {
        self.version
    }

    #[inline]
    fn data<U: Send + Sync + 'static>(&self) -> Option<&U> {
        self.data
            .as_ref()
            .and_then(|arc| arc.data_as_any().downcast_ref::<U>())
    }

    fn object_data(&self) -> Option<&Arc<dyn ObjectData>> {
        self.data.as_ref()
    }

    fn backend(&self) -> &WeakBackend {
        &self.backend
    }

    fn send_request(&self, req: Self::Request<'_>) -> Result<(), InvalidId> {
        let conn = Connection::from_backend(self.backend.upgrade().ok_or(InvalidId)?);
        let id = conn.send_request(self, req, None)?;
        debug_assert!(id.is_null());
        Ok(())
    }

    fn send_constructor<I: Proxy>(
        &self,
        req: Self::Request<'_>,
        data: Arc<dyn ObjectData>,
    ) -> Result<I, InvalidId> {
        let conn = Connection::from_backend(self.backend.upgrade().ok_or(InvalidId)?);
        let id = conn.send_request(self, req, Some(data))?;
        Proxy::from_id(&conn, id)
    }

    #[inline]
    fn from_id(conn: &Connection, id: ObjectId) -> Result<Self, InvalidId> {
        if !same_interface(id.interface(), Self::interface()) && !id.is_null() {
            return Err(InvalidId);
        }
        let version = conn
            .object_info(id.clone())
            .map(|info| info.version)
            .unwrap_or(0);
        let data = conn.get_object_data(id.clone()).ok();
        let backend = conn.backend().downgrade();
        Ok(Self {
            id,
            data,
            version,
            backend,
        })
    }

    #[inline]
    fn inert(backend: WeakBackend) -> Self {
        Self {
            id: ObjectId::null(),
            data: None,
            version: 0,
            backend,
        }
    }

    fn parse_event(
        conn: &Connection,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Result<(Self, Self::Event), DispatchError> {
        let me = Self::from_id(conn, msg.sender_id.clone()).unwrap();
        let mut arg_iter = msg.args.into_iter();
        match msg.opcode {
            0 => {
                if let (
                    Some(Argument::Uint(format)),
                    Some(Argument::Uint(width)),
                    Some(Argument::Uint(height)),
                    Some(Argument::Uint(stride)),
                ) = (
                    arg_iter.next(),
                    arg_iter.next(),
                    arg_iter.next(),
                    arg_iter.next(),
                ) {
                    Ok((
                        me,
                        FrameEvent::Buffer {
                            format,
                            width,
                            height,
                            stride,
                        },
                    ))
                } else {
                    Err(DispatchError::BadMessage {
                        sender_id: msg.sender_id,
                        interface: Self::interface().name,
                        opcode: msg.opcode,
                    })
                }
            }
            1 => {
                if let (
                    Some(Argument::Uint(x)),
                    Some(Argument::Uint(y)),
                    Some(Argument::Uint(width)),
                    Some(Argument::Uint(height)),
                ) = (
                    arg_iter.next(),
                    arg_iter.next(),
                    arg_iter.next(),
                    arg_iter.next(),
                ) {
                    Ok((me, FrameEvent::Damage { x, y, width, height }))
                } else {
                    Err(DispatchError::BadMessage {
                        sender_id: msg.sender_id,
                        interface: Self::interface().name,
                        opcode: msg.opcode,
                    })
                }
            }
            2 => {
                if let Some(Argument::Uint(flags)) = arg_iter.next() {
                    Ok((me, FrameEvent::Flags { flags }))
                } else {
                    Err(DispatchError::BadMessage {
                        sender_id: msg.sender_id,
                        interface: Self::interface().name,
                        opcode: msg.opcode,
                    })
                }
            }
            3 => {
                if let (
                    Some(Argument::Uint(tv_sec_hi)),
                    Some(Argument::Uint(tv_sec_lo)),
                    Some(Argument::Uint(tv_nsec)),
                ) = (arg_iter.next(), arg_iter.next(), arg_iter.next())
                {
                    Ok((
                        me,
                        FrameEvent::Ready {
                            tv_sec_hi,
                            tv_sec_lo,
                            tv_nsec,
                        },
                    ))
                } else {
                    Err(DispatchError::BadMessage {
                        sender_id: msg.sender_id,
                        interface: Self::interface().name,
                        opcode: msg.opcode,
                    })
                }
            }
            4 => Ok((me, FrameEvent::Failed)),
            5 => {
                if let (
                    Some(Argument::Uint(format)),
                    Some(Argument::Uint(width)),
                    Some(Argument::Uint(height)),
                ) = (arg_iter.next(), arg_iter.next(), arg_iter.next())
                {
                    Ok((
                        me,
                        FrameEvent::LinuxDmabuf {
                            format,
                            width,
                            height,
                        },
                    ))
                } else {
                    Err(DispatchError::BadMessage {
                        sender_id: msg.sender_id,
                        interface: Self::interface().name,
                        opcode: msg.opcode,
                    })
                }
            }
            6 => Ok((me, FrameEvent::BufferDone)),
            _ => Err(DispatchError::BadMessage {
                sender_id: msg.sender_id,
                interface: Self::interface().name,
                opcode: msg.opcode,
            }),
        }
    }

    fn write_request<'a>(
        &self,
        _conn: &Connection,
        msg: Self::Request<'a>,
    ) -> Result<(Message<ObjectId, BorrowedFd<'a>>, Option<(&'static Interface, u32)>), InvalidId>
    {
        match msg {
            FrameRequest::Copy {
                buffer,
                ignore_damage,
            } => {
                let mut args = smallvec::SmallVec::new();
                args.push(Argument::Object(Proxy::id(&buffer)));
                args.push(Argument::Int(ignore_damage));
                Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args,
                    },
                    None,
                ))
            }
            FrameRequest::Destroy => Ok((
                Message {
                    sender_id: self.id.clone(),
                    opcode: 1,
                    args: smallvec::SmallVec::new(),
                },
                None,
            )),
        }
    }
}

impl HyprlandToplevelExportFrameV1 {
    pub fn copy(&self, buffer: &WlBuffer, ignore_damage: i32) {
        let _ = self.send_request(FrameRequest::Copy {
            buffer: buffer.clone(),
            ignore_damage,
        });
    }

    pub fn destroy(&self) {
        let _ = self.send_request(FrameRequest::Destroy);
    }
}

/// Parses a Hyprland hex window address (e.g. `"0x55a1b2c3d4e0"`) into the 32-bit handle
/// expected by `hyprland_toplevel_export_manager_v1::capture_toplevel`.
pub fn parse_hyprland_window_handle(address: &str) -> Option<u32> {
    let trimmed = address.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() {
        return None;
    }
    let full = u64::from_str_radix(hex, 16).ok()?;
    (full != 0).then_some((full & 0xFFFF_FFFF) as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramePhase {
    WaitingBuffer,
    ReadyToCopy,
    Copying,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy)]
struct ShmBufferSpec {
    format_raw: u32,
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

struct CaptureApp {
    registry_state: RegistryState,
    shm: Shm,
    pool: Option<SlotPool>,
    spec: Option<ShmBufferSpec>,
    y_invert: bool,
    phase: FramePhase,
    manager_version: u32,
}

impl ShmHandler for CaptureApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for CaptureApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![];
}

delegate_shm!(CaptureApp);
delegate_registry!(CaptureApp);

impl Dispatch<HyprlandToplevelExportManagerV1, ()> for CaptureApp {
    fn event(
        _: &mut Self,
        _: &HyprlandToplevelExportManagerV1,
        _: ManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<HyprlandToplevelExportFrameV1, ()> for CaptureApp {
    fn event(
        state: &mut Self,
        _proxy: &HyprlandToplevelExportFrameV1,
        event: FrameEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            FrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let Ok(wl_fmt) = wl_shm::Format::try_from(format) {
                    state.spec = Some(ShmBufferSpec {
                        format_raw: format,
                        format: wl_fmt,
                        width,
                        height,
                        stride,
                    });
                    if state.manager_version < 2 {
                        state.phase = FramePhase::ReadyToCopy;
                    }
                } else {
                    state.phase = FramePhase::Failed;
                }
            }
            FrameEvent::BufferDone => {
                if state.spec.is_some() {
                    state.phase = FramePhase::ReadyToCopy;
                } else {
                    state.phase = FramePhase::Failed;
                }
            }
            FrameEvent::Flags { flags } => {
                state.y_invert = (flags & 1) != 0;
            }
            FrameEvent::Ready { .. } => {
                state.phase = FramePhase::Done;
            }
            FrameEvent::Failed => {
                state.phase = FramePhase::Failed;
            }
            FrameEvent::Damage { .. } | FrameEvent::LinuxDmabuf { .. } => {}
        }
    }
}

#[inline]
fn decode_pixel_rgb(row: &[u8], x: usize, format_raw: u32) -> [u8; 3] {
    // Standard wl_shm formats:
    // 0 = Argb8888, 1 = Xrgb8888 (little-endian bytes: [B, G, R, A/X])
    // 0x34324258 ('XB24') = Xbgr8888, 0x34324241 ('AB24') = Abgr8888 (little-endian bytes: [R, G, B, A/X])
    // 0x34325852 ('RX24') = Rgbx8888, 0x34324152 ('RA24') = Rgba8888 (little-endian bytes: [X/A, B, G, R])
    // 0x34325842 ('BX24') = Bgrx8888, 0x34324142 ('BA24') = Bgra8888 (little-endian bytes: [X/A, R, G, B])
    // 0x30335258 ('XR30') = Xrgb2101010, 0x30335241 ('AR30') = Argb2101010
    // 0x30334258 ('XB30') = Xbgr2101010, 0x30334241 ('AB30') = Abgr2101010
    match format_raw {
        0x34324258 | 0x34324241 => {
            let i = x * 4;
            [row[i], row[i + 1], row[i + 2]]
        }
        0x34325852 | 0x34324152 => {
            let i = x * 4;
            [row[i + 3], row[i + 2], row[i + 1]]
        }
        0x34325842 | 0x34324142 => {
            let i = x * 4;
            [row[i + 1], row[i + 2], row[i + 3]]
        }
        0x30335258 | 0x30335241 => {
            let i = x * 4;
            let v = u32::from_le_bytes([row[i], row[i + 1], row[i + 2], row[i + 3]]);
            let r = ((v >> 22) & 0xff) as u8;
            let g = ((v >> 12) & 0xff) as u8;
            let b = ((v >> 2) & 0xff) as u8;
            [r, g, b]
        }
        0x30334258 | 0x30334241 => {
            let i = x * 4;
            let v = u32::from_le_bytes([row[i], row[i + 1], row[i + 2], row[i + 3]]);
            let b = ((v >> 22) & 0xff) as u8;
            let g = ((v >> 12) & 0xff) as u8;
            let r = ((v >> 2) & 0xff) as u8;
            [r, g, b]
        }
        0x34324752 => {
            // Rgb888 (24-bit)
            let i = x * 3;
            [row[i + 2], row[i + 1], row[i]]
        }
        0x34324742 => {
            // Bgr888 (24-bit)
            let i = x * 3;
            [row[i], row[i + 1], row[i + 2]]
        }
        _ => {
            // Default: Argb8888 (0) / Xrgb8888 (1)
            let i = x * 4;
            [row[i + 2], row[i + 1], row[i]]
        }
    }
}

/// Converts a raw `wl_shm` frame buffer into a downscaled 8-bit RGB [`RgbFrame`] whose
/// longest side is at most `max_side`.
pub fn shm_to_rgb_frame(
    raw: &[u8],
    src_w: usize,
    src_h: usize,
    stride: usize,
    format_raw: u32,
    y_invert: bool,
    max_side: f64,
) -> Option<RgbFrame> {
    if src_w == 0 || src_h == 0 || stride == 0 || raw.len() < stride * src_h {
        return None;
    }
    let bytes_per_px = match format_raw {
        0x34324752 | 0x34324742 => 3usize,
        _ => 4usize,
    };
    if stride < src_w * bytes_per_px {
        return None;
    }
    let max_dim = src_w.max(src_h) as f64;
    let scale = if max_side > 0.0 && max_dim > max_side {
        max_side / max_dim
    } else {
        1.0
    };
    let dst_w = ((src_w as f64 * scale).round() as usize).max(1);
    let dst_h = ((src_h as f64 * scale).round() as usize).max(1);
    let mut pixels = vec![0u8; dst_w * dst_h * 3];

    for dy in 0..dst_h {
        let sy_logical = ((dy * src_h + src_h / 2) / dst_h).min(src_h - 1);
        let sy = if y_invert {
            src_h - 1 - sy_logical
        } else {
            sy_logical
        };
        let row = &raw[sy * stride..sy * stride + src_w * bytes_per_px];
        let out_row = &mut pixels[dy * dst_w * 3..(dy + 1) * dst_w * 3];
        for dx in 0..dst_w {
            let sx = ((dx * src_w + src_w / 2) / dst_w).min(src_w - 1);
            let rgb = decode_pixel_rgb(row, sx, format_raw);
            let dst_i = dx * 3;
            out_row[dst_i] = rgb[0];
            out_row[dst_i + 1] = rgb[1];
            out_row[dst_i + 2] = rgb[2];
        }
    }

    Some(RgbFrame {
        width: dst_w,
        height: dst_h,
        pixels,
        from_window_buffer: true,
    })
}

struct ToplevelCaptureSession {
    conn: Connection,
    queue: EventQueue<CaptureApp>,
    app: CaptureApp,
    manager: HyprlandToplevelExportManagerV1,
}

impl ToplevelCaptureSession {
    fn connect() -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect: {e}"))?;
        let (globals, mut queue) =
            registry_queue_init::<CaptureApp>(&conn).map_err(|e| format!("wayland registry: {e}"))?;
        let qh = queue.handle();
        let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
        let manager: HyprlandToplevelExportManagerV1 = globals
            .bind(&qh, 1..=2, ())
            .map_err(|e| format!("hyprland_toplevel_export_manager_v1: {e}"))?;
        let manager_version = manager.version();
        let mut app = CaptureApp {
            registry_state: RegistryState::new(&globals),
            shm,
            pool: None,
            spec: None,
            y_invert: false,
            phase: FramePhase::WaitingBuffer,
            manager_version,
        };
        queue
            .roundtrip(&mut app)
            .map_err(|e| format!("wayland roundtrip: {e}"))?;
        Ok(Self {
            conn,
            queue,
            app,
            manager,
        })
    }

    fn step_dispatch(&mut self, timeout: Duration) -> Result<(), String> {
        self.queue
            .dispatch_pending(&mut self.app)
            .map_err(|e| format!("dispatch: {e}"))?;
        self.queue.flush().map_err(|e| format!("flush: {e}"))?;
        if let Some(guard) = self.queue.prepare_read() {
            let fd = self.conn.backend().poll_fd().as_raw_fd();
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = timeout.as_millis().clamp(1, 500) as i32;
            // SAFETY: valid single pollfd on stack.
            let ready = unsafe { libc::poll(&mut pfd, 1, ms) };
            if ready > 0 && (pfd.revents & libc::POLLIN) != 0 {
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(format!("wayland read: {e}")),
                }
            } else if ready == 0 {
                drop(guard);
                return Err("toplevel export timed out".to_string());
            } else {
                drop(guard);
            }
        }
        self.queue
            .dispatch_pending(&mut self.app)
            .map_err(|e| format!("dispatch: {e}"))?;
        Ok(())
    }

    fn capture(&mut self, handle: u32, max_side: f64) -> Result<RgbFrame, String> {
        self.app.spec = None;
        self.app.y_invert = false;
        self.app.phase = FramePhase::WaitingBuffer;

        let qh = self.queue.handle();
        let frame = self.manager.capture_toplevel(0, handle, &qh, ());
        let deadline = Instant::now() + Duration::from_millis(400);

        while self.app.phase == FramePhase::WaitingBuffer {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                frame.destroy();
                let _ = self.queue.flush();
                return Err("timeout waiting for toplevel buffer spec".to_string());
            }
            self.step_dispatch(rem)?;
        }

        if self.app.phase != FramePhase::ReadyToCopy {
            frame.destroy();
            let _ = self.queue.flush();
            return Err("toplevel export failed before buffer copy".to_string());
        }

        let spec = self
            .app
            .spec
            .ok_or_else(|| "missing shm buffer spec".to_string())?;
        let needed = (spec.stride as usize).saturating_mul(spec.height as usize);
        if needed == 0 {
            frame.destroy();
            let _ = self.queue.flush();
            return Err("zero-sized toplevel buffer".to_string());
        }

        if self.app.pool.as_ref().is_none_or(|p| p.len() < needed) {
            self.app.pool = Some(
                SlotPool::new(needed, &self.app.shm)
                    .map_err(|e| format!("shm slot pool: {e}"))?,
            );
        }
        let (buffer, _) = self
            .app
            .pool
            .as_mut()
            .unwrap()
            .create_buffer(
                spec.width as i32,
                spec.height as i32,
                spec.stride as i32,
                spec.format,
            )
            .map_err(|e| format!("create shm buffer: {e}"))?;

        self.app.phase = FramePhase::Copying;
        frame.copy(buffer.wl_buffer(), 1);

        while self.app.phase == FramePhase::Copying {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                frame.destroy();
                let _ = self.queue.flush();
                return Err("timeout waiting for toplevel frame ready".to_string());
            }
            self.step_dispatch(rem)?;
        }

        frame.destroy();
        let _ = self.queue.flush();

        if self.app.phase != FramePhase::Done {
            return Err("toplevel export copy failed".to_string());
        }

        let raw = self
            .app
            .pool
            .as_mut()
            .and_then(|p| p.canvas(&buffer))
            .ok_or_else(|| "shm buffer canvas unavailable".to_string())?;
        shm_to_rgb_frame(
            raw,
            spec.width as usize,
            spec.height as usize,
            spec.stride as usize,
            spec.format_raw,
            self.app.y_invert,
            max_side,
        )
        .ok_or_else(|| "failed to decode shm frame".to_string())
    }
}

static SESSION: Mutex<Option<ToplevelCaptureSession>> = Mutex::new(None);

/// Captures a Hyprland toplevel window directly by its hex `window_address` via
/// `hyprland_toplevel_export_manager_v1`, bypassing all layer-shell overlays.
pub fn capture_toplevel_by_address(window_address: &str, max_side: f64) -> Result<RgbFrame, String> {
    let handle = parse_hyprland_window_handle(window_address)
        .ok_or_else(|| format!("invalid window address: {window_address}"))?;
    let mut guard = SESSION.lock();
    if guard.is_none() {
        *guard = Some(ToplevelCaptureSession::connect()?);
    }
    let res = guard.as_mut().unwrap().capture(handle, max_side);
    if res.is_err() {
        // Reconnect once in case the session was invalidated.
        *guard = ToplevelCaptureSession::connect().ok();
        if let Some(sess) = guard.as_mut() {
            return sess.capture(handle, max_side);
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprland_window_handle_from_hex_address() {
        assert_eq!(
            parse_hyprland_window_handle("0x55a1b2c3d4e0"),
            Some(0xb2c3d4e0)
        );
        assert_eq!(parse_hyprland_window_handle("0x1234"), Some(0x1234));
        assert_eq!(parse_hyprland_window_handle("abcdef01"), Some(0xabcdef01));
        assert_eq!(parse_hyprland_window_handle(""), None);
        assert_eq!(parse_hyprland_window_handle("0x0"), None);
        assert_eq!(parse_hyprland_window_handle("not-hex"), None);
    }

    #[test]
    fn shm_to_rgb_frame_decodes_formats_y_invert_and_downscales() {
        // 4x2 Xrgb8888 (format 1): little-endian [B, G, R, X]
        // Row 0: red (255, 0, 0), Row 1: blue (0, 0, 255)
        let mut raw = Vec::new();
        for _ in 0..4 {
            raw.extend_from_slice(&[0u8, 0, 255, 255]); // R=255, G=0, B=0
        }
        for _ in 0..4 {
            raw.extend_from_slice(&[255u8, 0, 0, 255]); // R=0, G=0, B=255
        }
        let normal = shm_to_rgb_frame(&raw, 4, 2, 16, 1, false, 100.0).unwrap();
        assert_eq!((normal.width, normal.height), (4, 2));
        assert_eq!(&normal.pixels[0..3], &[255, 0, 0]);
        assert_eq!(&normal.pixels[4 * 3..4 * 3 + 3], &[0, 0, 255]);

        // Y-inverted: Row 0 becomes blue, Row 1 becomes red
        let inverted = shm_to_rgb_frame(&raw, 4, 2, 16, 1, true, 100.0).unwrap();
        assert_eq!(&inverted.pixels[0..3], &[0, 0, 255]);
        assert_eq!(&inverted.pixels[4 * 3..4 * 3 + 3], &[255, 0, 0]);

        // Xbgr8888 (0x34324258): little-endian [R, G, B, X]
        let mut xbgr = Vec::new();
        for _ in 0..4 {
            xbgr.extend_from_slice(&[10u8, 20, 30, 255]);
        }
        let dec_xbgr = shm_to_rgb_frame(&xbgr, 2, 2, 8, 0x34324258, false, 100.0).unwrap();
        assert_eq!(&dec_xbgr.pixels[0..3], &[10, 20, 30]);

        // Downscaling 800x400 with max_side=400 -> 400x200
        let big = vec![128u8; 800 * 400 * 4];
        let scaled = shm_to_rgb_frame(&big, 800, 400, 800 * 4, 1, false, 400.0).unwrap();
        assert_eq!((scaled.width, scaled.height), (400, 200));
        assert_eq!(scaled.pixels.len(), 400 * 200 * 3);
    }

    #[test]
    #[ignore]
    fn live_toplevel_capture_benchmark() {
        use crate::platform::{self, ScreenRect};
        let win = platform::current()
            .active_window()
            .focused_window()
            .expect("focused_window")
            .expect("some window");
        let geom = win.geometry.expect("geometry");

        // 1. Capture without overlay via hyprland-toplevel-export-v1
        let t0 = Instant::now();
        let frame_clean =
            capture_toplevel_by_address(&win.address, 896.0).expect("toplevel capture");
        let first_elapsed = t0.elapsed();

        // 2. Put full-window censor overlay on top of the active window
        crate::censor_overlay::show_with_hint(
            vec![ScreenRect {
                x: geom.x as i32,
                y: geom.y as i32,
                w: geom.w as i32,
                h: geom.h as i32,
            }],
            win.address.clone(),
            true,
        );
        std::thread::sleep(Duration::from_millis(30));

        // 3. Capture again while covered by the overlay!
        let t1 = Instant::now();
        let frame_covered =
            capture_toplevel_by_address(&win.address, 896.0).expect("covered toplevel capture");
        let second_elapsed = t1.elapsed();

        crate::censor_overlay::clear();

        let diff = crate::screen_guard::frame_change_ratio(
            frame_clean.width,
            frame_clean.height,
            &frame_clean.pixels,
            frame_covered.width,
            frame_covered.height,
            &frame_covered.pixels,
            &[],
        );
        eprintln!(
            "live_toplevel_capture_benchmark: addr={} class={} size={}x{} first={:?} second={:?} overlay_diff={:.4}",
            win.address, win.class, frame_covered.width, frame_covered.height, first_elapsed, second_elapsed, diff
        );
        assert!(
            diff < 0.05,
            "toplevel export must read window buffer without censor overlay (diff={diff})"
        );
    }
}
