//! One outstanding request per output. Copy the first picture even if nothing moves.

use super::{State, error, output::turned};
use crate::Msg;
use crate::capture::{Capture, Newest};
use crate::monitors::Shot;
use gst::prelude::*;
use gstreamer as gst;
use rustix::fs::{MemfdFlags, memfd_create};
use std::fs::File;
use std::os::{fd::AsFd, unix::fs::FileExt};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_output::{Transform, WlOutput},
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{Event, Flags, ZwlrScreencopyFrameV1 as Frame},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 as Manager,
};

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore Manager);

pub struct Screen {
    manager: Manager,
    shm: WlShm,
    parts: Vec<Part>,
    caps: gst::Caps,
    size: (usize, usize),
    joined: Option<Frames>,
    dirty: bool,
    newest: Newest,
    number: u64,
}

struct Part {
    output: WlOutput,
    transform: Transform,
    size: (usize, usize),
    frame: Option<Frame>,
    buffer: Option<Buffer>,
    offers: Offers,
    inverted: bool,
    first: bool,
    last: Option<gst::Buffer>,
}

/// Screencopy offers are per frame. A reusable allocation from last time is
/// not permission to submit that format again.
#[derive(Default)]
struct Offers {
    shm: bool,
    dmabuf: Option<u32>,
}

impl Offers {
    fn finish(&mut self) -> Result<Option<u32>, &'static str> {
        let offered = std::mem::take(self);
        if !offered.shm {
            return Err("Hyprland did not offer shared memory for this frame");
        }
        Ok(offered.dmabuf)
    }
}

struct Buffer {
    wl: WlBuffer,
    file: File,
    stride: usize,
    format: Format,
    frames: Frames,
}

/// The encoder may keep a frame for a keyframe request. Only reuse its storage
/// after GStreamer returns the last reference. Never wait for an encoder here.
struct Frames(gst::BufferPool);

impl Frames {
    fn new(bytes: u32) -> Result<Self, String> {
        let pool = gst::BufferPool::new();
        let mut config = pool.config();
        config.set_params(None, bytes, 0, 0);
        pool.set_config(config).map_err(error)?;
        pool.set_active(true).map_err(error)?;
        Ok(Self(pool))
    }

    fn take(&self) -> Result<gst::Buffer, String> {
        self.0.acquire_buffer(None).map_err(error)
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        let _ = self.0.set_active(false);
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.wl.destroy();
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // Hyprland destroys outstanding frames with the manager.
        self.parts.clear();
        self.manager.destroy();
    }
}

