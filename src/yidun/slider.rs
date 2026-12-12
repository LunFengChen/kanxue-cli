//! 滑块缺口检测：纯 Rust 模板匹配（等价于 OpenCV 的 Canny + TM_CCOEFF_NORMED）。
//!
//! 背景图里有一个与拼图块同形状的缺口；把 front 的 alpha bbox 裁出来做模板，
//! 在 bg 的灰度/边缘图上做归一化相关，取最优位置的左边缘 x 即 gap_x。

use anyhow::{bail, Context, Result};
use image::{RgbImage, RgbaImage};

#[allow(dead_code)]
pub struct Gap {
    /// 缺口形状左边缘在背景图中的 x。
    pub x: i32,
    /// 拼图块形状在 front sprite 内的左边缘。
    pub px0: i32,
    /// 边缘模板的归一化相关分数。
    pub score: f64,
    /// 匹配位置 y（仅调试）。
    pub y: i32,
}

struct Gray {
    w: usize,
    h: usize,
    buf: Vec<u8>,
}

pub fn detect(bg_bytes: &[u8], front_bytes: &[u8]) -> Result<Gap> {
    let bg = image::load_from_memory(bg_bytes)
        .context("decode bg image")?
        .to_rgb8();
    let front = image::load_from_memory(front_bytes)
        .context("decode front image")?
        .to_rgba8();

    let (x0, y0, tw, th) = alpha_bbox(&front)?;
    let piece = crop_rgb(&front, x0, y0, tw, th);
    let bg_gray = to_gray(&bg);
    let piece_gray = to_gray(&piece);

    let bg_edge = edges(&bg_gray);
    let piece_edge = edges(&piece_gray);
    let (ex, ey, escore) = match_template(&bg_edge, bg_gray.w, bg_gray.h, &piece_edge, tw, th);
    let (gx, gy, gscore) =
        match_template(&bg_gray.buf, bg_gray.w, bg_gray.h, &piece_gray.buf, tw, th);

    let (bx, by, score) = if escore >= 0.2 {
        (ex, ey, escore)
    } else {
        (gx, gy, gscore)
    };
    Ok(Gap {
        x: bx as i32,
        y: by as i32,
        px0: x0 as i32,
        score,
    })
}

fn alpha_bbox(img: &RgbaImage) -> Result<(usize, usize, usize, usize)> {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[3] > 10 {
                x0 = x0.min(x as usize);
                y0 = y0.min(y as usize);
                x1 = x1.max(x as usize);
                y1 = y1.max(y as usize);
            }
        }
    }
    if x0 == usize::MAX {
        bail!("front sprite has empty alpha");
    }
    Ok((x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

fn crop_rgb(img: &RgbaImage, x0: usize, y0: usize, w: usize, h: usize) -> RgbImage {
    let mut out = RgbImage::new(w as u32, h as u32);
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel((x0 + x) as u32, (y0 + y) as u32);
            out.put_pixel(x as u32, y as u32, image::Rgb([p[0], p[1], p[2]]));
        }
    }
    out
}

fn to_gray(img: &RgbImage) -> Gray {
    let (w, h) = img.dimensions();
    let mut buf = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(x, y);
            let v = 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
            buf.push(v.round().clamp(0.0, 255.0) as u8);
        }
    }
    Gray {
        w: w as usize,
        h: h as usize,
        buf,
    }
}

fn at(g: &Gray, x: isize, y: isize) -> i32 {
    let xx = x.clamp(0, g.w as isize - 1) as usize;
    let yy = y.clamp(0, g.h as isize - 1) as usize;
    g.buf[yy * g.w + xx] as i32
}

/// Sobel（3x3，复制边界）+ 方向 NMS + 阈值 255，对齐 cv2.Canny(gray,255,255)。
fn edges(g: &Gray) -> Vec<u8> {
    let mut mag = vec![0i32; g.w * g.h];
    let mut dxs = vec![0i32; g.w * g.h];
    let mut dys = vec![0i32; g.w * g.h];
    for y in 0..g.h as isize {
        for x in 0..g.w as isize {
            let dx = -at(g, x - 1, y - 1) + at(g, x + 1, y - 1) - 2 * at(g, x - 1, y)
                + 2 * at(g, x + 1, y)
                - at(g, x - 1, y + 1)
                + at(g, x + 1, y + 1);
            let dy = -at(g, x - 1, y - 1) - 2 * at(g, x, y - 1) - at(g, x + 1, y - 1)
                + at(g, x - 1, y + 1)
                + 2 * at(g, x, y + 1)
                + at(g, x + 1, y + 1);
            let i = y as usize * g.w + x as usize;
            dxs[i] = dx;
            dys[i] = dy;
            mag[i] = dx.abs() + dy.abs();
        }
    }
    let mut out = vec![0u8; g.w * g.h];
    const TG22: f64 = 0.414_213_562_373_095_05;
    for y in 1..g.h as isize - 1 {
        for x in 1..g.w as isize - 1 {
            let i = y as usize * g.w + x as usize;
            let m = mag[i];
            if m < 255 {
                continue;
            }
            let adx = dxs[i].abs() as f64;
            let ady = dys[i].abs() as f64;
            let keep = if ady <= TG22 * adx {
                m >= mag[i - 1] && m > mag[i + 1]
            } else if adx <= TG22 * ady {
                m >= mag[i - g.w] && m > mag[i + g.w]
            } else if (dxs[i] > 0) == (dys[i] > 0) {
                m >= mag[i - g.w - 1] && m > mag[i + g.w + 1]
            } else {
                m >= mag[i - g.w + 1] && m > mag[i + g.w - 1]
            };
            if keep {
                out[i] = 255;
            }
        }
    }
    out
}

