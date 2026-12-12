//! 网易易盾 2.28.5 纯算：自定义 AES、xorEncode、validate 包装、ir-sdk d。
//!
//! 从 `reverse/captcha/src/platforms/yidun/crypto.py` 移植。所有字节运算都是
//! u8 回绕；Python 侧的 to_byte() 只是把结果规范回有符号字节，语义等价。

use crc32fast::hash as crc32;
use rand::seq::SliceRandom;
use rand::Rng;

const SEED_KEY: &str = "fd6a43ae25f74398b61c03c83be37449";
const ROUND_KEY: &str = "037606da0296055c";
const SBOX_HEX: &str = concat!(
    "a7be3f3933fa8c5fcf86c4b6908b569ba1e26c1a6d7cfbf60ae4b00e074a194d",
    "ac4b73e7f898541159a39d08183b76eedee3ed341e6685d2357440158394b1ff",
    "03a9004cbbb5ca7dcb7f41489a16e03dcc9c71eb3c9796685b1d01b4d56193a6",
    "e1f1a2470445c191ae49c5d82765dc82c350f263387a24a502fcbf442e2dddaa",
    "d0e936d9ea22b89275307b42518fbc3a626ba806d4ecd6d725f50cc8c72fefa4",
    "551ccd6fc9b2b7ab954f815c7264c6e51f4eaf99885a79892b1b60a0b3526e57",
    "ba5d178d370958847eb9fd28f9ce0bc023f4148a2adfe632126769057043d3bd",
    "8eda0df7872629f3809ef05310e83113216afe202c460fc23e789f77d1addb5e"
);
const AES_B64: &str = "MB.CfHUzEeJpsuGkgNwhqiSaI4Fd9L6jYKZAxn1/Vml0c5rbXRP+8tD3QTO2vWyo";
const AES_PAD: u8 = b'7';
const XOR_B64: &str = "i/x1XgU0z7k8N+lCpOnPrv6\\qu2Gj9HRcwTYZ4bfSJBhaWstAeoMIEQ5mDdVFLKy";
const XOR_PAD: u8 = b'3';

const IR_PN: &str = "YD00192283058223";
const IR_VER: &str = "2.0.13_yanzhengma";
const IR_VK: &str = "d44593ca";
const IR_CONTENT: &str = include_str!("ir_content.json");

const CB_ALPHA: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const CB_SUFFIX: &[u8] = b"m25b40";
const CB_POS: [usize; 6] = [1, 10, 12, 13, 26, 31];

// ---------------------------------------------------------------- 基础字节运算

