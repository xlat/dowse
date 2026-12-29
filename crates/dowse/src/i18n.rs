//! 面向用户的文案语言（中文 / 英文 / 法文）。
//!
//! 进程级全局设置，默认 [`Lang::Zh`]：桌面端和 MCP server 不调用 [`set_lang`]，
//! 看到的库内错误文案保持原样；只有 CLI 会在启动时按用户语言切换。

use std::sync::atomic::{AtomicU8, Ordering};

/// 文案语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// 中文（默认）。
    Zh,
    /// 英文。
    En,
    /// 法文。
    Fr,
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::Zh as u8);

impl Lang {
    /// 解析语言标记，大小写不敏感，只看主语言：`fr`、`fr-FR`、`zh_CN.UTF-8` 都可以。
    /// 不支持的语言返回 `None`。
    pub fn from_tag(tag: &str) -> Option<Self> {
        let primary = tag.trim().split(['-', '_', '.']).next()?;
        match primary.to_ascii_lowercase().as_str() {
            "zh" => Some(Self::Zh),
            "en" => Some(Self::En),
            "fr" => Some(Self::Fr),
            _ => None,
        }
    }

    /// 系统界面语言；不是中文或法文时一律用英文。
    pub fn detect_system() -> Self {
        system_lang().unwrap_or(Self::En)
    }
}

#[cfg(windows)]
fn system_lang() -> Option<Lang> {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;

    // LANGID 低 10 位是主语言：0x04 中文，0x0c 法文。
    match unsafe { GetUserDefaultUILanguage() } & 0x3ff {
        0x04 => Some(Lang::Zh),
        0x0c => Some(Lang::Fr),
        _ => None,
    }
}

#[cfg(not(windows))]
fn system_lang() -> Option<Lang> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
        .and_then(|tag| Lang::from_tag(&tag))
}

/// 当前文案语言。
pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        x if x == Lang::En as u8 => Lang::En,
        x if x == Lang::Fr as u8 => Lang::Fr,
        _ => Lang::Zh,
    }
}

/// 设置整个进程的文案语言。
pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// 按当前语言挑一条不带占位符的文案。
#[doc(hidden)]
pub fn pick(zh: &'static str, en: &'static str, fr: &'static str) -> &'static str {
    match lang() {
        Lang::Zh => zh,
        Lang::En => en,
        Lang::Fr => fr,
    }
}

/// 按当前语言格式化文案：`tr!(中文, 英文, 法文, 参数…)`，三条模板共用同一组参数，
/// 占位符由编译器逐条检查。
#[doc(hidden)]
#[macro_export]
macro_rules! tr {
    ($zh:literal, $en:literal, $fr:literal $($args:tt)*) => {
        match $crate::i18n::lang() {
            $crate::i18n::Lang::Zh => ::std::format!($zh $($args)*),
            $crate::i18n::Lang::En => ::std::format!($en $($args)*),
            $crate::i18n::Lang::Fr => ::std::format!($fr $($args)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_tag_reads_the_primary_language_only() {
        assert_eq!(Lang::from_tag("fr"), Some(Lang::Fr));
        assert_eq!(Lang::from_tag(" FR-ca "), Some(Lang::Fr));
        assert_eq!(Lang::from_tag("zh_CN.UTF-8"), Some(Lang::Zh));
        assert_eq!(Lang::from_tag("en-US"), Some(Lang::En));
        assert_eq!(Lang::from_tag("de"), None);
        assert_eq!(Lang::from_tag("french"), None);
        assert_eq!(Lang::from_tag(""), None);
    }
}
