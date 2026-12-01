//! JBIG2 compression of black-and-white images (ITU-T T.88): a lossless generic region,
//! arithmetic-coded with the MQ coder and template 0, as PDF's JBIG2Decode expects it
//! (embedded organisation: a page-information segment and one immediate generic region).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
//!
//! ponytail: generic region only, no symbol dictionaries or text regions (what jbig2enc's
//! "-s" mode adds); on scanned text that is roughly 10-30 % smaller than CCITT G4, while
//! symbol coding could gain more but risks substituting look-alike letters.

/// Probability estimation table (T.88 Table E.1): Qe, next index on MPS, on LPS, switch.
const QE: [(u32, u8, u8, bool); 47] = [
    (0x5601, 1, 1, true), (0x3401, 2, 6, false), (0x1801, 3, 9, false), (0x0AC1, 4, 12, false), (0x0521, 5, 29, false),
    (0x0221, 38, 33, false), (0x5601, 7, 6, true), (0x5401, 8, 14, false), (0x4801, 9, 14, false), (0x3801, 10, 14, false),
    (0x3001, 11, 17, false), (0x2401, 12, 18, false), (0x1C01, 13, 20, false), (0x1601, 29, 21, false), (0x5601, 15, 14, true),
    (0x5401, 16, 14, false), (0x5101, 17, 15, false), (0x4801, 18, 16, false), (0x3801, 19, 17, false), (0x3401, 20, 18, false),
    (0x3001, 21, 19, false), (0x2801, 22, 19, false), (0x2401, 23, 20, false), (0x2201, 24, 21, false), (0x1C01, 25, 22, false),
    (0x1801, 26, 23, false), (0x1601, 27, 24, false), (0x1401, 28, 25, false), (0x1201, 29, 26, false), (0x1101, 30, 27, false),
    (0x0AC1, 31, 28, false), (0x09C1, 32, 29, false), (0x08A1, 33, 30, false), (0x0521, 34, 31, false), (0x0441, 35, 32, false),
    (0x02A1, 36, 33, false), (0x0221, 37, 34, false), (0x0141, 38, 35, false), (0x0111, 39, 36, false), (0x0085, 40, 37, false),
    (0x0049, 41, 38, false), (0x0025, 42, 39, false), (0x0015, 43, 40, false), (0x0009, 44, 41, false), (0x0005, 45, 42, false),
    (0x0001, 45, 43, false), (0x5601, 46, 46, false),
];

/// The MQ arithmetic encoder (T.88 Annex E.2).
struct Mq {
    a: u32,
    c: u32,
    ct: u32,
    /// Output; byte 0 is the "byte before the start" the algorithm writes carries into.
    out: Vec<u8>,
    /// Per context: (state index, MPS).
    cx: Vec<(u8, u8)>,
}

impl Mq {
    fn new(contexts: usize) -> Mq {
        Mq { a: 0x8000, c: 0, ct: 12, out: vec![0], cx: vec![(0, 0); contexts] }
    }

    fn byte_out(&mut self) {
        let b = *self.out.last().unwrap();
        if b == 0xFF {
            self.out.push((self.c >> 20) as u8);
            self.c &= 0xFFFFF;
            self.ct = 7;
        } else if self.c < 0x800_0000 {
            self.out.push((self.c >> 19) as u8);
            self.c &= 0x7FFFF;
            self.ct = 8;
        } else {
            *self.out.last_mut().unwrap() = b + 1;
            if b + 1 == 0xFF {
                self.c &= 0x7FF_FFFF;
                self.out.push((self.c >> 20) as u8);
                self.c &= 0xFFFFF;
                self.ct = 7;
            } else {
                self.out.push((self.c >> 19) as u8);
                self.c &= 0x7FFFF;
                self.ct = 8;
            }
        }
    }

    fn renorm(&mut self) {
        loop {
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            if self.ct == 0 {
                self.byte_out();
            }
            if self.a & 0x8000 != 0 {
                break;
            }
        }
    }

    fn encode(&mut self, cx: usize, d: u8) {
        let (i, mps) = self.cx[cx];
        let (qe, nmps, nlps, switch) = QE[i as usize];
        self.a -= qe;
        if d == mps {
            if self.a & 0x8000 == 0 {
                if self.a < qe {
                    self.a = qe;
                } else {
                    self.c += qe;
                }
                self.cx[cx].0 = nmps;
                self.renorm();
            } else {
                self.c += qe;
            }
        } else {
            if self.a < qe {
                self.c += qe;
            } else {
                self.a = qe;
            }
            if switch {
                self.cx[cx].1 = 1 - mps;
            }
            self.cx[cx].0 = nlps;
            self.renorm();
        }
    }

