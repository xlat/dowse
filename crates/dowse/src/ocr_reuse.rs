//! 内容完全相同的图片 / 扫描件只识别一次。
//!
//! 识别前先看有没有大小相同、已经识别过的文件，有才读文件算哈希逐个比对；大多数
//! 图片大小各不相同，不会多读一次盘。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::indexer::file_stat;
use crate::ocr_queue::OcrQueue;

type Hash = [u8; 32];

/// 本次运行里算过的文件哈希，由全部 worker 共用。
#[derive(Default)]
pub(crate) struct FileHashes(Mutex<HashMap<(PathBuf, i64), Hash>>);

impl FileHashes {
    /// `path` 在给定 `(mtime, size)` 下的内容哈希；文件变了、读不到或者要触发云端
    /// 下载时返回 `None`。
    fn get(&self, path: &Path, mtime: i64, size: u64) -> Option<Hash> {
        let key = (path.to_path_buf(), mtime);
        let known = |hashes: &Self| {
            let hashes = hashes.0.lock().unwrap_or_else(|e| e.into_inner());
            hashes.get(&key).copied()
        };
        if file_stat(path) != Some((mtime, size)) {
            return None;
        }
        if let Some(hash) = known(self) {
            return Some(hash);
        }
        if crate::cloud::should_skip_path(path, &crate::rules::active_rules()) {
            return None;
        }
        let hash = hash_file(path).ok()?;
        // 读的过程中文件又变了，算出来的就不是当时识别的内容。
        if file_stat(path) != Some((mtime, size)) {
            return None;
        }
        let mut hashes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        hashes.insert(key, hash);
        Some(hash)
    }

    /// 找一个内容完全相同、已经识别过的文件，返回它的识别结果。
    ///
    /// `waiting` 是识别完但还没写回队列的结果 `(路径, mtime, size, 正文)`。图片和 PDF
    /// 的识别结果格式不同，不互相借用。
    pub(crate) fn find_recognized_copy(
        &self,
        queue: &OcrQueue,
        waiting: Vec<(PathBuf, i64, u64, String)>,
        path: &Path,
        mtime: i64,
        size: u64,
    ) -> Option<String> {
        let is_pdf = crate::ocr::is_pdf(path);
        let done = queue
            .recognized_with_size(size)
            .into_iter()
            .map(|(path, mtime)| (path, mtime, None));
        let candidates: Vec<_> = waiting
            .into_iter()
            .map(|(path, mtime, _, content)| (path, mtime, Some(content)))
            .chain(done)
            .filter(|(other, ..)| other != path && crate::ocr::is_pdf(other) == is_pdf)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let hash = self.get(path, mtime, size)?;
        candidates.into_iter().find_map(|(other, mtime, content)| {
            if self.get(&other, mtime, size)? != hash {
                return None;
            }
            content.or_else(|| queue.cached_content(&other, mtime, size))
        })
    }
}

fn hash_file(path: &Path) -> io::Result<Hash> {
    let mut hasher = Sha256::new();
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0; 1 << 16];
    loop {
        match io::Read::read(&mut file, &mut buffer)? {
            0 => return Ok(hasher.finalize().into()),
            n => hasher.update(&buffer[..n]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_identical_unchanged_files_of_the_same_nature_are_reused() {
        let index = tempfile::tempdir().unwrap();
        let queue = OcrQueue::for_index_dir(&index.path().join("index"));
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let (mtime, size) = file_stat(&path).unwrap();
            (path, mtime, size)
        };
        let find = |(path, mtime, size): &(PathBuf, i64, u64), waiting| {
            FileHashes::default().find_recognized_copy(&queue, waiting, path, *mtime, *size)
        };
        let copy = file("copy.png", b"same bytes");
        assert_eq!(find(&copy, vec![]), None);

        let (path, mtime, size) = file("other.png", b"diff bytes");
        queue.mark_processed(path, mtime, size, "other".into());
        let (path, mtime, size) = file("scan.pdf", b"same bytes");
        queue.mark_processed(path, mtime, size, "pdf".into());
        assert_eq!(find(&copy, vec![]), None);

        let (first, mtime, size) = file("first.jpg", b"same bytes");
        let waiting = vec![(first.clone(), mtime, size, "text".to_owned())];
        assert_eq!(find(&copy, waiting).as_deref(), Some("text"));
        queue.mark_processed(first.clone(), mtime, size, "text".into());
        assert_eq!(find(&copy, vec![]).as_deref(), Some("text"));

        // 识别过的那份后来被改了：记录里的正文不再对应磁盘上的内容。
        std::fs::write(&first, b"new content").unwrap();
        assert_eq!(find(&copy, vec![]), None);
    }
}
