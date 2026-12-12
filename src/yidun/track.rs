//! 拟人滑块轨迹 + 易盾 check data 打包。
//!
//! 移植 `reverse/captcha/src/track/human.py`（分段 overshoot + 回拉 + min-jerk）
//! 与 `types/slider/flow.py` 的 `build_atoms` / `_smooth_y` / `pack_data`。

use rand::seq::SliceRandom;
use rand::Rng;

use super::crypto::{aes_encrypt, make_cb, sample, xor_encode};
use super::feat;

#[derive(Clone, Copy, Debug)]
pub struct Atom {
    pub x: i32,
    pub y: i32,
    pub t: i32,
}

fn min_jerk(u: f64) -> f64 {
    10.0 * u.powi(3) - 15.0 * u.powi(4) + 6.0 * u.powi(5)
}

/// 分段拟人轨迹；只实现滑块用到的 `pullback="end"` + `std` 采样。
fn human_track(dist: f64, primary: (f64, f64), duration: i32) -> Vec<(f64, f64, i32)> {
    let mut rng = rand::thread_rng();
    let base_dt: i32 = 16;
    let (mut lo, mut hi) = primary;
    if hi <= 1.0 {
        lo = 1.02;
        hi = 1.07;
    }

    let x1 = dist;
    let mut segs: Vec<(f64, f64, f64)> = Vec::new();
    let first_to = dist * rng.gen_range(lo..hi);
    segs.push((0.0, first_to, rng.gen_range(0.55..0.75)));
    let remain = x1 - first_to;
    if remain.abs() > 1.0 {
        let n = if rng.gen_bool(0.75) { 1 } else { 2 };
        let mut cur = first_to;
        for k in 0..n {
            let nxt = if k == n - 1 {
                x1
            } else {
                cur + remain * rng.gen_range(0.5..0.9)
            };
            segs.push((cur, nxt, rng.gen_range(0.12..0.22)));
            cur = nxt;
        }
    }
    let wsum: f64 = segs.iter().map(|s| s.2).sum::<f64>().max(1.0);

    let mut pts: Vec<(f64, f64, i32)> = Vec::new();
    let mut t = rng.gen_range(30..=60);
    let dt = |rng: &mut rand::rngs::ThreadRng| -> i32 {
        let jitter = *[-2, -1, 0, 0, 0, 1, 2].choose(rng).unwrap();
        let mut d = base_dt + jitter;
        if rng.gen_bool(0.03) {
            d += rng.gen_range(30..=120);
        }
        d.max(4)
    };

    for (si, &(frm, to, w)) in segs.iter().enumerate() {
        let seg_ms = ((duration as f64 * w / wsum) as i32).max(base_dt * 3);
        let steps = (seg_ms / base_dt).max(3);
        let start = if si == 0 { 0 } else { 1 };
        for i in start..=steps {
            let u = i as f64 / steps as f64;
            let mut x = frm + (to - frm) * min_jerk(u);
            if i > 0 && i < steps && rng.gen_bool(0.03) {
                x -= rng.gen_range(1.0..3.0);
            }
            if i != 0 || si != 0 {
                t += dt(&mut rng);
            }
            pts.push((x, 0.0, t));
        }
    }

    let last_x = pts.last().unwrap().0;
    if (last_x - x1).abs() > 1.0 {
        let frm = last_x;
        let steps = ((frm - x1).abs() as i32).max(3);
        for j in 1..=steps {
            t += dt(&mut rng) + *[0, 0, 0, 8, 18].choose(&mut rng).unwrap();
            let x = frm + (x1 - frm) * (j as f64 / steps as f64);
            pts.push((x, 0.0, t));
        }
        let last = pts.len() - 1;
        pts[last] = (x1, 0.0, t);
    }
    pts
}