    fn flush(mut self) -> Vec<u8> {
        let temp = self.c + self.a;
        self.c |= 0xFFFF;
        if self.c >= temp {
            self.c -= 0x8000;
        }
        self.c <<= self.ct;
        self.byte_out();
        self.c <<= self.ct;
        self.byte_out();
        if *self.out.last().unwrap() != 0xFF {
            self.out.push(0xFF);
        }
        self.out.push(0xAC);
        self.out.remove(0);
        self.out
    }
}

/// Segment header: number, type, page 1, no referred-to segments.
fn segment(out: &mut Vec<u8>, number: u32, kind: u8, data: &[u8]) {
    out.extend(number.to_be_bytes());
    out.push(kind);
    out.push(0);
    out.push(1);
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
}

/// Encodes a w × h image (`black[y * w + x]`) as PDF JBIG2Decode data.
pub fn encode_generic(black: &[bool], w: u32, h: u32) -> Vec<u8> {
    let (wi, hi) = (w as i64, h as i64);
    let px = |x: i64, y: i64| -> u32 { (x >= 0 && y >= 0 && x < wi && y < hi && black[(y * wi + x) as usize]) as u32 };
    let mut mq = Mq::new(1 << 16);
    for y in 0..hi {
        for x in 0..wi {
            // Template 0 with the nominal adaptive pixels (3,-1) (-3,-1) (2,-2) (-2,-2).
            let cx = px(x - 1, y)
                | px(x - 2, y) << 1
                | px(x - 3, y) << 2
                | px(x - 4, y) << 3
                | px(x + 3, y - 1) << 4
                | px(x + 2, y - 1) << 5
                | px(x + 1, y - 1) << 6
                | px(x, y - 1) << 7
                | px(x - 1, y - 1) << 8
                | px(x - 2, y - 1) << 9
                | px(x - 3, y - 1) << 10
                | px(x + 2, y - 2) << 11
                | px(x + 1, y - 2) << 12
                | px(x, y - 2) << 13
                | px(x - 1, y - 2) << 14
                | px(x - 2, y - 2) << 15;
            mq.encode(cx as usize, px(x, y) as u8);
        }
    }
    let coded = mq.flush();
    let mut out = Vec::new();
    // Page information: size, unknown resolution, default pixel white, no striping.
    let mut page = Vec::new();
    page.extend(w.to_be_bytes());
    page.extend(h.to_be_bytes());
    page.extend([0u8; 8]);
    page.push(0);
    page.extend([0u8; 2]);
    segment(&mut out, 0, 48, &page);
    // Immediate lossless generic region: region info, flags (arithmetic, template 0, no
    // typical prediction), the four adaptive pixels, then the coded data.
    let mut region = Vec::new();
    region.extend(w.to_be_bytes());
    region.extend(h.to_be_bytes());
    region.extend([0u8; 8]);
    region.push(0);
    region.push(0);
    region.extend([3i8, -1, -3, -1, 2, -2, -2, -2].map(|v| v as u8));
    region.extend(coded);
    segment(&mut out, 1, 38, &region);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(data: &[u8]) -> (u32, u32, Vec<bool>) {
        let page = hayro_jbig2::Page::new_embedded(data, None, &hayro_jbig2::DecodeSettings { strict: true }).unwrap();
        struct Bits(Vec<bool>);
        impl hayro_jbig2::Decoder for Bits {
            fn push_pixel(&mut self, black: bool) {
                self.0.push(black);
            }
            fn push_pixel_chunk(&mut self, black: bool, n: u32) {
                self.0.extend(std::iter::repeat_n(black, n as usize * 8));
            }
            fn next_line(&mut self) {}
        }
        let mut b = Bits(Vec::new());
        page.decode(&mut b).unwrap();
        (page.width(), page.height(), b.0)
    }

    #[test]
    fn round_trips_through_an_independent_decoder() {
        // Text-like bars, a diagonal, noise, and a width that is not a multiple of 8.
        let (w, h) = (203u32, 120u32);
        let mut seed = 7u32;
        let img: Vec<bool> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                ((y / 6) % 3 == 0 && (x / 5) % 4 != 0) || x == y || (seed >> 16) % 97 == 0
            })
            .collect();
        let data = encode_generic(&img, w, h);
        let (dw, dh, back) = decode(&data);
        assert_eq!((dw, dh), (w, h));
        assert_eq!(&back[..img.len()], &img[..], "lossless");
        // All white and all black compress to almost nothing.
        assert!(encode_generic(&vec![false; 1000 * 1000], 1000, 1000).len() < 200);
        let black = encode_generic(&vec![true; 64 * 64], 64, 64);
        assert!(decode(&black).2.iter().take(64 * 64).all(|b| *b));
    }
}
