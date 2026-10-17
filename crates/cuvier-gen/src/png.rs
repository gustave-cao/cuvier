//! Tiny deterministic PNG thumbnail (`thumbnails/preview.png`) rasterised from a
//! [`Drawing`].
//!
//! Conception (français) : pas de dépendance supplémentaire. Les formes du dessin sont
//! remplies selon la règle pair-impair (un écrou vu de dessus devient un anneau), par
//! échantillonnage au centre des pixels avec 4×4 sous-échantillons, en niveaux de gris
//! 8 bits. Le flux zlib utilise des blocs « stockés » (sans compression : l'archive zip
//! du paquet compresse déjà) ; CRC-32 et Adler-32 sont calculés ici.

use crate::svg::{Drawing, Shape};

/// Default thumbnail size (pixels).
pub const THUMBNAIL_SIZE: u32 = 256;

const SUB: u32 = 4;

fn inside_polygon(x: f64, y: f64, p: &[(f64, f64)]) -> bool {
    let mut inside = false;
    let n = p.len();
    for i in 0..n {
        let (x0, y0) = p[i];
        let (x1, y1) = p[(i + 1) % n];
        if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
            inside = !inside;
        }
    }
    inside
}

fn covered(d: &Drawing, x: f64, y: f64) -> bool {
    d.shapes
        .iter()
        .filter(|s| match s {
            Shape::Polygon(p) => inside_polygon(x, y, p),
            Shape::Circle { cx, cy, r } => (x - cx).powi(2) + (y - cy).powi(2) < r * r,
        })
        .count()
        % 2
        == 1
}

/// Rasterises `d` into an 8-bit grayscale image of `size × size` pixels (dark part on a
/// white background, uniform scale, centred).
pub fn rasterise(d: &Drawing, size: u32) -> Vec<u8> {
    let size = size.max(1);
    let mut b: Option<(f64, f64, f64, f64)> = None;
    for s in &d.shapes {
        let pts: Vec<(f64, f64)> = match s {
            Shape::Polygon(p) => p.clone(),
            Shape::Circle { cx, cy, r } => vec![(cx - r, cy - r), (cx + r, cy + r)],
        };
        for (x, y) in pts {
            b = Some(match b {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        }
    }
    let (x0, y0, x1, y1) = b.unwrap_or((0.0, 0.0, 1.0, 1.0));
    let extent = (x1 - x0).max(y1 - y0).max(1e-9) * 1.1;
    let scale = extent / f64::from(size);
    let (cx, cy) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
    let mut img = vec![255u8; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0u32;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let u = f64::from(px) + (f64::from(sx) + 0.5) / f64::from(SUB);
                    let v = f64::from(py) + (f64::from(sy) + 0.5) / f64::from(SUB);
                    let x = cx + (u - 0.5 * f64::from(size)) * scale;
                    let y = cy - (v - 0.5 * f64::from(size)) * scale;
                    if covered(d, x, y) {
                        hits += 1;
                    }
                }
            }
            // 255 (white) → 70 (dark grey) with coverage.
            let shade = 255 - (185 * hits / (SUB * SUB));
            img[(py * size + px) as usize] = shade as u8;
        }
    }
    img
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = table[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(kind);
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// Encodes an 8-bit grayscale image as PNG.
pub fn encode_gray(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(((width + 1) * height) as usize);
    for row in pixels.chunks(width.max(1) as usize).take(height as usize) {
        raw.push(0); // filter: none
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Thumbnail PNG of a drawing.
pub fn thumbnail(d: &Drawing) -> Vec<u8> {
    encode_gray(
        THUMBNAIL_SIZE,
        THUMBNAIL_SIZE,
        &rasterise(d, THUMBNAIL_SIZE),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn ring_has_a_hole() {
        let d = Drawing {
            title: String::new(),
            shapes: vec![
                Shape::Circle {
                    cx: 0.0,
                    cy: 0.0,
                    r: 10.0,
                },
                Shape::Circle {
                    cx: 0.0,
                    cy: 0.0,
                    r: 5.0,
                },
            ],
        };
        let img = rasterise(&d, 64);
        assert_eq!(img[32 * 64 + 32], 255, "centre is a hole");
        assert!(img[32 * 64 + 32 + 20] < 100, "ring is dark");
        let png = encode_gray(64, 64, &img);
        assert_eq!(&png[1..4], b"PNG");
        assert!(png.ends_with(&[0xAE, 0x42, 0x60, 0x82]));
    }
}
