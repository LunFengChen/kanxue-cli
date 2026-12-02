//! 认证：cookie 粘贴 + 多账号持久化（仿 zsxq-cli）。
//!
//! 存储：~/.config/kanxue/accounts.json（0600）
//!   {"active": "<name>", "accounts": {"<name>": {"cookie": "bbs_sid=...; bbs_token=..."}}}
//!
//! 看雪登录走 passport.kanxue.com SSO，账密接口有网易易盾验证码，
//! CLI 不自动登录——浏览器登录后把 bbs.kanxue.com 的 cookie 整串贴进来即可。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

fn dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("kanxue")
}

fn store_path() -> PathBuf {
    dir().join("accounts.json")
}

/// 存储文件路径（展示用）。
pub fn store_display() -> String {
    store_path().display().to_string()
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Account {
    /// bbs.kanxue.com 的整串 Cookie 头值（至少含 bbs_sid；写操作建议含 bbs_token）
    pub cookie: String,
    /// 登录自检到的 uid（展示用；旧账号可能没有）
    #[serde(default)]
    pub uid: Option<String>,
    /// 登录时拉到的用户名（展示用）
    #[serde(default)]
    pub username: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    active: Option<String>,
    accounts: HashMap<String, Account>,
    /// 拉黑名单：纯数字条目按 uid 匹配，其余按用户名（忽略 ASCII 大小写）
    #[serde(default)]
    blocked: Vec<String>,
}

fn load_store() -> Store {
    if let Ok(s) = fs::read_to_string(store_path()) {
        if let Ok(st) = serde_json::from_str(&s) {
            return st;
        }
    }
    Store::default()
}

fn save_store(st: &Store) -> Result<()> {
    let p = store_path();
    fs::create_dir_all(p.parent().unwrap())?;
    fs::write(&p, serde_json::to_string_pretty(st)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// 当前激活账号：(name, account)。
pub fn active() -> Option<(String, Account)> {
    let st = load_store();
    st.active
        .and_then(|n| st.accounts.get(&n).map(|a| (n, a.clone())))
}

/// 按名取账号。
pub fn account(name: &str) -> Option<Account> {
    load_store().accounts.get(name).cloned()
}

/// 登录态解析：--account 指定 > 激活账号。
pub fn resolve(name: Option<&str>) -> Result<(String, Account)> {
    if let Some(n) = name {
        return account(n)
            .map(|a| (n.to_string(), a))
            .with_context(|| format!("账号 '{}' 不存在，`kanxue auth list` 查看", n));
    }
    active().context("未登录：`kanxue auth login` 粘贴 bbs.kanxue.com cookie")
}

/// 新登录/覆盖账号，设为激活。
pub fn login(name: &str, cookie: &str, uid: Option<&str>, username: Option<&str>) -> Result<()> {
    let mut st = load_store();
    st.accounts.insert(
        name.to_string(),
        Account {
            cookie: cookie.to_string(),
            uid: uid.map(|s| s.to_string()),
            username: username.map(|s| s.to_string()),
        },
    );
    st.active = Some(name.to_string());
    save_store(&st)
}

/// (名字, 账号) 列表（按名排序）+ 激活名
pub fn list() -> (Vec<(String, Account)>, Option<String>) {
    let st = load_store();
    let mut v: Vec<(String, Account)> = st
        .accounts
        .iter()
        .map(|(k, a)| (k.clone(), a.clone()))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    (v, st.active)
}

/// 切换激活账号。
pub fn set_active(name: &str) -> Result<()> {
    let mut st = load_store();
    if !st.accounts.contains_key(name) {
        bail!("账号 '{}' 不存在，`kanxue auth list` 查看", name);
    }
    st.active = Some(name.to_string());
    save_store(&st)
}

/// 删除账号；删的是激活号则自动切到剩余第一个。
pub fn remove(name: &str) -> Result<()> {
    let mut st = load_store();
    if st.accounts.remove(name).is_none() {
        bail!("账号 '{}' 不存在", name);
    }
    if st.active.as_deref() == Some(name) {
        let mut rest: Vec<String> = st.accounts.keys().cloned().collect();
        rest.sort();
        st.active = rest.first().cloned();
    }
    save_store(&st)
}

// ---------- 拉黑名单（存在 accounts.json 顶层 blocked，与登录信息同文件） ----------

/// 黑名单判定器：load 一次后复用，避免逐行读盘。
pub struct Blocklist(Vec<String>);

impl Blocklist {
    pub fn load() -> Self {
        Self(load_store().blocked)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// uid：行内作者 uid；name：行内作者名。数字条目按 uid 等值，其余按名字。
    pub fn hits(&self, uid: u64, name: &str) -> bool {
        self.0.iter().any(|b| {
            if b.chars().all(|c| c.is_ascii_digit()) {
                uid != 0 && b.parse::<u64>().ok() == Some(uid)
            } else {
                !name.is_empty() && name.eq_ignore_ascii_case(b)
            }
        })
    }
}

/// 黑名单原始列表（展示用）。
pub fn blocked() -> Vec<String> {
    load_store().blocked
}

/// 拉黑 uid 或用户名；已存在报错。
pub fn block(entry: &str) -> Result<()> {
    let e = entry.trim();
    if e.is_empty() {
        bail!("空目标");
    }
    let mut st = load_store();
    if st.blocked.iter().any(|b| b.eq_ignore_ascii_case(e)) {
        bail!("'{}' 已在黑名单", e);
    }
    st.blocked.push(e.to_string());
    save_store(&st)
}

/// 解除拉黑（uid 或用户名，数字条目也可用对应用户名匹配不到——按原样删）。
pub fn unblock(entry: &str) -> Result<()> {
    let e = entry.trim();
    let mut st = load_store();
    let n = st.blocked.len();
    st.blocked.retain(|b| !b.eq_ignore_ascii_case(e));
    if st.blocked.len() == n {
        bail!("'{}' 不在黑名单，`kanxue blocked` 查看", e);
    }
    save_store(&st)
}

/// 输入形态识别：
/// - `bbs`   —— 整串 cookie（含 bbs_sid=...）或裸 bbs_sid，直接用；
/// - `sso`   —— passport_token（整串 cookie 里含 passport_token=，或裸 token 值），
///   走 index.htm?token= 换 bbs 会话；
/// - `none`  —— 无法识别。
#[derive(Debug, PartialEq)]
pub enum CookieKind {
    Bbs,
    Sso(String), // passport_token 值
    None,
}

pub fn classify_cookie(input: &str) -> CookieKind {
    let s = input.trim().trim_matches('"').trim_matches('\'');
    let s = s
        .strip_prefix("Cookie:")
        .or_else(|| s.strip_prefix("cookie:"))
        .unwrap_or(s)
        .trim();
    if s.is_empty() {
        return CookieKind::None;
    }
    // 整串 cookie：优先 bbs_sid（已是 bbs 会话）
    if s.contains("bbs_sid=") {
        return CookieKind::Bbs;
    }
    // 含 passport_token=（.kanxue.com 域 cookie 导出）
    if let Some(pos) = s.find("passport_token=") {
        let rest = &s[pos + "passport_token=".len()..];
        let tok: String = rest
            .split(|c: char| c == ';' || c == '&' || c.is_whitespace())
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !tok.is_empty() {
            return CookieKind::Sso(tok);
        }
    }
    // 裸 passport_token 值：编码态 [A-Za-z0-9_] 或解码态 base64（含 +/=），长度 >=20
    if s.len() >= 20
        && !s.contains(' ')
        && !s.contains(';')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c))
    {
        return CookieKind::Sso(s.to_string());
    }
    CookieKind::None
}

/// 输入可以是：整串 cookie（含 bbs_sid=...）、`bbs_sid=xxx; ...`、
/// 或只给 bbs_sid 的值。返回可直接当 Cookie 头用的串。
pub fn normalize_cookie(input: &str) -> Option<String> {
    let mut s = input.trim().trim_matches('"').trim_matches('\'');
    // 容忍 "Cookie: bbs_sid=..." 前缀
    if let Some(rest) = s
        .strip_prefix("Cookie:")
        .or_else(|| s.strip_prefix("cookie:"))
    {
        s = rest.trim();
    }
    if s.is_empty() {
        return None;
    }
    // 已是 k=v; k=v 形式：确认含 bbs_sid 或看起来像 cookie 串
    if s.contains("bbs_sid=") {
        // 去掉换行，压缩多余空白
        let cleaned = s
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        return Some(cleaned);
    }
    // 裸 bbs_sid 值（32 位左右字母数字）
    if !s.contains(' ') && !s.contains(';') && !s.contains('=') && s.len() >= 16 {
        return Some(format!("bbs_sid={}", s));
    }
    None
}

/// 从 cookie 串里取某个键的值（如 bbs_token → csrf_token）。
pub fn cookie_value(cookie: &str, key: &str) -> Option<String> {
    for part in cookie.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix(&format!("{}=", key)) {
            let v = v.trim();
            if !v.is_empty() && v != "deleted" {
                return Some(v.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_cookie() {
        let c = "__jsluid_s=abc; bbs_sid=xyz123; bbs_token=tok456; cookie_test=t";
        let n = normalize_cookie(c).unwrap();
        assert!(n.contains("bbs_sid=xyz123"));
        assert_eq!(cookie_value(&n, "bbs_token").unwrap(), "tok456");
        assert_eq!(cookie_value(&n, "missing"), None);
    }

    #[test]
    fn bare_sid() {
        let n = normalize_cookie("abcdefgh12345678ABCDEFGH").unwrap();
        assert_eq!(n, "bbs_sid=abcdefgh12345678ABCDEFGH");
    }

    #[test]
    fn rejects_garbage() {
        assert!(normalize_cookie("").is_none());
        assert!(normalize_cookie("hello world").is_none());
        assert!(normalize_cookie("short").is_none());
    }
}
