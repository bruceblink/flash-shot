//! Device-independent contract for WASAPI shared-mode mix formats and PCM packets.
//!
//! No audio endpoint or FFmpeg process is opened here. Accept only explicitly
//! supported interleaved little-endian mono/stereo formats; never downmix or
//! reinterpret an unsupported format. The capture adapter owns COM buffers
//! and releases them independently of these validated, borrowed packet bytes.

use std::{borrow::Cow, io};

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;
const WAVEFORMATEX_BYTES: usize = 18;
const WAVEFORMATEXTENSIBLE_BYTES: usize = 40;
const EXTENSIBLE_EXTRA_BYTES: u16 = 22;
// GUID bytes in the little-endian Windows ABI layout.
const SUBTYPE_PCM: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
const SUBTYPE_IEEE_FLOAT: [u8; 16] = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];

const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 192_000;
const MONO_FRONT_CENTER: u32 = 0x4;
const STEREO_FRONT_LEFT_RIGHT: u32 = 0x3;

pub const PACKET_DATA_DISCONTINUITY: u32 = 0x1;
pub const PACKET_SILENT: u32 = 0x2;
pub const PACKET_TIMESTAMP_ERROR: u32 = 0x4;
const KNOWN_PACKET_FLAGS: u32 = PACKET_DATA_DISCONTINUITY | PACKET_SILENT | PACKET_TIMESTAMP_ERROR;

/// Native PCM encodings that have an exact FFmpeg raw demuxer representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmEncoding {
    Signed16,
    Signed24,
    Signed32,
    Float32,
}

impl PcmEncoding {
    pub const fn bytes_per_sample(self) -> u16 {
        match self {
            Self::Signed16 => 2,
            Self::Signed24 => 3,
            Self::Signed32 | Self::Float32 => 4,
        }
    }

    pub const fn ffmpeg_raw_format(self) -> &'static str {
        match self {
            Self::Signed16 => "s16le",
            Self::Signed24 => "s24le",
            Self::Signed32 => "s32le",
            Self::Float32 => "f32le",
        }
    }

    pub const fn ffmpeg_pcm_codec(self) -> &'static str {
        match self {
            Self::Signed16 => "pcm_s16le",
            Self::Signed24 => "pcm_s24le",
            Self::Signed32 => "pcm_s32le",
            Self::Float32 => "pcm_f32le",
        }
    }
}

/// Validated, interleaved native PCM. No resampling or gain conversion is implied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoopbackPcmFormat {
    encoding: PcmEncoding,
    sample_rate: u32,
    channels: u16,
    block_align: u16,
}

