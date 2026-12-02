//! HTML fragment → Markdown / 纯文本（看雪回帖正文转换）。

use scraper::{Html, Node};

fn inline_text(node: &ego_tree::NodeRef<scraper::Node>) -> String {
    // 收集文本，img.face 转 [em_N]
    let mut s = String::new();
    collect(node, &mut s);
    s
}

fn collect(node: &ego_tree::NodeRef<scraper::Node>, out: &mut String) {
    match node.value() {
        Node::Text(t) => out.push_str(t),
        Node::Element(el) => {
            let name = el.name();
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
                "p" | "div" | "section" | "article" | "pre" | "ul" | "ol" | "li"
                | "table" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "hr" | "br" => {
                    // 容器/块级：递归子节点
                    for c in node.children() {
                        block(&c, out);
                    }
                    match name {
                        "p" | "div" | "section" | "article" | "pre" | "ul" | "ol"
                        | "table" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            if !out.ends_with("\n\n") {
                                out.push_str("\n\n");
                            }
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
                        out.push_str(&t);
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