impl Screen {
    pub fn new(s: &State, shot: &Shot) -> Result<Self, String> {
        let manager = s.globals.bind(&s.qh, 3..=3, ()).map_err(error)?;
        let shm = s.shm.clone();
        let mut parts = Vec::new();
        for part in &shot.parts {
            let output = s
                .outputs
                .values()
                .find(|o| o.name == part.connector)
                .ok_or("output disappeared")?;
            parts.push(Part {
                output: output.wl.clone(),
                transform: output.transform,
                size: (part.pixels.0 as usize, part.pixels.1 as usize),
                frame: None,
                buffer: None,
                offers: Offers::default(),
                inverted: false,
                first: true,
                last: None,
            });
        }
        let width = parts.iter().map(|p| p.size.0).sum::<usize>();
        let height = parts.iter().map(|p| p.size.1).max().ok_or("no outputs")?;
        if width == 0 || height == 0 || width.saturating_mul(height) > 64 * 1024 * 1024 {
            return Err("desktop picture too large".into());
        }
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "BGRx")
            .field("width", width as i32)
            .field("height", height as i32)
            .build();
        let joined = (parts.len() > 1)
            .then(|| Frames::new((width * height * 4) as u32))
            .transpose()?;
        Ok(Self {
            joined,
            dirty: false,
            manager,
            shm,
            parts,
            caps,
            size: (width, height),
            newest: Newest::default(),
            number: 0,
        })
    }

    pub fn uses(&self, output: &WlOutput) -> bool {
        self.parts.iter().any(|part| &part.output == output)
    }

    pub fn start(&mut self, number: u64, qh: &QueueHandle<State>) -> Capture {
        self.number = number;
        for (i, part) in self.parts.iter_mut().enumerate() {
            part.frame = Some(self.manager.capture_output(1, &part.output, qh, i));
        }
        Capture::wayland(self.newest.clone())
    }

    fn handle(
        &mut self,
        frame: &Frame,
        event: Event,
        index: usize,
        qh: &QueueHandle<State>,
    ) -> Result<(), String> {
        let Some(part) = self
            .parts
            .get_mut(index)
            .filter(|p| p.frame.as_ref() == Some(frame))
        else {
            return Ok(());
        };
        match event {
            Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let WEnum::Value(format) = format else {
                    return Err("unknown shared memory format".into());
                };
                let (w, h) = (width as usize, height as usize);
                let size = if turned(part.transform) {
                    (h, w)
                } else {
                    (w, h)
                };
                if w == 0 || h == 0 || size != part.size {
                    return Err("output changed size".into());
                }
                if part
                    .buffer
                    .as_ref()
                    .is_none_or(|b| b.format != format || b.stride != stride as usize)
                {
                    part.buffer = Some(Buffer::new(&self.shm, qh, format, width, height, stride)?);
                }
                part.offers.shm = true;
            }
            Event::LinuxDmabuf { format, .. } => part.offers.dmabuf = Some(format),
            Event::BufferDone => {
                let dma = part.offers.finish()?;
                let buffer = part.buffer.as_ref().ok_or("no shared memory format")?;
                if part.first {
                    let offer = dma.map_or_else(|| "none".to_owned(), |f| format!("{f:#010x}"));
                    eprintln!(
                        "Hyprland output={index} capture=wl_shm format={:?} dmabuf-offer={offer}",
                        buffer.format
                    );
                    frame.copy(&buffer.wl);
                } else {
                    frame.copy_with_damage(&buffer.wl);
                }
            }
            Event::Flags {
                flags: WEnum::Value(flags),
            } => part.inverted = flags.contains(Flags::YInvert),
            Event::Failed => return Err("Hyprland could not copy the output".into()),
            Event::Ready { .. } => {
                let buffer = part.buffer.as_ref().ok_or("no screen buffer")?;
                let pixels = buffer.picture(part.size, part.transform, part.inverted)?;
                frame.destroy();
                part.first = false;
                part.inverted = false;
                part.frame = Some(self.manager.capture_output(1, &part.output, qh, index));
                part.last = Some(pixels);
                self.dirty = true;
            }
            _ => {}
        }
        Ok(())
    }

    /// A batch can contain a ready event for every monitor. Publish just the
    /// final picture, without waiting for any unchanged output to move.
    pub(super) fn publish(&mut self, to: &std::sync::mpsc::Sender<Msg>) -> Result<(), String> {
        if !std::mem::take(&mut self.dirty) || self.parts.iter().any(|p| p.last.is_none()) {
            return Ok(());
        }
        let picture = if let Some(pool) = &self.joined {
            let mut frame = pool.take()?;
            let mut bytes = frame.make_mut().map_writable().map_err(error)?;
            let mut offset = 0;
            for part in &self.parts {
                let src = part
                    .last
                    .as_ref()
                    .ok_or("missing output")?
                    .map_readable()
                    .map_err(error)?;
                composite(&mut bytes, self.size.0, offset, &src, part.size.0);
                offset += part.size.0;
            }
            drop(bytes);
            frame
        } else {
            self.parts[0].last.take().ok_or("missing picture")?
        };
        self.newest.put(
            gst::Sample::builder()
                .caps(&self.caps)
                .buffer(&picture)
                .build(),
            to,
            self.number,
        );
        Ok(())
    }
}

/// Write every pixel, including black padding below shorter monitors. A pooled
/// buffer may still contain an older frame in that space.
fn composite(out: &mut [u8], width: usize, offset: usize, pixels: &[u8], columns: usize) {
    let mut rows = pixels.chunks_exact(columns * 4);
    for line in out.chunks_exact_mut(width * 4) {
        let target = &mut line[4 * offset..4 * (offset + columns)];
        match rows.next() {
            Some(row) => target.copy_from_slice(row),
            None => target.fill(0),
        }
    }
}