/// y 轴平滑 wander：负穹顶 + 低频正弦，末端回正。
fn smooth_y(n: usize) -> Vec<f64> {
    let mut rng = rand::thread_rng();
    let depth = rng.gen_range(10.0..18.0);
    let power = rng.gen_range(0.8..1.4);
    let f1 = rng.gen_range(2.0..4.0);
    let f2 = rng.gen_range(5.0..9.0);
    let ph1 = rng.gen_range(0.0..std::f64::consts::TAU);
    let ph2 = rng.gen_range(0.0..std::f64::consts::TAU);
    let a1 = rng.gen_range(1.5..3.0);
    let a2 = rng.gen_range(0.8..2.0);
    let mut ys = Vec::with_capacity(n);
    let denom = if n <= 1 { 1.0 } else { (n - 1) as f64 };
    for i in 0..n {
        let u = i as f64 / denom;
        let mut v = -depth * (std::f64::consts::PI * u).sin().powf(power);
        v += a1 * (f1 * u * std::f64::consts::PI + ph1).sin()
            + a2 * (f2 * u * std::f64::consts::PI + ph2).sin();
        if u > 0.85 {
            v = v * 0.25 + rng.gen_range(1.0..4.0) * 0.75;
        }
        ys.push((v + rng.gen_range(-0.6..0.6)).clamp(-22.0, 6.0));
    }
    ys
}

/// 生成 atomTraceData 等价点列，去掉前导 dragX<=3 的点。
pub fn build_atoms(dis: i32, width: i32) -> Vec<Atom> {
    let _ = width;
    let distance = (dis as f64).max(1.0);
    let hi = (292.0 / distance).min(1.62);
    let lo = (hi * 0.82).min(1.18);
    let duration = rand::thread_rng().gen_range(850..=1250);
    let pts = human_track(distance, (lo, hi), duration);
    let ys = smooth_y(pts.len());
    let mut atoms: Vec<Atom> = pts
        .iter()
        .enumerate()
        .map(|(i, &(x, _y, t))| Atom {
            x: x.clamp(0.0, 298.0).round() as i32,
            y: ys[i].round() as i32,
            t,
        })
        .collect();
    let start = atoms.iter().position(|a| a.x > 3).unwrap_or(0);
    atoms.drain(..start);
    atoms
}

fn clean_float(value: f64) -> String {
    let text = format!("{:.6}", value);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// 打包 check 的 `data` 与 `cb` 参数值。
/// 返回 (紧凑 JSON 字符串, cb)。
pub fn pack_data(token: &str, dis: i32, width: i32, atoms: &[Atom]) -> (String, String) {
    let trace: Vec<String> = atoms
        .iter()
        .map(|a| format!("{},{},{},1", a.x, a.y, a.t))
        .collect();
    let enc: Vec<String> = trace.iter().map(|item| xor_encode(token, item)).collect();
    let percent = clean_float(dis as f64 / width as f64 * 100.0);
    let triples: Vec<(f64, f64, f64)> = atoms
        .iter()
        .map(|a| (a.x as f64, a.y as f64, a.t as f64))
        .collect();
    let features = feat::extract_f(&triples);
    let f_str = features
        .iter()
        .map(|v| format!("{}", v))
        .collect::<Vec<_>>()
        .join(",");

    let d = aes_encrypt(&sample(&enc, 50).join(":"), None);
    let p = aes_encrypt(&xor_encode(token, &percent), None);
    let f = aes_encrypt(&xor_encode(token, &f_str), None);
    let ext = aes_encrypt(&xor_encode(token, &format!("1,{}", atoms.len())), None);

    #[derive(serde::Serialize)]
    struct CheckData<'a> {
        d: &'a str,
        m: &'a str,
        p: &'a str,
        f: &'a str,
        ext: &'a str,
    }
    let data = serde_json::to_string(&CheckData {
        d: &d,
        m: "",
        p: &p,
        f: &f,
        ext: &ext,
    })
    .expect("serialize check data");
    (data, make_cb())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoms_look_human_and_reach_target() {
        let atoms = build_atoms(160, 320);
        assert!(atoms.len() > 20);
        assert!(atoms.iter().all(|a| a.x >= 0 && a.x <= 298));
        assert!(atoms.iter().all(|a| a.y >= -22 && a.y <= 6));
        let last = atoms.last().unwrap();
        assert!((last.x - 160).abs() <= 2, "last x = {}", last.x);
        // 时间单调递增
        assert!(atoms.windows(2).all(|w| w[1].t > w[0].t));
    }

    #[test]
    fn pack_data_has_five_fields() {
        let atoms = build_atoms(100, 320);
        let (data, cb) = pack_data("token123", 100, 320, &atoms);
        assert!(!cb.is_empty());
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        for key in ["d", "m", "p", "f", "ext"] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
        assert_eq!(v["m"], "");
    }
}
