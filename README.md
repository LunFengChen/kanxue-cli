# kanxue

看雪安全社区（bbs.kanxue.com）命令行客户端 —— 逆向/安全论坛的完整 CLI。

Rust 实现，结构仿 [`zsxq-cli`](../zsxq)：clap 子命令 + reqwest blocking + scraper 解析 + cookie 多账号。

## 安装

Linux / macOS 一键安装（二进制到 `~/.local/bin`，并自动配置 fish/bash/zsh 补全）：

```bash
curl -fsSL https://raw.githubusercontent.com/LunFengChen/kanxue-cli/master/install.sh | bash
```

Windows：到 [Releases](https://github.com/LunFengChen/kanxue-cli/releases) 下
`kanxue-cli-windows-x86_64.exe` 手动放入 PATH（install.sh 不适用）。

或源码编译（rustup 环境）：`cargo build --release`，产物在 `target/release/kanxue`。

## 功能

**浏览（匿名可用）**

| 命令 | 说明 |
|---|---|
| `kanxue forums` | 版块目录（树形，含 fid） |
| `kanxue forum <fid> [-p N] [--page N] [--digest] [--sort tid\|lastpid] [--ads]` | 版块主题列表；`-p`=拉取页数、`--page`=起始页（`--page 5 -p 2`=第5~6页）；`--sort tid`=最新发表（按发布时间），`lastpid`=最新回复（默认）；默认过滤推广帖，`--ads` 显示全部 |
| `kanxue thread <tid> [-p N] [--op-only]` | 主题详情 + 全部回帖（markdown 原文） |
| `kanxue user <uid>` | 用户主页聚合（境界/积分/雷达/修炼进度） |
| `kanxue user-threads\|user-replies\|user-digests <uid>` | 用户主题/回帖/精华列表 |
| `kanxue rank [all\|day\|month\|year]` | 积分排行（日榜=月榜，站点本身如此） |
| `kanxue hot [week\|month\|quarter\|year]` | 热榜 |
| `kanxue dynamic` | 全站最新动态（点赞/收藏/发帖/回帖） |
| `kanxue articles [栏目] [-p N]` | www 门户文章/专栏 feed；栏目：资讯/逆向/移动/漏洞/开发/IoT/WEB/CTF/业务安全/AI 或数字 id，不带=全部分类概览 |

所有列表/详情输出都带规范链接（`thread-N.htm`、`user-home-N.htm`、`forum-N-1.htm`、`article-detail-N.htm`），`-j` JSON 里对应 `url` 字段。

**登录后可用**

| 命令 | 说明 |
|---|---|
| `kanxue search <关键词> [--fid N]` | 搜索主题 |
| `kanxue new [threads\|posts\|digests] [-p N] [--page N] [--ads]` | 全站 feed：threads=新主题（按发布时间）、posts=最新回复、digests=最新精华；`-p`=页数、`--page`=起始页；默认过滤推广 |
| `kanxue collection [uid]` | 收藏列表 |
| `kanxue me` | 当前登录用户信息 |
| `kanxue signin` | 每日签到 |

**写操作**（消耗雪币/积分，谨慎）

| 命令 | 说明 |
|---|---|
| `kanxue post <fid> <标题> [内容\|-]` | 发新帖（`-` 或省略=stdin） |
| `kanxue reply <tid> <内容\|-> [--quote <pid>]` | 回帖 |
| `kanxue like <tid>` | 主题点赞（=赏雪币） |
| `kanxue like-post <tid> <pid>` | 回帖点赞 |
| `kanxue favorite <tid>` | 收藏开关（toggle） |
| `kanxue follow <uid>` | 关注开关（toggle） |

**黑名单**（纯本地过滤，不影响服务器；存于 accounts.json 顶层 `blocked`）

```bash
kanxue block <uid|用户名>    # 拉黑：其主题/回帖从 forum/new/search/user-*/hot/dynamic 过滤
kanxue unblock <uid|用户名>  # 解除
kanxue blocked              # 查看（uid 条目自动补用户名）
```

**账号**

```bash
kanxue auth login [name]     # 粘贴 cookie 或 passport_token 登录
kanxue auth list             # 账号列表（* = 激活）
kanxue auth use <name>       # 切换账号
kanxue auth status           # 登录态自检
kanxue auth logout [name]    # 删除凭据
```

全局参数：`-j/--json` 原始 JSON 输出、`-a/--account <name>` 指定账号。

## 登录方式

看雪账密登录有网易易盾验证码，CLI 不自动登录。两种 cookie 都支持：

1. **bbs cookie（推荐）**：浏览器登录 `bbs.kanxue.com` 后 F12 → Network → 任意请求 → 复制 `Cookie` 整串（含 `bbs_sid=`、`bbs_token=`），粘贴给 `kanxue auth login`。
2. **passport_token（SSO）**：登录 `www.kanxue.com`/`passport.kanxue.com` 后，从 `.kanxue.com` 域 cookie 里复制 `passport_token` 值（或整串 cookie），CLI 自动走 `index.htm?token=` 换 bbs 会话。

凭据存 `~/.config/kanxue/accounts.json`（0600），多账号 + `active` 切换。

## Shell 补全

支持 bash/zsh/fish。已安装时三者均已注册；新环境手动加：

```bash
eval "$(COMPLETE=bash kanxue)"   # bash
eval "$(COMPLETE=zsh kanxue)"    # zsh
eval "$(COMPLETE=fish kanxue)"   # fish
```

## 构建

```bash
cargo build --release
# 二进制：target/release/kanxue
```

## 实现要点（逆向结论）

- 平台 XiunoBBS 4.0 定制；JSON 端点统一 `{code:"0",message:...}`，POST 需 `X-Requested-With: XMLHttpRequest` + `csrf_token`（取自 `bbs_token` cookie）。
- 帖子正文优先取 `textarea.js-message-markdown`（markdown 原文）；回帖为 `div.message_rich_type` HTML → 本地转 md。
- 匿名可读：首页/版块/主题/用户/排行/动态/www 文章 feed；搜索、新主题 feed、写操作需登录。
- www 门户 feed：`GET www.kanxue.com/index-thread_list-{cat}-{page}.htm` → `{code,message:{list,totalnum,page,maxpage}}`；cat：0资讯 1逆向 2移动 3漏洞 4开发 5IoT 6WEB 7CTF 9业务安全 13AI。条目 `is_bbs_digest>=1`→bbs thread 链接、`is_external_link==1`→外链、否则 `article-detail-{articleid}.htm`。
- `my.htm` 对 SSO 会话会 302，登录自检改用首页 `var islogin`。
- `?token=` SSO：passport_token 免 cookie 换 `bbs_sid`+`bbs_token`，返回 302（Set-Cookie 在 302 上，客户端不能跟随重定向）。
- cookie 值是站点自定义 `_2B/_2F/_3D` 编码（`+`/`/`/`=`），原样回传即可。

分析过程存档：`~/Desktop/reverse/analysis/web/bbs.kanxue.com/`

## 已知限制

- `post`/`reply` 的表单字段按 XiunoBBS 惯例（`subject`/`message`）实现，未经真实发帖验证；如站点改字段需调整。
- `collection` 仅能查登录用户自己的收藏（接口按 uid 返回，实测他人 uid 也返回数据但权限以站点为准）。
- 私信（`www.kanxue.com/pm-send.htm`）未实现——跨域 + 表单结构未逆向。