impl State {
    fn capture_failed(&mut self, message: String) {
        if let Some(screen) = self.capture.take() {
            let _ = self.to.send(Msg::CaptureFailed {
                number: screen.number,
                message,
            });
        }
    }

    pub(super) fn publish(&mut self) {
        if let Some(screen) = &mut self.capture
            && let Err(message) = screen.publish(&self.to)
        {
            self.capture_failed(message);
        }
    }
}

impl Dispatch<Frame, usize> for State {
    fn event(
        s: &mut Self,
        frame: &Frame,
        event: Event,
        index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(screen) = &mut s.capture else { return };
        if let Err(message) = screen.handle(frame, event, *index, qh) {
            s.capture_failed(message);
        }
    }
}

impl Buffer {
    fn new(
        shm: &WlShm,
        qh: &QueueHandle<State>,
        format: Format,
        width: u32,
        height: u32,
        stride: u32,
    ) -> Result<Self, String> {
        use Format::*;
        if !matches!(
            format,
            Argb8888
                | Xrgb8888
                | Abgr8888
                | Xbgr8888
                | Argb2101010
                | Xrgb2101010
                | Abgr2101010
                | Xbgr2101010
        ) {
            return Err(format!("unsupported screen format {format:?}"));
        }
        let row = width.checked_mul(4).ok_or("invalid screen width")?;
        let len = stride
            .checked_mul(height)
            .filter(|n| *n > 0 && *n <= 256 * 1024 * 1024 && stride >= row)
            .ok_or("invalid screen stride")?;
        let frames = Frames::new(len)?;
        let file = File::from(memfd_create("screen", MemfdFlags::CLOEXEC).map_err(error)?);
        file.set_len(u64::from(len)).map_err(error)?;
        let pool = shm.create_pool(file.as_fd(), len as i32, qh, ());
        let wl = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        pool.destroy();
        Ok(Self {
            wl,
            file,
            stride: stride as usize,
            format,
            frames,
        })
    }

    fn picture(
        &self,
        (width, height): (usize, usize),
        transform: Transform,
        inverted: bool,
    ) -> Result<gst::Buffer, String> {
        let mut raw = self.frames.take()?;
        {
            let mut bytes = raw.make_mut().map_writable().map_err(error)?;
            self.file.read_exact_at(&mut bytes, 0).map_err(error)?;
            let row = if turned(transform) { height } else { width };
            for line in bytes.chunks_exact_mut(self.stride) {
                bgrx(&mut line[..row * 4], self.format);
            }
            if transform != Transform::Normal || inverted || self.stride != width * 4 {
                return Ok(gst::Buffer::from_slice(upright(
                    &bytes,
                    row,
                    self.stride,
                    transform,
                    inverted,
                )));
            }
        }
        Ok(raw)
    }
}