/// Python `string_to_bytes(text)` 等价于 text 的 UTF-8 字节：
/// quote() 把非安全字节转成 %XX 后又被解析回同一个字节。
pub fn string_to_bytes(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

pub(crate) fn bytes_to_hex(arr: &[u8]) -> String {
    let mut s = String::with_capacity(arr.len() * 2);
    for b in arr {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub(crate) fn xor_repeat(a: &[u8], b: &[u8]) -> Vec<u8> {
    if b.is_empty() {
        return a.to_vec();
    }
    a.iter()
        .enumerate()
        .map(|(i, &v)| v ^ b[i % b.len()])
        .collect()
}

pub(crate) fn add_repeat(a: &[u8], b: &[u8]) -> Vec<u8> {
    if b.is_empty() {
        return a.to_vec();
    }
    a.iter()
        .enumerate()
        .map(|(i, &v)| v.wrapping_add(b[i % b.len()]))
        .collect()
}

pub(crate) fn pad_repeat(arr: &[u8], n: usize) -> Vec<u8> {
    if arr.is_empty() {
        return vec![0; n];
    }
    (0..n).map(|i| arr[i % arr.len()]).collect()
}

/// 与 Python `pad_len` 一致：空数组返回整块 0；否则补零到块尾再附 4 字节长度。
pub(crate) fn pad_len(arr: &[u8], block: usize, tail: usize) -> Vec<u8> {
    if arr.is_empty() {
        return vec![0; block];
    }
    let n = arr.len();
    let rem = n % block;
    let extra = if rem <= block - tail {
        block - rem - tail
    } else {
        block * 2 - rem - tail
    };
    let mut out = arr.to_vec();
    out.resize(n + extra, 0);
    out.extend_from_slice(&(n as u32).to_be_bytes());
    out
}

fn sbox() -> &'static [u8; 256] {
    static SBOX: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    SBOX.get_or_init(|| {
        let mut out = [0u8; 256];
        for i in 0..256 {
            out[i] = u8::from_str_radix(&SBOX_HEX[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    })
}

fn inv_sbox_table() -> &'static [u8; 256] {
    static INV: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    INV.get_or_init(|| {
        let mut out = [0u8; 256];
        for (i, &b) in sbox().iter().enumerate() {
            out[b as usize] = i as u8;
        }
        out
    })
}

fn apply_sbox(arr: &[u8]) -> Vec<u8> {
    let t = sbox();
    arr.iter().map(|&b| t[b as usize]).collect()
}

#[allow(dead_code)]
fn apply_inv_sbox(arr: &[u8]) -> Vec<u8> {
    let t = inv_sbox_table();
    arr.iter().map(|&b| t[b as usize]).collect()
}

// ---------------------------------------------------------------- 自定义 AES

fn round_ops() -> &'static [(u8, u8)] {
    static OPS: std::sync::OnceLock<Vec<(u8, u8)>> = std::sync::OnceLock::new();
    OPS.get_or_init(|| {
        let mut v = Vec::new();
        let mut i = 0;
        while i < ROUND_KEY.len() {
            let op = u8::from_str_radix(&ROUND_KEY[i..i + 2], 16).unwrap();
            let arg = u8::from_str_radix(&ROUND_KEY[i + 2..i + 4], 16).unwrap();
            v.push((op, arg));
            i += 4;
        }
        v
    })
}

fn transform(block: &[u8]) -> Vec<u8> {
    let mut data = block.to_vec();
    for &(op, arg) in round_ops() {
        match op {
            0 => {}
            1 => {
                for b in data.iter_mut() {
                    *b ^= arg;
                }
            }
            2 => {
                for b in data.iter_mut() {
                    *b = b.wrapping_add(arg);
                }
            }
            3 => {
                let mut k = arg;
                for b in data.iter_mut() {
                    *b ^= k;
                    k = k.wrapping_add(1);
                }
            }
            4 => {
                let mut k = arg;
                for b in data.iter_mut() {
                    *b = b.wrapping_add(k);
                    k = k.wrapping_add(1);
                }
            }
            5 => {
                let mut k = arg;
                for b in data.iter_mut() {
                    *b ^= k;
                    k = k.wrapping_sub(1);
                }
            }
            6 => {
                let mut k = arg;
                for b in data.iter_mut() {
                    *b = b.wrapping_add(k);
                    k = k.wrapping_sub(1);
                }
            }
            _ => unreachable!("bad round op {op}"),
        }
    }
    data
}

fn gen_aes_key(iv: [u8; 4]) -> Vec<u8> {
    let seed = pad_repeat(&string_to_bytes(SEED_KEY), 64);
    let seed = xor_repeat(&seed, &pad_repeat(&iv, 64));
    pad_repeat(&seed, 64)
}

/// `aes_encrypt_bytes`：iv(4) + 每 64 字节块密文，自定义 base64。
pub fn aes_encrypt_bytes(plain: &[u8], iv: Option<[u8; 4]>) -> String {
    let iv = iv.unwrap_or_else(|| rand::thread_rng().gen::<[u8; 4]>());
    let k1 = gen_aes_key(iv);
    let crc = string_to_bytes(&crc32_hex(plain));
    let mut body = plain.to_vec();
    body.extend_from_slice(&crc);
    let padded = pad_len(&body, 64, 4);
    let mut out = iv.to_vec();
    let mut prev = k1.clone();
    for block in padded.chunks(64) {
        let mut t = xor_repeat(&transform(block), &k1);
        t = add_repeat(&t, &prev);
        t = xor_repeat(&t, &prev);
        prev = apply_sbox(&apply_sbox(&t));
        out.extend_from_slice(&prev);
    }
    b64_encode(&out, AES_B64.as_bytes(), AES_PAD)
}

pub fn aes_encrypt(text: &str, iv: Option<[u8; 4]>) -> String {
    aes_encrypt_bytes(text.as_bytes(), iv)
}

pub(crate) fn crc32_hex(arr: &[u8]) -> String {
    bytes_to_hex(&crc32(arr).to_be_bytes())
}

/// 自定义 base64（alphabet 可含 `\` `/` `+` 等）。
pub(crate) fn b64_encode(arr: &[u8], alphabet: &[u8], pad: u8) -> String {
    if arr.is_empty() {
        return String::new();
    }
    let mut out = Vec::with_capacity(arr.len() * 4 / 3 + 4);
    let mut i = 0;
    while i < arr.len() {
        let take = (arr.len() - i).min(3);
        let b0 = arr[i];
        let b1 = if take > 1 { arr[i + 1] } else { 0 };
        let b2 = if take > 2 { arr[i + 2] } else { 0 };
        out.push(alphabet[((b0 >> 2) & 63) as usize]);
        out.push(alphabet[(((b0 << 4) & 48) + ((b1 >> 4) & 15)) as usize]);
        match take {
            1 => {
                out.push(pad);
                out.push(pad);
            }
            2 => {
                out.push(alphabet[(((b1 << 2) & 60) + ((b2 >> 6) & 3)) as usize]);
                out.push(pad);
            }
            _ => {
                out.push(alphabet[(((b1 << 2) & 60) + ((b2 >> 6) & 3)) as usize]);
                out.push(alphabet[(b2 & 63) as usize]);
            }
        }
        i += 3;
    }
    // alphabet 的字符可能不是 ASCII（易盾这两套都是 ASCII），统一按字节输出。
    String::from_utf8(out).expect("ascii alphabet")
}

// ---------------------------------------------------------------- 协议字段

/// xorEncode：明文与 token 逐字节循环 xor，再走自定义 base64。
pub fn xor_encode(token: &str, text: &str) -> String {
    let x = xor_repeat(&string_to_bytes(text), &string_to_bytes(token));
    b64_encode(&x, XOR_B64.as_bytes(), XOR_PAD)
}

pub fn slash_map(s: &str) -> String {
    s.replace('\\', "-").replace('/', "_").replace('+', "*")
}

pub fn wrap_validate(raw: &str, fingerprint: &str, zone_id: &str) -> String {
    wrap_validate_iv(raw, fingerprint, zone_id, None)
}

pub fn wrap_validate_iv(
    raw: &str,
    fingerprint: &str,
    zone_id: &str,
    iv: Option<[u8; 4]>,
) -> String {
    let text = format!("{}::{}", raw, fingerprint);
    let hashed = slash_map(&aes_encrypt(&text, iv));
    if zone_id.is_empty() {
        format!("{}_v_i_1", hashed)
    } else {
        format!("{}_{}_v_i_1", zone_id, hashed)
    }
}

pub fn make_cb() -> String {
    let mut rng = rand::thread_rng();
    let mut chars: Vec<u8> = (0..32)
        .map(|_| CB_ALPHA[rng.gen_range(0..CB_ALPHA.len())])
        .collect();
    for (i, &ch) in CB_SUFFIX.iter().enumerate() {
        chars[CB_POS[i]] = ch;
    }
    aes_encrypt(std::str::from_utf8(&chars).unwrap(), None)
}

/// Python `_sample`：把 n 个点尽量均匀地抽出来。
pub fn sample(arr: &[String], n: usize) -> Vec<String> {
    if arr.is_empty() {
        return Vec::new();
    }
    if arr.len() <= n {
        return arr.to_vec();
    }
    let last = (arr.len() - 1) as f64;
    let denom = (n - 1) as f64;
    let mut out = Vec::with_capacity(n);
    let mut k = 0usize;
    for (i, item) in arr.iter().enumerate() {
        if (i as f64) >= (k as f64) * last / denom {
            out.push(item.clone());
            k += 1;
        }
    }
    out
}

pub fn ir_uuid() -> String {
    let pattern = "xxxxxxxxxxxx4xxxyxxxxxxxxxxxxxxx";
    let mut rng = rand::thread_rng();
    pattern
        .chars()
        .map(|ch| match ch {
            'x' => std::char::from_digit(rng.gen_range(0..16), 16).unwrap(),
            'y' => std::char::from_digit((rng.gen_range(0..16) & 3) | 8, 16).unwrap(),
            other => other,
        })
        .collect()
}

// ---------------------------------------------------------------- ir-sdk v4/j/up

#[derive(serde::Deserialize, Clone)]
struct IrItem {
    a: i32,
    b: i32,
    #[serde(default)]
    p: Vec<i32>,
}

fn ir_bytes_of_str(s: &str) -> Vec<i32> {
    // Python `ord(ch)`：BMP 以内就是码点；这里的字段都是 ASCII。
    s.chars().map(|c| c as i32).collect()
}

fn load_ir_items() -> Vec<IrItem> {
    serde_json::from_str(IR_CONTENT).expect("embedded ir_content.json")
}

fn prepare_ir_items(
    referer: &str,
    product: &str,
    now_ms: i64,
    nonce: &str,
    shuffle: bool,
) -> Vec<IrItem> {
    let mut items = load_ir_items();
    let ts = now_ms.to_string();
    for it in items.iter_mut() {
        match (it.a, it.b) {
            (0, 2) => it.p = ir_bytes_of_str(product),
            (0, 4) => it.p = ir_bytes_of_str(IR_VER),
            (0, 5) | (11, -65) => it.p = ir_bytes_of_str(nonce),
            (0, 6) => it.p = ir_bytes_of_str(&ts),
            (2, -68) => it.p = ir_bytes_of_str(referer),
            _ => {}
        }
    }
    if shuffle {
        items.shuffle(&mut rand::thread_rng());
    }
    items
}

fn flatten_ir_items(items: &[IrItem]) -> Vec<u8> {
    let mut out = Vec::new();
    for it in items {
        out.push(it.a as u8);
        out.push(it.b as u8);
        let plen = it.p.len() as u16;
        out.push((plen >> 8) as u8);
        out.push((plen & 0xff) as u8);
        out.extend(it.p.iter().map(|&v| v as u8));
    }
    out
}

/// 返回 (d, 内层设备 uuid)。
pub fn pack_ir_d(
    referer: &str,
    product: &str,
    now_ms: i64,
    nonce: &str,
    iv: Option<[u8; 4]>,
) -> (String, String) {
    pack_ir_d_impl(referer, product, now_ms, nonce, iv, true)
}

#[cfg(test)]
fn pack_ir_d_unshuffled(
    referer: &str,
    product: &str,
    now_ms: i64,
    nonce: &str,
    iv: Option<[u8; 4]>,
) -> String {
    pack_ir_d_impl(referer, product, now_ms, nonce, iv, false).0
}

fn pack_ir_d_impl(
    referer: &str,
    product: &str,
    now_ms: i64,
    nonce: &str,
    iv: Option<[u8; 4]>,
    shuffle: bool,
) -> (String, String) {
    let items = prepare_ir_items(referer, product, now_ms, nonce, shuffle);
    (
        aes_encrypt_bytes(&flatten_ir_items(&items), iv),
        nonce.to_string(),
    )
}

pub fn ir_up_body(referer: &str, product: &str, now_ms: i64, nonce: &str) -> serde_json::Value {
    let (d, _) = pack_ir_d(referer, product, now_ms, nonce, None);
    serde_json::json!({
        "p": product,
        "v": IR_VER,
        "vk": IR_VK,
        "n": ir_uuid(),
        "d": d,
    })
}

pub const IR_PRODUCT: &str = IR_PN;

#[cfg(test)]
mod tests {
    use super::*;

    const IV: [u8; 4] = [1, 2, 3, 4];

    #[test]
    fn aes_matches_python_vector() {
        assert_eq!(
            aes_encrypt("hello", Some(IV)),
            "MgECBprYCotnH.u/HCzJKJZR1RlqMVcVFqcTEf5FAx5pcM3x1Z3kiPTPyk2Zef9yH9N3PCFzov4rzul1zpiXzBX6W3X7"
        );
        assert_eq!(
            aes_encrypt("滑动验证::fpABC", Some(IV)),
            "MgECBEI35euh.eNt1lkurz2GydjMi6ClTnMzxJ2Hv85pcM3x1Z3kiPTPyk2Zef9yH9N3PCFzov4rzul1zpiXzBX6WDQ7"
        );
    }

    #[test]
    fn xor_and_wrap_match_python_vectors() {
        assert_eq!(xor_encode("token123", "1,2,3,1"), "Or+unvI9iA33");
        assert_eq!(
            wrap_validate_iv("rawvalidate", "fpX", "CN31", Some(IV)),
            "CN31_MgECB.Xoo1Mbk00Q9njXoa2SahMHO96x0QE1ff5FAx5pcM3x1Z3kiPTPyk2Zef9yH9N3PCFzov4rzul1zpiXzBX6Wtf7_v_i_1"
        );
    }

    #[test]
    fn ir_pack_matches_python_vector() {
        // Python 侧把 random.shuffle 关掉后生成的固定向量（TLV 顺序 = 文件顺序）。
        let d = pack_ir_d_unshuffled(
            "https://bbs.kanxue.com/thread-20378.htm",
            IR_PRODUCT,
            1_700_000_000_000,
            "0123456789abcdef0123456789abcdef",
            Some(IV),
        );
        assert!(d.starts_with(
            "MgECBkugMEKslGLg2gwkAK0YEAF/G1Bmr0Heu5HFsx5qG9r23S3kH.2+a9IkuU9CtffkPCFzx9dxeDlxzGQ8d6uqxWCs3/VHjVhI/nscUrFV6mNVpqI1iG2G4mSvJqOiKhjsSP8Vk8xI9bbYBFwBQ38og0abLGhruE/yqNRlZWsq1cSn5hunSug1O9aTK9S9UvdtjoVqZQTWVxvGwt56hdXuyHdlTgWti/pSG9pOCByRoVjoxI9+kO4w1DQ95Iv9eO+z5Abq60eOytBg4QHhT9bkELOI+or+3AazEJeaYLaER4sjLKE39BooBO3UIS5v+Gc9GMZWOlUDoYzk2QOCW+kFzYcjrWH68ZuDoZGHEePV2s/iQH+yFQVHKNQ/lUMdYMIseGniOQGz9rzdF1GFaTCMy59NcldSgWc53p9fV59YrEJxW0INXU2fskRnxxDGYFN48YNMSP2ZhthNJzCm+JMsP8W52sZ8QXoUZS2.oIV3IVb4JyYy.Ul8riv/qMSrT3In+jid8oPPqQqwjaLOV.gtnwHbyZqDxWJ26fo//QrHm12ocAiSELN.BH.5U9dw9sBNHLWpub88+3qUSqDnZxasWoKCMiFtz0/do5Bm/p1CwZtCQ6I0gWIv/5Eciewf9zwXxdoi1RFD8g6edZLMbW1myPCcpaYob0pvVioDKSOXwU8LLFNDPlUAWwG6i9qI6ZnFf42MmTdLWoB6kNbJrqjJs6kUYt9Ci/Zzn8OpQswtXz96iXUSmNQCA4t0omyP2PV+Tqh1hrFLwCSiRhuPJAEEV3yl2tAR2/u2sc1mN9l.NPg2SbIk3MoR3HelECcNChy1zsOx/uBxgVer8PlKP/omL4wFQrOjEjxIDOSVan8DzxGvdYa/Tx/CbUYq0QB2k5NlJ.EhlNq5lPSs6u/6IKyu6iNcHrZdRCFYg8/SBqjxbGeEL3mbXkdB..b.QKsp2Y4GVM9ZvCB4DwbDl1Ahxlm2ZndpXI3uAAsBgWErEQk0hHltjXe4N8fkWpSXaDOGDYokzWoaVS8TnQP85NRLWOXoxtRGC04zUDfN4tRqIx6lBp9qXWDSM.T3+VnonmRet2g5E0E9uC5ly83s.YqWvPpxMyGSLwnUqlqAe3P1+XKILIiM4ETJ2TT2FoFnDNmpTh135Dqbc0LTuWRgZbDPcMGB+t5xUZEH3PDef6qhu3C/RC2gX8Vyq9giwTGcK8QMV5qoVyleidw.f/mWEyPyv35Uw6Dvc5iE3itLV0BAGhQYcaNnypZ5thhhnD2hk6suklTv3kMsekU33gwdn2kTlJZoQPl8vrpL+bX6mFpRXjwujLBRYCfqpwLax0DA+SJAuTf/z8mTqL61QTjMjE4UCIH2+8u6OWQCl.u2Vq.9zlAXifa00wFa5lWzIECJ9gc5Q5zWAjjJNsbBWZ/wQcDu.KiBGCjL6wjcLuGoY4IfiazYFY6gM6Tocvo/JQS6H9Sg4XArGo0I+5tmVA/eVZtdxleDcUihbhWRay8r8Bl5sPv4Cq9j.z/ogtx94GWZRtC+.gGKzSH5tt0QptZqaTE0ROhsmfWM5VyfNE/TBLSPT2gs..gT15DzZJmPfkEk8vqv0f1CHWaqG4.BWnD3oqIf88cdxpg21CbXXq2yDSZ6qmX22eEWPPCG3I1iWP5ugggIzca3XBD8EIW6.13SxW+t.ou.WE6tKtcWUKdkoDkm+RPBRIoab69w/pTiRtc/capKhcd9226gjCvzT9TmFZDkW6BWCa359a+UmKouRXauySEnD.9FON/ZiM+b1cqk6oauwX+GQqeOeY2ZSClPGVah6cnPTScqCc+cB+sTQhpH6D1Zd+R2xYp9vtCN14Gq8oEjavIvQ0/dIySLGg6Zw3Ctk.NP9nM2tK+L+DWkEb.H2w0dSC.bVfLxbHjafXSCZTYA//g9LyXfeWduKY0BytnVKvQocz+Oijv54BDZ6+1zuunmH/8eRi4jDPa4bN6RTeGob6thmopBFSIUh6lssmpDVrMvC+UPkhAPu2+wTapFfTpzXSC4j++ocFI9bUQ9tIc98OXCRY77"
        ));
    }

    #[test]
    fn sample_is_evenly_spaced() {
        let arr: Vec<String> = (0..100).map(|i| i.to_string()).collect();
        let got = sample(&arr, 50);
        assert_eq!(got.len(), 50);
        assert_eq!(got.first().unwrap(), "0");
        assert_eq!(got.last().unwrap(), "99");
    }
}
