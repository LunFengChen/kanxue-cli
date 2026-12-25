//! HTML → 结构化数据。版块/新帖/搜索页共用 tr.thread 行结构；
//! 主题页为 h3.subject + 首楼 message + tr.post 回帖行；热榜为 #arctilelist 表格。

use scraper::{Html, Selector};

use crate::client::BBS;

/// 规范链接助手（输出/JSON 用）。
pub fn thread_url(tid: u64) -> String {
    format!("{}/thread-{}.htm", BBS, tid)
}
pub fn user_url(uid: u64) -> String {
    format!("{}/user-home-{}.htm", BBS, uid)
}
pub fn forum_url(fid: u64) -> String {
    format!("{}/forum-{}-1.htm", BBS, fid)
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("valid selector")
}

fn text_of(el: &scraper::ElementRef) -> String {
    el.text()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn node_all_text(n: &ego_tree::NodeRef<scraper::Node>) -> String {
    n.descendants()
        .filter_map(|d| match d.value() {
            scraper::Node::Text(t) => Some(t.to_string()),
            _ => None,
        })
        .collect()
}

fn attr<'a>(el: &scraper::ElementRef<'a>, name: &str) -> Option<&'a str> {
    el.value().attr(name)
}

/// "336w" → 336000，"849" → 849，"1.2w" → 12000
pub fn parse_count(s: &str) -> u64 {
    let s = s.trim().replace(',', "");
    if let Some(w) = s.strip_suffix('w').or_else(|| s.strip_suffix('W')) {
        if let Ok(v) = w.parse::<f64>() {
            return (v * 10000.0) as u64;
        }
    }
    s.parse::<u64>().unwrap_or(0)
}

// ==================== 版块列表 ====================

#[derive(Debug, Clone, serde::Serialize)]
pub struct Forum {
    pub fid: u32,
    pub fup: u32,
    pub name: String,
    pub rank: u32,
    /// 版块第一页链接
    pub url: String,
}

/// 首页 `var forumlist = [...]`（JSON 数组文本）。
pub fn forum_list(html_src: &str) -> Vec<Forum> {
    let re = regex::Regex::new(r"(?s)var\s+forumlist\s*=\s*(\[.*?\])\s*;").unwrap();
    let Some(cap) = re.captures(html_src) else {
        return Vec::new();
    };
    let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(cap.get(1).unwrap().as_str())
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| {
            Some(Forum {
                fid: v.get("fid")?.as_u64()? as u32,
                fup: v.get("fup")?.as_u64()? as u32,
                name: v.get("name")?.as_str()?.to_string(),
                rank: v.get("rank")?.as_u64()? as u32,
                url: forum_url(v.get("fid")?.as_u64()?),
            })
        })
        .collect()
}

// ==================== 主题行（版块/新帖/搜索共用） ====================

#[derive(Debug, Clone, serde::Serialize)]
pub struct ThreadRow {
    pub tid: u64,
    pub title: String,
    pub top: u8,      // 0 普通, 1/2/3 置顶级
    pub digest: bool, // 精华
    pub author_uid: u64,
    pub author: String,
    pub created: String,
    pub last_uid: u64,
    pub last_user: String,
    pub last_date: String,
    pub views: u64,
    pub replies: u64,
    /// 主题链接
    pub url: String,
}

fn user_home_uid(href: &str) -> Option<u64> {
    let re = regex::Regex::new(r"user-home-(\d+)\.htm").unwrap();
    re.captures(href)?.get(1)?.as_str().parse().ok()
}

