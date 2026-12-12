//! 易盾滑块 check `f` 字段：47 维行为特征向量。
//!
//! 移植 `reverse/captcha/src/platforms/yidun/types/slider/feat.py`（JS 模块
//! 0x38 的等价实现）：速度/加速度六个数组各取 7 个统计量 + 5 个头部特征。

fn mean(arr: &[f64]) -> f64 {
    arr.iter().sum::<f64>() / arr.len() as f64
}

fn std(arr: &[f64]) -> f64 {
    let m = mean(arr);
    (arr.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / arr.len() as f64).sqrt()
}

fn uniq_count(arr: &[f64]) -> usize {
    let mut seen: Vec<f64> = Vec::new();
    for &v in arr {
        if !seen.contains(&v) {
            seen.push(v);
        }
    }
    seen.len()
}

/// JS `parseFloat(x.toFixed(4))`。
fn r4(x: f64) -> f64 {
    format!("{:.4}", x).parse().unwrap_or(x)
}

/// JS `_0x2989d7`：排序后线性插值百分位。
fn pct(arr: &[f64], p: f64) -> f64 {
    if arr.is_empty() {
        return 0.0;
    }
    let mut s = arr.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if p <= 0.0 {
        return s[0];
    }
    if p >= 100.0 {
        return s[s.len() - 1];
    }
    let pos = (s.len() - 1) as f64 * (p / 100.0);
    let idx = pos.floor() as usize;
    let lo = s[idx];
    let hi = if idx + 1 < s.len() {
        s[idx + 1]
    } else {
        s[idx]
    };
    lo + (hi - lo) * (pos - idx as f64)
}

/// JS `_0x5bf768`：dB/dA = (b[i+1]-b[i])/(a[i+1]-a[i])。
fn vel(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for i in 0..a.len().saturating_sub(1) {
        let da = a[i + 1] - a[i];
        if da == 0.0 {
            continue;
        }
        out.push((b[i + 1] - b[i]) / da);
    }
    out
}

fn block(arr: &[f64]) -> Vec<f64> {
    if arr.is_empty() {
        return vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    }
    let min = arr.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = arr.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    vec![
        r4(min),
        r4(max),
        r4(mean(arr)),
        r4(std(arr)),
        uniq_count(arr) as f64,
        r4(pct(arr, 25.0)),
        r4(pct(arr, 75.0)),
    ]
}

/// `triples = [(dragX, dragY, t_ms), ...]` → 47 个特征值；元素数 <=2 返回空。
pub fn extract_f(triples: &[(f64, f64, f64)]) -> Vec<f64> {
    if triples.len() <= 2 {
        return Vec::new();
    }
    let xs: Vec<f64> = triples.iter().map(|t| t.0).collect();
    let ys: Vec<f64> = triples.iter().map(|t| t.1).collect();
    let ts: Vec<f64> = triples.iter().map(|t| t.2).collect();

    let radial: Vec<f64> = xs
        .iter()
        .zip(ys.iter())
        .map(|(x, y)| (x * x + y * y).sqrt())
        .collect();

    let xv = vel(&ts, &xs);
    let yv = vel(&ts, &ys);
    let rv = vel(&ts, &radial);
    let ts_s = &ts[..ts.len() - 1];
    let xa = vel(ts_s, &xv);
    let ya = vel(ts_s, &yv);
    let ra = vel(ts_s, &rv);

    let mut feats = vec![
        uniq_count(&xs) as f64,
        uniq_count(&ys) as f64,
        r4(mean(&ys)),
        r4(std(&ys)),
        xs.len() as f64,
    ];
    for arr in [&xv, &yv, &rv, &xa, &ya, &ra] {
        feats.extend(block(arr));
    }
    feats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_vector() {
        let triples = [
            (0.0, 0.0, 16.0),
            (5.0, -2.0, 32.0),
            (30.0, 1.0, 48.0),
            (100.0, 0.0, 64.0),
            (160.0, -3.0, 80.0),
            (163.0, 0.0, 96.0),
            (161.0, 1.0, 112.0),
            (163.0, 0.0, 128.0),
        ];
        let expected: Vec<f64> = vec![
            7.0, 4.0, -0.375, 1.317, 8.0, -0.125, 4.375, 1.4554, 1.7313, 7.0, 0.1562, 2.6562,
            -0.1875, 0.1875, 0.0, 0.1377, 5.0, -0.0938, 0.125, -0.1248, 4.374, 1.4554, 1.7291, 7.0,
            0.1553, 2.6456, -0.2227, 0.1758, -0.002, 0.1216, 6.0, -0.0342, 0.0625, -0.0156, 0.0234,
            0.0007, 0.015, 4.0, -0.0078, 0.0127, -0.2229, 0.1772, -0.0022, 0.1217, 6.0, -0.034,
            0.0603,
        ];
        let got = extract_f(&triples);
        assert_eq!(got.len(), 47);
        for (i, (a, b)) in got.iter().zip(expected.iter()).enumerate() {
            assert!((a - b).abs() < 1e-9, "feature {i}: {a} != {b}");
        }
        assert!(extract_f(&[(0.0, 0.0, 1.0), (1.0, 1.0, 2.0)]).is_empty());
    }
}
