//! Bounded reusable byte buffer pool and pre-validated wire frame codec with packet batching.

use std::sync::Mutex;

use bytes::{Buf, BufMut, Bytes, BytesMut};
use comfort_core::{ComfortError, ComfortResult};
use smallvec::SmallVec;

/// Wire magic prefix `"CF"` (`0x4346`).
pub const FRAME_MAGIC: u16 = 0x4346;
/// Wire protocol framing version.
pub const FRAME_VERSION: u8 = 1;
/// Fixed 8-byte wire frame header: `[magic:2][version:1][channel:1][len:4]`.
pub const FRAME_HEADER_LEN: usize = 8;
pub(crate) const UDP_PACKET_BYTES: usize = 1200;
/// Channel flag indicating a coalesced multi-frame packet batch.
pub const CHANNEL_BATCH_FLAG: u8 = 0x80;

/// Bounded pool of reusable `BytesMut` buffers to reduce per-tick allocator churn without RSS leaks.
#[derive(Debug)]
pub struct BufferPool {
    buffers: Mutex<Vec<BytesMut>>,
    max_pooled: usize,
    default_capacity: usize,
    max_retain_capacity: usize,
}

impl BufferPool {
    /// Creates a bounded buffer pool.
    ///
    /// Buffers larger than `max_retain_capacity` are dropped instead of pooled so rare large packets
    /// cannot permanently inflate memory usage.
    pub fn new(max_pooled: usize, default_capacity: usize, max_retain_capacity: usize) -> Self {
        let cap = default_capacity.max(64);
        Self {
            buffers: Mutex::new(Vec::with_capacity(max_pooled.min(4096))),
            max_pooled: max_pooled.max(1),
            default_capacity: cap,
            max_retain_capacity: max_retain_capacity.max(cap),
        }
    }

    /// Acquires a cleared `BytesMut` from the pool or allocates a fresh one.
    pub fn acquire(&self) -> BytesMut {
        let mut guard = match self.buffers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(mut buf) = guard.pop() {
            buf.clear();
            buf
        } else {
            BytesMut::with_capacity(self.default_capacity)
        }
    }

    /// Returns a buffer to the pool if under capacity and within retention size bounds.
    pub fn recycle(&self, mut buf: BytesMut) {
        if buf.capacity() > self.max_retain_capacity {
            return;
        }
        buf.clear();
        let mut guard = match self.buffers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.len() < self.max_pooled {
            guard.push(buf);
        }
    }

    /// Current number of idle buffers available in the pool.
    pub fn available(&self) -> usize {
        let guard = match self.buffers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.len()
    }
}

/// Decoded transport frame carrying a logical channel ID and zero-copy payload bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireFrame {
    /// Logical channel (`0..=127`).
    pub channel: u8,
    /// Payload bytes.
    pub payload: Bytes,
}

impl WireFrame {
    /// Constructs a new wire frame.
    pub fn new(channel: u8, payload: impl Into<Bytes>) -> ComfortResult<Self> {
        if channel & CHANNEL_BATCH_FLAG != 0 {
            return Err(ComfortError::validation(
                "channel ID must be in range 0..=127",
            ));
        }
        Ok(Self {
            channel,
            payload: payload.into(),
        })
    }
}

/// Stateless header pre-validator and frame encoder/decoder.
#[derive(Clone, Copy, Debug)]
pub struct FrameCodec {
    max_frame_bytes: usize,
}

impl FrameCodec {
    /// Creates a codec enforcing `max_frame_bytes` before any payload allocation.
    pub const fn new(max_frame_bytes: usize) -> Self {
        Self { max_frame_bytes }
    }

    /// Validates an 8-byte header in-place without heap allocation.
    ///
    /// Returns `(raw_channel_byte, payload_len)` if valid.
    pub fn prevalidate_header(&self, header: &[u8]) -> ComfortResult<(u8, usize)> {
        if header.len() < FRAME_HEADER_LEN {
            return Err(ComfortError::validation("truncated frame header"));
        }
        let magic = u16::from_be_bytes([header[0], header[1]]);
        if magic != FRAME_MAGIC {
            return Err(ComfortError::validation("invalid frame magic"));
        }
        if header[2] != FRAME_VERSION {
            return Err(ComfortError::validation("unsupported frame version"));
        }
        let channel = header[3];
        if channel & CHANNEL_BATCH_FLAG != 0 && channel != CHANNEL_BATCH_FLAG {
            return Err(ComfortError::validation("invalid batch channel"));
        }
        let len = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len > self.max_frame_bytes || len.checked_add(FRAME_HEADER_LEN).is_none() {
            return Err(ComfortError::limit_exceeded(format!(
                "frame payload {} exceeds max_frame_bytes {}",
                len, self.max_frame_bytes
            )));
        }
        Ok((channel, len))
    }

    /// Encodes a single [`WireFrame`] into `dst`.
    pub fn encode(&self, frame: &WireFrame, dst: &mut BytesMut) -> ComfortResult<()> {
        if frame.payload.len() > self.max_frame_bytes {
            return Err(ComfortError::limit_exceeded(
                "outbound frame exceeds max_frame_bytes",
            ));
        }
        let len = u32::try_from(frame.payload.len())
            .map_err(|_| ComfortError::limit_exceeded("frame too large for u32"))?;
        dst.reserve(FRAME_HEADER_LEN + frame.payload.len());
        dst.put_u16(FRAME_MAGIC);
        dst.put_u8(FRAME_VERSION);
        dst.put_u8(frame.channel);
        dst.put_u32(len);
        dst.extend_from_slice(&frame.payload);
        Ok(())
    }