/// 解析一页 tr.thread 行。
pub fn thread_rows(html_src: &str) -> Vec<ThreadRow> {
    let doc = Html::parse_document(html_src);
    let row_sel = sel("tr.thread");
    let re_tid_href = regex::Regex::new(r"thread-(\d+)\.htm").unwrap();
    let re_thread_exact = regex::Regex::new(r"^thread-\d+\.htm$").unwrap();
    let re_top = regex::Regex::new(r"top_(\d)").unwrap();
    let re_icon_top = regex::Regex::new(r"icon-top-(\d)").unwrap();
    let re_last_date =
        regex::Regex::new(r"\d{4}-\d{1,2}-\d{1,2}[^\s]*|\d+分钟前|\d+小时前|\d+天前|\d+秒前")
            .unwrap();
    let mut out = Vec::new();
    for tr in doc.select(&row_sel) {
        let tid: u64 = attr(&tr, "data-tid")
            .and_then(|s| s.parse().ok())
            .or_else(|| {
                // 兜底：从行内 thread-N.htm 链接抠
                let a_sel = sel("a[href^='thread-'], a[href^=\"thread-\"]");
                tr.select(&a_sel).find_map(|a| {
                    re_tid_href
                        .captures(attr(&a, "href")?)?
                        .get(1)?
                        .as_str()
                        .parse()
                        .ok()
                })
            })
            .unwrap_or(0);
        if tid == 0 {
            continue;
        }

        // 标题：.subject 下第一个文本非空且 href 恰为 thread-N.htm 的 a
        let mut title = String::new();
        if let Some(subj) = tr.select(&sel(".subject")).next() {
            let a_sel = sel("a[href]");
            for a in subj.select(&a_sel) {
                let href = attr(&a, "href").unwrap_or("");
                if re_thread_exact.is_match(href) {
                    let t = text_of(&a);
                    if !t.is_empty() {
                        title = t;
                        break;
                    }
                }
            }
        }
        if title.is_empty() {
            continue;
        }

        // 置顶/精华
        let cls = attr(&tr, "class").unwrap_or("");
        let mut top = 0u8;
        if let Some(c) = re_top.captures(cls) {
            top = c.get(1).unwrap().as_str().parse().unwrap_or(0);
        }
        if top == 0 {
            if let Some(i) = tr.select(&sel("i[class*='icon-top-']")).next() {
                if let Some(c) = re_icon_top.captures(attr(&i, "class").unwrap_or("")) {
                    top = c.get(1).unwrap().as_str().parse().unwrap_or(0);
                }
            }
        }
        let digest = tr
            .select(&sel("[class*='icon-digest'], .icon-digest"))
            .next()
            .is_some()
            || cls.contains("digest");

        // 作者（第一行 hidden-sm 的 username）
        let mut author_uid = 0u64;
        let mut author = String::new();
        let mut created = String::new();
        let users: Vec<_> = tr.select(&sel("a.username[href*='user-home-']")).collect();
        if let Some(a) = users.first() {
            author_uid = attr(a, "href").and_then(user_home_uid).unwrap_or(0);
            author = text_of(a);
        }
        if let Some(d) = tr.select(&sel(".date")).next() {
            created = text_of(&d).trim_start_matches('・').to_string();
        }

        // 最后回复：最后一个 username（@xxx）+ 其后的日期文本
        let mut last_uid = 0u64;
        let mut last_user = String::new();
        let mut last_date = String::new();
        if let Some(a) = users.last() {
            if users.len() > 1 {
                last_uid = attr(a, "href").and_then(user_home_uid).unwrap_or(0);
                last_user = text_of(a).trim_start_matches('@').to_string();
                // 父容器文本里抠日期（"@X1天前" → "1天前"）
                if let Some(par) = a.parent() {
                    let t = node_all_text(&par);
                    if let Some(m) = re_last_date.find(&t) {
                        last_date = m.as_str().to_string();
                    }
                }
            }
        }

        // 浏览/回复数：.text-right 下前两个纯数字 span
        let mut views = 0u64;
        let mut replies = 0u64;
        if let Some(box_) = tr.select(&sel(".text-right")).next() {
            let nums: Vec<u64> = box_
                .select(&sel("span"))
                .filter_map(|s| {
                    let t = text_of(&s);
                    let t = t.trim();
                    if t.chars()
                        .all(|c| c.is_ascii_digit() || c == 'w' || c == 'W' || c == ',')
                        && !t.is_empty()
                    {
                        Some(parse_count(t))
                    } else {
                        None
                    }
                })
                .collect();
            if nums.len() >= 2 {
                views = nums[0];
                replies = nums[1];
            }
        }

        out.push(ThreadRow {
            tid,
            title,
            top,
            digest,
            author_uid,
            author,
            created,
            last_uid,
            last_user,
            last_date,
            views,
            replies,
            url: thread_url(tid),
        });
    }
    out
}

