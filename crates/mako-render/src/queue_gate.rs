use std::ops::{Deref, Range};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::upload_ring::{self, UploadRing};

const SPIN: Duration = Duration::from_micros(300);
/// How much later than asked a sleeping thread may wake up.
const WAKE: Duration = Duration::from_micros(100);
const MISSES: u32 = 4;

static SPIN_HERE: LazyLock<Duration> =
    LazyLock::new(|| spin_on(std::thread::available_parallelism().map_or(1, usize::from)));

/// With few logical processors a spinning thread holds up the one it waits for.
fn spin_on(processors: usize) -> Duration {
    match processors {
        0..=2 => Duration::ZERO,
        3..=4 => SPIN / 4,
        _ => SPIN,
    }
}

/// How long a frame thread spins before it sleeps. Spinning only pays when the wait is about as
/// short as a wake-up, at more than a thousand frames per second. After a few longer waits in a row
/// the thread sleeps at once, until a wait is short again.
#[derive(Default)]
pub struct SpinWait {
    misses: AtomicU32,
}

impl SpinWait {
    pub fn limit(&self) -> Duration {
        self.limit_of(*SPIN_HERE)
    }

    fn limit_of(&self, spin: Duration) -> Duration {
        if self.misses.load(Ordering::Relaxed) < MISSES {
            spin
        } else {
            Duration::ZERO
        }
    }

    pub fn waited(&self, time: Duration) {
        self.waited_with(*SPIN_HERE, time);
    }