impl LoopbackPcmFormat {
    /// Parse the exact WAVEFORMATEX allocation bytes (18 + cbSize).
    /// The caller must copy a live OS allocation into a bounded slice before
    /// calling this safe parser. Packed fields are decoded without pointer casts.
    pub fn parse_wave_format(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() < WAVEFORMATEX_BYTES {
            return Err(invalid("WAVEFORMATEX header is truncated"));
        }
        let read_u16 = |offset: usize| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        let read_u32 = |offset: usize| {
            u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ])
        };
        let tag = read_u16(0);
        let channels = read_u16(2);
        let sample_rate = read_u32(4);
        let avg_bytes = read_u32(8);
        let block_align = read_u16(12);
        let bits = read_u16(14);
        let extra_bytes = read_u16(16);
        if bytes.len() != WAVEFORMATEX_BYTES + usize::from(extra_bytes) {
            return Err(invalid(
                "WAVEFORMATEX cbSize does not match the supplied bytes",
            ));
        }
        if !matches!(channels, 1 | 2) {
            return Err(unsupported(
                "only mono and stereo loopback PCM are supported",
            ));
        }
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
            return Err(unsupported("loopback PCM sample rate is outside 8–192 kHz"));
        }
        let encoding_tag = match tag {
            WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT if extra_bytes == 0 => tag,
            WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT => {
                return Err(unsupported("unexpected basic WAVEFORMATEX extension"));
            }
            WAVE_FORMAT_EXTENSIBLE => {
                if extra_bytes != EXTENSIBLE_EXTRA_BYTES
                    || bytes.len() != WAVEFORMATEXTENSIBLE_BYTES
                {
                    return Err(unsupported("unsupported WAVEFORMATEXTENSIBLE size"));
                }
                let valid_bits = read_u16(18);
                let mask = read_u32(20);
                if valid_bits != bits {
                    return Err(unsupported(
                        "reduced valid bits in a wider PCM container are not supported",
                    ));
                }
                let expected_mask = if channels == 1 {
                    MONO_FRONT_CENTER
                } else {
                    STEREO_FRONT_LEFT_RIGHT
                };
                if mask != expected_mask {
                    return Err(unsupported(
                        "ambiguous or unsupported loopback channel mask",
                    ));
                }
                match &bytes[24..40] {
                    guid if guid == SUBTYPE_PCM => WAVE_FORMAT_PCM,
                    guid if guid == SUBTYPE_IEEE_FLOAT => WAVE_FORMAT_IEEE_FLOAT,
                    _ => return Err(unsupported("unsupported WAVEFORMATEXTENSIBLE subtype")),
                }
            }
            _ => return Err(unsupported("unsupported WAVEFORMATEX encoding")),
        };
        let encoding = match (encoding_tag, bits) {
            (WAVE_FORMAT_PCM, 16) => PcmEncoding::Signed16,
            (WAVE_FORMAT_PCM, 24) => PcmEncoding::Signed24,
            (WAVE_FORMAT_PCM, 32) => PcmEncoding::Signed32,
            (WAVE_FORMAT_IEEE_FLOAT, 32) => PcmEncoding::Float32,
            _ => return Err(unsupported("unsupported PCM container bit width")),
        };
        let expected_align = channels * encoding.bytes_per_sample();
        let expected_avg = sample_rate
            .checked_mul(u32::from(expected_align))
            .ok_or_else(|| invalid("PCM average byte rate overflow"))?;
        if block_align != expected_align || avg_bytes != expected_avg {
            return Err(invalid(
                "PCM block alignment or average byte rate is inconsistent",
            ));
        }
        Ok(Self {
            encoding,
            sample_rate,
            channels,
            block_align,
        })
    }

    pub const fn encoding(self) -> PcmEncoding {
        self.encoding
    }
    pub const fn sample_rate(self) -> u32 {
        self.sample_rate
    }
    pub const fn channels(self) -> u16 {
        self.channels
    }
    pub const fn block_align(self) -> u16 {
        self.block_align
    }

    /// Explicit one-second cap on any single capture packet. This is a safety
    /// bound, not a claim about every endpoint's actual engine buffer size.
    pub const fn max_packet_frames(self) -> u32 {
        self.sample_rate
    }

    pub fn packet_byte_len(self, frames: u32) -> io::Result<usize> {
        if frames == 0 || frames > self.max_packet_frames() {
            return Err(invalid(
                "PCM packet frame count is empty or exceeds the one-second bound",
            ));
        }
        usize::try_from(frames)
            .ok()
            .and_then(|frames| frames.checked_mul(usize::from(self.block_align)))
            .ok_or_else(|| invalid("PCM packet byte count overflow"))
    }
}

/// A validated packet. Non-silent data remains borrowed from its owner; for a
/// SILENT packet the caller must not dereference the OS data pointer at all.
/// Discontinuity and timestamp error flags survive validation so a future
/// timeline policy can reject or account for them, not silently erase them.
#[derive(Debug, PartialEq)]
pub struct LoopbackPcmPacket<'a> {
    frames: u32,
    flags: u32,
    bytes: Cow<'a, [u8]>,
}

impl<'a> LoopbackPcmPacket<'a> {
    pub fn from_buffer(
        format: LoopbackPcmFormat,
        frames: u32,
        flags: u32,
        data: Option<&'a [u8]>,
    ) -> io::Result<Self> {
        if flags & !KNOWN_PACKET_FLAGS != 0 {
            return Err(invalid("unknown WASAPI packet flags"));
        }
        let len = format.packet_byte_len(frames)?;
        let bytes = if flags & PACKET_SILENT != 0 {
            if data.is_some() {
                return Err(invalid(
                    "silent WASAPI packet must not read its data pointer",
                ));
            }
            // All accepted signed integer and IEEE Float32 formats are silent
            // at zero bytes. Fallible allocation is bounded by packet_byte_len.
            let mut zeros = Vec::new();
            zeros.try_reserve_exact(len).map_err(io::Error::other)?;
            zeros.resize(len, 0);
            Cow::Owned(zeros)
        } else {
            let data = data.ok_or_else(|| invalid("non-silent PCM packet is missing its bytes"))?;
            if data.len() != len {
                return Err(invalid(
                    "PCM packet length does not match the declared frame count",
                ));
            }
            Cow::Borrowed(data)
        };
        Ok(Self {
            frames,
            flags,
            bytes,
        })
    }

