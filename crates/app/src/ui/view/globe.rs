//! Orbit's planet, a little further turned each time: plain pixels, no window.
//!
//! The picture in the window stays as it is. What covers the planet in it is made here, out of
//! three pictures from the same Blender scene: the planet's surface unrolled into a map, how much
//! light each pixel of the planet gets, and what lies in front of it (haze, the ring, rocks). So
//! light, shadows and rocks stand still while the surface moves under them, and a frame is one
//! look-up, one multiply and one add per pixel.

use image::RgbaImage;

/// Where a frame lies in the picture of the window, in that picture's pixels: left and top. Its
/// size is that of the files.
pub(super) const AT: (f32, f32) = (884., 298.);

static MAP: &[u8] = include_bytes!("../assets/orbit/turn-map.jpg");
static LIGHT: &[u8] = include_bytes!("../assets/orbit/turn-light.jpg");
static GROUND: &[u8] = include_bytes!("../assets/orbit/turn-ground.jpg");

/// The scene's camera as the planet sees it (radius 1, its axis along z): where it stands, and
/// its right, up and back. Printed by the scene.
const EYE: [f32; 3] = [-0.630_653_85, -3.029_959_3, 1.837_258_8];
const RIGHT: [f32; 3] = [0.116_451_38, -0.018_383_15, -0.031_196_743];
const UP: [f32; 3] = [0.035_848_34, 0.043_713_087, 0.108_056_3];
const BACK: [f32; 3] = [-0.005_106_215, -0.112_353_58, 0.047_145_53];
/// The camera's focal length, and the middle of the picture, in pixels.
const FOCAL: f32 = 1928.889;
const MIDDLE: (f32, f32) = (1120., 683.5);

/// What a lit pixel needs for every frame.
struct Spot {
    /// The pixel in the frame.
    at: u32,
    /// The place in the map, and how far past it in 1/256.
    x: u16,
    y: u16,
    part: [u8; 2],
    /// Blue, green, red, nothing; 128 is the map's own brightness.
    light: [u8; 4],
}

pub(super) struct Globe {
    /// Blue, green, red, nothing. One column more than the map is wide: the first one again.
    map: Vec<[u8; 4]>,
    wide: usize,
    /// The frame without the planet's surface, see-through where there is none.
    ground: RgbaImage,
    spots: Vec<Spot>,
}

impl Globe {
    /// Takes about a tenth of a second: not for the thread that draws the window.
    pub fn new() -> image::ImageResult<Globe> {
        let open = |bytes| image::load_from_memory(bytes).map(|i| i.to_rgb8());
        let (map, light, ground) = (open(MAP)?, open(LIGHT)?, open(GROUND)?);
        let (wide, high) = (map.width() as usize, map.height() as usize);
        let map: Vec<[u8; 4]> = map
            .as_raw()
            .chunks_exact(wide * 3)
            .flat_map(|row| row.chunks_exact(3).chain(row.chunks_exact(3).take(1)))
            .map(|p| [p[2], p[1], p[0], 0])
            .collect();

        let mut frame = RgbaImage::new(ground.width(), ground.height());
        let mut spots = Vec::new();
        for (at, (px, (x, y, ground))) in frame
            .pixels_mut()
            .zip(ground.enumerate_pixels())
            .enumerate()
        {
            let [r, g, b] = ground.0;
            // GPUI images are BGRA.
            px.0 = [b, g, r, 0];
            let [r, g, b] = light.get_pixel(x, y).0;
            // Below this it is JPEG noise.
            if r.max(g).max(b) < 3 {
                continue;
            }
            let Some([east, north]) = place(AT.0 + x as f32 + 0.5, AT.1 + y as f32 + 0.5) else {
                continue;
            };
            px.0[3] = 255;
            let u = (east * wide as f32 - 0.5).rem_euclid(wide as f32);
            let v = ((0.5 - north) * high as f32 - 0.5).clamp(0., high as f32 - 1.01);
            spots.push(Spot {
                at: at as u32,
                // `rem_euclid` may round up to `wide` itself.
                x: (u as usize % wide) as u16,
                y: v as u16,
                part: [u, v].map(|v| (v.fract() * 256.) as u8),
                light: [b, g, r, 0],
            });
        }
        Ok(Globe {
            map,
            wide,
            ground: frame,
            spots,
        })
    }

