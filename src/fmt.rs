//! HTML fragment → Markdown / 纯文本（看雪回帖正文转换）。

use scraper::{Html, Node};

fn inline_text(node: &ego_tree::NodeRef<scraper::Node>) -> String {
    // 收集文本，img.face 转 [em_N]
    let mut s = String::new();
    collect(node, &mut s);
    s
}

/// 看雪 `<mark class="encrypted">` 链接的替换表（顺序与站点 kx_url_decrypt.js 一致）。
const KX_URL_PAIRS: &[(&str, &str)] = &[
    ("K9", "a"),
    ("L8", "b"),
    ("M7", "c"),
    ("N6", "d"),
    ("P5", "e"),
    ("Q4", "f"),
    ("R3", "g"),
    ("S2", "h"),
    ("T1", "i"),
    ("U0", "j"),
    ("V1", "k"),
    ("W2", "l"),
    ("X3", "m"),
    ("Y4", "n"),
    ("Z5", "o"),
    ("A6", "p"),
    ("B7", "q"),
    ("C8", "r"),
    ("D9", "s"),
    ("E0", "t"),
    ("F1", "u"),
    ("G2", "v"),
    ("H3", "w"),
    ("I4", "x"),
    ("J5", "y"),
    ("K6", "z"),
    ("l9", "A"),
    ("m8", "B"),
    ("n7", "C"),
    ("o6", "D"),
    ("p5", "E"),
    ("q4", "F"),
    ("r3", "G"),
    ("s2", "H"),
    ("t1", "I"),
    ("u0", "J"),
    ("v1", "K"),
    ("w2", "L"),
    ("x3", "M"),
    ("y4", "N"),
    ("z5", "O"),
    ("a6", "P"),
    ("b7", "Q"),
    ("c8", "R"),
    ("d9", "S"),
    ("e0", "T"),
    ("f1", "U"),
    ("g2", "V"),
    ("h3", "W"),
    ("i4", "X"),
    ("j5", "Y"),
    ("k6", "Z"),
    ("@1", "0"),
    ("#2", "1"),
    ("$3", "2"),
    ("%4", "3"),
    ("^5", "4"),
    ("&6", "5"),
    ("*7", "6"),
    ("(8", "7"),
    (")9", "8"),
    ("!0", "9"),
    ("-_", "+"),
    ("|~", "/"),
    ("`.", "="),
];

/// 标准 base64 解码（只接受 A-Za-z0-9+/=，长度须为 4 的倍数）。
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        let mut pad = 0usize;
        for &c in chunk {
            if c == b'=' {
                pad += 1;
                n <<= 6;
                continue;
            }
            if pad > 0 {
                return None;
            }
            n = (n << 6) | u32::from(val(c)?);
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// 解码 `<mark class="encrypted">` 里的看雪链接：
/// 前 3 字符是盐 → 替换表 → 补 `=` 的 base64 → `_` 转 `%` 后 percent-decode。
/// 对应站点 `/plugin/link/kx_url_decrypt.js` + `xn.urldecode`。失败返回 None。
fn decode_kx_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains("http://") || raw.contains("https://") || raw.contains("www.")
    {
        return None;
    }
    let mut base64 = raw.get(3..)?.to_string();
    for (pat, repl) in KX_URL_PAIRS {
        if base64.contains(pat) {
            base64 = base64.replace(pat, repl);
        }
    }
    while base64.len() % 4 != 0 {
        base64.push('=');
    }
    let clean: String = base64
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        .collect();
    let bytes = b64_decode(&clean)?;
    let decoded = String::from_utf8(bytes).ok()?;
    let pct = decoded.replace('_', "%");
    Some(
        percent_encoding::percent_decode_str(&pct)
            .decode_utf8_lossy()
            .into_owned(),
    )
}

