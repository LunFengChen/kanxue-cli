//! 看雪正文页的网易易盾滑块兜底（纯 Rust，无外部进程）。
//!
//! 正文页被风控时会返回一个 200 的「安全验证」页：表单 POST 到
//! thread-<tid>-1.htm，字段 NECaptchaValidate。这里解析该页，跑本地易盾
//! 协议 + 模板匹配缺口识别，拿到 validate 后按
//! `<zone>_<slash_map(aes(validate::fp))>_v_i_1` 包装并提交。
//!
//! 一次通过后账号会话约 1 小时读全站正文都不再触发。

use anyhow::{bail, Context, Result};
use reqwest::blocking::Client as Http;
use reqwest::header::{HeaderValue, COOKIE};

use crate::client::BBS;
use crate::yidun;

/// 是否命中「安全验证」中间页。
pub fn is_captcha(html: &str) -> bool {
    html.contains("NECaptchaValidate") && html.contains("安全验证")
}

/// 从 thread-<tid>[-<page>].htm 里取 tid。
pub fn extract_tid(path: &str) -> Option<String> {
    let re = regex::Regex::new(r"thread-(\d+)").ok()?;
    re.captures(path).map(|c| c[1].to_string())
}

struct Gate {
    captcha_id: String,
    action: String,
    tid: String,
}

fn parse_gate(html: &str, tid_hint: &str) -> Gate {
    let cid_re = regex::Regex::new(r#"captchaId:\s*['"]([0-9a-f]+)['"]"#).unwrap();
    let action_re = regex::Regex::new(r#"<form[^>]+action="([^"]+)""#).unwrap();
    let tid_re = regex::Regex::new(r#"name="tid"\s+value="(\d+)""#).unwrap();
    let captcha_id = cid_re
        .captures(html)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| "e019d55cf18348519c201a0d2f80ebfb".to_string());
    let tid = tid_re
        .captures(html)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| tid_hint.to_string());
    let action = action_re
        .captures(html)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| format!("./thread-{}-1.htm", tid));
    Gate {
        captcha_id,
        action,
        tid,
    }
}

fn resolve_url(base: &str, action: &str) -> String {
    if action.starts_with("http://") || action.starts_with("https://") {
        return action.to_string();
    }
    let action = action.strip_prefix("./").unwrap_or(action);
    if let Some(rest) = action.strip_prefix('/') {
        return format!("{}/{}", BBS, rest);
    }
    match base.rfind('/') {
        Some(i) => format!("{}/{}", &base[..i], action),
        None => format!("{}/{}", BBS, action),
    }
}

fn post_unlock(http: &Http, cookie: &str, url: &str, tid: &str, wrapped: &str) -> Result<String> {
    let mut req = http
        .post(url)
        .form(&[("tid", tid), ("NECaptchaValidate", wrapped)]);
    if let Ok(v) = HeaderValue::from_str(cookie) {
        req = req.header(COOKIE, v);
    }
    let resp = req.send().with_context(|| format!("POST {}", url))?;
    let status = resp.status();
    let body = resp.text()?;
    if !status.is_success() {
        bail!("解锁表单返回 HTTP {}", status);
    }
    Ok(body)
}

/// 解开正文验证并返回解锁后的正文页。
///
/// 匿名会话也能解（易盾本地滑块 + 表单提交），但每个受保护帖子都要解一次；
/// 登录账号会话通过后整站正文约 1 小时免重复验证。
pub fn unlock(http: &Http, cookie: &str, page_url: &str, html: &str) -> Result<String> {
    let tid_hint = extract_tid(page_url).unwrap_or_default();
    let gate = parse_gate(html, &tid_hint);
    let post_url = resolve_url(page_url, &gate.action);

    let mut last = String::new();
    for attempt in 1..=2 {
        let sol = yidun::solve(&gate.captcha_id, page_url)
            .with_context(|| format!("第 {} 次易盾滑块识别失败", attempt))?;
        let wrapped = yidun::crypto::wrap_validate(&sol.validate, &sol.fp, &sol.zone_id);
        let body = post_unlock(http, cookie, &post_url, &gate.tid, &wrapped)?;
        if body.contains("主题不存在") || body.contains("帖子不存在") || body.contains("数据有问题")
        {
            bail!("主题不存在");
        }
        let failed = body.contains("滑动验证失败") || is_captcha(&body);
        let looks_like_thread = body.contains("postlist") || body.contains("id=\"message\"");
        if !failed && looks_like_thread && body.len() > 2000 {
            return Ok(body);
        }
        last = format!(
            "第 {} 次提交被拒（{} 字节，status 见上）",
            attempt,
            body.len()
        );
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    bail!("看雪安全验证未通过：{}", last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_only_real_captcha_page() {
        assert!(is_captcha(
            "<form action=\"thread-20378-1.htm\"><input name=\"NECaptchaValidate\"><h1>安全验证</h1></form>"
        ));
        assert!(!is_captcha("<html><div id=\"postlist\">正文</div></html>"));
        assert!(!is_captcha("<input name=\"NECaptchaValidate\">"));
        assert!(!is_captcha("<h1>安全验证</h1>"));
    }

    #[test]
    fn extracts_tid_from_thread_paths() {
        assert_eq!(
            extract_tid("thread-293855-1.htm").as_deref(),
            Some("293855")
        );
        assert_eq!(extract_tid("/thread-20378.htm").as_deref(), Some("20378"));
        assert_eq!(
            extract_tid("https://bbs.kanxue.com/thread-123-2.htm").as_deref(),
            Some("123")
        );
        assert_eq!(extract_tid("forum-4-1.htm"), None);
    }

    #[test]
    fn parses_kanxue_gate_form() {
        let html = r#"
            <form action="thread-20378-1.htm" method="post">
              <input type="hidden" name="tid" value="20378">
              <input type="hidden" name="NECaptchaValidate" value="">
            </form>
            <script>initNECaptcha({captchaId: 'e019d55cf18348519c201a0d2f80ebfb'})</script>
        "#;
        let g = parse_gate(html, "20378");
        assert_eq!(g.captcha_id, "e019d55cf18348519c201a0d2f80ebfb");
        assert_eq!(g.action, "thread-20378-1.htm");
        assert_eq!(g.tid, "20378");
    }

    #[test]
    fn resolves_relative_form_actions() {
        assert_eq!(
            resolve_url("https://bbs.kanxue.com/thread-1.htm", "./thread-1-1.htm"),
            "https://bbs.kanxue.com/thread-1-1.htm"
        );
        assert_eq!(
            resolve_url("https://bbs.kanxue.com/thread-1.htm", "/thread-1-1.htm"),
            "https://bbs.kanxue.com/thread-1-1.htm"
        );
        assert_eq!(
            resolve_url("https://bbs.kanxue.com/thread-1.htm", "https://x/y"),
            "https://x/y"
        );
    }
}
