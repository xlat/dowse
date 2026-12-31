//! [`tr!`] 宏。库和命令行程序各自引入一份，因此不必对外公开。

include!(concat!(env!("OUT_DIR"), "/tr_macros.rs"));

/// 按当前语言格式化文案。原文写在代码里，译文在 `locales/*.po`，占位符由编译器逐条检查。
///
/// 用法同 `format!`，只是直接写在文案里的变量要再传一次：`tr!("失败: {e}", e = e)`。
macro_rules! tr {
    ($zh:tt $($args:tt)*) => {
        match ::dowse::i18n::lang() {
            ::dowse::i18n::Lang::Zh => ::std::format!($zh $($args)*),
            ::dowse::i18n::Lang::En => tr_en!($zh $($args)*),
            ::dowse::i18n::Lang::Fr => tr_fr!($zh $($args)*),
        }
    };
}
