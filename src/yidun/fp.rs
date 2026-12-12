//! 易盾 `gdxidpyhxde` 设备指纹离线生成。
//!
//! 移植 `reverse/captcha/src/platforms/yidun/fp.py`：murmur3(UTF-16) +
//! 4 位数字统计 → canvas 指纹串；再用一套自定义分组密码 + 自定义 base64
//! 包成 `<body>:<ts>`。随机源换成 Rust（不需要和 Python 的 MT 逐位一致）。

use rand::seq::SliceRandom;
use rand::Rng;

use super::crypto::{
    add_repeat, b64_encode, crc32_hex, pad_len, pad_repeat, string_to_bytes, xor_repeat,
};

const COOKIE_SEED: &str = "14731255234d414cF91356d684E4E8F5F56c8f1bc";
const COOKIE_RAND_ALPHA: &[u8] = b"aZbY0cXdW1eVf2Ug3Th4SiR5jQk6PlO7mNn8MoL9pKqJrIsHtGuFvEwDxCyBzA";
const COOKIE_B64: &str = "240aYHiQxL\\ZufVlg8sPMR6dGkXvO/Cbw9WDj1ETyIScmeoJz37qthBrU+KNA5pn";
const COOKIE_PAD: u8 = b'F';
const COOKIE_SBOX: [u8; 256] = [
    247, 172, 206, 59, 115, 102, 57, 125, 94, 241, 15, 2, 184, 158, 177, 38, 200, 207, 76, 230,
    139, 60, 90, 9, 149, 244, 185, 156, 63, 42, 238, 28, 136, 245, 33, 45, 79, 92, 37, 97, 4, 58,
    98, 84, 159, 168, 95, 152, 243, 167, 78, 166, 119, 190, 13, 251, 29, 140, 252, 175, 27, 40,
    197, 213, 85, 48, 182, 109, 192, 26, 67, 223, 141, 0, 219, 154, 88, 208, 127, 170, 41, 105,
    254, 122, 214, 112, 162, 81, 225, 191, 155, 242, 65, 49, 189, 142, 153, 169, 237, 104, 66, 183,
    222, 178, 211, 229, 147, 148, 47, 61, 86, 43, 202, 25, 64, 221, 212, 53, 144, 36, 73, 89, 174,
    51, 224, 39, 173, 80, 171, 145, 12, 198, 103, 180, 210, 129, 34, 1, 157, 14, 199, 110, 106, 93,
    204, 11, 113, 20, 150, 75, 62, 187, 217, 201, 137, 126, 114, 123, 10, 77, 135, 248, 74, 21,
    163, 17, 195, 235, 151, 130, 18, 124, 239, 52, 246, 179, 232, 234, 120, 161, 231, 96, 146, 22,
    233, 69, 131, 128, 209, 218, 255, 3, 236, 100, 68, 101, 5, 117, 134, 44, 205, 220, 215, 24,
    176, 30, 82, 193, 216, 164, 91, 250, 203, 132, 194, 228, 111, 19, 50, 108, 70, 188, 227, 181,
    99, 165, 196, 186, 71, 138, 253, 83, 87, 249, 32, 55, 31, 133, 121, 107, 143, 46, 226, 118, 54,
    23, 116, 240, 7, 6, 35, 16, 160, 56, 72, 8,
];