fn collect(node: &ego_tree::NodeRef<scraper::Node>, out: &mut String) {
    match node.value() {
        Node::Text(t) => out.push_str(t),
        Node::Element(el) => {
            let name = el.name();
            if name == "mark"
                && el
                    .attr("class")
                    .map(|c| c.split_whitespace().any(|k| k == "encrypted"))
                    .unwrap_or(false)
            {
                let raw = inline_text_children(node);
                match decode_kx_url(&raw) {
                    Some(url) => out.push_str(&url),
                    None => out.push_str(&raw),
                }
                return;
            }
            if name == "img" {
                let src = el.attr("src").unwrap_or("");
                if let Some(n) = src.rsplit('/').next().and_then(|f| f.strip_suffix(".gif")) {
                    if n.chars().all(|c| c.is_ascii_digit()) {
                        out.push_str(&format!("[em_{}]", n));
                        return;
                    }
                }
                out.push_str(&format!("![]({})", src));
                return;
            }
            if name == "br" {
                out.push('\n');
                return;
            }
            if name == "a" {
                let text = inline_text_children(node);
                let href = el.attr("href").unwrap_or("");
                if text.is_empty() {
                    return;
                }
                if href.is_empty() || href.starts_with("javascript:") {
                    out.push_str(&text);
                } else {
                    out.push_str(&format!("[{}]({})", text, href));
                }
                return;
            }
            if name == "strong" || name == "b" {
                out.push_str("**");
                for c in node.children() {
                    collect(&c, out);
                }
                out.push_str("**");
                return;
            }
            if name == "em" || name == "i" {
                out.push('*');
                for c in node.children() {
                    collect(&c, out);
                }
                out.push('*');
                return;
            }
            if name == "code" {
                let mut t = String::new();
                for d in node.descendants() {
                    if let scraper::Node::Text(x) = d.value() {
                        t.push_str(x);
                    }
                }
                out.push('`');
                out.push_str(t.trim());
                out.push('`');
                return;
            }
            for c in node.children() {
                collect(&c, out);
            }
        }
        _ => {}
    }
}

fn inline_text_children(node: &ego_tree::NodeRef<scraper::Node>) -> String {
    let mut s = String::new();
    for c in node.children() {
        collect(&c, &mut s);
    }
    s.trim().to_string()
}

/// 把一个 HTML fragment（div.inner_html() 或整页片段）转成 markdown。
pub fn html_to_md(frag: &Html) -> String {
    let mut out = String::new();
    for child in frag.tree.root().children() {
        block(&child, &mut out);
    }
    // 收尾：压缩 3+ 空行，去首尾空白行
    let re = regex::Regex::new(r"\n{3,}").unwrap();
    let s = re.replace_all(&out, "\n\n");
    s.trim().to_string()
}

fn block(node: &ego_tree::NodeRef<scraper::Node>, out: &mut String) {
    match node.value() {
        Node::Text(t) => {
            let t = t.trim();
            if !t.is_empty() {
                if !out.is_empty() && !out.ends_with("\n\n") {
                    out.push('\n');
                }
                out.push_str(t);
            }
        }
        Node::Element(el) => {
            let name = el.name();
            if name == "blockquote" {
                // 引用块：子内容渲染后逐行加 "> "
                let mut inner = String::new();
                for c in node.children() {
                    block(&c, &mut inner);
                }
                let inner = inner.trim();
                if !inner.is_empty() {
                    if !out.is_empty() && !out.ends_with("\n\n") {
                        out.push_str("\n\n");
                    }
                    for line in inner.lines() {
                        out.push_str("> ");
                        out.push_str(line);
                        out.push('\n');
                    }
                    out.push('\n');
                }
                return;
            }
            match name {
                "p" | "div" | "section" | "article" | "pre" | "ul" | "ol" | "li" | "table"
                | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "hr" | "br" => {
                    // 容器/块级：递归子节点
                    for c in node.children() {
                        block(&c, out);
                    }
                    match name {
                        "p" | "div" | "section" | "article" | "pre" | "ul" | "ol" | "table"
                        | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                            if !out.ends_with("\n\n") =>
                        {
                            out.push_str("\n\n");
                        }
                        _ => {}
                    }
                }
                _ => {
                    // 未知行内元素：当文本处理
                    let t = inline_text(node);
                    let t = t.trim();
                    if !t.is_empty() {
                        if !out.is_empty() && !out.ends_with("\n") {
                            out.push(' ');
                        }
                        out.push_str(t);
                    }
                }
            }
        }
        _ => {}
    }
}