/// 推广/广告帖判定：官方小编号，或标题含招生培训类关键词。
pub fn is_promo(r: &ThreadRow) -> bool {
    if r.author.eq_ignore_ascii_case("editor") {
        return true;
    }
    let re = regex::Regex::new(
        r"招生|培训|课程|高级班|实战班|集训营|训练营|招募|招聘|内推|代理|合作代理",
    )
    .unwrap();
    re.is_match(&r.title)
}

/// 页面里出现的最大页码（forum-N-M.htm / thread-T-M.htm / ?page=M）。
pub fn max_page(html_src: &str, kind: &str, id: u64) -> u32 {
    let pat = match kind {
        "forum" => format!(r"forum-{}-(\d+)\.htm", id),
        "thread" => format!(r"thread-{}-(\d+)\.htm", id),
        _ => r"[?&]page=(\d+)".to_string(),
    };
    max_page_pat(html_src, &pat)
}

/// 用自定义正则（含一个捕获组=页码）取页面最大页码；取不到返回 1。
pub fn max_page_pat(html_src: &str, pat: &str) -> u32 {
    let re = regex::Regex::new(pat).unwrap();
    re.captures_iter(html_src)
        .filter_map(|c| c.get(1).unwrap().as_str().parse::<u32>().ok())
        .max()
        .unwrap_or(1)
}

// ==================== 主题页 ====================