/// TM_CCOEFF_NORMED；返回 (x, y, score)。
fn match_template(
    hay: &[u8],
    hw: usize,
    hh: usize,
    tpl: &[u8],
    tw: usize,
    th: usize,
) -> (usize, usize, f64) {
    assert_eq!(hw * hh, hay.len());
    assert_eq!(tw * th, tpl.len());
    let n = (tw * th) as f64;
    let mut sum_t = 0f64;
    let mut sum_t2 = 0f64;
    for &v in tpl {
        let x = v as f64;
        sum_t += x;
        sum_t2 += x * x;
    }
    let var_t = sum_t2 - sum_t * sum_t / n;

    // 积分图：sum 与 sum²。
    let iw = hw + 1;
    let mut ii = vec![0u64; iw * (hh + 1)];
    let mut ii2 = vec![0u64; iw * (hh + 1)];
    for y in 0..hh {
        let mut row = 0u64;
        let mut row2 = 0u64;
        for x in 0..hw {
            let v = hay[y * hw + x] as u64;
            row += v;
            row2 += v * v;
            ii[(y + 1) * iw + x + 1] = ii[y * iw + x + 1] + row;
            ii2[(y + 1) * iw + x + 1] = ii2[y * iw + x + 1] + row2;
        }
    }
    let rect = |t: &[u64], x: usize, y: usize| -> u64 {
        t[(y + th) * iw + x + tw] + t[y * iw + x] - t[y * iw + x + tw] - t[(y + th) * iw + x]
    };

    let mut best = (0usize, 0usize, f64::NEG_INFINITY);
    for y in 0..=(hh - th) {
        for x in 0..=(hw - tw) {
            let sum_i = rect(&ii, x, y) as f64;
            let sum_i2 = rect(&ii2, x, y) as f64;
            let var_i = sum_i2 - sum_i * sum_i / n;
            if var_t <= 0.0 || var_i <= 0.0 {
                continue;
            }
            let mut cross = 0f64;
            for ty in 0..th {
                let hrow = (y + ty) * hw + x;
                let trow = ty * tw;
                for tx in 0..tw {
                    let t = tpl[trow + tx];
                    if t != 0 {
                        cross += t as f64 * hay[hrow + tx] as f64;
                    }
                }
            }
            let num = cross - sum_t * sum_i / n;
            let score = num / (var_t * var_i).sqrt();
            if score > best.2 {
                best = (x, y, score);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_matching_finds_known_offset() {
        // 32x16 灰度图，在 x=9,y=4 处放一个 4x3 的亮块。
        let mut hay = vec![0u8; 32 * 16];
        for y in 4..7 {
            for x in 9..13 {
                hay[y * 32 + x] = if x < 11 { 200 } else { 100 };
            }
        }
        let tpl = vec![200u8, 200, 100, 100, 200, 200, 100, 100, 200, 200, 100, 100];
        let (x, y, score) = match_template(&hay, 32, 16, &tpl, 4, 3);
        assert_eq!((x, y), (9, 4));
        assert!(score > 0.99);
    }

    #[test]
    #[ignore = "需要 /tmp/yidun_samples 下的真实样本"]
    fn detector_on_saved_samples() {
        for i in 0..5 {
            let Ok(bg) = std::fs::read(format!("/tmp/yidun_samples/bg_{i}.bin")) else {
                continue;
            };
            let fr = std::fs::read(format!("/tmp/yidun_samples/fr_{i}.bin")).unwrap();
            let g = detect(&bg, &fr).unwrap();
            eprintln!(
                "sample {i}: gap_x={} px0={} y={} score={:.4}",
                g.x, g.px0, g.y, g.score
            );
        }
    }
}