    fn waited_with(&self, spin: Duration, time: Duration) {
        let misses = self.misses.load(Ordering::Relaxed);
        let caught = if misses < MISSES { spin } else { spin + WAKE };
        let misses = if time <= caught {
            0
        } else {
            (misses + 1).min(MISSES)
        };
        self.misses.store(misses, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Gate {
    pending: AtomicU32,
    spin: SpinWait,
    lock: Mutex<()>,
    idle: Condvar,
    blocked_ns: AtomicU64,
}

impl Gate {
    pub fn begin(&self) {
        self.pending.fetch_add(1, Ordering::AcqRel);
    }

    pub fn finish(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.idle.notify_all();
    }

    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0
    }

    pub fn wait_idle(&self) -> bool {
        self.wait_below(1)
    }

    pub fn wait_below(&self, limit: u32) -> bool {
        if self.pending.load(Ordering::Acquire) < limit {
            return false;
        }
        let start = Instant::now();
        let spin = self.spin.limit();
        while start.elapsed() < spin {
            if self.pending.load(Ordering::Acquire) < limit {
                self.passed(start.elapsed());
                return false;
            }
            std::hint::spin_loop();
        }
        let mut guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        while self.pending.load(Ordering::Acquire) >= limit {
            guard = self
                .idle
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(guard);
        self.passed(start.elapsed());
        true
    }

    fn passed(&self, waited: Duration) {
        self.spin.waited(waited);
        self.blocked_ns
            .fetch_add(waited.as_nanos() as u64, Ordering::Relaxed);
    }

    pub fn take_blocked(&self) -> Duration {
        Duration::from_nanos(self.blocked_ns.swap(0, Ordering::Relaxed))
    }
}

enum Write {
    Buffer {
        buffer: wgpu::Buffer,
        offset: wgpu::BufferAddress,
        bytes: Range<usize>,
    },
    OwnedBuffer {
        buffer: wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: Vec<u8>,
    },
    Shared {
        buffer: wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: SharedBytes,
    },
    Texture {
        texture: wgpu::Texture,
        mip_level: u32,
        origin: wgpu::Origin3d,
        aspect: wgpu::TextureAspect,
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
        bytes: Range<usize>,
    },
}

/// Bytes the caller keeps alive and unchanged until they are written, so they are not copied first.
pub type SharedBytes = Box<dyn AsRef<[u8]> + Send + Sync>;

const MAX_OWNED_SPARES: usize = 4;
/// Loading textures needs far more than a normal frame, so a larger buffer is freed after use.
const MAX_SPARE_BYTES: usize = 8 << 20;
/// After this many frames, room that none of them used is given back.
const TRIM_EVERY: u32 = 240;

/// What D3D12 wants for the start of a texture's bytes in a buffer.
const TEXTURE_OFFSET_ALIGN: u64 = 512;

/// The rows of a texture write, as the caller packed them and as the upload buffer holds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rows {
    count: usize,
    len: usize,
    from_stride: usize,
    to_stride: usize,
}

impl Rows {
    /// `None` for what the queue's own path has to handle or reject.
    fn of(
        format: wgpu::TextureFormat,
        aspect: wgpu::TextureAspect,
        layout: &wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
        bytes: usize,
    ) -> Option<Self> {
        let plain = format.block_dimensions() == (1, 1)
            && size.depth_or_array_layers == 1
            && size.width > 0
            && size.height > 0
            && layout.offset == 0;
        if !plain {
            return None;
        }
        let len = size
            .width
            .checked_mul(format.block_copy_size(Some(aspect))?)?;
        let from_stride = layout.bytes_per_row.unwrap_or(len);
        let to_stride = len.checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)?;
        let rows = Self {
            count: size.height as usize,
            len: len as usize,
            from_stride: from_stride as usize,
            to_stride: to_stride as usize,
        };
        let needed = (rows.count - 1)
            .checked_mul(rows.from_stride)?
            .checked_add(rows.len)?;
        (from_stride >= len && bytes >= needed).then_some(rows)
    }

    fn staged_len(&self) -> u64 {
        self.count as u64 * self.to_stride as u64
    }
}

impl Write {
    /// The bytes this write takes in an upload buffer filled up to `at`; `None` when it has to
    /// take the queue's own path.
    fn staged(&self, at: u64) -> Option<Range<u64>> {
        let (start, len) = match self {
            Self::Texture {
                texture,
                aspect,
                layout,
                size,
                bytes,
                ..
            } => {
                let rows = Rows::of(texture.format(), *aspect, layout, *size, bytes.len())?;
                (at.next_multiple_of(TEXTURE_OFFSET_ALIGN), rows.staged_len())
            }
            Self::Buffer { bytes, .. } => (at, bytes.len() as u64),
            Self::OwnedBuffer { data, .. } => (at, data.len() as u64),
            Self::Shared { data, .. } => (at, (**data).as_ref().len() as u64),
        };
        len.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
            .then_some(start..start + len)
    }
}

/// A run of neighbouring buffer writes, copied by one command.
struct CopyRun {
    buffer: wgpu::Buffer,
    from: u64,
    to: u64,
    len: u64,
}

impl CopyRun {
    /// Adds a write that carries on where this run ends.
    fn extend(&mut self, buffer: &wgpu::Buffer, from: u64, to: u64, len: u64) -> bool {
        let follows =
            self.from + self.len == from && self.to + self.len == to && self.buffer == *buffer;
        if follows {
            self.len += len;
        }
        follows
    }

    fn encode(self, encoder: &mut wgpu::CommandEncoder, source: &wgpu::Buffer) {
        encoder.copy_buffer_to_buffer(source, self.from, &self.buffer, self.to, self.len);
    }
}

#[derive(Default)]
pub struct Writes {
    bytes: Vec<u8>,
    writes: Vec<Write>,
    owned_spares: Vec<Vec<u8>>,
    peak: usize,
    owned_peak: usize,
    uses: u32,
}

fn recycle_owned(spares: &mut Vec<Vec<u8>>, mut data: Vec<u8>) {
    data.clear();
    if spares.len() < MAX_OWNED_SPARES && data.capacity() <= MAX_SPARE_BYTES {
        spares.push(data);
    }
}

impl Writes {
    fn push_bytes(&mut self, data: &[u8]) -> Range<usize> {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(data);
        start..self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    /// Adds `other`'s writes after these, in their order.
    fn append(&mut self, mut other: Writes) {
        let base = self.bytes.len();
        self.bytes.extend_from_slice(&other.bytes);
        let moved = |bytes: Range<usize>| bytes.start + base..bytes.end + base;
        for write in other.writes.drain(..) {
            self.writes.push(match write {
                Write::Buffer {
                    buffer,
                    offset,
                    bytes,
                } => Write::Buffer {
                    buffer,
                    offset,
                    bytes: moved(bytes),
                },
                Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes,
                } => Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes: moved(bytes),
                },
                owned @ Write::OwnedBuffer { .. } => owned,
                shared @ Write::Shared { .. } => shared,
            });
        }
    }

