//! kanxue —— 看雪安全社区（bbs.kanxue.com）命令行客户端
//!
//! 逆向/安全论坛的完整 CLI：版块、主题、回帖、用户、排行、热榜、动态、
//! 搜索（登录）、发帖回帖、点赞收藏关注、签到、个人中心。
//! 数据来自 bbs.kanxue.com 的 HTML 页 + user-*.htm JSON 端点（XiunoBBS 4.0 定制）。

mod auth;
mod captcha;
mod client;
mod fmt;
mod parse;
mod yidun;

use anyhow::{bail, Context, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use client::KxClient;
use rand::Rng;
use serde_json::{json, Value};
use std::io::{self, Read, Write};

const HELP_TPL: &str = "\
kanxue —— 看雪安全社区 CLI

用法：kanxue <命令> [选项]

全局选项：
  -j, --json       输出原始 JSON
  -a, --account    指定账号（默认激活账号；读操作未登录也可匿名）
  --anon           强制匿名游客（忽略 -a 与激活账号，只读操作）

浏览（匿名可用）：
  forums                          版块目录（树形）
  forum <fid> [-p N] [--digest]   版块主题列表（--sort tid=最新发表 lastpid=最新回复，默认过滤推广）
  thread <tid> [-p N]             主题详情 + 回帖（-p 翻页）
  user <uid>                      用户主页聚合（概况/境界/雷达）
  user-threads <uid>              用户发布的主题
  user-replies <uid>              用户的回帖
  user-digests <uid>              用户的精华主题
  rank [all|day|month|year]       积分排行
  hot [week|month|quarter|year]   热榜
  dynamic                         全站最新动态
  articles [栏目] [-p N]          www 门户文章/专栏 feed（不带栏目=全部分类概览）

登录后可用：
  search <关键词> [--fid N]       搜索主题
  new [threads|posts|digests]     新主题/最新回复/最新精华 feed（也可传 tid|lastpid|digest）
  collection [uid]                收藏列表（默认自己）
  me                              当前登录用户信息
  signin                          每日签到

写操作（消耗雪币/积分，谨慎）：
  post <fid> <标题> [内容|-]       发新帖（内容省略则 stdin 读入）
  reply <tid> <内容|-> [--quote <pid>]  回帖
  like <tid> [--golds N] [--comment S]  给主题点赞/赞赏（0=纯点赞）
  like-post <tid> <pid>           给回帖点赞
  favorite <tid>                  收藏/取消收藏（toggle）
  follow <uid>                    关注/取消关注（toggle）

黑名单（本地生效，不影响服务器）：
  block <uid|用户名>               拉黑：其主题/回帖从 forum/new/search 等列表过滤
  unblock <uid|用户名>             解除拉黑
  blocked                        查看黑名单

账号：
  auth login [name]               粘贴 bbs.kanxue.com cookie 完成登录
  auth list / use <name> / status / logout [name]

站点：bbs.kanxue.com 社区 · www.kanxue.com 文章 · passport.kanxue.com 登录
登录方式：浏览器登录后复制 bbs.kanxue.com 的 Cookie 整串粘贴
（账密登录有网易易盾验证码，CLI 不自动登录）。
";

#[derive(Parser)]
#[command(
    name = "kanxue",
    version,
    disable_help_flag = true,
    disable_version_flag = true
)]
struct Cli {
    #[command(flatten)]
    help: HelpFlag,
    #[arg(short = 'j', long = "json", global = true)]
    json: bool,
    #[arg(short = 'a', long = "account", global = true)]
    account: Option<String>,
    /// 强制匿名游客：忽略 -a 与激活账号（只读操作）
    #[arg(long = "anon", global = true)]
    anon: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Args)]
struct HelpFlag {
    /// 显示帮助
    #[arg(long = "help", short = 'h', action = clap::ArgAction::Help, help_heading = "选项")]
    help: Option<bool>,
    /// 显示版本
    #[arg(long = "version", short = 'V', action = clap::ArgAction::Version, help_heading = "选项")]
    version: Option<bool>,
}

