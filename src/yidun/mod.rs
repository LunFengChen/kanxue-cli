//! 网易易盾滑块（type=2）纯协议流程：getconf → irToken → fp → get →
//! 本地缺口识别 → check → validate。
//!
//! 移植自 `reverse/captcha/src/platforms/yidun/types/slider/flow.py`，无外部
//! 进程、无打码平台；缺口识别走本地模板匹配。易盾 c.dun.163.com 必须过
//! TLS/HTTP2 指纹，这条链路用 wreq + Chrome 仿真；站点请求仍走 reqwest。

pub mod crypto;
pub mod feat;
pub mod fp;
pub mod slider;
pub mod track;

use anyhow::{bail, Context, Result};
use rand::Rng;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use wreq::header::{HeaderMap, HeaderValue};
use wreq::{Client, IntoEmulation};

pub const UA: &str = concat!(
    "Mozilla/5.0 (Linux; Android 11; Pixel 2 XL Build/RP1A.201005.004.A1; wv) ",
    "AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/83.0.4103.106 ",
    "Mobile Safari/537.36"
);
const CONF_REFERER: &str = "https://cstaticdun.126.net/api/v2/mobile.v2.13.5.html";
const LOAD_VERSION: &str = "2.5.3";
const ZONE: &str = "CN31";
const SDK_VERSION: &str = "2.28.5";
const GETCONF_URL: &str = "https://c.dun.163.com/api/v2/getconf";
const GET_URL: &str = "https://c.dun.163.com/api/v3/get";
const CHECK_URL: &str = "https://c.dun.163.com/api/v3/check";
const IR_UP_URL: &str = "https://ir-sdk.dun.163.com/v4/j/up";

#[allow(dead_code)]
pub struct Solution {
    pub validate: String,
    pub zone_id: String,
    pub offset: i32,
    /// 本次使用的 gdxidpyhxde 指纹；wrap_validate 必须用同一串。
    pub fp: String,
    /// 本次消耗的 check 次数（1~10）。
    pub tries: usize,
}

struct Got {
    token: String,
    bg: String,
    front: String,
}

struct CheckResult {
    result: bool,
    validate: String,
    zone_id: String,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn jsonp_name() -> String {
    let mut rng = rand::thread_rng();
    let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let tag: String = (0..7)
        .map(|_| alphabet[rng.gen_range(0..alphabet.len())] as char)
        .collect();
    format!("__JSONP_{}_0", tag)
}

fn yidun_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    let mut add = |k: &'static str, v: &str| {
        h.insert(k, HeaderValue::from_str(v).unwrap());
    };
    add("user-agent", UA);
    add("x-requested-with", "com.netease.xyqcbg");
    add("sec-fetch-site", "cross-site");
    add("sec-fetch-mode", "no-cors");
    add("sec-fetch-dest", "script");
    add("referer", CONF_REFERER);
    add("accept-language", "zh-CN,zh;q=0.9,en-US;q=0.8,en;q=0.7");
    h
}

/// 只取 Chrome 画像的 TLS/HTTP1/HTTP2 选项，默认请求头仍用易盾移动端采集
/// 到的那套（UA 与 gdxidpyhxde 指纹绑定，不能换成桌面 Chrome 的 UA）。
fn client() -> Result<(Client, Arc<wreq::cookie::Jar>)> {
    let jar = Arc::new(wreq::cookie::Jar::default());
    let emu = wreq_util::Emulation::Chrome147.into_emulation();
    let mut builder = Client::builder()
        .tls_options(emu.tls_options)
        .http1_options(emu.http1_options)
        .http2_options(emu.http2_options)
        .default_headers(yidun_headers())
        .cookie_provider(jar.clone())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30));
    if let Some(url) = crate::client::proxy_from_env() {
        builder = builder.proxy(wreq::Proxy::all(url.as_str())?);
    }
    let http = builder.build().context("build yidun http client")?;
    Ok((http, jar))
}

fn jsonp(text: &str) -> Result<Value> {
    let t = text.trim().trim_end_matches(';');
    let payload = match (t.find('('), t.rfind(')')) {
        (Some(i), Some(j)) if j > i => &t[i + 1..j],
        _ => t,
    };
    serde_json::from_str(payload).with_context(|| {
        format!(
            "解析易盾 JSONP 失败（前 120 字节）: {:?}",
            &payload[..payload.len().min(120)]
        )
    })
}

async fn get_json(http: &Client, url: &str, params: &[(&str, String)]) -> Result<Value> {
    let text = http
        .get(url)
        .query(&params)
        .send()
        .await
        .with_context(|| format!("GET {}", url))?
        .error_for_status()
        .with_context(|| format!("HTTP {}", url))?
        .text()
        .await
        .with_context(|| format!("read {}", url))?;
    jsonp(&text)
}