const COOKIE_HOST: &str = "www.zhihu.com";
const FP_WEBGL: &str = concat!(
    "ANGLE_instanced_arrays,EXT_blend_minmax,EXT_clip_control,EXT_color_buffer_half_float,",
    "EXT_depth_clamp,EXT_disjoint_timer_query,EXT_float_blend,EXT_frag_depth,",
    "EXT_polygon_offset_clamp,EXT_shader_texture_lod,EXT_texture_compression_bptc,",
    "EXT_texture_compression_rgtc,EXT_texture_filter_anisotropic,",
    "EXT_texture_mirror_clamp_to_edge,EXT_sRGB,KHR_parallel_shader_compile,",
    "OES_element_index_uint,OES_fbo_render_mipmap,OES_standard_derivatives,",
    "OES_texture_float,OES_texture_float_linear,OES_texture_half_float,",
    "OES_texture_half_float_linear,OES_vertex_array_object,WEBGL_blend_func_extended,",
    "WEBGL_color_buffer_float,WEBGL_compressed_texture_astc,WEBGL_compressed_texture_etc,",
    "WEBGL_compressed_texture_etc1,WEBGL_compressed_texture_s3tc,",
    "WEBGL_compressed_texture_s3tc_srgb,WEBGL_debug_renderer_info,WEBGL_debug_shaders,",
    "WEBGL_depth_texture,WEBGL_draw_buffers,WEBGL_lose_context,WEBGL_multi_draw,",
    "WEBGL_polygon_mode;33474427384529"
);
const FP_COLORS: &str = concat!(
    "ActiveBorder:rgb(0, 0, 0):ActiveCaption:rgb(0, 0, 0):AppWorkspace:rgb(255, 255, 255):",
    "Background:rgb(255, 255, 255):ButtonFace:rgb(239, 239, 239):ButtonHighlight:rgb(239, 239, 239):",
    "ButtonShadow:rgb(239, 239, 239):ButtonText:rgb(0, 0, 0):CaptionText:rgb(0, 0, 0):",
    "GrayText:rgb(128, 128, 128):Highlight:rgba(0, 65, 198, 0.8):HighlightText:rgb(255, 255, 255):",
    "InactiveBorder:rgb(0, 0, 0):InactiveCaption:rgb(255, 255, 255):",
    "InactiveCaptionText:rgb(128, 128, 128):InfoBackground:rgb(255, 255, 255):",
    "InfoText:rgb(0, 0, 0):Menu:rgb(255, 255, 255):MenuText:rgb(0, 0, 0):",
    "Scrollbar:rgb(255, 255, 255):ThreeDDarkShadow:rgb(0, 0, 0):ThreeDFace:rgb(239, 239, 239):",
    "ThreeDHighlight:rgb(0, 0, 0):ThreeDLightShadow:rgb(0, 0, 0):ThreeDShadow:rgb(0, 0, 0):",
    "Window:rgb(255, 255, 255):WindowFrame:rgb(0, 0, 0):WindowText:rgb(0, 0, 0)"
);
const FP_PLUGINS_BASE: &str = concat!(
    "PDF Viewer::Portable Document Format::application/pdf~pdf,text/pdf~pdf$",
    "Chrome PDF Viewer::Portable Document Format::application/pdf~pdf,text/pdf~pdf$",
    "Chromium PDF Viewer::Portable Document Format::application/pdf~pdf,text/pdf~pdf$",
    "Microsoft Edge PDF Viewer::Portable Document Format::application/pdf~pdf,text/pdf~pdf$",
    "WebKit built-in PDF::Portable Document Format::application/pdf~pdf,text/pdf~pdf"
);
const FP_FONTS: [&str; 117] = [
    "Abadi MT Condensed Light",
    "Adobe Fangsong Std",
    "Adobe Hebrew",
    "Adobe Ming Std",
    "Agency FB",
    "Arab",
    "Arabic Typesetting",
    "Arial Black",
    "Batang",
    "Bauhaus 93",
    "Bell MT",
    "Bitstream Vera Serif",
    "Bodoni MT",
    "Bookman Old Style",
    "Braggadocio",
    "Broadway",
    "Calibri",
    "Californian FB",
    "Castellar",
    "Casual",
    "Centaur",
    "Century Gothic",
    "Chalkduster",
    "Colonna MT",
    "Copperplate Gothic Light",
    "DejaVu LGC Sans Mono",
    "Desdemona",
    "DFKai-SB",
    "Dotum",
    "Engravers MT",
    "Eras Bold ITC",
    "Eurostile",
    "FangSong",
    "Forte",
    "Franklin Gothic Heavy",
    "French Script MT",
    "Gabriola",
    "Gigi",
    "Gisha",
    "Goudy Old Style",
    "Gulim",
    "GungSeo",
    "Haettenschweiler",
    "Harrington",
    "Hiragino Sans GB",
    "Impact",
    "Informal Roman",
    "KacstOne",
    "Kino MT",
    "Kozuka Gothic Pr6N",
    "Lohit Gujarati",
    "Loma",
    "Lucida Bright",
    "Lucida Fax",
    "Magneto",
    "Malgun Gothic",
    "Matura MT Script Capitals",
    "Menlo",
    "MingLiU-ExtB",
    "MoolBoran",
    "MS PMincho",
    "MS Reference Sans Serif",
    "News Gothic MT",
    "Niagara Solid",
    "Nyala",
    "Palace Script MT",
    "Papyrus",
    "Perpetua",
    "Playbill",
    "PMingLiU",
    "Rachana",
    "Rockwell",
    "Sawasdee",
    "Script MT Bold",
    "Segoe Print",
    "Showcard Gothic",
    "SimHei",
    "Snap ITC",
    "TlwgMono",
    "Tw Cen MT Condensed Extra Bold",
    "Ubuntu",
    "Umpush",
    "Univers",
    "Utopia",
    "Vladimir Script",
    "Wide Latin",
    "仿宋",
    "华文中宋",
    "华文仿宋",
    "华文宋体",
    "华文彩云",
    "华文新魏",
    "华文楷体",
    "华文琥珀",
    "华文细黑",
    "华文行楷",
    "华文隶书",
    "宋体",
    "幼圆",
    "微软雅黑",
    "新宋体",
    "方正姚体",
    "方正舒体",
    "楷体",
    "隶书",
    "黑体",
    "新细明体",
    "细明体",
    "标楷体",
    "仿宋_GB2312",
    "楷体_GB2312",
    "微软正黑体",
    "华文黑体",
    "丽黑 Pro",
    "丽宋 Pro",
    "苹果丽中黑",
    "苹果丽细宋",
];
const FP_TODATAURL_ALPHA: &[u8] = b"abacdefghjklmnopqrstuvwxyzABCDEFGHJKLMNOPQRSTUVWXYZ/+";

