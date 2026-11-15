//! Blurred previews ("BlurHash"): for each image, Jellyfin provides a string of about
//! thirty characters describing its broad areas of colour. We decode it into a very small
//! image (a few dozen pixels), which the GPU stretches while smoothing it: a poster's
//! slot is never empty while it downloads.
//!
//! Format : <https://github.com/woltapp/blurhash/blob/master/Algorithm.md>.

use gpui::RenderImage;

const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

/// Integer written in base 83.
fn base83(s: &[u8]) -> Option<u32> {
    s.iter().try_fold(0u32, |acc, c| Some(acc * 83 + ALPHABET.iter().position(|a| a == c)? as u32))
}

fn srgb_to_linear(v: u32) -> f32 {
    let c = v as f32 / 255.;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(v: f32) -> u8 {
    let c = v.clamp(0., 1.);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 };
    (s * 255. + 0.5) as u8
}

/// Decodes `hash` into an image of `w` × `h` pixels (opaque BGRA), or `None` if it is invalid.
pub fn decode(hash: &str, w: u32, h: u32) -> Option<RenderImage> {
    let img = image::RgbaImage::from_raw(w, h, pixels(hash, w, h)?)?;
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]))
}

/// Colours (R, G, B) of the image's top-left and bottom-right corners: enough to
/// tint a page's background from its poster.
pub fn corners(hash: &str) -> Option<([u8; 3], [u8; 3])> {
    let px = pixels(hash, 3, 3)?;
    let rgb = |i: usize| [px[i * 4 + 2], px[i * 4 + 1], px[i * 4]];
    Some((rgb(0), rgb(8)))
}

/// The `w` × `h` decoded pixels, in BGRA.
fn pixels(hash: &str, w: u32, h: u32) -> Option<Vec<u8>> {
    let s = hash.as_bytes();
    let size = base83(s.get(..1)?)?;
    let (nx, ny) = ((size % 9 + 1) as usize, (size / 9 + 1) as usize);
    if s.len() != 4 + 2 * nx * ny || w == 0 || h == 0 {
        return None;
    }
    let max = (base83(&s[1..2])? + 1) as f32 / 166.;
    // DC component (average colour), then the detail components
    let dc = base83(&s[2..6])?;
    let mut colors = vec![[srgb_to_linear(dc >> 16), srgb_to_linear((dc >> 8) & 255), srgb_to_linear(dc & 255)]];
    for i in 1..nx * ny {
        let v = base83(&s[4 + i * 2..6 + i * 2])?;
        let ac = |q: u32| {
            let x = (q as f32 - 9.) / 9.;
            x * x.abs() * max
        };
        colors.push([ac(v / 361), ac(v / 19 % 19), ac(v % 19)]);
    }
    let cosines = |n: usize, len: u32| -> Vec<f32> {
        (0..len as usize * n)
            .map(|k| (std::f32::consts::PI * (k / n) as f32 * (k % n) as f32 / len as f32).cos())
            .collect()
    };
    let (cos_x, cos_y) = (cosines(nx, w), cosines(ny, h));
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let mut px = [0f32; 3];
            for j in 0..ny {
                for i in 0..nx {
                    let basis = cos_x[x * nx + i] * cos_y[y * ny + j];
                    let c = colors[i + j * nx];
                    px[0] += c[0] * basis;
                    px[1] += c[1] * basis;
                    px[2] += c[2] * basis;
                }
            }
            bgra.extend_from_slice(&[linear_to_srgb(px[2]), linear_to_srgb(px[1]), linear_to_srgb(px[0]), 255]);
        }
    }
    Some(bgra)
}