async fn getconf(http: &Client, captcha_id: &str) -> Result<String> {
    let cb = jsonp_name();
    let payload = get_json(
        http,
        GETCONF_URL,
        &[
            ("referer", CONF_REFERER.to_string()),
            ("zoneId", String::new()),
            ("id", captcha_id.to_string()),
            ("ipv6", "false".into()),
            ("runEnv", "20".into()),
            ("iv", "5".into()),
            ("loadVersion", LOAD_VERSION.into()),
            ("theme", "light".into()),
            ("lang", "zh-CN".into()),
            ("sdkVersion", "3.4.3".into()),
            ("callback", cb),
        ],
    )
    .await?;
    Ok(payload["data"]["dt"].as_str().unwrap_or("").to_string())
}

async fn issue_ir_token(http: &Client, referer: &str) -> Result<String> {
    let ts = now_ms();
    let nonce = crypto::ir_uuid();
    let mut first = String::new();
    for _ in 0..2 {
        let body = crypto::ir_up_body(referer, crypto::IR_PRODUCT, ts, &nonce);
        let payload = serde_json::to_string(&body)?;
        let resp = http
            .post(IR_UP_URL)
            .header("content-type", "text/plain")
            .header("origin", "https://www.zhihu.com")
            .header("referer", referer)
            .body(payload)
            .send()
            .await;
        let Ok(resp) = resp else { continue };
        let Ok(obj) = resp.json::<Value>().await else {
            continue;
        };
        let data = &obj["data"];
        let tk = data["tk"]
            .as_str()
            .or_else(|| data["token"].as_str())
            .unwrap_or("");
        if !tk.is_empty() && first.is_empty() {
            first = tk.to_string();
        }
    }
    Ok(first)
}

async fn captcha_get(
    http: &Client,
    captcha_id: &str,
    dt: &str,
    fp_val: &str,
    ir_token: &str,
    referer: &str,
) -> Result<Got> {
    let cb = jsonp_name();
    let callback = cb.clone();
    let payload = get_json(
        http,
        GET_URL,
        &[
            ("referer", referer.to_string()),
            ("zoneId", ZONE.into()),
            ("dt", dt.to_string()),
            ("irToken", ir_token.to_string()),
            ("id", captcha_id.to_string()),
            ("fp", fp_val.to_string()),
            ("https", "true".into()),
            ("type", "2".into()),
            ("version", SDK_VERSION.into()),
            ("dpr", "1.25".into()),
            ("dev", "1".into()),
            ("cb", crypto::make_cb()),
            ("ipv6", "false".into()),
            ("runEnv", "10".into()),
            ("group", String::new()),
            ("scene", String::new()),
            ("lang", "zh-CN".into()),
            ("sdkVersion", String::new()),
            ("loadVersion", LOAD_VERSION.into()),
            ("iv", "4".into()),
            ("user", String::new()),
            ("width", "320".into()),
            ("audio", "false".into()),
            ("sizeType", "10".into()),
            ("smsVersion", "v3".into()),
            ("token", String::new()),
            ("callback", callback),
        ],
    )
    .await?;
    let data = &payload["data"];
    let first_url = |v: &Value| -> String {
        if let Some(s) = v.as_str() {
            s.to_string()
        } else {
            v[0].as_str().unwrap_or("").to_string()
        }
    };
    let got = Got {
        token: data["token"].as_str().unwrap_or("").to_string(),
        bg: first_url(&data["bg"]),
        front: first_url(&data["front"]),
    };
    if got.token.is_empty() || got.bg.is_empty() || got.front.is_empty() {
        bail!("易盾 get 未返回完整挑战（token/bg/front 缺一）");
    }
    Ok(got)
}

async fn download(http: &Client, url: &str) -> Result<Vec<u8>> {
    let bytes = http
        .get(url)
        .send()
        .await
        .with_context(|| format!("下载验证码图片 {}", url))?
        .error_for_status()?
        .bytes()
        .await?;
    Ok(bytes.to_vec())
}

async fn check(
    http: &Client,
    captcha_id: &str,
    dt: &str,
    token: &str,
    data: &str,
    cb: &str,
    referer: &str,
) -> Result<CheckResult> {
    let callback = jsonp_name();
    let payload = get_json(
        http,
        CHECK_URL,
        &[
            ("referer", referer.to_string()),
            ("zoneId", ZONE.into()),
            ("dt", dt.to_string()),
            ("id", captcha_id.to_string()),
            ("token", token.to_string()),
            ("data", data.to_string()),
            ("width", "320".into()),
            ("type", "2".into()),
            ("version", SDK_VERSION.into()),
            ("cb", cb.to_string()),
            ("user", String::new()),
            ("extraData", String::new()),
            ("bf", "0".into()),
            ("runEnv", "10".into()),
            ("sdkVersion", String::new()),
            ("loadVersion", LOAD_VERSION.into()),
            ("iv", "4".into()),
            ("callback", callback),
        ],
    )
    .await?;
    let data = if payload.get("data").is_some() {
        &payload["data"]
    } else {
        &payload
    };
    let result = match &data["result"] {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    };
    Ok(CheckResult {
        result,
        validate: data["validate"].as_str().unwrap_or("").to_string(),
        zone_id: data["zoneId"]
            .as_str()
            .or_else(|| data["zone_id"].as_str())
            .unwrap_or(ZONE)
            .to_string(),
    })
}