fn u32_wrap(n: u64) -> u32 {
    (n & 0xffff_ffff) as u32
}

fn imul(a: u32, b: u32) -> u32 {
    a.wrapping_mul(b)
}

/// JS `charCodeAt` / UTF-16 码元。
fn js_units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn murmur3_32(s: &str, seed: u32) -> u32 {
    let units = js_units(s);
    let length = units.len();
    let rem = length & 3;
    let nblocks = length - rem;
    let c1: u32 = 3_432_918_353;
    let mut h1 = seed;
    let mut i = 0;
    while i < nblocks {
        let mut k1 = (units[i] as u32 & 255)
            | ((units[i + 1] as u32 & 255) << 8)
            | ((units[i + 2] as u32 & 255) << 16)
            | ((units[i + 3] as u32 & 255) << 24);
        i += 4;
        k1 = imul(k1, c1);
        k1 = k1.rotate_left(15);
        k1 = imul(k1, 461_845_907);
        h1 ^= k1;
        h1 = h1.rotate_left(13);
        h1 = imul(h1, 5);
        let lo = (h1 & 0xffff).wrapping_add(27_492);
        let hi = ((h1 >> 16).wrapping_add(58_964)) & 0xffff;
        h1 = u32_wrap((lo as u64) + ((hi as u64) << 16));
    }
    let mut k1: u32 = 0;
    if rem >= 3 {
        k1 ^= (units[i + 2] as u32 & 255) << 16;
    }
    if rem >= 2 {
        k1 ^= (units[i + 1] as u32 & 255) << 8;
    }
    if rem >= 1 {
        k1 ^= units[i] as u32 & 255;
        k1 = imul(k1, c1);
        k1 = k1.rotate_left(15);
        k1 = imul(k1, 461_845_907);
        h1 ^= k1;
    }
    h1 ^= length as u32;
    h1 ^= h1 >> 16;
    h1 = imul(h1, 2_246_822_507);
    h1 ^= h1 >> 13;
    h1 = imul(h1, 3_266_489_909);
    h1 ^= h1 >> 16;
    h1
}