    /// Coalesces up to `frames` into a single MTU-bounded batched wire packet (`CHANNEL_BATCH_FLAG`).
    pub fn encode_batch(
        &self,
        frames: &[WireFrame],
        max_packet_bytes: usize,
        dst: &mut BytesMut,
    ) -> ComfortResult<usize> {
        let Some(first) = frames.first() else {
            return Ok(0);
        };
        if first.payload.len() > max_packet_bytes.saturating_sub(FRAME_HEADER_LEN)
            || max_packet_bytes < FRAME_HEADER_LEN
        {
            return Err(ComfortError::limit_exceeded("frame exceeds packet size"));
        }

        let body_limit = max_packet_bytes
            .saturating_sub(FRAME_HEADER_LEN)
            .min(self.max_frame_bytes);
        let mut body_len = 0;
        let mut packed = 0;
        for frame in frames.iter().take(64) {
            if frame.payload.len() > usize::from(u16::MAX) {
                break;
            }
            let entry_len = 3 + frame.payload.len();
            if entry_len > body_limit - body_len {
                break;
            }
            body_len += entry_len;
            packed += 1;
        }
        if packed < 2 {
            self.encode(first, dst)?;
            return Ok(1);
        }

        let total_len = u32::try_from(body_len)
            .map_err(|_| ComfortError::limit_exceeded("batch payload exceeds u32"))?;
        dst.reserve(FRAME_HEADER_LEN + body_len);
        dst.put_u16(FRAME_MAGIC);
        dst.put_u8(FRAME_VERSION);
        dst.put_u8(CHANNEL_BATCH_FLAG);
        dst.put_u32(total_len);
        for frame in &frames[..packed] {
            dst.put_u8(frame.channel);
            dst.put_u16(frame.payload.len() as u16);
            dst.extend_from_slice(&frame.payload);
        }
        Ok(packed)
    }

    /// Attempts to decode the next frame (or coalesced batch) from a streaming byte buffer.
    ///
    /// Returns `Ok(None)` if more bytes are needed, or `Err` immediately if the header is invalid
    /// or declares an oversized payload (before waiting for the attacker to stream the body!).
    pub fn decode_stream(
        &self,
        src: &mut BytesMut,
    ) -> ComfortResult<Option<SmallVec<[WireFrame; 4]>>> {
        if src.len() < FRAME_HEADER_LEN {
            return Ok(None);
        }
        let (raw_channel, payload_len) = self.prevalidate_header(&src[..FRAME_HEADER_LEN])?;
        if src.len() < FRAME_HEADER_LEN + payload_len {
            return Ok(None);
        }
        src.advance(FRAME_HEADER_LEN);
        let payload = src.split_to(payload_len).freeze();
        Self::unpack_payload(raw_channel, payload).map(Some)
    }

    /// Decodes an entire datagram packet (must match exact length, zero trailing garbage).
    pub fn decode_datagram(&self, datagram: Bytes) -> ComfortResult<SmallVec<[WireFrame; 4]>> {
        if datagram.len() < FRAME_HEADER_LEN {
            return Err(ComfortError::validation(
                "datagram shorter than frame header",
            ));
        }
        let (raw_channel, payload_len) = self.prevalidate_header(&datagram[..FRAME_HEADER_LEN])?;
        if datagram.len() != FRAME_HEADER_LEN + payload_len {
            return Err(ComfortError::validation(
                "datagram length mismatch against declared frame length",
            ));
        }
        // Consume the owned handle without cloning it into shared storage.
        // Empty frames must not retain the packet's backing allocation.
        let mut payload = datagram;
        if payload_len == 0 {
            payload = Bytes::new();
        } else {
            payload.advance(FRAME_HEADER_LEN);
        }
        Self::unpack_payload(raw_channel, payload)
    }

    fn unpack_payload(
        raw_channel: u8,
        mut payload: Bytes,
    ) -> ComfortResult<SmallVec<[WireFrame; 4]>> {
        let mut out = SmallVec::new();
        if raw_channel & CHANNEL_BATCH_FLAG == 0 {
            out.push(WireFrame {
                channel: raw_channel,
                payload,
            });
            return Ok(out);
        }
        let mut count = 0usize;
        while !payload.is_empty() {
            if payload.len() < 3 {
                return Err(ComfortError::validation("corrupt batched subframe header"));
            }
            count += 1;
            if count > 64 {
                return Err(ComfortError::limit_exceeded(
                    "batch contains more than 64 subframes",
                ));
            }
            let ch = payload[0];
            if ch & CHANNEL_BATCH_FLAG != 0 {
                return Err(ComfortError::validation(
                    "nested frame batches are forbidden",
                ));
            }
            let sub_len = u16::from_be_bytes([payload[1], payload[2]]) as usize;
            payload.advance(3);
            if payload.len() < sub_len {
                return Err(ComfortError::validation("truncated batched subframe body"));
            }
            let body = payload.split_to(sub_len);
            out.push(WireFrame {
                channel: ch,
                payload: body,
            });
        }
        if out.is_empty() {
            return Err(ComfortError::validation("empty batch frame"));
        }
        Ok(out)
    }
}
