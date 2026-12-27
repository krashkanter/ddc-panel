//! The app icon, drawn in code so the tray, the window and the exe share one source.
//! `build.rs` includes this file to embed the icon in the Windows exe.
//! Each target uses only some of it.
#![allow(dead_code)]

const AZURE: [u8; 3] = [0x00, 0x7F, 0xFF];
const SAMPLES: u32 = 4;

fn rounded(x: f32, y: f32, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32) -> bool {
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    x >= x0 && x <= x1 && y >= y0 && y <= y1 && (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

/// Monochrome monitor outline for the macOS menu bar, black on transparent, on an 18-unit
/// grid. macOS uses it as a template and picks the colour to match the other icons.
pub fn template(size: u32) -> Vec<u8> {
    let scale = size as f32 / 18.;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0u32;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / scale;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / scale;
                    let screen = rounded(x, y, (1.5, 2.5, 16.5, 13.), 2.5) && !rounded(x, y, (3., 4., 15., 11.5), 1.);
                    let stand = (8. ..10.).contains(&x) && (13. ..15.).contains(&y);
                    let base = rounded(x, y, (5.5, 14.5, 12.5, 16.), 0.75);
                    hits += u32::from(screen || stand || base);
                }
            }
            out[((py * size + px) * 4 + 3) as usize] = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
        }
    }
    out
}

/// Azure rounded square with a white monitor outline, as RGBA pixels at `size` x `size`.
/// Shapes are laid out on a 32-unit grid and supersampled.
pub fn rgba(size: u32) -> Vec<u8> {
    let scale = size as f32 / 32.;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let (mut bg, mut fg) = (0u32, 0u32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / scale;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / scale;
                    if !rounded(x, y, (0., 0., 32., 32.), 8.) {
                        continue;
                    }
                    bg += 1;
                    let screen = rounded(x, y, (6., 7., 26., 21.), 2.5) && !rounded(x, y, (8.5, 9.5, 23.5, 18.5), 1.);
                    let stand = (14.5..17.5).contains(&x) && (21. ..24.).contains(&y);
                    let base = rounded(x, y, (10.5, 23.5, 21.5, 25.5), 1.);
                    if screen || stand || base {
                        fg += 1;
                    }
                }
            }
            let i = ((py * size + px) * 4) as usize;
            let t = fg as f32 / bg.max(1) as f32;
            for c in 0..3 {
                out[i + c] = (AZURE[c] as f32 * (1. - t) + 255. * t).round() as u8;
            }
            out[i + 3] = (bg * 255 / (SAMPLES * SAMPLES)) as u8;
        }
    }
    out
}