    fn swap_owned(&mut self, data: &mut Vec<u8>) -> Vec<u8> {
        self.owned_peak = self.owned_peak.max(data.len());
        let spare = self.owned_spares.pop().unwrap_or_default();
        std::mem::replace(data, spare)
    }

    pub fn apply(&mut self, queue: &wgpu::Queue) {
        for write in self.writes.drain(..) {
            match write {
                Write::Buffer {
                    buffer,
                    offset,
                    bytes,
                } => queue.write_buffer(&buffer, offset, &self.bytes[bytes]),
                Write::OwnedBuffer {
                    buffer,
                    offset,
                    data,
                } => {
                    queue.write_buffer(&buffer, offset, &data);
                    recycle_owned(&mut self.owned_spares, data);
                }
                Write::Shared {
                    buffer,
                    offset,
                    data,
                } => queue.write_buffer(&buffer, offset, (*data).as_ref()),
                Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes,
                } => queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level,
                        origin,
                        aspect,
                    },
                    &self.bytes[bytes],
                    layout,
                    size,
                ),
            }
        }
        self.clear_bytes();
    }

    fn staged_len(&self) -> Option<u64> {
        let mut at = 0;
        for write in &self.writes {
            at = write.staged(at)?.end;
        }
        Some(at.next_multiple_of(wgpu::MAP_ALIGNMENT))
    }

    /// Like `apply`, with all bytes in one buffer of `ring`. The commands returned come first in
    /// the submit; call `UploadRing::recall` after it.
    pub fn upload(
        &mut self,
        ring: &mut UploadRing,
        queue: &wgpu::Queue,
    ) -> Option<wgpu::CommandBuffer> {
        // All or nothing: a write that skipped the ring would overtake the others.
        let len = self
            .staged_len()
            .filter(|len| (1..=upload_ring::MAX_BYTES).contains(len));
        let source = len.map(|len| (ring.take(len), len));
        let mapped = source.and_then(|(source, len)| {
            let staging = source.get_mapped_range_mut(..len).ok()?;
            Some((source, staging))
        });
        let Some((source, mut staging)) = mapped else {
            self.apply(queue);
            return None;
        };
        let mut encoder = ring
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame uploads"),
            });
        let mut run: Option<CopyRun> = None;
        let mut at = 0;
        for write in self.writes.drain(..) {
            let Some(range) = write.staged(at) else {
                continue;
            };
            at = range.end;
            let len = range.end - range.start;
            if len == 0 {
                continue;
            }
            let start = range.start as usize;
            let mut put = |data: &[u8]| {
                staging
                    .slice(start..start + data.len())
                    .copy_from_slice(data);
            };
            let (buffer, to) = match write {
                Write::Buffer {
                    buffer,
                    offset,
                    bytes,
                } => {
                    put(&self.bytes[bytes]);
                    (buffer, offset)
                }
                Write::OwnedBuffer {
                    buffer,
                    offset,
                    data,
                } => {
                    put(&data);
                    recycle_owned(&mut self.owned_spares, data);
                    (buffer, offset)
                }
                Write::Shared {
                    buffer,
                    offset,
                    data,
                } => {
                    put((*data).as_ref());
                    (buffer, offset)
                }
                Write::Texture {
                    texture,
                    mip_level,
                    origin,
                    aspect,
                    layout,
                    size,
                    bytes,
                } => {
                    let Some(rows) = Rows::of(texture.format(), aspect, &layout, size, bytes.len())
                    else {
                        continue;
                    };
                    let data = &self.bytes[bytes];
                    for row in 0..rows.count {
                        let from = row * rows.from_stride;
                        let to = start + row * rows.to_stride;
                        staging
                            .slice(to..to + rows.len)
                            .copy_from_slice(&data[from..from + rows.len]);
                    }
                    if let Some(run) = run.take() {
                        run.encode(&mut encoder, &source);
                    }
                    encoder.copy_buffer_to_texture(
                        wgpu::TexelCopyBufferInfo {
                            buffer: &source,
                            layout: wgpu::TexelCopyBufferLayout {
                                offset: range.start,
                                bytes_per_row: Some(rows.to_stride as u32),
                                rows_per_image: None,
                            },
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &texture,
                            mip_level,
                            origin,
                            aspect,
                        },
                        size,
                    );
                    continue;
                }
            };
            if run
                .as_mut()
                .is_some_and(|run| run.extend(&buffer, range.start, to, len))
            {
                continue;
            }
            let next = CopyRun {
                buffer,
                from: range.start,
                to,
                len,
            };
            if let Some(run) = run.replace(next) {
                run.encode(&mut encoder, &source);
            }
        }
        if let Some(run) = run {
            run.encode(&mut encoder, &source);
        }
        drop(staging);
        ring.close(source);
        self.clear_bytes();
        Some(encoder.finish())
    }

    fn clear_bytes(&mut self) {
        self.peak = self.peak.max(self.bytes.len());
        self.bytes.clear();
        self.bytes.shrink_to(MAX_SPARE_BYTES);
        self.uses += 1;
        if self.uses < TRIM_EVERY {
            return;
        }
        self.bytes.shrink_to(2 * self.peak);
        let owned = 4 * self.owned_peak;
        self.owned_spares.retain(|spare| spare.capacity() <= owned);
        self.uses = 0;
        self.peak = 0;
        self.owned_peak = 0;
    }
}