#[derive(Subcommand)]
enum Cmd {
    /// 账号管理
    Auth {
        #[command(subcommand)]
        cmd: AuthCmd,
    },
    /// 版块目录（树形）
    Forums,
    /// 版块主题列表
    Forum {
        /// 版块 fid（forums 查看）
        fid: u32,
        /// 页数（默认 1，上限 50）
        #[arg(short = 'p', long = "pages", default_value_t = 1)]
        pages: u32,
        /// 起始页（默认 1）；-p 为拉取页数，如 --page 5 -p 2 = 第 5~6 页
        #[arg(long = "page", default_value_t = 1)]
        page: u32,
        /// 只看精华
        #[arg(long)]
        digest: bool,
        /// 排序：tid|new=最新发表（按发布时间），lastpid|reply=最新回复（默认）
        #[arg(long = "sort", value_name = "tid|lastpid")]
        sort: Option<String>,
        /// 包含推广/广告帖（默认过滤 Editor 及招生培训类）
        #[arg(long)]
        ads: bool,
    },
    /// 主题详情 + 回帖
    Thread {
        tid: u64,
        /// 回帖翻页数（默认全部已加载页，最多 20）
        #[arg(short = 'p', long = "pages", default_value_t = 0)]
        pages: u32,
        /// 只输出楼主正文（不含回帖）
        #[arg(long = "op-only")]
        op_only: bool,
    },
    /// 本地易盾滑块自检（默认易盾官网 demo，注意频率）
    CaptchaTest {
        /// 连续测试轮数
        #[arg(long, default_value_t = 1)]
        rounds: u32,
        /// 易盾 captchaId
        #[arg(long, default_value = "4ee324321f2e45c788dfd4773c3a1f76")]
        captcha_id: String,
        /// 页面 referer
        #[arg(long, default_value = "https://dun.163.com/trial/jigsaw")]
        referer: String,
    },
    /// 用户主页聚合信息
    User { uid: u64 },
    /// 用户发布的主题
    UserThreads { uid: u64 },
    /// 用户的回帖
    UserReplies { uid: u64 },
    /// 用户的精华主题
    UserDigests { uid: u64 },
    /// 积分排行
    Rank {
        /// all|day|month|year（默认 all）
        kind: Option<String>,
        #[arg(short = 'p', long = "page", default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// 热榜
    Hot {
        /// week|month|quarter|year（默认 week）
        period: Option<String>,
    },
    /// 全站最新动态
    Dynamic,
    /// www 门户文章/专栏 feed。栏目：资讯/逆向/移动/漏洞/开发/IoT/WEB/CTF/业务安全/AI 或数字 id；不带=全部分类
    Articles {
        /// 栏目名或 id（0资讯 1逆向 2移动 3漏洞 4开发 5IoT 6WEB 7CTF 9业务安全 13AI）
        cate: Option<String>,
        #[arg(short = 'p', long = "page", default_value_t = 1)]
        page: u32,
    },
    /// 搜索主题（需登录）
    Search {
        keyword: String,
        /// 限定版块 fid
        #[arg(long)]
        fid: Option<u32>,
    },
    /// 新主题/最新回复/最新精华 feed（需登录）
    New {
        /// threads|posts|digests（默认 threads）
        kind: Option<String>,
        #[arg(short = 'p', long = "pages", default_value_t = 1)]
        pages: u32,
        /// 起始页（默认 1）
        #[arg(long = "page", default_value_t = 1)]
        page: u32,
        /// 包含推广/广告帖（默认过滤）
        #[arg(long)]
        ads: bool,
    },
    /// 收藏列表（默认自己，需登录）
    Collection { uid: Option<u64> },
    /// 当前登录用户
    Me,
    /// 每日签到
    Signin,
    /// 发新帖（需登录；内容 - 表示 stdin）
    Post {
        fid: u32,
        title: String,
        content: Option<String>,
        /// 标记为精华申请 / 所属版块扩展参数预留
        #[arg(long)]
        digest: bool,
    },
    /// 回帖（需登录；内容 - 表示 stdin）
    Reply {
        tid: u64,
        content: String,
        /// 引用某楼层 pid
        #[arg(long)]
        quote: Option<u64>,
    },
    /// 给主题点赞/赞赏（需登录；golds 0=纯点赞，1~10=赏雪币）
    Like {
        tid: u64,
        /// 雪币数量 0-10（默认 0，纯点赞不花币）
        #[arg(long, default_value_t = 0)]
        golds: u32,
        /// 赞赏留言（站点 UI 默认文案）
        #[arg(long, default_value = "为你点赞！")]
        comment: String,
    },
    /// 给回帖点赞（需登录）
    LikePost { tid: u64, pid: u64 },
    /// 收藏/取消收藏主题（toggle）
    Favorite { tid: u64 },
    /// 关注/取消关注用户（toggle）
    Follow { uid: u64 },
    /// 拉黑用户（uid 或用户名）：其主题/回帖从列表输出过滤
    Block { target: String },
    /// 解除拉黑
    Unblock { target: String },
    /// 查看黑名单
    Blocked,
}

#[derive(Subcommand)]
enum AuthCmd {
    /// 粘贴 cookie 登录（name 默认 "main"；从 stdin 或参数读入）
    Login {
        name: Option<String>,
        /// 直接给 cookie 串；不给则交互/从 stdin 读
        cookie: Option<String>,
    },
    /// 列出账号
    List,
    /// 切换激活账号
    Use { name: String },
    /// 登录状态 + 当前用户
    Status,
    /// 退出登录（删除 cookie）
    Logout { name: Option<String> },
}

fn main() -> Result<()> {
    // COMPLETE=<fish|zsh|bash> kanxue 输出补全脚本/候选（动态补全，clap_complete）
    clap_complete::CompleteEnv::with_factory(Cli::command).complete();

    // Unix: 下游管道关闭（| head）走默认 SIGPIPE 退出，而不是 println! panic
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    let cli = Cli::parse();
    if cli.cmd.is_none() {
        print!("{}", HELP_TPL);
        return Ok(());
    }
    let json_out = cli.json;
    let account = cli.account.as_deref();
    let anon = cli.anon;

    // 读操作：账号不存在时回落匿名；写操作：严格要求登录
    let read_client = || -> Result<KxClient> {
        if anon {
            KxClient::anon()
        } else {
            KxClient::for_account(account)
        }
    };
    let write_client = || -> Result<KxClient> {
        if anon {
            bail!("--anon 与写操作冲突：写操作需要登录");
        }
        let c = KxClient::for_account(account)?;
        if !c.has_cookie() {
            bail!("该操作需要登录：`kanxue auth login` 粘贴 cookie");
        }
        Ok(c)
    };

    let cmd = cli.cmd.unwrap();
    match cmd {
        Cmd::Auth { cmd } => auth_cmd(cmd, json_out)?,
        Cmd::Forums => {
            let c = read_client()?;
            let html = c.page("/")?;
            let forums = parse::forum_list(&html);
            if json_out {
                println!("{}", serde_json::to_string_pretty(&forums)?);
            } else {
                print_forums(&forums);
            }
        }
        Cmd::Forum {
            fid,
            pages,
            page,
            digest,
            sort,
            ads,
        } => {
            let c = read_client()?;
            let mut all = Vec::new();
            let mut fname = String::new();
            let mut maxp = 0u32;
            // 站点规范：forum-{fid}-{page}.htm?orderby={tid|lastpid}&digest={0|1}
            // tid=按主题创建（≈发布时间），lastpid=按最后回复（站点默认）
            let orderby = match sort.as_deref() {
                Some("tid") | Some("new") | Some("latest") => "tid",
                Some("lastpid") | Some("reply") | Some("active") | None => "lastpid",
                Some(other) => bail!("未知排序 {other}（tid=最新发表，lastpid=最新回复）"),
            };
            let dig = if digest { 1 } else { 0 };
            let first = page.max(1);
            let last = first.saturating_add(pages.min(50) - 1);
            for p in first..=last {
                let html = c.page(&format!(
                    "forum-{}-{}.htm?orderby={}&digest={}",
                    fid, p, orderby, dig
                ))?;
                if p == first {
                    fname = forum_name(&html);
                }
                maxp = maxp.max(parse::max_page(&html, "forum", fid as u64));
                let rows = parse::thread_rows(&html);
                if rows.is_empty() {
                    break;
                }
                all.extend(rows);
            }
            let mut notes = Vec::new();
            if !ads {
                let n = all.iter().filter(|r| parse::is_promo(r)).count();
                all.retain(|r| !parse::is_promo(r));
                if n > 0 {
                    notes.push(format!("已过滤 {} 条推广", n));
                }
            }
            let bl = auth::Blocklist::load();
            if !bl.is_empty() {
                let n = all
                    .iter()
                    .filter(|r| bl.hits(r.author_uid, &r.author))
                    .count();
                all.retain(|r| !bl.hits(r.author_uid, &r.author));
                if n > 0 {
                    notes.push(format!("已过滤 {} 条拉黑", n));
                }
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else {
                let pg = if maxp > 0 {
                    if first == last {
                        format!("第 {} 页 / 共 {} 页，", first, maxp)
                    } else {
                        format!("第 {}~{} 页 / 共 {} 页，", first, last, maxp)
                    }
                } else {
                    String::new()
                };
                let note = if notes.is_empty() {
                    String::new()
                } else {
                    format!("，{}", notes.join("，"))
                };
                println!("版块 {} {}（{}{} 主题{}）", fid, fname, pg, all.len(), note);
                print_thread_rows(&all);
            }
        }
        Cmd::Thread {
            tid,
            pages,
            op_only,
        } => {
            let c = read_client()?;
            let maxp = if pages == 0 { 20 } else { pages.min(50) };
            let mut first = None;
            let mut posts = Vec::new();
            for p in 1..=maxp {
                let path = if p == 1 {
                    format!("thread-{}.htm", tid)
                } else {
                    format!("thread-{}-{}.htm", tid, p)
                };
                let html = c.page(&path)?;
                let tp = parse::parse_thread(&html, tid);
                if first.is_none() {
                    first = Some(tp.clone());
                }
                if tp.posts.is_empty() {
                    break;
                }
                posts.extend(tp.posts);
                if (pages > 0 && p >= pages) || p >= tp.max_page.max(1) {
                    break;
                }
            }
            let tp = first.context("主题不存在或已删除")?;
            if json_out {
                let mut v = serde_json::to_value(&tp)?;
                v["all_posts"] = serde_json::to_value(&posts)?;
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                print_thread(&tp, &posts, op_only);
            }
        }
        Cmd::CaptchaTest {
            rounds,
            captcha_id,
            referer,
        } => {
            let mut details = Vec::new();
            let mut ok = 0u32;
            let mut tries_sum = 0u32;
            let mut ms_sum = 0u128;
            for i in 1..=rounds {
                let t0 = std::time::Instant::now();
                let res = yidun::solve(&captcha_id, &referer);
                let ms = t0.elapsed().as_millis();
                ms_sum += ms;
                match res {
                    Ok(sol) => {
                        ok += 1;
                        tries_sum += sol.tries as u32;
                        details.push(json!({
                            "round": i, "ok": true, "offset": sol.offset,
                            "tries": sol.tries, "ms": ms, "zone": sol.zone_id,
                        }));
                        if !json_out {
                            println!(
                                "[{}/{}] ok  offset={} tries={} zone={} {}ms",
                                i, rounds, sol.offset, sol.tries, sol.zone_id, ms
                            );
                        }
                    }
                    Err(e) => {
                        details.push(json!({
                            "round": i, "ok": false, "ms": ms, "error": e.to_string(),
                        }));
                        if !json_out {
                            println!("[{}/{}] FAIL {}ms: {:#}", i, rounds, ms, e);
                        }
                    }
                }
                if i < rounds {
                    let sleep = rand::thread_rng().gen_range(3000..6000);
                    std::thread::sleep(std::time::Duration::from_millis(sleep));
                }
            }
            let rate = ok as f64 / rounds.max(1) as f64 * 100.0;
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "rounds": rounds, "ok": ok, "rate_pct": (rate * 10.0).round() / 10.0,
                        "avg_tries": if ok > 0 { tries_sum as f64 / ok as f64 } else { 0.0 },
                        "avg_ms": ms_sum as f64 / rounds.max(1) as f64,
                        "details": details,
                    }))?
                );
            } else {
                println!(
                    "success {}/{} ({:.1}%), avg tries {:.2}, avg {:.0}ms",
                    ok,
                    rounds,
                    rate,
                    if ok > 0 {
                        tries_sum as f64 / ok as f64
                    } else {
                        0.0
                    },
                    ms_sum as f64 / rounds.max(1) as f64
                );
            }
        }
        Cmd::User { uid } => {
            let c = read_client()?;
            let public = c.user_public(&uid.to_string())?;
            let gid = c.user_gid(&uid.to_string()).unwrap_or(Value::Null);
            let cult = c.user_cultivation(&uid.to_string()).unwrap_or(Value::Null);
            let radar = c.user_radar(&uid.to_string()).unwrap_or(Value::Null);
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "uid": uid.to_string(),
                        "url": parse::user_url(uid),
                        "public": public, "gid": gid, "cultivation": cult, "radar": radar
                    }))?
                );
            } else {
                print_user(&uid.to_string(), &public, &gid, &cult, &radar);
            }
        }
        Cmd::UserThreads { uid } => {
            let c = read_client()?;
            let mut d = c.user_threads(&uid.to_string())?;
            inject_tid_urls(&mut d);
            let bl = auth::Blocklist::load();
            let n = filter_blocked_list(&mut d, "threadlist", &bl);
            if n > 0 {
                eprintln!("（已过滤 {} 条拉黑）", n);
            }
            emit_list(json_out, &d, |m| {
                let arr = m.get("threadlist").cloned().unwrap_or(json!([]));
                print_threadlist_json(&arr);
            })?;
        }
        Cmd::UserReplies { uid } => {
            let c = read_client()?;
            let mut d = c.user_replies(&uid.to_string())?;
            inject_tid_urls(&mut d);
            let bl = auth::Blocklist::load();
            let n = filter_blocked_list(&mut d, "postlist", &bl);
            if n > 0 {
                eprintln!("（已过滤 {} 条拉黑）", n);
            }
            emit_list(json_out, &d, |m| {
                let arr = m.get("postlist").cloned().unwrap_or(json!([]));
                print_postlist(&arr);
            })?;
        }
        Cmd::UserDigests { uid } => {
            let c = read_client()?;
            let mut d = c.user_digests(&uid.to_string())?;
            inject_tid_urls(&mut d);
            let bl = auth::Blocklist::load();
            let n = filter_blocked_list(&mut d, "threadlist", &bl);
            if n > 0 {
                eprintln!("（已过滤 {} 条拉黑）", n);
            }
            emit_list(json_out, &d, |m| {
                let arr = m.get("threadlist").cloned().unwrap_or(json!([]));
                print_threadlist_json(&arr);
            })?;
        }
        Cmd::Rank { kind, page, limit } => {
            let c = read_client()?;
            let k = kind.as_deref().unwrap_or("all");
            let d = c.points_rank(k, page)?;
            let arr = d.as_array().cloned().unwrap_or_default();
            if json_out {
                println!("{}", serde_json::to_string_pretty(&arr)?);
            } else {
                let kn = match k {
                    "day" | "d" | "日" => "日榜",
                    "month" | "m" | "月" => "月榜",
                    "year" | "y" | "年" => "年榜",
                    _ => "总榜",
                };
                println!("积分{}（第 {} 页）", kn, page);
                use fmt::Align::*;
                let headers = ["排名", "用户", "积分", "uid", "主页"];
                let aligns = [Right, Left, Right, Left, Left];
                let grid: Vec<Vec<String>> = arr
                    .iter()
                    .take(limit)
                    .enumerate()
                    .map(|(i, it)| {
                        let rank = num(it, "rank");
                        let rank = if rank == 0 { i as u64 + 1 } else { rank };
                        let name = it.get("username").and_then(|v| v.as_str()).unwrap_or("?");
                        let uid = it
                            .get("uid")
                            .and_then(|v| {
                                v.as_u64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                            })
                            .unwrap_or(0);
                        let pts = num(it, "points");
                        vec![
                            rank.to_string(),
                            fmt::truncate_w(name, 20),
                            pts.to_string(),
                            uid.to_string(),
                            if uid > 0 {
                                parse::user_url(uid)
                            } else {
                                String::new()
                            },
                        ]
                    })
                    .collect();
                println!("{}", fmt::table(&headers, &aligns, &grid));
            }
        }
        Cmd::Hot { period } => {
            let c = read_client()?;
            let (path, label) = match period.as_deref() {
                Some("month") | Some("m") | Some("月") => ("thread-hotlist-all-0.htm", "月度"),
                Some("quarter") | Some("q") | Some("季") => ("thread-hotlist-all-1.htm", "季度"),
                Some("year") | Some("y") | Some("年") => ("thread-hotlist-all-2.htm", "年度"),
                _ => ("thread-hotlist-all-3.htm", "本周"),
            };
            let html = c.page(path)?;
            let mut rows = parse::hot_rows(&html);
            let bl = auth::Blocklist::load();
            let blocked_n = if bl.is_empty() {
                0
            } else {
                let n = rows.iter().filter(|r| bl.hits(r.uid, &r.username)).count();
                rows.retain(|r| !bl.hits(r.uid, &r.username));
                n
            };
            if blocked_n > 0 {
                eprintln!("（已过滤 {} 条拉黑）", blocked_n);
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                println!("热榜·{}", label);
                use fmt::Align::*;
                let headers = ["排名", "热度", "标题", "作者", "链接"];
                let aligns = [Right, Right, Left, Left, Left];
                let grid: Vec<Vec<String>> = rows
                    .iter()
                    .map(|r| {
                        vec![
                            r.rank.to_string(),
                            r.heat.to_string(),
                            fmt::truncate_w(&r.title, 50),
                            r.username.clone(),
                            r.url.clone(),
                        ]
                    })
                    .collect();
                println!("{}", fmt::table(&headers, &aligns, &grid));
            }
        }
        Cmd::Dynamic => {
            let c = read_client()?;
            let mut d = c.dynamic()?;
            let bl = auth::Blocklist::load();
            let blocked_n = filter_blocked_value(&mut d, &bl);
            if blocked_n > 0 {
                eprintln!("（已过滤 {} 条拉黑）", blocked_n);
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                let arr = d.as_array().cloned().unwrap_or_default();
                use fmt::Align::*;
                let headers = ["用户", "动作", "标题", "链接"];
                let aligns = [Left, Left, Left, Left];
                let grid: Vec<Vec<String>> = arr
                    .iter()
                    .take(50)
                    .map(|it| {
                        let user = it.get("username").and_then(|v| v.as_str()).unwrap_or("?");
                        let tid = it
                            .get("tid")
                            .and_then(|v| {
                                v.as_u64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                            })
                            .unwrap_or(0);
                        let subj =
                            unescape(it.get("subject").and_then(|v| v.as_str()).unwrap_or(""));
                        let ev = it.get("event").and_then(|v| v.as_str()).unwrap_or("");
                        vec![
                            user.to_string(),
                            ev.to_string(),
                            fmt::truncate_w(&subj, 60),
                            if tid > 0 {
                                parse::thread_url(tid)
                            } else {
                                String::new()
                            },
                        ]
                    })
                    .collect();
                println!("{}", fmt::table(&headers, &aligns, &grid));
            }
        }
        Cmd::Articles { cate, page } => {
            let c = read_client()?;
            const CATS: &[(&str, &str)] = &[
                ("0", "资讯"),
                ("1", "逆向"),
                ("2", "移动"),
                ("3", "漏洞"),
                ("4", "开发"),
                ("5", "IoT"),
                ("6", "WEB"),
                ("7", "CTF"),
                ("9", "业务安全"),
                ("13", "AI技术"),
            ];
            let resolve = |s: &str| -> Option<&'static str> {
                CATS.iter()
                    .find(|(id, name)| *id == s || *name == s || name.contains(s))
                    .map(|(id, _)| *id)
            };
            if let Some(cs) = cate.as_deref() {
                let id = resolve(cs).with_context(|| {
                    format!(
                        "未知栏目 '{}'，可选：{}",
                        cs,
                        CATS.iter().map(|(_, n)| *n).collect::<Vec<_>>().join("/")
                    )
                })?;
                let label = CATS
                    .iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, n)| *n)
                    .unwrap_or(id);
                let d = c.www_api_get(&format!("index-thread_list-{}-{}.htm", id, page))?;
                let msg = KxClient::checked(d)?;
                let all = msg
                    .get("list")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let total = msg.get("totalnum").and_then(|v| v.as_u64()).unwrap_or(0);
                let maxp = msg.get("maxpage").and_then(|v| v.as_u64()).unwrap_or(1);
                if json_out {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "cate": id, "category": label, "page": page,
                            "total": total, "maxpage": maxp, "list": all
                        }))?
                    );
                } else {
                    println!("文章·{}（第 {} 页，共 {} 条）", label, page, all.len());
                    print_articles(&all);
                }
            } else {
                // 全部分类各取第 1 页
                let mut sections: Vec<(String, Vec<Value>)> = Vec::new();
                for (id, name) in CATS {
                    let d = c.www_api_get(&format!("index-thread_list-{}-1.htm", id))?;
                    let msg = KxClient::checked(d).unwrap_or(Value::Null);
                    let arr = msg
                        .get("list")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if !arr.is_empty() {
                        sections.push((name.to_string(), arr));
                    }
                }
                if json_out {
                    let obj: serde_json::Map<String, Value> = sections
                        .into_iter()
                        .map(|(n, a)| (n, Value::Array(a)))
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&Value::Object(obj))?);
                } else {
                    for (name, arr) in sections {
                        println!("── {} ──", name);
                        print_articles(&arr);
                    }
                }
            }
        }
        Cmd::Search { keyword, fid } => {
            let c = read_client()?;
            if !c.has_cookie() {
                bail!("搜索需要登录：`kanxue auth login`");
            }
            let mut q = format!("search.htm?keyword={}", urlenc(&keyword));
            if let Some(f) = fid {
                q.push_str(&format!("&fid={}", f));
            }
            let html = c.page(&q)?;
            let mut rows = parse::thread_rows(&html);
            let bl = auth::Blocklist::load();
            let blocked_n = if bl.is_empty() {
                0
            } else {
                let n = rows
                    .iter()
                    .filter(|r| bl.hits(r.author_uid, &r.author))
                    .count();
                rows.retain(|r| !bl.hits(r.author_uid, &r.author));
                n
            };
            if json_out {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                let note = if blocked_n > 0 {
                    format!("，已过滤 {} 条拉黑", blocked_n)
                } else {
                    String::new()
                };
                println!("搜索「{}」: {} 条{}", keyword, rows.len(), note);
                print_thread_rows(&rows);
            }
        }
        Cmd::New {
            kind,
            pages,
            page,
            ads,
        } => {
            let c = read_client()?;
            let k = match kind.as_deref() {
                Some("posts") | Some("p") | Some("回复") | Some("lastpid") => "lastpid",
                Some("digests") | Some("d") | Some("精华") | Some("digest") => "digest",
                _ => "tid",
            };
            let mut all = Vec::new();
            let mut maxp = 0u32;
            let first = page.max(1);
            let last = first.saturating_add(pages.min(20) - 1);
            for p in first..=last {
                let path = if p == 1 {
                    format!("new-{}.htm", k)
                } else {
                    format!("new-{}-{}.htm", k, p)
                };
                let html = c.page(&path)?;
                maxp = maxp.max(parse::max_page_pat(&html, &format!(r"new-{}-(\d+)", k)));
                let rows = parse::thread_rows(&html);
                if rows.is_empty() {
                    break;
                }
                all.extend(rows);
            }
            if all.is_empty() && !c.has_cookie() {
                bail!("新主题 feed 需要登录：`kanxue auth login`");
            }
            let mut notes = Vec::new();
            if !ads {
                let n = all.iter().filter(|r| parse::is_promo(r)).count();
                all.retain(|r| !parse::is_promo(r));
                if n > 0 {
                    notes.push(format!("已过滤 {} 条推广", n));
                }
            }
            let bl = auth::Blocklist::load();
            if !bl.is_empty() {
                let n = all
                    .iter()
                    .filter(|r| bl.hits(r.author_uid, &r.author))
                    .count();
                all.retain(|r| !bl.hits(r.author_uid, &r.author));
                if n > 0 {
                    notes.push(format!("已过滤 {} 条拉黑", n));
                }
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else {
                let label = match k {
                    "lastpid" => "最新回复",
                    "digest" => "最新精华",
                    _ => "新主题",
                };
                let pg = if maxp > 0 {
                    if first == last {
                        format!("第 {} 页 / 共 {} 页，", first, maxp)
                    } else {
                        format!("第 {}~{} 页 / 共 {} 页，", first, last, maxp)
                    }
                } else {
                    String::new()
                };
                let note = if notes.is_empty() {
                    String::new()
                } else {
                    format!("，{}", notes.join("，"))
                };
                println!("{}（{}{} 条{}）", label, pg, all.len(), note);
                print_thread_rows(&all);
            }
        }
        Cmd::Collection { uid } => {
            let c = write_client()?;
            let target = uid.map(|u| u.to_string()).unwrap_or_else(|| own_uid(&c));
            if target.is_empty() {
                bail!("无法确定 uid，请显式传 uid");
            }
            let mut d = c.user_collection(&target)?;
            // 收藏结构 {tid: {...}}：给每个条目补 tid/url
            if let Value::Object(map) = &mut d {
                let keys: Vec<String> = map.keys().cloned().collect();
                for k in keys {
                    if let (Ok(t), Some(Value::Object(m))) = (k.parse::<u64>(), map.get_mut(&k)) {
                        m.entry("tid".to_string()).or_insert(Value::from(t));
                        m.insert("url".to_string(), Value::String(parse::thread_url(t)));
                    }
                }
            }
            if json_out {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                print_collection(&d);
            }
        }
        Cmd::Me => {
            let c = write_client()?;
            let (ok, uid) = c.check_login();
            if !ok || uid.is_empty() {
                bail!("cookie 无效或已过期，请重新 `kanxue auth login`");
            }
            let public = c.user_public(&uid)?;
            let gid = c.user_gid(&uid).unwrap_or(Value::Null);
            let cult = c.user_cultivation(&uid).unwrap_or(Value::Null);
            let radar = c.user_radar(&uid).unwrap_or(Value::Null);
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "uid": uid,
                        "url": parse::user_url(uid.parse().unwrap_or(0)),
                        "public": public, "gid": gid,
                        "cultivation": cult, "radar": radar
                    }))?
                );
            } else {
                print_user(&uid, &public, &gid, &cult, &radar);
            }
        }
        Cmd::Signin => {
            let c = write_client()?;
            let st = c.signin_status()?;
            let already = st
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .contains("已签")
                || st.get("code").and_then(|v| v.as_str()) == Some("0");
            if already {
                println!("今天已签到");
                return Ok(());
            }
            let msg = c.signin()?;
            let text = msg
                .as_str()
                .map(|s| s.to_string())
                .unwrap_or_else(|| msg.to_string());
            println!("{}", text);
        }
        Cmd::Post {
            fid,
            title,
            content,
            digest: _,
        } => {
            let c = write_client()?;
            let body = read_content(content)?;
            // 看雪发帖端点：thread-create-{fid}.htm，字段 subject/message（与 XiunoBBS 一致）
            let msg = c.post_page_form(
                &format!("/thread-create-{}.htm", fid),
                &[("subject", &title), ("message", &body)],
            )?;
            let tid = msg
                .get("tid")
                .or_else(|| msg.get("threadid"))
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                });
            println!("{}", serde_json::to_string_pretty(&msg)?);
            if let Some(t) = tid {
                println!("已发帖: https://bbs.kanxue.com/thread-{}.htm", t);
            }
        }
        Cmd::Reply {
            tid,
            content,
            quote,
        } => {
            let c = write_client()?;
            let body = read_content(Some(content))?;
            let q = quote.map(|p| p.to_string());
            let msg = c.reply(&tid.to_string(), &body, q.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&msg)?);
        }
        Cmd::Like {
            tid,
            golds,
            comment,
        } => {
            let c = write_client()?;
            let msg = c.like_thread(&tid.to_string(), 1, golds, &comment)?;
            println!("{}", serde_json::to_string_pretty(&msg)?);
        }
        Cmd::LikePost { tid, pid } => {
            let c = write_client()?;
            // 找回帖作者 uid 和所在页
            let (uid, page) = find_post(&c, &tid, &pid)?;
            let msg = c.like_post(&tid.to_string(), &uid.to_string(), &pid.to_string(), page)?;
            println!("{}", serde_json::to_string_pretty(&msg)?);
        }
        Cmd::Favorite { tid } => {
            let c = write_client()?;
            let msg = c.favorite(&tid.to_string())?;
            println!("{}", serde_json::to_string_pretty(&msg)?);
        }
        Cmd::Follow { uid } => {
            let c = write_client()?;
            let msg = c.follow(&uid.to_string())?;
            println!("{}", serde_json::to_string_pretty(&msg)?);
        }
        Cmd::Block { target } => {
            auth::block(&target)?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&auth::blocked())?);
            } else {
                println!(
                    "已拉黑 {}（`kanxue blocked` 查看，`kanxue unblock {}` 解除）",
                    target, target
                );
            }
        }
        Cmd::Unblock { target } => {
            auth::unblock(&target)?;
            println!("已解除拉黑 {}", target);
        }
        Cmd::Blocked => {
            let list = auth::blocked();
            if json_out {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else if list.is_empty() {
                println!("黑名单为空（`kanxue block <uid|用户名>` 添加）");
            } else {
                // 数字条目尽量补用户名（需登录态；失败只显 uid）
                let c = read_client().ok();
                use fmt::Align::*;
                let headers = ["#", "uid", "用户名", "匹配方式"];
                let aligns = [Right, Left, Left, Left];
                let grid: Vec<Vec<String>> = list
                    .iter()
                    .enumerate()
                    .map(|(i, b)| {
                        let is_uid = b.chars().all(|ch| ch.is_ascii_digit());
                        let name = if is_uid {
                            c.as_ref()
                                .and_then(|cl| cl.user_public(b).ok())
                                .and_then(|v| {
                                    v.get("username")
                                        .and_then(|u| u.as_str())
                                        .map(|s| s.to_string())
                                })
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                        vec![
                            (i + 1).to_string(),
                            if is_uid { b.clone() } else { String::new() },
                            if is_uid { name } else { b.clone() },
                            if is_uid {
                                "uid".into()
                            } else {
                                "用户名".into()
                            },
                        ]
                    })
                    .collect();
                println!("{}", fmt::table(&headers, &aligns, &grid));
            }
        }
    }
    Ok(())
}