/// 简单版：HTML → 纯文本（用户回帖列表展示用）。
pub fn html_to_text(frag: &Html) -> String {
    let mut s = String::new();
    for child in frag.tree.root().children() {
        collect(&child, &mut s);
    }
    let re = regex::Regex::new(r"\s+").unwrap();
    re.replace_all(&s, " ").trim().to_string()
}

/// 帖子正文里的「回复可见」占位提示。
pub fn is_locked(html_src: &str) -> bool {
    html_src.contains("回复或点赞可查看完整内容") || html_src.contains("回复可见")
}

// ==================== 表格 / 显示宽度 ====================

/// 字符串显示宽度（CJK/全角=2，ASCII=1，emoji 按 unicode-width）。
pub fn disp_width(s: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(s)
}

/// 按显示宽度截断：超出 maxw 列时保留前缀加 '…'（多字节安全）。
pub fn truncate_w(s: &str, maxw: usize) -> String {
    if disp_width(s) <= maxw {
        return s.to_string();
    }
    let budget = maxw.saturating_sub(1);
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// 渲染等宽表格：表头 + ──分隔线 + 行。列间两空格，按显示宽度补齐。
/// 单元格内换行会被压成空格。返回不含末尾换行的多行字符串。
pub fn table(headers: &[&str], aligns: &[Align], rows: &[Vec<String>]) -> String {
    use Align::*;
    let ncol = headers.len();
    if ncol == 0 {
        return String::new();
    }
    let aligns: Vec<Align> = (0..ncol)
        .map(|i| aligns.get(i).copied().unwrap_or(Left))
        .collect();
    // 单元格预处理：换行→空格
    let clean = |c: &str| c.replace('\n', " ").replace('\r', "");
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            (0..ncol)
                .map(|i| clean(r.get(i).map(|s| s.as_str()).unwrap_or("")))
                .collect()
        })
        .collect();
    // 列宽 = max(表头, 所有单元格) 显示宽度
    let mut w = vec![0usize; ncol];
    for (i, h) in headers.iter().enumerate() {
        w[i] = disp_width(h);
    }
    for r in &cells {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(disp_width(c));
        }
    }
    let pad = |s: &str, i: usize| -> String {
        let p = w[i].saturating_sub(disp_width(s));
        match aligns[i] {
            Right => format!("{}{}", " ".repeat(p), s),
            Left => format!("{}{}", s, " ".repeat(p)),
        }
    };
    let render = |row: &[String]| -> String {
        (0..ncol)
            .map(|i| pad(&row[i], i))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let header_cells: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
    let mut lines = vec![render(&header_cells)];
    let total = w.iter().sum::<usize>() + 2 * (ncol - 1);
    lines.push("─".repeat(total));
    for r in &cells {
        lines.push(render(r));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_kanxue_encrypted_links() {
        assert_eq!(
            decode_kx_url(
                "dbdK9s2c8@1M7s2y4Q4x3@1q4Q4x3V1k6Q4x3V1k6&6N6i4g2C8K9g2)9J5k6h3y4G2L8$3I4Q4x3V1k6H3L8%4y4@1M7#2)9J5c8Y4y4Z5j5h3c8G2N6$3c8W2N6r3g2U0N6q4)9J5c8Y4y4Z5j5h3c8G2N6$3c8W2N6r3g2U0N6q4)9J5c8R3`."
            )
            .as_deref(),
            Some("https://yuuki.cool/posts/shadowdetect/shadowdetect/")
        );
        assert_eq!(
            decode_kx_url(
                "3b0K9s2c8@1M7s2y4Q4x3@1q4Q4x3V1k6Q4x3V1k6&6N6i4g2C8K9g2)9J5k6h3y4G2L8$3I4Q4x3V1k6H3L8%4y4@1M7#2)9J5c8X3c8T1K9h3c8W2N6r3g2U0N6q4)9J5c8X3c8T1K9g2)9#2k6X3c8W2N6r3g2U0N6q4)9J5c8R3`."
            )
            .as_deref(),
            Some("https://yuuki.cool/posts/dbidetect/dbi_detect/")
        );
        assert_eq!(decode_kx_url("already https://example.com"), None);
    }
}