fn bgrx(line: &mut [u8], format: Format) {
    use Format::*;
    match format {
        Argb8888 | Xrgb8888 => {}
        Abgr8888 | Xbgr8888 => {
            for pixel in line.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        _ => {
            let swap = matches!(format, Abgr2101010 | Xbgr2101010);
            for pixel in line.as_chunks_mut::<4>().0 {
                let n = u32::from_le_bytes(*pixel);
                let (lo, green, hi) = ((n >> 2) as u8, (n >> 12) as u8, (n >> 22) as u8);
                *pixel = if swap {
                    [hi, green, lo, 255]
                } else {
                    [lo, green, hi, 255]
                };
            }
        }
    }
}

fn upright(
    bytes: &[u8],
    width: usize,
    stride: usize,
    transform: Transform,
    inverted: bool,
) -> Vec<u8> {
    let height = bytes.len() / stride;
    let columns = if turned(transform) { height } else { width };
    let mut out = vec![0; width * height * 4];
    for (y, row) in bytes.chunks_exact(stride).enumerate() {
        let y = if inverted { height - 1 - y } else { y };
        for (x, pixel) in row[..width * 4].as_chunks::<4>().0.iter().enumerate() {
            let (u, v) = match transform {
                Transform::_90 => (height - 1 - y, x),
                Transform::_180 => (width - 1 - x, height - 1 - y),
                Transform::_270 => (y, width - 1 - x),
                Transform::Flipped => (width - 1 - x, y),
                Transform::Flipped90 => (y, x),
                Transform::Flipped180 => (x, height - 1 - y),
                Transform::Flipped270 => (height - 1 - y, width - 1 - x),
                _ => (x, y),
            };
            let at = (v * columns + u) * 4;
            out[at..at + 4].copy_from_slice(pixel);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_allocation_is_not_an_offer_for_the_next_frame() {
        let mut offers = Offers {
            shm: true,
            dmabuf: Some(0x34325241),
        };
        assert_eq!(offers.finish(), Ok(Some(0x34325241)));
        offers.dmabuf = Some(0x34325241);
        assert!(offers.finish().is_err());
        offers.shm = true;
        assert_eq!(offers.finish(), Ok(None));
        assert!(offers.finish().is_err());
    }

    #[test]
    fn a_held_frame_is_immutable_and_every_padding_pixel_is_black() {
        gst::init().unwrap();
        let frames = Frames::new(24).unwrap();
        let mut first = frames.take().unwrap();
        first.make_mut().map_writable().unwrap().fill(91);
        let mut next = frames.take().unwrap();
        {
            let mut bytes = next.make_mut().map_writable().unwrap();
            bytes.fill(255);
            composite(
                &mut bytes,
                3,
                0,
                &[1u8, 2, 3, 4].map(|x| [x; 4]).concat(),
                2,
            );
            composite(&mut bytes, 3, 2, &[5; 4], 1);
        }
        assert_eq!(first.map_readable().unwrap().as_slice(), [91; 24]);
        assert_eq!(
            next.map_readable().unwrap().as_slice(),
            [1u8, 2, 5, 3, 4, 0].map(|x| [x; 4]).concat()
        );
        drop(first);
        let _replacement = frames.take().unwrap();
        drop(frames);
        assert_eq!(
            next.map_readable().unwrap().as_slice(),
            [1u8, 2, 5, 3, 4, 0].map(|x| [x; 4]).concat()
        );
    }

    #[test]
    fn rgb_and_ten_bit_channels_become_bgr() {
        let mut line = [1, 2, 3, 4, 5, 6, 7, 8];
        bgrx(&mut line, Format::Abgr8888);
        assert_eq!(line, [3, 2, 1, 4, 7, 6, 5, 8]);
        let packed = ((1023u32 << 20) | (512 << 10) | 4).to_le_bytes();
        for (format, expected) in [
            (Format::Xrgb2101010, [1, 128, 255, 255]),
            (Format::Xbgr2101010, [255, 128, 1, 255]),
        ] {
            let mut pixel = packed;
            bgrx(&mut pixel, format);
            assert_eq!(pixel, expected);
        }
    }

    #[test]
    fn padding_flip_and_rotation_are_independent() {
        let src = [1, 2, 3, 0, 4, 5, 6, 0].map(|n| [n; 4]).concat();
        let read = |t, i| {
            upright(&src, 3, 16, t, i)
                .into_iter()
                .step_by(4)
                .collect::<Vec<_>>()
        };
        assert_eq!(read(Transform::Normal, true), [4, 5, 6, 1, 2, 3]);
        for (transform, expected) in [
            (Transform::Normal, [1, 2, 3, 4, 5, 6]),
            (Transform::_90, [4, 1, 5, 2, 6, 3]),
            (Transform::_180, [6, 5, 4, 3, 2, 1]),
            (Transform::_270, [3, 6, 2, 5, 1, 4]),
            (Transform::Flipped, [3, 2, 1, 6, 5, 4]),
            (Transform::Flipped90, [1, 4, 2, 5, 3, 6]),
            (Transform::Flipped180, [4, 5, 6, 1, 2, 3]),
            (Transform::Flipped270, [6, 3, 5, 2, 4, 1]),
        ] {
            assert_eq!(read(transform, false), expected, "{transform:?}");
        }
        assert_eq!(read(Transform::Flipped270, true), [3, 6, 2, 5, 1, 4]);
    }
}