// ==================== 辅助 ====================

fn auth_cmd(cmd: AuthCmd, json_out: bool) -> Result<()> {
    match cmd {
        AuthCmd::Login { name, cookie } => {
            let name = name.unwrap_or_else(|| "main".into());
            let raw = match cookie {
                Some(c) => c,
                None => {
                    // 交互读一行；非 tty 时读 stdin 全部
                    if atty_stdin() {
                        print!("粘贴 Cookie：bbs.kanxue.com 整串（含 bbs_sid=）或 kanxue.com 的 passport_token：\n> ");
                        io::stdout().flush().ok();
                        let mut s = String::new();
                        io::stdin().read_line(&mut s)?;
                        s
                    } else {
                        let mut s = String::new();
                        io::stdin().read_to_string(&mut s)?;
                        s
                    }
                }
            };
            // 形态识别：bbs cookie 直存；passport_token 走 SSO 换 bbs 会话
            let ck = match auth::classify_cookie(&raw) {
                auth::CookieKind::Bbs => auth::normalize_cookie(&raw)
                    .context("cookie 串无法识别：需要含 bbs_sid=...")?,
                auth::CookieKind::Sso(tok) => {
                    println!("检测到 passport_token，正在换取 bbs 会话…");
                    KxClient::sso_login(&tok)
                        .context("SSO 换取失败：token 可能已过期，请重新从浏览器复制")?
                }
                auth::CookieKind::None => bail!(
                    "无法识别输入：支持 ①bbs.kanxue.com 的 cookie 整串（含 bbs_sid=）②kanxue.com 的 passport_token"
                ),
            };
            // 校验：能否取到用户信息；顺手拉用户名存档
            let c = KxClient::new(&ck)?;
            let (ok, uid) = c.check_login();
            let username = if ok && !uid.is_empty() {
                c.user_public(&uid).ok().and_then(|v| {
                    v.get("username")
                        .and_then(|u| u.as_str())
                        .map(|s| s.to_string())
                })
            } else {
                None
            };
            auth::login(
                &name,
                &ck,
                if ok && !uid.is_empty() {
                    Some(&uid)
                } else {
                    None
                },
                username.as_deref(),
            )?;
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "account": name, "uid": uid, "username": username, "logged_in": ok
                    }))?
                );
            } else if ok {
                let who = username
                    .as_deref()
                    .map(|u| format!("{}(uid={})", u, uid))
                    .unwrap_or_else(|| format!("uid={}", uid));
                println!(
                    "✓ 已登录为 {}（账号 {}），凭据存于 {}",
                    who,
                    name,
                    auth::store_display()
                );
                println!("  主页：https://bbs.kanxue.com/user-home-{}.htm", uid);
            } else {
                println!(
                    "⚠ cookie 已保存（账号 {}），但自检未确认登录态——可能已过期或缺 bbs_sid。",
                    name
                );
                println!("  存储位置：{}", auth::store_display());
            }
        }
        AuthCmd::List => {
            let (accounts, active) = auth::list();
            if json_out {
                let arr: Vec<Value> = accounts
                    .iter()
                    .map(|(n, a)| {
                        json!({
                            "name": n, "uid": a.uid, "username": a.username,
                            "active": Some(n) == active.as_ref()
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"accounts": arr}))?
                );
            } else if accounts.is_empty() {
                println!("无账号。`kanxue auth login` 粘贴 cookie 登录。");
            } else {
                for (n, a) in accounts {
                    let mark = if Some(&n) == active.as_ref() {
                        "*"
                    } else {
                        " "
                    };
                    let who = match (&a.username, &a.uid) {
                        (Some(u), Some(id)) => format!("  {} uid={}", u, id),
                        (Some(u), None) => format!("  {}", u),
                        (None, Some(id)) => format!("  uid={}", id),
                        (None, None) => String::new(),
                    };
                    println!("{} {}{}", mark, n, who);
                }
            }
        }
        AuthCmd::Use { name } => {
            auth::set_active(&name)?;
            println!("已切换到账号 {}", name);
        }
        AuthCmd::Status => match auth::active() {
            None => println!("未登录。`kanxue auth login` 粘贴 cookie。"),
            Some((name, acc)) => {
                let c = KxClient::new(&acc.cookie)?;
                let (ok, uid) = c.check_login();
                let uid = if uid.is_empty() {
                    acc.uid.clone().unwrap_or_default()
                } else {
                    uid
                };
                let username = acc.username.clone().unwrap_or_default();
                if json_out {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "account": name, "logged_in": ok, "uid": uid, "username": username
                        }))?
                    );
                } else {
                    println!("账号：{}", name);
                    if !username.is_empty() {
                        println!("用户：{}", username);
                    }
                    println!("登录态：{}", if ok { "有效" } else { "无效/过期" });
                    if !uid.is_empty() {
                        println!("uid：{}", uid);
                        println!("主页：https://bbs.kanxue.com/user-home-{}.htm", uid);
                    }
                }
            }
        },
        AuthCmd::Logout { name } => match name {
            Some(n) => {
                auth::remove(&n)?;
                println!("已删除账号 {}", n);
            }
            None => match auth::active() {
                Some((n, _)) => {
                    auth::remove(&n)?;
                    println!("已退出账号 {}", n);
                }
                None => println!("当前无激活账号。"),
            },
        },
    }
    Ok(())
}