#[derive(Debug, Clone, serde::Serialize)]
pub struct Post {
    pub pid: u64,
    pub uid: u64,
    pub username: String,
    pub floor: u32,
    pub date: String,
    pub likes: u32,
    /// markdown 原文或 html_to_md 后的正文
    pub content: String,
    pub is_op: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ThreadPage {
    pub tid: u64,
    pub title: String,
    pub author_uid: u64,
    pub author: String,
    pub created: String,
    pub views: u64,
    pub replies: u64,
    pub digest: bool,
    pub top: u8,
    pub content: String,
    pub posts: Vec<Post>,
    pub max_page: u32,
    /// 正文被「回复可见」锁定
    pub locked: bool,
    /// 主题链接
    pub url: String,
}

fn first_text(doc: &Html, s: &str) -> String {
    doc.select(&sel(s))
        .next()
        .map(|e| text_of(&e))
        .unwrap_or_default()
}

fn html_inner_md(el: &scraper::ElementRef) -> String {
    let frag = Html::parse_fragment(&el.inner_html());
    crate::fmt::html_to_md(&frag)
}

/// 解析 thread-N.htm（含 -page 后缀亦可，tid 从 URL/参数传入更稳）。
pub fn parse_thread(html_src: &str, tid: u64) -> ThreadPage {
    let doc = Html::parse_document(html_src);

    let title = first_text(&doc, "h3.subject");

    // 头部区 = 首个楼主正文（isfirst message）之前的 HTML 片段：
    // h3.subject + 作者行 + 日期 + 浏览数都在里面，手机/桌面双份但值相同。
    let cutoff = html_src
        .find("isfirst=\"1\"")
        .or_else(|| html_src.find("tr class=\"post\""))
        .or_else(|| html_src.find("js-message-markdown"))
        .unwrap_or(html_src.len());
    // 头部再收窄到首个 <h3（标题）起，排除导航/面包屑噪声
    let h3pos = html_src.find("<h3").unwrap_or(0).min(cutoff);
    let head = Html::parse_fragment(&html_src[h3pos..cutoff]);

    let mut author_uid = 0u64;
    let mut author = String::new();
    let mut created = String::new();
    let mut views = 0u64;
    let mut replies = 0u64;

    // 作者：头部里第一个文本非空的 user-home 链接（img 链接文本为空会跳过）
    for a in head.select(&sel("a[href*='user-home-']")) {
        let t = text_of(&a);
        if !t.is_empty() {
            author_uid = attr(&a, "href").and_then(user_home_uid).unwrap_or(0);
            author = t;
            break;
        }
    }
    // 日期：span.date 文本里抠 YYYY-M-D HH:MM（可能带"发表于："前缀）
    if let Some(d) = head.select(&sel("span.date")).next() {
        let t = text_of(&d);
        let dre = regex::Regex::new(r"\d{4}-\d{1,2}-\d{1,2}\s+\d{1,2}:\d{2}").unwrap();
        created = dre.find(&t).map(|m| m.as_str().to_string()).unwrap_or(t);
    }
    // 浏览数：头部里 svg 图标紧邻的数字 span（与版块行同构）
    for sp in head.select(&sel("svg + span")) {
        let t = text_of(&sp);
        let t = t.trim();
        if !t.is_empty()
            && t.chars()
                .all(|c| c.is_ascii_digit() || c == 'w' || c == 'W' || c == ',')
        {
            views = parse_count(t);
            break;
        }
    }
    // 兜底：头部 .text-right 下第一个纯数字 span
    if views == 0 {
        'outer: for box_ in head.select(&sel(".text-right")) {
            for sp in box_.select(&sel("span")) {
                let t = text_of(&sp);
                let t = t.trim();
                if !t.is_empty()
                    && t.chars()
                        .all(|c| c.is_ascii_digit() || c == 'w' || c == 'W' || c == ',')
                {
                    views = parse_count(t);
                    break 'outer;
                }
            }
        }
    }
    // 回复数："最新回复（N)" 的 .posts（在正文之后，全局取首个）
    if let Some(e) = doc.select(&sel(".posts")).next() {
        let n = parse_count(&text_of(&e));
        if n > 0 {
            replies = n;
        }
    }

    // 正文：优先首楼 textarea.js-message-markdown（markdown 原文）
    let mut content = String::new();
    let mut op_is_md = false;
    if let Some(ta) = doc.select(&sel("textarea.js-message-markdown")).next() {
        content = ta.text().collect::<String>().trim().to_string();
        op_is_md = true;
    }
    if content.is_empty() {
        // rich html 首楼
        if let Some(m) = doc
            .select(&sel("div.message_rich_type, div.message"))
            .next()
        {
            content = html_inner_md(&m);
        }
    }
    let _ = op_is_md;

    // 标题前缀判断精华/置顶：title 或 body 顶部标记
    let digest = title.contains("精") || html_src.contains("icon-digest");
    let top = if html_src.contains("icon-top-") { 1 } else { 0 };