    /// The planet turned `turn` columns of its map to the east, which at its middle is about a
    /// pixel each. Zero is the picture of the window.
    pub fn frame(&self, turn: usize) -> RgbaImage {
        let mut frame = self.ground.clone();
        let (pixels, _) = frame.as_flat_samples_mut().samples.as_chunks_mut::<4>();
        let back = self.wide - turn % self.wide;
        // Gathered a batch at a time and then reckoned in 16 bits, so the compiler makes vectors
        // of the second loop: a third less time than pixel by pixel.
        const BATCH: usize = 256;
        let mut corners = [[[0u8; 4]; BATCH]; 4];
        let mut parts = [[[0u8; 4]; BATCH]; 2];
        let mut light = [[0u8; 4]; BATCH];
        let mut out = [[0u8; 4]; BATCH];
        for spots in self.spots.chunks(BATCH) {
            for (i, spot) in spots.iter().enumerate() {
                let x = (spot.x as usize + back) % self.wide;
                let above = spot.y as usize * (self.wide + 1) + x;
                let below = above + self.wide + 1;
                for (corner, from) in corners.iter_mut().zip([above, above + 1, below, below + 1]) {
                    corner[i] = self.map[from];
                }
                for (part, from) in parts.iter_mut().zip(spot.part) {
                    part[i] = [from; 4];
                }
                light[i] = spot.light;
                out[i] = pixels[spot.at as usize];
            }
            let [a, b, c, d] = corners.each_ref().map(|c| c.as_flattened());
            let [fx, fy] = parts.each_ref().map(|p| p.as_flattened());
            let light = light.as_flattened();
            for (i, out) in out.as_flattened_mut().iter_mut().enumerate() {
                let fy = u16::from(fy[i]);
                // Between the two columns in 1/256, between the two rows in 1/128, then the
                // light on it and what lies in front.
                let surface = high(between(a[i], b[i], fx[i]), (256 - fy) << 7)
                    .wrapping_add(high(between(c[i], d[i], fx[i]), fy << 7));
                let lit = high(surface, u16::from(light[i]) << 8).wrapping_add(32) >> 6;
                *out = lit.wrapping_add(u16::from(*out)).min(255) as u8;
            }
            for (spot, out) in spots.iter().zip(&out) {
                pixels[spot.at as usize] = *out;
            }
        }
        frame
    }
}

/// `part`/256 of the way from `a` to `b`, in 1/256: at most 255 · 256, which fits.
fn between(a: u8, b: u8, part: u8) -> u16 {
    let part = u16::from(part);
    (u16::from(a).wrapping_mul(256 - part)).wrapping_add(u16::from(b).wrapping_mul(part))
}

/// The upper half of the product.
fn high(a: u16, b: u16) -> u16 {
    ((u32::from(a) * u32::from(b)) >> 16) as u16
}

/// The place on the planet at a point of the picture: how far around and how far north, as parts of
/// the map: 0 to 1 and -0.5 (the south pole) to 0.5. `None` beside the planet.
fn place(x: f32, y: f32) -> Option<[f32; 2]> {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (u, v) = ((x - MIDDLE.0) / FOCAL, (MIDDLE.1 - y) / FOCAL);
    let ray: [f32; 3] = std::array::from_fn(|i| u * RIGHT[i] + v * UP[i] - BACK[i]);
    let (aa, ab) = (dot(ray, ray), dot(ray, EYE));
    let (out, root) = (dot(EYE, EYE), ab * ab - aa * (dot(EYE, EYE) - 1.));
    // A pixel and a half beyond the edge still counts: those pixels are half planet.
    if (out - ab * ab / aa).max(0.).sqrt() > 1. + 1.5 / 540. {
        return None;
    }
    let far = (-ab - root.max(0.).sqrt()) / aa;
    let hit: [f32; 3] = std::array::from_fn(|i| EYE[i] + ray[i] * far);
    let north = hit[2] / dot(hit, hit).sqrt();
    use std::f32::consts::PI;
    Some([
        hit[1].atan2(hit[0]) / (2. * PI) + 0.5,
        north.clamp(-1., 1.).asin() / PI,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Standing still it is the picture of the window, or the planet would jump when it starts;
    /// turned it is not, and a whole turn later it is again. Revert to see it fail: swap `UP`
    /// and `RIGHT`, or drop the light.
    #[test]
    fn it_starts_as_the_picture_and_comes_round() {
        let globe = Globe::new().unwrap();
        let picture = image::load_from_memory(crate::ui::icons::Picture::Planet.bytes())
            .unwrap()
            .to_rgb8();
        let off = |frame: &RgbaImage| {
            let (mut sum, mut n) = (0u64, 0u64);
            for (x, y, px) in frame.enumerate_pixels().filter(|(.., p)| p.0[3] == 255) {
                let real = picture.get_pixel(x + AT.0 as u32, y + AT.1 as u32).0;
                sum += (0..3)
                    .map(|c| u64::from(px.0[2 - c].abs_diff(real[c])))
                    .sum::<u64>();
                n += 3;
            }
            assert!(n > 2_000_000, "the planet is missing: {n}");
            sum as f64 / n as f64
        };
        let start = globe.frame(0);
        assert!(off(&start) < 3., "{}", off(&start));
        assert!(off(&globe.frame(globe.wide / 2)) > 2. * off(&start));
        assert!(globe.frame(globe.wide) == start);
    }
}
