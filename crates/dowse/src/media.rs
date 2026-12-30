//! 视频 / 音频文件：按名字收录，视频另外收录内嵌的文本字幕（见 [`crate::subtitles`]）。
//!
//! 正文字段第一行放最近两级父目录名（如 `videos\road-trip`），因为媒体文件常常
//! 靠目录归类：专辑、歌手、剧集名往往只出现在目录上，文件名里没有。

use std::path::{Component, Path};

use crate::ext_groups::{AUDIO, VIDEO};
use crate::rules::IndexRules;

/// 正文里收录的父目录级数（对应常见的"歌手\专辑"、"剧名\季"两级归类）。
const PARENT_DIR_LEVELS: usize = 2;

/// 视频返回 `"video"`，音频返回 `"audio"`（即索引里的 `kind` 值），其余返回 `None`。
/// 只看扩展名；用户在规则里声明为文本的扩展名仍按文本处理。
pub(crate) fn media_kind(path: &Path, rules: &IndexRules) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if rules.is_extra_text_ext(&ext) || crate::secret_guard::is_sensitive_path(path) {
        return None;
    }
    if VIDEO.contains(&ext.as_str()) {
        Some("video")
    } else if AUDIO.contains(&ext.as_str()) {
        Some("audio")
    } else {
        None
    }
}

/// 媒体文件写进索引的正文：父目录名，加上内嵌字幕。
///
/// 会尝试读字幕的容器，正文里**一定**有换行（没有字幕也有），对账靠它认出旧版本
/// 只按名字收录、还没读过字幕的视频，见 [`subtitles_never_read`]。
pub(crate) fn media_content(path: &Path) -> String {
    let dirs = parent_dirs_text(path);
    // 云端占位文件不碰：读它会把整个视频下载回来。
    if !crate::subtitles::may_have_subtitles(path) || crate::cloud::is_cloud_placeholder_path(path)
    {
        return dirs;
    }
    format!("{dirs}\n{}", crate::subtitles::extract(path))
}

/// 索引里这个视频的正文是不是由不读字幕的旧版本写下的，需要重新收录一次。
pub(crate) fn subtitles_never_read(path: &Path, kind: &str, content: &str) -> bool {
    kind == "video"
        && !content.contains('\n')
        && crate::subtitles::may_have_subtitles(path)
        && !crate::cloud::is_cloud_placeholder_path(path)
}

/// 最近两级父目录名，不含盘符。直接放在盘根下的文件得到空串。
fn parent_dirs_text(path: &Path) -> String {
    let mut names: Vec<_> = path
        .parent()
        .into_iter()
        .flat_map(|dir| dir.components().rev())
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .take(PARENT_DIR_LEVELS)
        .collect();
    names.reverse();
    names.join(std::path::MAIN_SEPARATOR_STR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kind_covers_video_and_audio_but_not_typescript() {
        let rules = IndexRules::default();
        assert_eq!(media_kind(Path::new("a.WebM"), &rules), Some("video"));
        assert_eq!(media_kind(Path::new("a.opus"), &rules), Some("audio"));
        // `.ts` / `.mts` 也是视频容器扩展名，但这里一律当 TypeScript。
        assert_eq!(media_kind(Path::new("a.ts"), &rules), None);
        assert_eq!(media_kind(Path::new("a.mts"), &rules), None);
        assert_eq!(media_kind(Path::new("noext"), &rules), None);
    }

    #[cfg(windows)]
    #[test]
    fn parent_dirs_text_keeps_two_levels_without_the_drive() {
        let text = |p: &str| parent_dirs_text(Path::new(p));
        assert_eq!(text(r"\\?\D:\m\Artist\Album\01.mp3"), r"Artist\Album");
        assert_eq!(text(r"D:\videos\a.mp4"), "videos");
        assert_eq!(text(r"D:\a.mp4"), "");
    }
}