/// Python `_take2`：取 str(x) 前两个非 `.` 字符，按整数解析（用于 0<=x<10）。
fn take2(x: f64) -> u32 {
    debug_assert!((0.0..10.0).contains(&x));
    let text = python_float_str(x);
    let mut digits = String::new();
    for ch in text.chars() {
        if ch != '.' {
            digits.push(ch);
        }
        if digits.len() == 2 {
            break;
        }
    }
    if digits.is_empty() {
        0
    } else {
        digits.parse().unwrap_or(0)
    }
}

/// 尽量贴近 Python `str(float)`：整数补 ".0"（take2 结果不变，但保持习惯）。
fn python_float_str(x: f64) -> String {
    if x.fract() == 0.0 && x.is_finite() && x.abs() < 1e16 {
        format!("{:.1}", x)
    } else {
        format!("{}", x)
    }
}

fn pad2(n: u32) -> String {
    format!("{:02}", n)
}

/// murmur 十进制 + 4 位（均值/差）校验尾。
pub fn digit_stats(h: u32) -> String {
    let digits = h.to_string();
    let total: u32 = digits.bytes().map(|b| (b - b'0') as u32).sum();
    let cnt = digits.len().max(1);
    let avg = take2(total as f64 / cnt as f64);
    let first = avg / 10;
    let mut lo_s = 0u32;
    let mut lo_n = 0u32;
    let mut hi_s = 0u32;
    let mut hi_n = 0u32;
    for b in digits.bytes() {
        let d = (b - b'0') as u32;
        if d < first {
            lo_n += 1;
            lo_s += d;
        } else {
            hi_n += 1;
            hi_s += d;
        }
    }
    if lo_n == 0 {
        lo_n = 1;
    }
    if hi_n == 0 {
        hi_n = 1;
    }
    let diff = take2(hi_s as f64 / hi_n as f64 - lo_s as f64 / lo_n as f64);
    format!("{}{}{}", digits, pad2(avg), pad2(diff))
}

pub fn yidun_hash_token(s: &str) -> String {
    digit_stats(murmur3_32(s, 31))
}

fn rand_alpha(n: usize) -> String {
    let mut rng = rand::thread_rng();
    (0..n)
        .map(|_| COOKIE_RAND_ALPHA[rng.gen_range(0..COOKIE_RAND_ALPHA.len())] as char)
        .collect()
}

fn fonts_from_seed() -> String {
    let mut rng = rand::thread_rng();
    let mut fonts = FP_FONTS;
    fonts.shuffle(&mut rng);
    fonts[..4].join(";")
}

fn canvas_from_seed() -> String {
    let mut rng = rand::thread_rng();
    let body: String = (0..64)
        .map(|_| FP_TODATAURL_ALPHA[rng.gen_range(0..FP_TODATAURL_ALPHA.len())] as char)
        .collect();
    format!("data:image/png;base64,{}", body)
}

fn join_parts(parts: &[String], sep: &str) -> String {
    parts.join(sep)
}

/// `canvas_fp_hash`：两段 ### 采集串 → murmur32 + 4 位数字统计。
pub fn canvas_fp_hash_with(
    canvas: &str,
    ua: &str,
    platform: &str,
    fonts: &str,
    winwh: &str,
    tz: i32,
    webgl: &str,
) -> String {
    let plugins = format!("{}{}", FP_PLUGINS_BASE, ";".repeat(119));
    let left = join_parts(
        &[
            "true".into(),
            "true".into(),
            "true".into(),
            "undefined".into(),
            "undefined".into(),
            String::new(),
            platform.into(),
            canvas.into(),
            webgl.into(),
            FP_COLORS.into(),
        ],
        "###",
    );
    let right = join_parts(
        &[
            fonts.into(),
            ua.into(),
            "zh-CN".into(),
            "24".into(),
            winwh.into(),
            tz.to_string(),
            String::new(),
            plugins,
        ],
        "###",
    );
    format!("{},{}", yidun_hash_token(&left), yidun_hash_token(&right))
}

pub fn canvas_fp_hash(ua: &str) -> String {
    canvas_fp_hash_with(
        &canvas_from_seed(),
        ua,
        "Linux armv8l",
        &fonts_from_seed(),
        "1080x1920",
        -480,
        FP_WEBGL,
    )
}