fn atty_stdin() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal()
}

fn urlenc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn read_content(content: Option<String>) -> Result<String> {
    match content.as_deref() {
        // None（post 未给内容位）或 "-"：stdin 读入；tty 下 None 直接报错防误阻塞
        None => {
            if atty_stdin() {
                bail!("缺少内容参数：直接给文本，或传 - 从 stdin 读入");
            }
            let mut s = String::new();
            io::stdin().read_to_string(&mut s)?;
            Ok(s)
        }
        Some("-") => {
            let mut s = String::new();
            io::stdin().read_to_string(&mut s)?;
            Ok(s)
        }
        Some(s) => Ok(s.to_string()),
    }
}

fn own_uid(c: &KxClient) -> String {
    let uid = c.check_login().1;
    if !uid.is_empty() {
        return uid;
    }
    // 兜底：首页 var uid = 'N' / user-home-N.htm
    if let Ok(html) = c.page("/") {
        let re = regex::Regex::new(r"var\s+uid\s*=\s*'(\d+)'|user-home-(\d+)\.htm").unwrap();
        if let Some(cap) = re.captures(&html) {
            return cap
                .get(1)
                .or_else(|| cap.get(2))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// 在主题各页里找 pid 对应的作者 uid 和页码（like-post 用）
fn find_post(c: &KxClient, tid: &u64, pid: &u64) -> Result<(u64, u32)> {
    for p in 1..=10u32 {
        let path = if p == 1 {
            format!("thread-{}.htm", tid)
        } else {
            format!("thread-{}-{}.htm", tid, p)
        };
        let html = c.page(&path)?;
        let tp = parse::parse_thread(&html, *tid);
        for post in &tp.posts {
            if post.pid == *pid {
                return Ok((post.uid, p));
            }
        }
        if p >= tp.max_page.max(1) {
            break;
        }
    }
    bail!("在主题 {} 中未找到回帖 {}", tid, pid)
}

fn forum_name(html: &str) -> String {
    // 面包屑 .breadcrumb 里最后一个 forum-N.htm 链接 = 当前版块
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse(".breadcrumb a[href*='forum-']").unwrap();
    doc.select(&sel)
        .next_back()
        .map(|e| {
            e.text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn emit_list<F: Fn(&Value)>(json_out: bool, d: &Value, human: F) -> Result<()> {
    if json_out {
        println!("{}", serde_json::to_string_pretty(d)?);
    } else {
        human(d);
    }
    Ok(())
}

/// 从 JSON 项提取作者 (uid, username)：兼容 uid/author_uid、username/author。
fn json_author(it: &Value) -> (u64, String) {
    let uid = it
        .get("uid")
        .or_else(|| it.get("author_uid"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .unwrap_or(0);
    let name = it
        .get("username")
        .or_else(|| it.get("author"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    (uid, name)
}

/// Value::Array 就地过滤拉黑用户条目，返回过滤数。
fn filter_blocked_value(v: &mut Value, bl: &auth::Blocklist) -> usize {
    let Value::Array(arr) = v else { return 0 };
    let n = arr
        .iter()
        .filter(|it| {
            let (u, nm) = json_author(it);
            bl.hits(u, &nm)
        })
        .count();
    arr.retain(|it| {
        let (u, nm) = json_author(it);
        !bl.hits(u, &nm)
    });
    n
}

/// {maxpage, threadlist|postlist, ...} 结构里过滤指定键的数组。
fn filter_blocked_list(d: &mut Value, key: &str, bl: &auth::Blocklist) -> usize {
    match d.get_mut(key) {
        Some(v) => filter_blocked_value(v, bl),
        None => 0,
    }
}

/// 给 JSON 里所有含 tid/threadid 的对象补 "url" 字段（user-threads/replies/digests/collection）。
fn inject_tid_urls(v: &mut Value) {
    match v {
        Value::Array(arr) => arr.iter_mut().for_each(inject_tid_urls),
        Value::Object(map) => {
            let tid = map
                .get("tid")
                .or_else(|| map.get("threadid"))
                .and_then(|t| {
                    t.as_u64()
                        .or_else(|| t.as_str().and_then(|s| s.parse().ok()))
                });
            if let Some(t) = tid {
                if t > 0 {
                    map.insert("url".into(), Value::String(parse::thread_url(t)));
                }
            }
            for val in map.values_mut() {
                inject_tid_urls(val);
            }
        }
        _ => {}
    }
}

/// www 文章 feed 行：{subject, brief, views, create_date_fmt, tags, userinfo.username, source_url, articleid, is_bbs_digest, is_external_link}
fn article_url(it: &Value) -> String {
    let ext = it
        .get("is_external_link")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        == 1;
    let bbs = it
        .get("is_bbs_digest")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        >= 1;
    let src = it.get("source_url").and_then(|v| v.as_str()).unwrap_or("");
    if (ext || bbs) && !src.is_empty() {
        return format!("{}?style=1", src);
    }
    let aid = it.get("articleid").and_then(|v| v.as_u64()).unwrap_or(0);
    format!("{}/article-detail-{}.htm", client::WWW, aid)
}

fn print_articles(arr: &[Value]) {
    use fmt::Align::*;
    let headers = ["徽标", "标题", "作者", "浏览", "日期", "标签", "链接"];
    let aligns = [Left, Left, Left, Right, Left, Left, Left];
    let grid: Vec<Vec<String>> = arr
        .iter()
        .map(|it| {
            let subj = unescape(it.get("subject").and_then(|v| v.as_str()).unwrap_or(""));
            let author = it
                .get("userinfo")
                .and_then(|u| u.get("username"))
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            let views = num(it, "views");
            let date = it
                .get("create_date_fmt")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let tags = it.get("tags").and_then(|v| v.as_str()).unwrap_or("");
            let badge = if it
                .get("is_external_link")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                == 1
            {
                "链"
            } else if it
                .get("is_bbs_digest")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                >= 1
            {
                "帖"
            } else {
                "文"
            };
            vec![
                badge.to_string(),
                fmt::truncate_w(&subj, 48),
                fmt::truncate_w(author, 14),
                views.to_string(),
                date.to_string(),
                fmt::truncate_w(tags, 20),
                article_url(it),
            ]
        })
        .collect();
    println!("{}", fmt::table(&headers, &aligns, &grid));
}

// ==================== 打印 ====================

fn print_forums(forums: &[parse::Forum]) {
    // 建 children 映射，fup=0（或指向不存在 fid）为顶层
    let ids: std::collections::HashSet<u32> = forums.iter().map(|f| f.fid).collect();
    let mut children: std::collections::HashMap<u32, Vec<&parse::Forum>> =
        std::collections::HashMap::new();
    for f in forums {
        let parent = if f.fup == 0 || !ids.contains(&f.fup) {
            0
        } else {
            f.fup
        };
        children.entry(parent).or_default().push(f);
    }
    for v in children.values_mut() {
        v.sort_by_key(|f| std::cmp::Reverse(f.rank));
    }
    let mut lines = Vec::new();
    fn walk(
        children: &std::collections::HashMap<u32, Vec<&parse::Forum>>,
        parent: u32,
        depth: usize,
        lines: &mut Vec<String>,
    ) {
        if let Some(kids) = children.get(&parent) {
            for k in kids {
                lines.push(format!(
                    "{}{}  fid={}  {}",
                    "  ".repeat(depth),
                    k.name,
                    k.fid,
                    k.url
                ));
                walk(children, k.fid, depth + 1, lines);
            }
        }
    }
    walk(&children, 0, 0, &mut lines);
    for l in lines {
        println!("{}", l);
    }
}

fn print_thread_rows(rows: &[parse::ThreadRow]) {
    use fmt::Align::*;
    let headers = [
        "标记",
        "TID",
        "标题",
        "作者",
        "发布",
        "浏览",
        "回复",
        "最后回复",
        "链接",
    ];
    let aligns = [Left, Left, Left, Left, Left, Right, Right, Left, Left];
    let grid: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let flags = format!(
                "{}{}",
                match r.top {
                    1 => "[顶]",
                    2 => "[顶2]",
                    3 => "[顶3]",
                    _ => "",
                },
                if r.digest { "[精]" } else { "" }
            );
            let last = if r.last_user.is_empty() {
                String::new()
            } else {
                format!("{} {}", r.last_user, r.last_date)
            };
            vec![
                flags,
                format!("t-{}", r.tid),
                fmt::truncate_w(&r.title, 46),
                r.author.clone(),
                r.created.clone(),
                r.views.to_string(),
                r.replies.to_string(),
                last,
                r.url.clone(),
            ]
        })
        .collect();
    println!("{}", fmt::table(&headers, &aligns, &grid));
}

fn print_thread(tp: &parse::ThreadPage, posts: &[parse::Post], op_only: bool) {
    let flags = if tp.top > 0 {
        format!("[置顶{}] ", tp.top)
    } else {
        String::new()
    } + if tp.digest { "[精华] " } else { "" };
    println!("{}{}", flags, tp.title);
    println!(
        "t-{}  楼主 {}(uid {})  {}  浏览 {} 回复 {}",
        tp.tid, tp.author, tp.author_uid, tp.created, tp.views, tp.replies
    );
    println!("链接 {}", tp.url);
    if tp.author_uid != 0 {
        println!("作者主页 {}", parse::user_url(tp.author_uid));
    }
    println!("────────────────────────────────────────");
    if tp.locked {
        if !tp.content.is_empty() {
            println!("{}", tp.content);
        }
        println!(
            "[正文被「回复或点赞可见」锁定——还剩部分内容服务端未下发，登录并回复/点赞后可查看]"
        );
    } else {
        println!("{}", tp.content);
    }
    if !op_only {
        for p in posts {
            println!("────────────────────────────────────────");
            println!(
                "#{} {}(uid {})  {}  赞{}",
                p.floor, p.username, p.uid, p.date, p.likes
            );
            println!("{}", p.content);
        }
    }
}

fn print_threadlist_json(arr: &Value) {
    use fmt::Align::*;
    let Some(list) = arr.as_array() else {
        println!("{}", arr);
        return;
    };
    let headers = ["TID", "标题", "浏览", "回复", "赞", "日期", "标签", "链接"];
    let aligns = [Left, Left, Right, Right, Right, Left, Left, Left];
    let grid: Vec<Vec<String>> = list
        .iter()
        .map(|it| {
            let tid = it
                .get("tid")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let subj = unescape(it.get("subject").and_then(|v| v.as_str()).unwrap_or(""));
            let views = it
                .get("views")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let posts = it
                .get("posts")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let likes = it
                .get("likes")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let date = it
                .get("create_date_fmt")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let tags = it
                .get("tag")
                .or_else(|| it.get("tags"))
                .map(|t| {
                    t.as_str()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| t.to_string())
                })
                .unwrap_or_default();
            vec![
                format!("t-{}", tid),
                fmt::truncate_w(&subj, 46),
                views.to_string(),
                posts.to_string(),
                likes.to_string(),
                date.to_string(),
                fmt::truncate_w(&tags, 18),
                if tid > 0 {
                    parse::thread_url(tid)
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    println!("{}", fmt::table(&headers, &aligns, &grid));
}

fn print_postlist(arr: &Value) {
    use fmt::Align::*;
    let Some(list) = arr.as_array() else {
        println!("{}", arr);
        return;
    };
    let headers = ["回帖", "用户", "日期", "内容", "链接"];
    let aligns = [Left, Left, Left, Left, Left];
    let grid: Vec<Vec<String>> = list
        .iter()
        .map(|it| {
            let tid = it
                .get("tid")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let pid = it
                .get("pid")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .unwrap_or(0);
            let user = it.get("username").and_then(|v| v.as_str()).unwrap_or("?");
            let date = it
                .get("create_date_fmt")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let msg = it.get("message").or_else(|| it.get("message_fmt"));
            let text = msg
                .and_then(|m| {
                    m.as_str().map(|s| s.to_string()).or_else(|| {
                        // message_fmt 可能是 HTML
                        let h = m.as_str()?;
                        Some(fmt::html_to_text(&scraper::Html::parse_fragment(h)))
                    })
                })
                .unwrap_or_default();
            vec![
                format!("t-{}#{}", tid, pid),
                user.to_string(),
                date.to_string(),
                fmt::truncate_w(&unescape(&text), 72),
                if tid > 0 {
                    parse::thread_url(tid)
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    println!("{}", fmt::table(&headers, &aligns, &grid));
}

fn print_collection(d: &Value) {
    use fmt::Align::*;
    // message 可能是对象 {tid: {...}} 或数组
    let m = d.as_object().cloned().unwrap_or_default();
    if m.is_empty() {
        println!("（空）");
        return;
    }
    let mut keys: Vec<(&String, &Value)> = m.iter().collect();
    keys.sort_by_key(|(k, _)| k.parse::<u64>().unwrap_or(u64::MAX));
    let headers = ["TID", "标题", "日期", "链接"];
    let aligns = [Left, Left, Left, Left];
    let grid: Vec<Vec<String>> = keys
        .iter()
        .take(100)
        .map(|(k, v)| {
            let subj = unescape(v.get("subject").and_then(|x| x.as_str()).unwrap_or(""));
            let tid = v
                .get("tid")
                .and_then(|x| x.as_u64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| (*k).clone());
            let tid_num = tid.parse::<u64>().unwrap_or(0);
            let date = v
                .get("create_date_fmt")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            vec![
                format!("t-{}", tid),
                fmt::truncate_w(&subj, 60),
                date.to_string(),
                if tid_num > 0 {
                    parse::thread_url(tid_num)
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    println!("{}", fmt::table(&headers, &aligns, &grid));
}

fn print_user(uid: &str, public: &Value, gid: &Value, cult: &Value, radar: &Value) {
    let g = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let n = num;

    let golds = n(public, "golds");
    let ripport = n(public, "ripport");
    let points = n(gid, "points");
    println!("用户 {}", g(public, "username"));
    if let Ok(u) = uid.parse::<u64>() {
        if u > 0 {
            println!("主页 {}", parse::user_url(u));
        }
    }
    let realm = {
        let r = g(cult, "realm");
        if r.is_empty() {
            g(gid, "level")
        } else {
            r
        }
    };
    let next = g(cult, "next_realm");
    println!(
        "uid={}  境界:{}{}  组:{}  排名:{}",
        uid,
        realm,
        if next.is_empty() {
            String::new()
        } else {
            format!("→{}", next)
        },
        g(gid, "group"),
        g(public, "rank")
    );
    println!(
        "主题{} 回帖{} 精华{} 粉丝{} 关注{}",
        n(public, "threads"),
        n(public, "posts"),
        n(public, "digests"),
        n(gid, "fans"),
        n(gid, "follows")
    );
    println!("雪币:{} 积分:{} 活跃值:{}", golds, ripport, points);
    if let Some(prog) = cult.get("progress").and_then(|p| p.as_u64()) {
        println!("修炼进度 {}%", prog);
    }
    if let Some(tips) = cult.get("tips").and_then(|t| t.as_str()) {
        if !tips.is_empty() {
            println!("{}", tips);
        }
    }
    // radar：{"逆向":n,"漏洞":n,...,"all_ranks":n}
    let radar_keys = ["逆向", "漏洞", "渗透", "开发", "KCTF", "杂项"];
    let vals: Vec<String> = radar_keys
        .iter()
        .map(|k| format!("{}:{}", k, num(radar, k)))
        .collect();
    if vals.iter().any(|v| !v.ends_with(":0")) || num(radar, "all_ranks") > 0 {
        println!("能力雷达 {}", vals.join(" "));
    }
    let avatar = g(public, "avatar_url");
    if !avatar.is_empty() && !avatar.starts_with("static/") {
        println!(
            "头像 https://bbs.kanxue.com/{}",
            avatar.trim_start_matches('/')
        );
    }
}

/// 取数值字段：兼容 number / numeric-string
fn num(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(x) => x
            .as_u64()
            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(0),
        None => 0,
    }
}

/// JSON 接口字段里的 HTML 实体反转义（&quot; &amp; &lt; &gt; &#39; &nbsp;）
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