    // 回帖行
    let mut posts = Vec::new();
    for tr in doc.select(&sel("tr.post[data-pid]")) {
        let pid: u64 = attr(&tr, "data-pid")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if pid == 0 {
            continue;
        }
        // 作者：.username_box[data-uid]（a 或 span，兼有 uid 与名字）
        let mut uid = 0u64;
        let mut uname = String::new();
        if let Some(a) = tr.select(&sel(".username_box[data-uid]")).next() {
            uid = attr(&a, "data-uid")
                .and_then(|s| s.parse().ok())
                .or_else(|| attr(&a, "href").and_then(user_home_uid))
                .unwrap_or(0);
            uname = text_of(&a);
        }
        if uname.is_empty() {
            // 兜底：行内第一个文本非空的 user-home 链接（跳过头像 img 链接）
            for a in tr.select(&sel("a[href*='user-home-']")) {
                let t = text_of(&a);
                if !t.is_empty() {
                    uid = attr(&a, "href").and_then(user_home_uid).unwrap_or(uid);
                    uname = t;
                    break;
                }
            }
        }
        if uid == 0 {
            if let Some(a) = tr.select(&sel("[data-uid]")).next() {
                uid = attr(&a, "data-uid")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            }
        }
        let floor = tr
            .select(&sel(".floor"))
            .next()
            .and_then(|e| text_of(&e).parse::<u32>().ok())
            .unwrap_or(0);
        let date = tr
            .select(&sel("span.date"))
            .next()
            .map(|e| text_of(&e))
            .unwrap_or_default();
        let likes = tr
            .select(&sel(".thumb_num"))
            .next()
            .map(|e| text_of(&e).parse::<u32>().unwrap_or(0))
            .unwrap_or(0);
        // 正文：md 原文优先，否则 rich html → md
        let mut body = String::new();
        if let Some(ta) = tr.select(&sel("textarea.js-message-markdown")).next() {
            body = ta.text().collect::<String>().trim().to_string();
        }
        if body.is_empty() {
            if let Some(m) = tr.select(&sel("div.message_rich_type, div.message")).next() {
                body = html_inner_md(&m);
            }
        }
        posts.push(Post {
            pid,
            uid,
            username: uname,
            floor,
            date,
            likes,
            content: body,
            is_op: false,
        });
    }

    // 锁标记：textarea 拿到全量 markdown 时不算锁定（页面上的锁只是前端遮罩）；
    // 富文本正文被服务端截断时，content 会带「回复或点赞可查看完整内容」占位。
    let locked =
        crate::fmt::is_locked(&content) || (content.is_empty() && crate::fmt::is_locked(html_src));
    ThreadPage {
        tid,
        title,
        author_uid,
        author,
        created,
        views,
        replies,
        digest,
        top,
        content,
        posts,
        max_page: max_page(html_src, "thread", tid),
        locked,
        url: thread_url(tid),
    }
}

// ==================== 热榜 ====================

#[derive(Debug, Clone, serde::Serialize)]
pub struct HotRow {
    pub rank: u32,
    pub tid: u64,
    pub title: String,
    pub uid: u64,
    pub username: String,
    pub heat: u64,
    /// 主题链接
    pub url: String,
}

/// thread-hotlist-all-{0..3}.htm：0月 1季 2年 3周
pub fn hot_rows(html_src: &str) -> Vec<HotRow> {
    let doc = Html::parse_document(html_src);
    let re_tid = regex::Regex::new(r"thread-(\d+)\.htm").unwrap();
    let mut out = Vec::new();
    for tr in doc.select(&sel("#arctilelist tr, table.table tbody tr")) {
        let tds: Vec<_> = tr.select(&sel("td")).collect();
        if tds.len() < 4 {
            continue;
        }
        let rank = text_of(&tds[0]).parse::<u32>().unwrap_or(0);
        let a_t = tds[1].select(&sel("a[href*='thread-']")).next();
        let a_u = tds[2].select(&sel("a[href*='user-home-']")).next();
        let (Some(a_t), Some(a_u)) = (a_t, a_u) else {
            continue;
        };
        let tid = attr(&a_t, "href")
            .and_then(|h| re_tid.captures(h)?.get(1)?.as_str().parse().ok())
            .unwrap_or(0);
        out.push(HotRow {
            rank,
            tid,
            title: text_of(&a_t),
            uid: attr(&a_u, "href").and_then(user_home_uid).unwrap_or(0),
            username: text_of(&a_u),
            heat: parse_count(&text_of(&tds[3])),
            url: thread_url(tid),
        });
    }
    out
}