#[derive(Clone)]
pub struct GatedQueue {
    queue: wgpu::Queue,
    gate: Arc<Gate>,
    deferred: Arc<Mutex<Writes>>,
    defer: Arc<AtomicBool>,
}

impl GatedQueue {
    pub fn new(queue: wgpu::Queue, gate: Arc<Gate>) -> Self {
        Self {
            queue,
            gate,
            deferred: Arc::default(),
            defer: Arc::default(),
        }
    }

    pub fn gate(&self) -> &Arc<Gate> {
        &self.gate
    }

    pub fn raw(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn set_deferred(&self, defer: bool) {
        if !defer {
            self.flush_deferred();
        }
        self.defer.store(defer, Ordering::Release);
    }

    pub fn take_deferred(&self, spare: Writes) -> Writes {
        let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *deferred, spare)
    }

    /// A queue for work on another thread: it only records, so that thread never waits for the gate and nothing
    /// it writes reaches the GPU before [`GatedQueue::absorb`] hands it over.
    pub fn recording(&self) -> Self {
        let queue = Self::new(self.queue.clone(), self.gate.clone());
        queue.defer.store(true, Ordering::Release);
        queue
    }

    /// Writes what a [`GatedQueue::recording`] queue saved, as this queue writes anything.
    pub fn absorb(&self, recorded: &GatedQueue) {
        let writes = recorded.take_deferred(Writes::default());
        if writes.is_empty() {
            return;
        }
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            deferred.append(writes);
        } else {
            self.gate.wait_idle();
            let mut writes = writes;
            writes.apply(&self.queue);
        }
    }

    pub fn flush_deferred(&self) {
        let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
        deferred.apply(&self.queue);
    }

    pub fn write_buffer(&self, buffer: &wgpu::Buffer, offset: wgpu::BufferAddress, data: &[u8]) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            let bytes = deferred.push_bytes(data);
            deferred.writes.push(Write::Buffer {
                buffer: buffer.clone(),
                offset,
                bytes,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_buffer(buffer, offset, data);
    }

    pub fn write_buffer_shared(
        &self,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: SharedBytes,
    ) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            deferred.writes.push(Write::Shared {
                buffer: buffer.clone(),
                offset,
                data,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_buffer(buffer, offset, (*data).as_ref());
    }

    pub fn write_buffer_owned(
        &self,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        data: &mut Vec<u8>,
    ) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            let owned = deferred.swap_owned(data);
            deferred.writes.push(Write::OwnedBuffer {
                buffer: buffer.clone(),
                offset,
                data: owned,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_buffer(buffer, offset, data);
        data.clear();
    }

    pub fn write_texture(
        &self,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) {
        if self.defer.load(Ordering::Acquire) {
            let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
            let bytes = deferred.push_bytes(data);
            deferred.writes.push(Write::Texture {
                texture: texture.texture.clone(),
                mip_level: texture.mip_level,
                origin: texture.origin,
                aspect: texture.aspect,
                layout,
                size,
                bytes,
            });
            return;
        }
        self.gate.wait_idle();
        self.queue.write_texture(texture, data, layout, size);
    }
}

impl Deref for GatedQueue {
    type Target = wgpu::Queue;

    fn deref(&self) -> &wgpu::Queue {
        &self.queue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_below_returns_once_enough_jobs_finish() {
        let gate = Arc::new(Gate::default());
        assert!(!gate.busy());
        gate.begin();
        gate.begin();
        assert!(gate.busy());
        gate.wait_below(3);
        let worker = Arc::clone(&gate);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            worker.finish();
        });
        gate.wait_below(2);
        assert_eq!(gate.pending.load(Ordering::Acquire), 1);
        handle.join().unwrap();
        gate.finish();
        gate.wait_idle();
        assert!(!gate.busy());
    }

    #[test]
    fn few_processors_spin_little_or_not_at_all() {
        assert_eq!(spin_on(1), Duration::ZERO);
        assert_eq!(spin_on(2), Duration::ZERO);
        assert_eq!(spin_on(4), SPIN / 4);
        assert_eq!(spin_on(6), SPIN);
        assert_eq!(spin_on(32), SPIN);
    }

    #[test]
    fn long_waits_stop_the_spinning_until_a_short_one() {
        let spin = SpinWait::default();
        let (long, short) = (SPIN * 5, SPIN / 2);
        for _ in 0..MISSES {
            assert_eq!(spin.limit_of(SPIN), SPIN);
            spin.waited_with(SPIN, long);
        }
        assert_eq!(spin.limit_of(SPIN), Duration::ZERO);
        spin.waited_with(SPIN, long);
        assert_eq!(spin.limit_of(SPIN), Duration::ZERO);
        // A sleep that would have been caught, measured with the time to wake up.
        spin.waited_with(SPIN, short + WAKE);
        assert_eq!(spin.limit_of(SPIN), SPIN);
    }

    #[test]
    fn one_long_wait_between_short_ones_keeps_the_spinning() {
        let spin = SpinWait::default();
        for _ in 0..3 * MISSES {
            spin.waited_with(SPIN, SPIN * 5);
            spin.waited_with(SPIN, SPIN / 3);
            assert_eq!(spin.limit_of(SPIN), SPIN);
        }
    }

    #[test]
    fn owned_write_buffers_swap_and_recycle_with_cap() {
        let mut writes = Writes::default();
        let mut pending = Vec::new();
        for _ in 0..(MAX_OWNED_SPARES + 2) {
            let mut buf = Vec::with_capacity(128);
            buf.extend_from_slice(&[1, 2, 3, 4]);
            let owned = writes.swap_owned(&mut buf);
            assert!(buf.is_empty());
            assert_eq!(owned, [1, 2, 3, 4]);
            pending.push(owned);
        }
        for owned in pending {
            recycle_owned(&mut writes.owned_spares, owned);
        }
        assert_eq!(writes.owned_spares.len(), MAX_OWNED_SPARES);
        let mut fresh = Vec::new();
        let owned = writes.swap_owned(&mut fresh);
        assert!(owned.is_empty());
        assert!(fresh.capacity() >= 128);
        assert_eq!(writes.owned_spares.len(), MAX_OWNED_SPARES - 1);
    }

    #[test]
    fn a_large_upload_does_not_keep_its_memory() {
        let mut writes = Writes::default();
        writes.push_bytes(&vec![1; 1024]);
        let normal = writes.bytes.capacity();
        writes.clear_bytes();
        assert_eq!(writes.bytes.capacity(), normal);

        writes.push_bytes(&vec![1; MAX_SPARE_BYTES * 2]);
        writes.clear_bytes();
        assert!(writes.bytes.is_empty());
        assert!(writes.bytes.capacity() <= MAX_SPARE_BYTES);

        recycle_owned(&mut writes.owned_spares, vec![1; MAX_SPARE_BYTES * 2]);
        assert!(writes.owned_spares.is_empty());
    }

    #[test]
    fn small_frames_give_back_the_room_of_a_burst() {
        let mut writes = Writes::default();
        writes.push_bytes(&vec![1; 1 << 20]);
        writes.owned_spares.push(Vec::with_capacity(1 << 20));
        for _ in 0..2 * TRIM_EVERY {
            writes.push_bytes(&[1; 1024]);
            let owned = writes.swap_owned(&mut vec![1; 1024]);
            recycle_owned(&mut writes.owned_spares, owned);
            writes.clear_bytes();
        }
        assert!((1024..=4096).contains(&writes.bytes.capacity()));
        assert!(writes.owned_spares.iter().all(|s| s.capacity() <= 4096));
    }

    const RGBA: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    fn rows(
        format: wgpu::TextureFormat,
        (width, height): (u32, u32),
        bytes_per_row: Option<u32>,
        bytes: usize,
    ) -> Option<Rows> {
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row,
            rows_per_image: None,
        };
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        Rows::of(format, wgpu::TextureAspect::All, &layout, size, bytes)
    }

    #[test]
    fn texture_rows_are_padded_and_bad_ones_are_left_to_the_queue() {
        let tile = rows(RGBA, (16, 16), Some(64), 16 * 64).unwrap();
        assert_eq!((tile.count, tile.len), (16, 64));
        assert_eq!((tile.from_stride, tile.to_stride), (64, 256));
        assert_eq!(tile.staged_len(), 16 * 256);
        let pixel = rows(RGBA, (1, 1), None, 4).unwrap();
        assert_eq!((pixel.from_stride, pixel.to_stride), (4, 256));
        assert_eq!(rows(RGBA, (16, 16), Some(64), 16 * 64 - 1), None);
        assert_eq!(rows(RGBA, (16, 16), Some(32), 16 * 64), None);
        assert_eq!(rows(RGBA, (0, 16), Some(64), 16 * 64), None);
        let blocks = wgpu::TextureFormat::Bc1RgbaUnorm;
        assert_eq!(rows(blocks, (16, 16), Some(32), 4 * 32), None);
    }

    fn noop_device() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, from: &wgpu::Buffer) -> Vec<u8> {
        let to = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: from.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(from, 0, &to, 0, from.size());
        queue.submit([encoder.finish()]);
        to.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        to.get_mapped_range(..).unwrap().to_vec()
    }

    #[test]
    fn the_ring_writes_the_same_bytes_as_the_queue_in_order() {
        let (device, queue) = noop_device();
        let mut ring = UploadRing::new(&device, wgpu::Backend::Noop).unwrap();
        let target = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        };
        let gated = GatedQueue::new(queue.clone(), Default::default());
        gated.set_deferred(true);
        for round in 1..4u8 {
            let written = [true, false].map(|through_ring| {
                let (first, second) = (target(), target());
                gated.write_buffer(&first, 0, &[round; 8]);
                gated.write_buffer(&first, 8, &[round + 10; 8]);
                gated.write_buffer(&second, 32, &[round + 20; 16]);
                gated.write_buffer_owned(&first, 4, &mut vec![round + 30; 8]);
                gated.write_buffer_shared(&second, 60, Box::new(vec![round + 40; 4]));
                let mut writes = gated.take_deferred(Writes::default());
                if through_ring {
                    let commands = writes.upload(&mut ring, &queue).unwrap();
                    queue.submit([commands]);
                    ring.recall();
                } else {
                    writes.apply(&queue);
                }
                assert!(writes.is_empty() && writes.bytes.is_empty());
                [first, second].map(|buffer| read_back(&device, &queue, &buffer))
            });
            assert_eq!(written[0], written[1]);
        }
    }

    #[test]
    fn an_empty_or_oversized_batch_does_not_use_the_ring() {
        let (device, queue) = noop_device();
        let mut ring = UploadRing::new(&device, wgpu::Backend::Noop).unwrap();
        assert!(Writes::default().upload(&mut ring, &queue).is_none());
        let size = upload_ring::MAX_BYTES + 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gated = GatedQueue::new(queue.clone(), Default::default());
        gated.set_deferred(true);
        gated.write_buffer_owned(&buffer, 0, &mut vec![1; size as usize]);
        let mut writes = gated.take_deferred(Writes::default());
        assert!(writes.upload(&mut ring, &queue).is_none());
        assert!(writes.is_empty());
    }
}
