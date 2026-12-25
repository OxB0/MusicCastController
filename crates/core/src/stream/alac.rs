use super::FRAMES_PER_PACKET;
use crate::audio::Frame;

/// Wrap samples in an ALAC frame using the codec's "uncompressed" form.
///
/// It is bit-exact, costs almost no CPU, and still fits one network packet.
pub fn encode(frames: &[Frame; FRAMES_PER_PACKET]) -> Vec<u8> {
    let mut bits = BitWriter::with_capacity(FRAMES_PER_PACKET * 4 + 8);
    bits.put(1, 3); // element: channel pair
    bits.put(0, 4); // element instance
    bits.put(0, 12); // reserved
    bits.put(0, 1); // full-length frame, no explicit size
    bits.put(0, 2); // no extra low bytes
    bits.put(1, 1); // uncompressed
    for frame in frames {
        for sample in frame {
            bits.put(to_i16(*sample) as u16 as u32, 16);
        }
    }
    bits.put(7, 3); // element: end
    bits.finish()
}

/// Plain big-endian samples, the "L16" network format.
pub fn pcm_be(frames: &[Frame]) -> Vec<u8> {
    frames.iter().flatten().flat_map(|s| to_i16(*s).to_be_bytes()).collect()
}

fn to_i16(sample: f32) -> i16 {
    (sample * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

struct BitWriter {
    bytes: Vec<u8>,
    pending: u64,
    count: u32,
}

impl BitWriter {
    fn with_capacity(n: usize) -> Self {
        Self { bytes: Vec::with_capacity(n), pending: 0, count: 0 }
    }

    fn put(&mut self, value: u32, width: u32) {
        self.pending = (self.pending << width) | value as u64;
        self.count += width;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.pending >> self.count) as u8);
        }
        self.pending &= (1 << self.count) - 1;
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push((self.pending << (8 - self.count)) as u8);
        }
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_bit_exact() {
        let mut frames = [[0f32; 2]; FRAMES_PER_PACKET];
        frames[0] = [1.0, -1.0];
        let data = encode(&frames);
        assert_eq!(data.len(), (23 + FRAMES_PER_PACKET * 32 + 3usize).div_ceil(8));
        let bit = |i: usize| (data[i / 8] >> (7 - i % 8)) & 1;
        let word = |start: usize| (0..16).fold(0u16, |acc, i| (acc << 1) | bit(start + i) as u16);
        assert_eq!(data[0], 0b0010_0000);
        assert_eq!(bit(22), 1);
        assert_eq!(word(23) as i16, 32767);
        assert_eq!(word(39) as i16, -32767);
        assert_eq!(word(55), 0);
    }

    #[test]
    fn loud_input_clips_instead_of_wrapping() {
        assert_eq!(to_i16(2.0), 32767);
        assert_eq!(to_i16(-2.0), -32768);
    }
}