/// 跑完整易盾滑块流程，返回可包装的 validate。
pub fn solve(captcha_id: &str, referer: &str) -> Result<Solution> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build tokio runtime for yidun")?;
    rt.block_on(solve_async(captcha_id, referer))
}

async fn solve_async(captcha_id: &str, referer: &str) -> Result<Solution> {
    let (http, jar) = client()?;
    let conf_dt = getconf(&http, captcha_id).await?;
    let ir_token = issue_ir_token(&http, referer).await?;
    if ir_token.is_empty() {
        bail!("易盾 irToken 获取失败（/v4/j/up 无 tk）");
    }
    let fp_val = fp::generate(UA);
    jar.add(format!("gdxidpyhxde={}", fp_val), "https://c.dun.163.com/");
    let got = captcha_get(&http, captcha_id, &conf_dt, &fp_val, &ir_token, referer).await?;
    let bg = download(&http, &got.bg).await?;
    let front = download(&http, &got.front).await?;
    let gap = slider::detect(&bg, &front)?;
    // 标定：看雪 captchaId 实测 5/5 首检通过在 gap_x - px0 - 2。
    // 原因是最小/最大边界检测到的缺口左缘比服务端槽位偏右 3px，而拼图块
    // alpha>0 的形状左缘是 px0-1（px0 按 alpha>10 取）。候选仍向两侧展开，
    // 覆盖检测噪声；先打标定值，避免把 check 次数浪费在窗口两端。
    let base = gap.x - gap.px0 - 2;
    let mut cands: Vec<i32> = Vec::new();
    for d in [0, -1, 1, -2, 2, -3, 3, -4, 4, -5] {
        let v = base + d;
        if v > 0 && !cands.contains(&v) {
            cands.push(v);
        }
    }
    if cands.is_empty() {
        bail!(
            "缺口检测未得到有效拖动距离（gap_x={} px0={}）",
            gap.x,
            gap.px0
        );
    }

    // 现场留存：图片 + 检测结果 + 每次 check 的 accepted 位移。
    let dump_dir = std::env::var("KANXUE_YIDUN_DUMP").ok().map(|root| {
        let d = std::path::PathBuf::from(root).join(format!("run-{}", now_ms()));
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("bg.bin"), &bg);
        let _ = std::fs::write(d.join("front.bin"), &front);
        let _ = std::fs::write(
            d.join("meta.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "captcha_id": captcha_id,
                "gap_x": gap.x, "gap_y": gap.y,
                "px0": gap.px0, "score": gap.score,
                "base": base,
            }))
            .unwrap_or_default(),
        );
        d
    });

    let mut rng = rand::thread_rng();
    tokio::time::sleep(Duration::from_millis(rng.gen_range(800..1600))).await;
    let mut last: Option<(i32, CheckResult)> = None;
    let mut tries = 0usize;
    for dis in cands {
        tries += 1;
        let atoms = track::build_atoms(dis, 320);
        let (data, cb) = track::pack_data(&got.token, dis, 320, &atoms);
        let chk = check(&http, captcha_id, &conf_dt, &got.token, &data, &cb, referer).await?;
        if let Some(dir) = &dump_dir {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("attempts.jsonl"))
            {
                let _ = writeln!(
                    f,
                    "{}",
                    serde_json::json!({"dis": dis, "result": chk.result})
                );
            }
        }
        if chk.result {
            return Ok(Solution {
                validate: chk.validate,
                zone_id: chk.zone_id,
                offset: dis,
                fp: fp_val,
                tries,
            });
        }
        last = Some((dis, chk));
        tokio::time::sleep(Duration::from_millis(rng.gen_range(100..250))).await;
    }
    let (dis, _) = last.expect("candidates non-empty");
    bail!(
        "易盾 check 未通过（{} 次尝试，最后 dis={}，gap_x={}）",
        tries,
        dis,
        gap.x
    )
}

#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore = "network: 真实易盾滑块"]
    fn live_solve_kanxue_captcha() {
        let sol = solve(
            "e019d55cf18348519c201a0d2f80ebfb",
            "https://bbs.kanxue.com/thread-20378.htm",
        )
        .expect("live yidun solve");
        assert!(!sol.validate.is_empty());
        assert!(sol.offset > 0);
        eprintln!(
            "live ok: offset={} zone={} validate_len={}",
            sol.offset,
            sol.zone_id,
            sol.validate.len()
        );
    }
}
