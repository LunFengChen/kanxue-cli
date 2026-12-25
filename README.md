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
| `kanxue like <tid> [--golds N] [--comment S]` | 主题点赞/赞赏（golds 0-10，0=纯点赞不花币；已赞过幂等返回） |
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

## 正文安全验证（内置自动解锁，纯本地）

看雪部分帖子页会对未解锁的账号会话返回网易易盾滑块验证页（`NECaptchaValidate` + `安全验证`）。`kanxue` 已内置完整易盾 type=2 协议，**不依赖 Python、外部脚本或任何打码平台**：

1. 正文页命中验证页时，解析 `captchaId`、表单 action、`tid`；
2. 本地跑易盾流程：`getconf` → ir-sdk `/v4/j/up` → `gdxidpyhxde` 指纹 → `get` → 缺口识别 → `check`；
3. 易盾链路单独用 `wreq` 做 Chrome TLS/HTTP1/HTTP2 仿真（`c.dun.163.com` 会校验传输层指纹），UA 与 `gdxidpyhxde` 指纹保持易盾移动端采集到的那一套；看雪站内请求仍走 `reqwest`；
4. 缺口识别为纯 Rust 模板匹配（Canny 风格边缘 + `TM_CCOEFF_NORMED`），拖动轨迹与 47 维行为特征按协议生成；拖动距离按看雪 `captchaId` 实测标定为 `gap_x - px0 - 2`（8/8 首检通过）；
5. `validate` 按 `CN31_<slash_map(aes(validate::fp))>_v_i_1` 包装，带当前账号 cookie 提交回验证表单；
6. 成功后自动重试原请求。一次解锁绑定账号会话，约 1 小时内读全站正文不再触发。

网络只访问 `c.dun.163.com`、`ir-sdk.dun.163.com` 和验证码图片 CDN；cookie 始终复用 `KxClient` 的登录态，不落日志。匿名会话无法解锁（没有可绑定的账号 cookie）。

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

- 平台 XiunoBBS 4.0 定制；JSON 端点统一 `{code:"0",message:...}`，POST 需 `X-Requested-With: XMLHttpRequest` + `csrf_token`；两类 csrf：多数接口用 `bbs_token` cookie，`thumbs_up`（点赞/赞赏）校验页面 `<meta name="csrf-token">`。
- 帖子正文优先取 `textarea.js-message-markdown`（markdown 原文）；回帖为 `div.message_rich_type` HTML → 本地转 md。
- 「回复或点赞可见」是服务端截断：Markdown 帖隐藏 textarea 里仍是全文（可直接读）；富文本帖只下发截断 HTML，`locked=true`，需 `kanxue reply` 或 `kanxue like` 后再读全文。
- 回帖走快速回帖表单 `POST post-create-{tid}-1.htm`（`doctype=1&return_html=1&quotepid=0&message=`）；点赞 `POST thumbs_up-thumbs.htm`（`threadid,type,page,golds,comments`+meta csrf），`code=1`=已赞过。
- `<mark class="encrypted">` 是看雪 URL 混淆（`/plugin/link/kx_url_decrypt.js`：3 位盐 + 替换表还原 base64 + `xn.urldecode`），本地离线解码。
- 匿名可读：首页/版块/主题/用户/排行/动态/www 文章 feed；搜索、新主题 feed、写操作需登录。
- www 门户 feed：`GET www.kanxue.com/index-thread_list-{cat}-{page}.htm` → `{code,message:{list,totalnum,page,maxpage}}`；cat：0资讯 1逆向 2移动 3漏洞 4开发 5IoT 6WEB 7CTF 9业务安全 13AI。条目 `is_bbs_digest>=1`→bbs thread 链接、`is_external_link==1`→外链、否则 `article-detail-{articleid}.htm`。
- `my.htm` 对 SSO 会话会 302，登录自检改用首页 `var islogin`。
- `?token=` SSO：passport_token 免 cookie 换 `bbs_sid`+`bbs_token`，返回 302（Set-Cookie 在 302 上，客户端不能跟随重定向）。
- cookie 值是站点自定义 `_2B/_2F/_3D` 编码（`+`/`/`/`=`），原样回传即可。

分析过程存档：`~/Desktop/reverse/analysis/web/bbs.kanxue.com/`

## 已知限制

- `post` 的表单字段按 XiunoBBS 惯例（`subject`/`message`）实现，未经真实发帖验证（`reply` 已按页面快速回帖表单实测通过）；如站点改字段需调整。
- `collection` 仅能查登录用户自己的收藏（接口按 uid 返回，实测他人 uid 也返回数据但权限以站点为准）。
- 私信（`www.kanxue.com/pm-send.htm`）未实现——跨域 + 表单结构未逆向。