fn cookie_sbox(arr: &[u8]) -> Vec<u8> {
    arr.iter().map(|&b| COOKIE_SBOX[b as usize]).collect()
}

fn cookie_dump(v: &str, fp: &str, u: &str, h: &str) -> String {
    let esc = |s: &str| s.replace('\'', "\\'");
    format!(
        "{{'v':'{}','fp':'{}','u':'{}','h':'{}'}}",
        esc(v),
        esc(fp),
        esc(u),
        esc(h)
    )
}

fn cookie_fp_inner(
    now_ms: i64,
    iv: Option<[u8; 4]>,
    hashes: &str,
    host: &str,
    u_override: Option<&str>,
) -> String {
    let ts = now_ms + 900_000;
    let u = u_override
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}{}{}", rand_alpha(3), ts, rand_alpha(3)));
    let dumped = cookie_dump("v1.1", hashes, &u, host);
    let crc = crc32_hex(&string_to_bytes(&dumped));
    let mut body = string_to_bytes(&dumped);
    body.extend_from_slice(crc.as_bytes());
    let padded = pad_len(&body, 64, 4);
    let iv = iv.unwrap_or_else(|| rand::thread_rng().gen::<[u8; 4]>());
    let k1 = {
        let seed = pad_repeat(&string_to_bytes(COOKIE_SEED), 64);
        let seed = xor_repeat(&seed, &pad_repeat(&iv, 64));
        pad_repeat(&seed, 64)
    };
    let mut out = iv.to_vec();
    let mut prev = k1.clone();
    for block in padded.chunks(64) {
        let mut t: Vec<u8> = block.iter().map(|&b| b ^ 37).collect();
        let mut k: u8 = 35;
        for b in t.iter_mut() {
            *b ^= k;
            k = k.wrapping_sub(1);
        }
        let mut k2: u8 = (-44i8) as u8;
        for b in t.iter_mut() {
            *b = b.wrapping_add(k2);
            k2 = k2.wrapping_add(1);
        }
        t = xor_repeat(&t, &k1);
        t = add_repeat(&t, &prev);
        t = xor_repeat(&t, &prev);
        prev = cookie_sbox(&cookie_sbox(&t));
        out.extend_from_slice(&prev);
    }
    format!(
        "{}:{}",
        b64_encode(&out, COOKIE_B64.as_bytes(), COOKIE_PAD),
        ts
    )
}

/// 产出一个 gdxidpyhxde 指纹串（`<body>:<ts>`）。
pub fn generate(ua: &str) -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    cookie_fp_inner(now_ms, None, &canvas_fp_hash(ua), COOKIE_HOST, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_hash_matches_python_vector() {
        assert_eq!(
            canvas_fp_hash_with(
                "data:image/png;base64,AAAA",
                "UA-test",
                "Linux armv8l",
                "Arial;SimHei",
                "1080x1920",
                -480,
                FP_WEBGL,
            ),
            "4383298585546,9212966965558"
        );
    }

    #[test]
    fn cookie_fp_matches_python_vector_with_fixed_u() {
        assert_eq!(
            cookie_fp_inner(
                1_700_000_000_000,
                Some([9, 8, 7, 6]),
                "hash,123",
                COOKIE_HOST,
                Some("qqq1700000900000qqq"),
            ),
            "0gwQ4eqQY7gWzq8BnQvp3sctPNvqkjau+K\\ZcoZGV5Zrwlj5vku4hQp2TQ3AYx8nO5TQ3U+bCDTKLuuHt3WqMSp5cI9N0ARLi2SJr+UOdQJASbclyjHf3AsWPBVMxcJ7BKSk2KiI153W3eMKVItindunWyye8R9+ldVB6PILS1gSOy8E:1700000900000"
        );
    }

    #[test]
    fn murmur_matches_python() {
        // python: fp.murmur3_32("hello", 31)
        assert_eq!(murmur3_32("hello", 31), 168_865_661);
        assert_eq!(yidun_hash_token("hello"), "1688656615254");
    }
}