    /// Copies borrowed samples with a bounded fallible allocation, or moves
    /// the already-owned silent samples without a second allocation.
    #[cfg(any(windows, test))]
    pub(crate) fn try_into_owned(self) -> io::Result<LoopbackPcmPacket<'static>> {
        let bytes = match self.bytes {
            Cow::Owned(bytes) => bytes,
            Cow::Borrowed(samples) => {
                let mut bytes = Vec::new();
                bytes
                    .try_reserve_exact(samples.len())
                    .map_err(io::Error::other)?;
                bytes.extend_from_slice(samples);
                bytes
            }
        };
        Ok(LoopbackPcmPacket {
            frames: self.frames,
            flags: self.flags,
            bytes: Cow::Owned(bytes),
        })
    }

    pub const fn frames(&self) -> u32 {
        self.frames
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub const fn is_silent(&self) -> bool {
        self.flags & PACKET_SILENT != 0
    }
    pub const fn has_discontinuity(&self) -> bool {
        self.flags & PACKET_DATA_DISCONTINUITY != 0
    }
    pub const fn has_timestamp_error(&self) -> bool {
        self.flags & PACKET_TIMESTAMP_ERROR != 0
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(encoding: PcmEncoding, rate: u32, channels: u16, extensible: bool) -> Vec<u8> {
        let tag = if encoding == PcmEncoding::Float32 {
            WAVE_FORMAT_IEEE_FLOAT
        } else {
            WAVE_FORMAT_PCM
        };
        let bits = encoding.bytes_per_sample() * 8;
        let align = channels * encoding.bytes_per_sample();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(
            &(if extensible {
                WAVE_FORMAT_EXTENSIBLE
            } else {
                tag
            })
            .to_le_bytes(),
        );
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
        bytes.extend_from_slice(&align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(
            &(if extensible {
                EXTENSIBLE_EXTRA_BYTES
            } else {
                0
            })
            .to_le_bytes(),
        );
        if extensible {
            bytes.extend_from_slice(&bits.to_le_bytes());
            bytes.extend_from_slice(
                &(if channels == 1 {
                    MONO_FRONT_CENTER
                } else {
                    STEREO_FRONT_LEFT_RIGHT
                })
                .to_le_bytes(),
            );
            bytes.extend_from_slice(if tag == WAVE_FORMAT_PCM {
                &SUBTYPE_PCM
            } else {
                &SUBTYPE_IEEE_FLOAT
            });
        }
        bytes
    }

    #[test]
    fn s2b_pcm_formats_preserve_exact_encoding_rate_and_layout() {
        for (encoding, raw, codec) in [
            (PcmEncoding::Signed16, "s16le", "pcm_s16le"),
            (PcmEncoding::Signed24, "s24le", "pcm_s24le"),
            (PcmEncoding::Signed32, "s32le", "pcm_s32le"),
            (PcmEncoding::Float32, "f32le", "pcm_f32le"),
        ] {
            for channels in [1, 2] {
                for rate in [8_000, 44_100, 48_000, 192_000] {
                    for extensible in [false, true] {
                        let f = LoopbackPcmFormat::parse_wave_format(&fixture(
                            encoding, rate, channels, extensible,
                        ))
                        .unwrap();
                        assert_eq!(f.encoding(), encoding);
                        assert_eq!(f.encoding().ffmpeg_raw_format(), raw);
                        assert_eq!(f.encoding().ffmpeg_pcm_codec(), codec);
                        assert_eq!((f.sample_rate(), f.channels()), (rate, channels));
                        assert_eq!(f.block_align(), channels * encoding.bytes_per_sample());
                    }
                }
            }
        }
    }

    #[test]
    fn s2b_pcm_formats_reject_malformed_or_unsupported_mix_formats() {
        let valid = fixture(PcmEncoding::Float32, 48_000, 2, true);
        for len in 0..valid.len() {
            assert!(LoopbackPcmFormat::parse_wave_format(&valid[..len]).is_err());
        }
        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(LoopbackPcmFormat::parse_wave_format(&trailing).is_err());
        for (offset, value) in [
            (0, 0x55),
            (2, 0),
            (2, 3),
            (4, 0),
            (12, 0),
            (8, 1),
            (14, 16),
            (16, 0),
            (18, 24),
            (20, 0),
            (20, 4),
            (24, 0x55),
        ] {
            let mut malformed = valid.clone();
            malformed[offset] = value;
            assert!(
                LoopbackPcmFormat::parse_wave_format(&malformed).is_err(),
                "offset {offset}"
            );
        }
        let reduced_bits = {
            let mut pcm = fixture(PcmEncoding::Signed32, 48_000, 2, true);
            pcm[18..20].copy_from_slice(&24_u16.to_le_bytes());
            pcm
        };
        assert_eq!(
            LoopbackPcmFormat::parse_wave_format(&reduced_bits)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
        let mut bad_rate = fixture(PcmEncoding::Signed16, 48_000, 1, false);
        bad_rate[4..8].copy_from_slice(&192_001_u32.to_le_bytes());
        assert_eq!(
            LoopbackPcmFormat::parse_wave_format(&bad_rate)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    fn s2b_pcm_packets_preserve_bytes_silence_and_continuity_flags() {
        let f =
            LoopbackPcmFormat::parse_wave_format(&fixture(PcmEncoding::Signed24, 48_000, 2, true))
                .unwrap();
        let data = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        let packet = LoopbackPcmPacket::from_buffer(
            f,
            2,
            PACKET_DATA_DISCONTINUITY | PACKET_TIMESTAMP_ERROR,
            Some(&data),
        )
        .unwrap();
        assert_eq!(packet.frames(), 2);
        assert_eq!(packet.bytes(), &data);
        assert!(matches!(&packet.bytes, Cow::Borrowed(_)));
        assert!(!packet.is_silent());
        assert!(packet.has_discontinuity());
        assert!(packet.has_timestamp_error());
        for encoding in [
            PcmEncoding::Signed16,
            PcmEncoding::Signed24,
            PcmEncoding::Signed32,
            PcmEncoding::Float32,
        ] {
            let fmt =
                LoopbackPcmFormat::parse_wave_format(&fixture(encoding, 48_000, 2, true)).unwrap();
            let silent = LoopbackPcmPacket::from_buffer(
                fmt,
                3,
                PACKET_SILENT | PACKET_DATA_DISCONTINUITY,
                None,
            )
            .unwrap();
            assert_eq!(silent.bytes(), vec![0; usize::from(fmt.block_align()) * 3]);
            assert!(
                silent.is_silent() && silent.has_discontinuity() && !silent.has_timestamp_error()
            );
        }
    }

    #[test]
    fn s2b_pcm_packets_reject_unknown_flags_lengths_and_excessive_frames() {
        let f =
            LoopbackPcmFormat::parse_wave_format(&fixture(PcmEncoding::Float32, 192_000, 2, true))
                .unwrap();
        let data = [0_u8; 8];
        for (frames, flags, data) in [
            (0, 0, Some(data.as_slice())),
            (1, 8, Some(data.as_slice())),
            (1, 0, None),
            (1, 0, Some(&data[..7])),
            (2, 0, Some(data.as_slice())),
            (1, PACKET_SILENT, Some(data.as_slice())),
            (192_001, PACKET_SILENT, None),
            (u32::MAX, PACKET_SILENT, None),
        ] {
            assert!(LoopbackPcmPacket::from_buffer(f, frames, flags, data).is_err());
        }
        assert_eq!(f.packet_byte_len(f.max_packet_frames()).unwrap(), 1_536_000);
        assert!(f.packet_byte_len(f.max_packet_frames() + 1).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn s2b_pcm_contract_matches_windows_sdk_layout_and_packet_flags() {
        use std::mem::{offset_of, size_of};
        use windows::Win32::Media::Audio::{
            AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
            AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        };
        let guid_bytes = |guid: windows::core::GUID| {
            [
                guid.data1.to_le_bytes().as_slice(),
                guid.data2.to_le_bytes().as_slice(),
                guid.data3.to_le_bytes().as_slice(),
                guid.data4.as_slice(),
            ]
            .concat()
        };
        assert_eq!(
            guid_bytes(windows::core::GUID::from_u128(
                0x00000001_0000_0010_8000_00aa00389b71
            )),
            SUBTYPE_PCM
        );
        assert_eq!(
            guid_bytes(windows::core::GUID::from_u128(
                0x00000003_0000_0010_8000_00aa00389b71
            )),
            SUBTYPE_IEEE_FLOAT
        );
        assert_eq!(size_of::<WAVEFORMATEX>(), WAVEFORMATEX_BYTES);
        assert_eq!(offset_of!(WAVEFORMATEX, nSamplesPerSec), 4);
        assert_eq!(offset_of!(WAVEFORMATEX, nAvgBytesPerSec), 8);
        assert_eq!(offset_of!(WAVEFORMATEX, nBlockAlign), 12);
        assert_eq!(offset_of!(WAVEFORMATEX, wBitsPerSample), 14);
        assert_eq!(offset_of!(WAVEFORMATEX, cbSize), 16);
        assert_eq!(
            size_of::<WAVEFORMATEXTENSIBLE>(),
            WAVEFORMATEXTENSIBLE_BYTES
        );
        assert_eq!(offset_of!(WAVEFORMATEXTENSIBLE, Samples), 18);
        assert_eq!(offset_of!(WAVEFORMATEXTENSIBLE, dwChannelMask), 20);
        assert_eq!(offset_of!(WAVEFORMATEXTENSIBLE, SubFormat), 24);
        assert_eq!(
            AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32,
            PACKET_DATA_DISCONTINUITY
        );
        assert_eq!(AUDCLNT_BUFFERFLAGS_SILENT.0 as u32, PACKET_SILENT);
        assert_eq!(
            AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32,
            PACKET_TIMESTAMP_ERROR
        );
    }
}
