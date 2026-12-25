//! bbs.kanxue.com 客户端（XiunoBBS 4.0 定制）。
//!
//! 两类接口：
//! - HTML 页：forum-/thread-/homepage-/new-/search-*.htm，服务端渲染，scraper 解析；
//! - JSON 端点：user-*.htm / *_sort_index-*.htm，返回 {"code":"0","message":...}，
//!   POST 一律带 X-Requested-With: XMLHttpRequest，表单字段附 csrf_token（bbs_token cookie）。
//!
//! 匿名可读：首页/版块/主题/用户主页/排行/动态；
//! 登录（cookie）后：搜索、新主题 feed、发帖回帖、点赞收藏关注、签到、收藏列表。

use anyhow::{bail, Context, Result};
use reqwest::blocking::Client as Http;
use reqwest::header::{HeaderMap, HeaderValue, COOKIE};
use serde_json::Value;

use crate::auth;

pub const BBS: &str = "https://bbs.kanxue.com";
pub const WWW: &str = "https://www.kanxue.com";

fn browser_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        "accept",
        HeaderValue::from_static(
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,*/*;q=0.8",
        ),
    );
    h.insert(
        "accept-language",
        HeaderValue::from_static("zh-CN,zh;q=0.9,en;q=0.8"),
    );
    h.insert(
        "sec-ch-ua",
        HeaderValue::from_static("\"Chromium\";v=\"131\", \"Not_A Brand\";v=\"24\""),
    );
    h.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
    h.insert("sec-ch-ua-platform", HeaderValue::from_static("\"Linux\""));
    h.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
    h.insert("sec-fetch-mode", HeaderValue::from_static("navigate"));
    h.insert("sec-fetch-dest", HeaderValue::from_static("document"));
    h.insert("upgrade-insecure-requests", HeaderValue::from_static("1"));
    h.insert(
        "User-Agent",
        HeaderValue::from_static(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        ),
    );
    h
}

fn bbs_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{}", path)
    }
}

/// 代理：KANXUE_PROXY 优先，其次标准 HTTPS_PROXY / ALL_PROXY。
/// 池地址形如 `http://user:pass@host:port`（HTTP CONNECT）。
pub(crate) fn proxy_from_env() -> Option<String> {
    [
        "KANXUE_PROXY",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .iter()
    .find_map(|k| std::env::var(k).ok())
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
}

fn http_builder() -> Result<reqwest::blocking::ClientBuilder> {
    let mut builder = Http::builder()
        .default_headers(browser_headers())
        .connect_timeout(std::time::Duration::from_secs(10));
    if let Some(url) = proxy_from_env() {
        builder = builder.proxy(reqwest::Proxy::all(&url)?);
    }
    Ok(builder)
}

pub struct KxClient {
    http: Http,
    /// bbs.kanxue.com Cookie 头值；空 = 匿名
    cookie: String,
}

impl KxClient {
    /// cookie 可为空（匿名）。
    pub fn new(cookie: &str) -> Result<Self> {
        Ok(Self {
            http: http_builder()?
                .redirect(reqwest::redirect::Policy::limited(10))
                .build()?,
            cookie: cookie.to_string(),
        })
    }

    /// 匿名客户端。
    pub fn anon() -> Result<Self> {
        Self::new("")
    }

    /// 由账号名构造（读操作也可用，带上登录态拿全量数据）。
    pub fn for_account(name: Option<&str>) -> Result<Self> {
        match auth::resolve(name) {
            Ok((_, acc)) => Self::new(&acc.cookie),
            Err(_) => Self::anon(),
        }
    }

    /// 是否持有登录 cookie（粗判：含 bbs_sid 且不只匿名会话无法区分，
    /// 真正校验走 check_login）。
    pub fn has_cookie(&self) -> bool {
        !self.cookie.is_empty() && self.cookie.contains("bbs_sid=")
    }

    fn with_cookie(
        &self,
        mut req: reqwest::blocking::RequestBuilder,
    ) -> reqwest::blocking::RequestBuilder {
        if !self.cookie.is_empty() {
            if let Ok(v) = HeaderValue::from_str(&self.cookie) {
                req = req.header(COOKIE, v);
            }
        }
        req
    }

    /// GET HTML 页，返回正文文本。path 形如 "forum-4-2.htm?orderby=tid&digest=0"。
    /// 正文页命中「安全验证」时本地解易盾滑块并提交，返回解锁后的正文。
    pub fn page(&self, path: &str) -> Result<String> {
        let html = self.page_once(path)?;
        if crate::captcha::is_captcha(&html) {
            let url = if path.starts_with("http") {
                path.to_string()
            } else {
                format!("{}{}", BBS, bbs_path(path))
            };
            eprintln!("检测到看雪安全验证，本地解易盾滑块…");
            return crate::captcha::unlock(&self.http, &self.cookie, &url, &html);
        }
        Ok(html)
    }

    fn page_once(&self, path: &str) -> Result<String> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{}{}", BBS, bbs_path(path))
        };
        let r = self
            .with_cookie(self.http.get(&url))
            .send()?
            .error_for_status()
            .with_context(|| format!("GET {}", url))?;
        Ok(r.text()?)
    }

    /// GET JSON 端点（user-*.htm 系）。返回 {code,message} 原始 Value。
    pub fn api_get(&self, path: &str) -> Result<Value> {
        self.get_json(&format!("{}{}", BBS, bbs_path(path)), "JSON 端点")
    }

    /// www.kanxue.com JSON 端点（门户文章/专栏 feed：index-thread_list-{cat}-{page}.htm）。
    /// 匿名可用；cookie 顺带带上无害。
    pub fn www_api_get(&self, path: &str) -> Result<Value> {
        let p = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{}", path)
        };
        self.get_json(&format!("{}{}", WWW, p), "www JSON 端点")
    }

    fn get_json(&self, url: &str, what: &str) -> Result<Value> {
        let d: Value = self
            .with_cookie(self.http.get(url))
            .send()?
            .error_for_status()
            .with_context(|| format!("GET {}", url))?
            .json()
            .with_context(|| format!("{}响应非 JSON", what))?;
        Ok(d)
    }

    /// POST 表单到 JSON 端点。params 为 k=v 对；未自带 csrf_token 时补 bbs_token。
    /// thumbs_up 等接口要求的是页面 <meta name="csrf-token">，由调用方显式带进来。
    pub fn api_post(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}{}", BBS, bbs_path(path));
        let mut form: Vec<(String, String)> = params
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let has_csrf = form.iter().any(|(k, _)| k == "csrf_token");
        if !has_csrf {
            if let Some(tok) = auth::cookie_value(&self.cookie, "bbs_token") {
                form.push(("csrf_token".into(), tok));
            }
        }
        let d: Value = self
            .with_cookie(
                self.http
                    .post(&url)
                    .header("X-Requested-With", "XMLHttpRequest")
                    .form(&form),
            )
            .send()?
            .error_for_status()
            .with_context(|| format!("POST {}", url))?
            .json()
            .context("写接口响应非 JSON")?;
        Ok(d)
    }

    /// POST 到 HTML 页（回帖：POST thread-N.htm 表单，服务端回 JSON {code,message}）。
    pub fn post_page_form(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        self.api_post(path, params)
    }

    /// 校验 {code,message}：code=="0" 成功；否则 bail message。
    /// 返回 message 字段（可能是对象/数组/字符串）。
    pub fn checked(d: Value) -> Result<Value> {
        let code = d
            .get("code")
            .map(|c| {
                c.as_str()
                    .map(|s| s.to_string())
                    .or_else(|| c.as_i64().map(|i| i.to_string()))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if code == "0" {
            return Ok(d.get("message").cloned().unwrap_or(Value::Null));
        }
        let msg = d
            .get("message")
            .and_then(|m| m.as_str())
            .map(|s| s.to_string())
            .or_else(|| d.get("message").map(|m| m.to_string()))
            .unwrap_or_else(|| format!("code={}", code));
        bail!("{}", msg)
    }

    /// 便捷：api_post + checked。
    pub fn post_checked(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        Self::checked(self.api_post(path, params)?)
    }

    // ================= JSON 端点 =================

    /// 用户概况：uid/username/threads/posts/digests/golds/rank/ripport/avatar/时间
    pub fn user_public(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_get(&format!("/user-public_json-{}.htm", uid))?)
    }

    /// 用户境界组：level/group/points/fans/follows/is_signined/cert_list
    pub fn user_gid(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_get(&format!("/user-get_gid-{}.htm", uid))?)
    }

    /// 用户修炼进度：realm/next_realm/progress/tech_score
    pub fn user_cultivation(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_get(&format!("/user-get_cultivation-{}.htm", uid))?)
    }

    /// 用户能力雷达：逆向/漏洞/渗透/开发/KCTF/杂项 + threadlist
    pub fn user_radar(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_get(&format!("/user-get_radar_chart-{}.htm", uid))?)
    }

    /// 全站动态 feed（匿名）：[{uid,tid,username,subject,event}]
    pub fn dynamic(&self) -> Result<Value> {
        Self::checked(self.api_get("/user-dynamic.htm")?)
    }

    /// 用户主题列表（首页，约 9 条）：{maxpage,totalcount,threadlist[]}
    pub fn user_threads(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_post("/user-hthread.htm", &[("uid", uid)])?)
    }

    /// 用户回帖列表：{postlist[]}，含 message/message_fmt 内容
    pub fn user_replies(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_post("/user-postlist.htm", &[("uid", uid)])?)
    }

    /// 用户精华主题：{threadlist[]}
    pub fn user_digests(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_post("/user-digest.htm", &[("uid", uid)])?)
    }

    /// 用户收藏（需登录）：message 为对象，values 为条目
    pub fn user_collection(&self, uid: &str) -> Result<Value> {
        Self::checked(self.api_post("/user-user_collect.htm", &[("uid", uid)])?)
    }

    /// 积分排行：type 0全部 1日 2月 3年；返回 [{uid,username,points}]
    pub fn points_rank(&self, kind: &str, page: u32) -> Result<Value> {
        let t = match kind {
            "day" | "d" | "日" => "1",
            "month" | "m" | "月" => "2",
            "year" | "y" | "年" => "3",
            _ => "0",
        };
        Self::checked(self.api_post(&format!("/user-points_sort_index-{}-{}.htm", t, page), &[])?)
    }

    /// 签到状态：{"code":"1","message":"未签到"} 或已签
    pub fn signin_status(&self) -> Result<Value> {
        let d = self.api_get("/user-is_signin.htm")?;
        Ok(d)
    }

    /// 执行签到（需登录）
    pub fn signin(&self) -> Result<Value> {
        self.post_checked("/user-signin.htm", &[])
    }

    /// 从页面 HTML 里取 `<meta name="csrf-token">`（thumbs_up 等插件校验这个，
    /// 而不是 bbs_token cookie——直接用 bbs_token 会报 Token check error）。
    pub fn meta_csrf(html: &str) -> Option<String> {
        let re = regex::Regex::new(r#"<meta name="csrf-token" content="([0-9a-f]+)""#).ok()?;
        re.captures(html).map(|c| c[1].to_string())
    }

    /// 取某主题页的新鲜 meta csrf token（GET 正文页，必要时先解易盾）。
    pub fn thumb_csrf_token(&self, tid: &str) -> Result<String> {
        let html = self.page(&format!("thread-{}.htm", tid))?;
        Self::meta_csrf(&html).with_context(|| format!("thread-{} 页面未找到 csrf-token meta", tid))
    }

    /// thumbs_up 结果校验：code 0 成功（message 为送出的雪币数）；
    /// code 1 = 已点赞过，也按成功处理返回 message，便于幂等/解锁判定。
    fn checked_thumb(d: Value) -> Result<Value> {
        let code = d
            .get("code")
            .map(|c| {
                c.as_str()
                    .map(|s| s.to_string())
                    .or_else(|| c.as_i64().map(|i| i.to_string()))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if code == "0" || code == "1" {
            return Ok(d.get("message").cloned().unwrap_or(Value::Null));
        }
        Self::checked(d)
    }

    /// 主题点赞/赞赏：{threadid,type:1,page,golds,comments} + 页面 meta csrf。
    /// golds 0~10（0 = 纯点赞）；comments 为赞赏留言，服务端的赞赏记录会带上。
    pub fn like_thread(&self, tid: &str, page: u32, golds: u32, comments: &str) -> Result<Value> {
        if golds > 10 {
            bail!("golds 最多 10（站点限制）");
        }
        let csrf = self.thumb_csrf_token(tid)?;
        let page_s = page.to_string();
        let golds_s = golds.to_string();
        Self::checked_thumb(self.api_post(
            "/thumbs_up-thumbs.htm",
            &[
                ("threadid", tid),
                ("type", "1"),
                ("page", &page_s),
                ("golds", &golds_s),
                ("comments", comments),
                ("csrf_token", &csrf),
            ],
        )?)
    }

    /// 回帖点赞：{threadid,type:2,praised_uid,pid,page} + 页面 meta csrf。
    pub fn like_post(&self, tid: &str, praised_uid: &str, pid: &str, page: u32) -> Result<Value> {
        let csrf = self.thumb_csrf_token(tid)?;
        let page_s = page.to_string();
        Self::checked_thumb(self.api_post(
            "/thumbs_up-thumbs.htm",
            &[
                ("threadid", tid),
                ("praised_uid", praised_uid),
                ("pid", pid),
                ("type", "2"),
                ("page", &page_s),
                ("csrf_token", &csrf),
            ],
        )?)
    }

    /// 收藏开关（toggle）：POST thread-favorite-{tid}.htm 空表单
    pub fn favorite(&self, tid: &str) -> Result<Value> {
        self.post_checked(&format!("/thread-favorite-{}.htm", tid), &[])
    }

    /// 关注开关（toggle）：{followed_uid}；code0=已关注 code1=已取消
    pub fn follow(&self, uid: &str) -> Result<Value> {
        self.post_checked("/user-follow.htm", &[("followed_uid", uid)])
    }

    /// 回帖：走页面快速回帖表单 POST post-create-{tid}-1.htm。
    /// 字段 doctype=1（富文本）、return_html=1、quotepid（0=不引用）、message；
    /// 服务端返回 {code, message}，成功时 message 是新增回帖行的 HTML。
    pub fn reply(&self, tid: &str, message: &str, quotepid: Option<&str>) -> Result<Value> {
        let q = quotepid.filter(|s| !s.is_empty()).unwrap_or("0");
        self.post_checked(
            &format!("/post-create-{}-1.htm", tid),
            &[
                ("doctype", "1"),
                ("return_html", "1"),
                ("quotepid", q),
                ("message", message),
            ],
        )
    }

    /// 登录态自检：GET 首页看 `var islogin = 'N'`（N>0 即登录，值即 uid）。
    /// my.htm 对 SSO 会话会 302，不可靠；首页 islogin 是权威标志。
    /// 返回 (logged_in, uid_or_empty)。
    pub fn check_login(&self) -> (bool, String) {
        let url = format!("{}/", BBS);
        let r = self.with_cookie(self.http.get(&url)).send();
        match r {
            Ok(resp) => {
                let html = resp.text().unwrap_or_default();
                let re = regex::Regex::new(r"var\s+islogin\s*=\s*'(\d+)'").unwrap();
                if let Some(c) = re.captures(&html) {
                    let uid = c.get(1).unwrap().as_str().to_string();
                    let logged = uid != "0" && !uid.is_empty();
                    return (logged, if logged { uid } else { String::new() });
                }
                (false, String::new())
            }
            Err(_) => (false, String::new()),
        }
    }

    /// passport_token → bbs 会话（SSO）：
    /// GET index.htm?token=<passport_token>，从 Set-Cookie 收 bbs_sid/bbs_token/cookie_test。
    /// 返回可直接当 Cookie 头的整串。token 免 cookie、一次性。
    pub fn sso_login(passport_token: &str) -> Result<String> {
        // token 消费返回 302→index.htm，Set-Cookie 在 302 上——禁止跟随重定向
        let http = http_builder()?
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let url = format!("{}/index.htm?token={}", BBS, passport_token);
        let resp = http.get(&url).send()?;
        if !(resp.status().is_success() || resp.status().is_redirection()) {
            bail!("SSO 请求失败：HTTP {}", resp.status());
        }
        let mut kv: Vec<(String, String)> = Vec::new();
        for sc in resp.headers().get_all(reqwest::header::SET_COOKIE) {
            let s = sc.to_str().unwrap_or("");
            // 形如 "bbs_sid=xxx; expires=...; HttpOnly" —— 取第一段 k=v
            if let Some(pair) = s.split(';').next() {
                if let Some((k, v)) = pair.split_once('=') {
                    let (k, v) = (k.trim().to_string(), v.trim().to_string());
                    if !v.is_empty() && v != "deleted" {
                        // 同名后者覆盖（token 接口会先发 deleted 再发真值）
                        if let Some(e) = kv.iter_mut().find(|(ek, _)| *ek == k) {
                            e.1 = v;
                        } else {
                            kv.push((k, v));
                        }
                    }
                }
            }
        }
        let need = ["bbs_sid", "bbs_token", "cookie_test"];
        for n in need {
            if !kv.iter().any(|(k, _)| k == n) {
                bail!("SSO 换取 bbs 会话失败：缺少 {}（token 可能已过期）", n);
            }
        }
        Ok(kv
            .iter()
            .map(|(k, v)| format!("{}={}", k, v))
            .collect::<Vec<_>>()
            .join("; "))
    }
}
