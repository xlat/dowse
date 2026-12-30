//! 相同正文只存一份：按内容寻址的正文存储（思路来自 Plakar / restic 这类备份工具）。
//!
//! 整盘索引里有大量内容完全相同的文件（依赖包、项目副本、导出的数据）。每份都单独
//! 分词、建倒排、存原文，体积和建索引时间都白白翻倍。这里把一篇正文写成一篇不对应
//! 任何文件的**正文文档**（`kind = "shared"`，带内容指纹 `blob_id`），文件文档只记
//! `content_ref` 指向它：
//!
//! - **写入**：指纹已经在索引里就只写引用，见 [`SharedFields::claim`]；
//! - **检索**：正文条件先在正文文档上求值，再换算成引用它们的文件，见
//!   [`SharedContentQuery`]。换算后的结果只含文件文档，可以跟文件名、路径、扩展名、
//!   时间等条件任意组合；
//! - **回收**：删文件只删引用，不再被引用的正文由 [`unused_blobs`] 找出来统一清理，
//!   中途崩溃最多多占一点空间。
//!
//! 跟备份工具不同，这里不把正文再切成小块去重：倒排表按整篇正文建立，切块对它没有
//! 帮助，只能省下一小部分原文存储。
//!
//! 短正文（[`MIN_SHARED_BYTES`] 以下）直接写在文件文档里，多一次间接引用不划算。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use sha2::{Digest, Sha256};
use tantivy::collector::{Count, DocSetCollector};
use tantivy::index::SegmentId;
use tantivy::query::{
    AllQuery, BooleanQuery, EnableScoring, Explanation, Occur, Query, Scorer, TermQuery, Weight,
};
use tantivy::schema::{Field, IndexRecordOption, Value};
use tantivy::{
    DocAddress, DocId, DocSet, Index, ReloadPolicy, Score, Searcher, SegmentReader, TERMINATED,
    TantivyDocument, Term,
};

use crate::Fields;

/// 正文文档的 `kind` 值；不对外展示。
pub(crate) const SHARED_KIND: &str = "shared";
pub(crate) const BLOB_ID: &str = "blob_id";
pub(crate) const CONTENT_REF: &str = "content_ref";
/// 短于这个字节数的正文不共享。
const MIN_SHARED_BYTES: usize = 512;

/// 指纹本身已经均匀分布，直接当哈希值用。
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("只用于 u64 键")
    }
    fn write_u64(&mut self, id: u64) {
        self.0 = id;
    }
}

type IdHash = BuildHasherDefault<IdHasher>;

/// 正文指纹：SHA-256 的前 64 位。一千万篇不同正文里出现一次碰撞的概率约为 3e-6。
fn content_id(content: &str) -> u64 {
    let digest = Sha256::digest(content.as_bytes());
    u64::from_be_bytes(digest[..8].try_into().expect("SHA-256 有 32 字节"))
}

/// 共享正文用到的字段，加上写入端已知的指纹集合。旧版索引没有这些字段。
pub(crate) struct SharedFields {
    pub blob_id: Field,
    pub content_ref: Field,
    /// 索引里已有、或本次会话已经写入但未必提交的指纹。写入端重开（未提交的写入被
    /// 丢弃）后必须用 [`Self::load_known`] 重新对齐，否则会留下指向空处的引用。
    known: Mutex<HashSet<u64, IdHash>>,
}

impl SharedFields {
    pub(crate) fn new(blob_id: Field, content_ref: Field) -> Self {
        Self {
            blob_id,
            content_ref,
            known: Mutex::default(),
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, HashSet<u64, IdHash>> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 这篇正文该共享时返回 `(指纹, 是否需要先写入正文文档)`。
    pub(crate) fn claim(&self, content: &str) -> Option<(u64, bool)> {
        if content.len() < MIN_SHARED_BYTES {
            return None;
        }
        let id = content_id(content);
        Some((id, self.known().insert(id)))
    }

    /// 撤销一次 [`Self::claim`]：正文文档没写成功，或者正文已被回收。
    pub(crate) fn forget(&self, id: u64) {
        self.known().remove(&id);
    }

    /// 按已提交的索引内容重置已知指纹。
    pub(crate) fn load_known(&self, index: &Index) -> Result<()> {
        let mut known = HashSet::default();
        for reader in committed(index)?.segment_readers() {
            for_each_id(reader, BLOB_ID, |_, id| {
                known.insert(id);
            })?;
        }
        *self.known() = known;
        Ok(())
    }
}

fn committed(index: &Index) -> Result<Searcher> {
    let reader: tantivy::IndexReader = index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()?;
    Ok(reader.searcher())
}

/// 遍历一个段里未删除文档的某个指纹列。
fn for_each_id(
    reader: &SegmentReader,
    column: &str,
    mut visit: impl FnMut(DocId, u64),
) -> tantivy::Result<()> {
    if let Some(ids) = reader.fast_fields().column_opt::<u64>(column)? {
        for doc in reader.doc_ids_alive() {
            if let Some(id) = ids.first(doc) {
                visit(doc, id);
            }
        }
    }
    Ok(())
}

/// 已提交的索引里不再被任何文件引用的正文指纹。
pub(crate) fn unused_blobs(index: &Index) -> Result<Vec<u64>> {
    let searcher = committed(index)?;
    let mut unused: HashSet<u64, IdHash> = HashSet::default();
    for reader in searcher.segment_readers() {
        for_each_id(reader, BLOB_ID, |_, id| {
            unused.insert(id);
        })?;
    }
    for reader in searcher.segment_readers() {
        for_each_id(reader, CONTENT_REF, |_, id| {
            unused.remove(&id);
        })?;
    }
    Ok(unused.into_iter().collect())
}

/// 文件文档的正文是不是另存在正文文档里。
pub(crate) fn has_content_ref(reader: &SegmentReader, doc: DocId) -> tantivy::Result<bool> {
    let refs = reader.fast_fields().column_opt::<u64>(CONTENT_REF)?;
    Ok(refs.is_some_and(|refs| refs.first(doc).is_some()))
}

/// 文件文档的正文指纹；正文直接写在文档里时为 `None`。
pub(crate) fn content_ref(fields: &Fields, doc: &TantivyDocument) -> Option<u64> {
    doc.get_first(fields.shared.as_ref()?.content_ref)?.as_u64()
}

/// 存着这个文件正文的正文文档；正文直接写在文件文档里时为 `None`。
pub(crate) fn content_address(
    fields: &Fields,
    searcher: &Searcher,
    doc: &TantivyDocument,
) -> Result<Option<DocAddress>> {
    let (Some(shared), Some(id)) = (&fields.shared, content_ref(fields, doc)) else {
        return Ok(None);
    };
    let blob = TermQuery::new(
        Term::from_field_u64(shared.blob_id, id),
        IndexRecordOption::Basic,
    );
    Ok(searcher.search(&blob, &DocSetCollector)?.into_iter().next())
}

/// 取一篇文件文档的正文，需要时到正文文档里去拿。
pub(crate) fn content_of<'a>(
    fields: &Fields,
    searcher: &Searcher,
    doc: &'a TantivyDocument,
) -> Result<Cow<'a, str>> {
    fn text(doc: &TantivyDocument, content: Field) -> &str {
        doc.get_first(content)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
    }
    Ok(match content_address(fields, searcher, doc)? {
        Some(addr) => Cow::Owned(text(&searcher.doc(addr)?, fields.content).to_owned()),
        None => Cow::Borrowed(text(doc, fields.content)),
    })
}

fn blobs_query(fields: &Fields) -> Box<dyn Query> {
    Box::new(TermQuery::new(
        Term::from_field_text(fields.kind, SHARED_KIND),
        IndexRecordOption::Basic,
    ))
}

/// 匹配全部文件文档，不含正文文档。
pub(crate) fn files_query(fields: &Fields) -> Box<dyn Query> {
    Box::new(BooleanQuery::new(vec![
        (Occur::Must, Box::new(AllQuery)),
        (Occur::MustNot, blobs_query(fields)),
    ]))
}

/// 索引里的文件数，不含正文文档。
pub(crate) fn file_count(searcher: &Searcher, fields: &Fields) -> Result<u64> {
    let blobs = searcher.search(&blobs_query(fields), &Count)? as u64;
    Ok(searcher.num_docs() - blobs)
}

const NOT_A_BLOB: u32 = u32::MAX;

/// 某个 reader 快照里"正文文档 → 引用它的文件文档"的对照表。
struct Links {
    /// `[段][文档]` → 正文编号；整段没有正文文档时内层为空。
    blob_of_doc: Vec<Vec<u32>>,
    /// 正文 `n` 的文件是 `files[starts[n]..starts[n + 1]]`。
    starts: Vec<u32>,
    files: Vec<(u32, DocId)>,
}

impl Links {
    fn build(searcher: &Searcher) -> tantivy::Result<Self> {
        let readers = searcher.segment_readers();
        let mut numbers: HashMap<u64, u32, IdHash> = HashMap::default();
        let mut blob_of_doc = Vec::with_capacity(readers.len());
        for reader in readers {
            let mut blobs = Vec::new();
            for_each_id(reader, BLOB_ID, |doc, id| {
                if blobs.is_empty() {
                    blobs = vec![NOT_A_BLOB; reader.max_doc() as usize];
                }
                let next = numbers.len() as u32;
                blobs[doc as usize] = *numbers.entry(id).or_insert(next);
            })?;
            blob_of_doc.push(blobs);
        }

        let mut refs: Vec<(u32, u32, DocId)> = Vec::new();
        let mut starts = vec![0u32; numbers.len() + 1];
        for (segment, reader) in readers.iter().enumerate() {
            for_each_id(reader, CONTENT_REF, |doc, id| {
                if let Some(&blob) = numbers.get(&id) {
                    starts[blob as usize + 1] += 1;
                    refs.push((blob, segment as u32, doc));
                }
            })?;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut files = vec![(0, 0); refs.len()];
        for (blob, segment, doc) in refs {
            let at = &mut next[blob as usize];
            files[*at as usize] = (segment, doc);
            *at += 1;
        }
        Ok(Self {
            blob_of_doc,
            starts,
            files,
        })
    }

    fn files_of(&self, blob: u32) -> &[(u32, DocId)] {
        let blob = blob as usize;
        &self.files[self.starts[blob] as usize..self.starts[blob + 1] as usize]
    }
}

/// 按 reader 快照缓存 [`Links`]：索引没有新提交时，连续输入不必每次重建。
#[derive(Default)]
pub(crate) struct LinkCache(Mutex<Option<(u64, Arc<Links>)>>);

impl LinkCache {
    fn get(&self, searcher: &Searcher) -> tantivy::Result<Arc<Links>> {
        let generation = searcher.generation().generation_id();
        let mut cached = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((id, links)) = cached.as_ref()
            && *id == generation
        {
            return Ok(links.clone());
        }
        let links = Arc::new(Links::build(searcher)?);
        *cached = Some((generation, links.clone()));
        Ok(links)
    }
}

/// 包住一条**只含正文字段**的查询，让它匹配"正文满足条件的文件"而不是正文文档本身。
/// 正文直接写在文件文档里的照常匹配。
#[derive(Clone)]
pub(crate) struct SharedContentQuery {
    inner: Arc<dyn Query>,
    links: Arc<LinkCache>,
}

impl SharedContentQuery {
    pub(crate) fn wrap(inner: Box<dyn Query>, links: &Arc<LinkCache>) -> Box<dyn Query> {
        Box::new(Self {
            inner: inner.into(),
            links: links.clone(),
        })
    }

    /// 处理 `QueryParser` 的产物：它把文件名和正文条件混在一棵布尔树里，逐个叶子包装。
    pub(crate) fn wrap_leaves(
        query: Box<dyn Query>,
        content: Field,
        links: &Arc<LinkCache>,
    ) -> Box<dyn Query> {
        if let Some(tree) = query.downcast_ref::<BooleanQuery>() {
            let clauses = tree
                .clauses()
                .iter()
                .map(|(occur, q)| (*occur, Self::wrap_leaves(q.box_clone(), content, links)))
                .collect();
            return Box::new(BooleanQuery::with_minimum_required_clauses(
                clauses,
                tree.get_minimum_number_should_match(),
            ));
        }
        let (mut any, mut all) = (false, true);
        query.query_terms(&mut |term, _| {
            any = true;
            all &= term.field() == content;
        });
        if any && all {
            Self::wrap(query, links)
        } else {
            query
        }
    }
}

impl fmt::Debug for SharedContentQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SharedContentQuery")
            .field(&self.inner)
            .finish()
    }
}

impl Query for SharedContentQuery {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let weight = self.inner.weight(scoring)?;
        let Some(searcher) = scoring.searcher() else {
            return Ok(weight);
        };
        let links = self.links.get(searcher)?;
        if links.starts.len() == 1 {
            return Ok(weight);
        }

        let readers = searcher.segment_readers();
        let mut found: Vec<Vec<(DocId, Score)>> = vec![Vec::new(); readers.len()];
        for (segment, reader) in readers.iter().enumerate() {
            let blobs = &links.blob_of_doc[segment];
            let alive = reader.alive_bitset();
            let mut scorer = weight.scorer(reader, 1.0)?;
            let mut doc = scorer.doc();
            while doc != TERMINATED {
                if alive.is_none_or(|bits| bits.is_alive(doc)) {
                    let score = if scoring.is_scoring_enabled() {
                        scorer.score()
                    } else {
                        1.0
                    };
                    match blobs.get(doc as usize) {
                        Some(&blob) if blob != NOT_A_BLOB => {
                            for &(segment, file) in links.files_of(blob) {
                                found[segment as usize].push((file, score));
                            }
                        }
                        _ => found[segment].push((doc, score)),
                    }
                }
                doc = scorer.advance();
            }
        }

        let hits = readers
            .iter()
            .zip(found)
            .map(|(reader, found)| (reader.segment_id(), Hits::new(found, reader.max_doc())))
            .collect();
        Ok(Box::new(SharedContentWeight { hits }))
    }

    fn query_terms<'a>(&'a self, visitor: &mut dyn FnMut(&'a Term, bool)) {
        self.inner.query_terms(visitor);
    }
}

/// 一个段里命中的文件文档，按文档号升序。
#[derive(Default)]
struct Hits {
    docs: Vec<DocId>,
    scores: Vec<Score>,
}

impl Hits {
    fn new(mut found: Vec<(DocId, Score)>, max_doc: DocId) -> Arc<Self> {
        // 命中很多时按文档号填表再扫一遍，比排序快。
        if found.len() > max_doc as usize / 16 {
            let mut scores = vec![Score::NAN; max_doc as usize];
            for (doc, score) in &found {
                scores[*doc as usize] = *score;
            }
            found.clear();
            found.extend(
                scores
                    .into_iter()
                    .enumerate()
                    .filter(|(_, score)| !score.is_nan())
                    .map(|(doc, score)| (doc as DocId, score)),
            );
        } else {
            found.sort_unstable_by_key(|(doc, _)| *doc);
            found.dedup_by_key(|(doc, _)| *doc);
        }
        let (docs, scores) = found.into_iter().unzip();
        Arc::new(Self { docs, scores })
    }
}

struct SharedContentWeight {
    hits: HashMap<SegmentId, Arc<Hits>>,
}

impl Weight for SharedContentWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(HitScorer {
            hits: self
                .hits
                .get(&reader.segment_id())
                .cloned()
                .unwrap_or_default(),
            at: 0,
            boost,
        }))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut scorer = self.scorer(reader, 1.0)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(Explanation::new("SharedContentQuery", scorer.score()))
    }
}

struct HitScorer {
    hits: Arc<Hits>,
    at: usize,
    boost: Score,
}

impl DocSet for HitScorer {
    fn advance(&mut self) -> DocId {
        self.at = (self.at + 1).min(self.hits.docs.len());
        self.doc()
    }

    fn seek(&mut self, target: DocId) -> DocId {
        // 先成倍探测再二分：跟别的条件求交集时，目标通常就在前面不远。
        let rest = &self.hits.docs[self.at..];
        let mut step = 1;
        while step < rest.len() && rest[step] < target {
            step *= 2;
        }
        let low = step / 2;
        let high = (step + 1).min(rest.len());
        self.at += low + rest[low..high].partition_point(|doc| *doc < target);
        self.doc()
    }

    fn doc(&self) -> DocId {
        self.hits.docs.get(self.at).copied().unwrap_or(TERMINATED)
    }

    fn size_hint(&self) -> u32 {
        (self.hits.docs.len() - self.at) as u32
    }
}

impl Scorer for HitScorer {
    fn score(&mut self) -> Score {
        self.hits.scores[self.at] * self.boost
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IndexUpdater, PendingChange, PendingOp, Searcher as Dowse};
    use std::path::Path;

    #[test]
    fn hits_seek_like_a_linear_scan() {
        let docs: Vec<DocId> = (0..200).filter(|d| d % 7 == 0 || d % 11 == 0).collect();
        for max_doc in [200, 200_000] {
            let found = docs.iter().rev().map(|d| (*d, *d as Score)).collect();
            let hits = Hits::new(found, max_doc);
            assert_eq!(hits.docs, docs);
            for from in 0..docs.len() {
                for target in docs[from]..=201 {
                    let mut scorer = HitScorer {
                        hits: hits.clone(),
                        at: from,
                        boost: 1.0,
                    };
                    let expected = docs.iter().copied().find(|d| *d >= target);
                    assert_eq!(scorer.seek(target), expected.unwrap_or(TERMINATED));
                }
            }
        }
    }

    fn long(marker: &str) -> String {
        format!(
            "{marker} premier\n{}{marker} dernier",
            "remplissage utile\n".repeat(60)
        )
    }

    fn found(searcher: &Dowse, query: &str) -> Vec<String> {
        searcher.reload().unwrap();
        let page = searcher
            .search_paged(query, 50, 0, None, crate::SortMode::Relevance)
            .unwrap();
        let mut names: Vec<String> = page
            .hits
            .iter()
            .map(|h| {
                let name = Path::new(&h.path).file_name().unwrap();
                name.to_string_lossy().into_owned()
            })
            .collect();
        assert_eq!(page.total, names.len(), "{query}");
        names.sort();
        names
    }

    fn blobs(index_dir: &Path) -> usize {
        let index =
            Index::open_in_dir(crate::meta::active_tantivy_dir(index_dir).unwrap()).unwrap();
        let mut n = 0;
        for reader in committed(&index).unwrap().segment_readers() {
            for_each_id(reader, BLOB_ID, |_, _| n += 1).unwrap();
        }
        n
    }

    #[test]
    fn copies_share_one_content_and_every_query_still_finds_each_file() -> Result<()> {
        let index_dir = tempfile::tempdir()?;
        let root = tempfile::Builder::new().prefix("dowse-share-").tempdir()?;
        let root = root.path().canonicalize()?;
        std::fs::create_dir(root.join("copie"))?;
        for name in ["un.md", "copie/deux.md", "copie/trois.txt"] {
            std::fs::write(root.join(name), long("zorglub"))?;
        }
        std::fs::write(root.join("autre.md"), long("fantasio"))?;
        std::fs::write(root.join("court.md"), "zorglub court")?;
        crate::rebuild_index(index_dir.path(), &root)?;
        assert_eq!(blobs(index_dir.path()), 2);

        let searcher = Dowse::open(index_dir.path())?;
        assert_eq!(searcher.num_docs(), 5, "正文文档不计入文档数");
        let all = ["court.md", "deux.md", "trois.txt", "un.md"];
        assert_eq!(found(&searcher, "zorglub"), all);
        assert_eq!(found(&searcher, "zorg"), all);
        let long_ones = &all[1..];
        assert_eq!(found(&searcher, "\"zorglub premier\""), long_ones);
        assert_eq!(found(&searcher, "text:remplissage zorglub"), long_ones);
        // 文件名和正文条件混在一起、再叠加路径 / 扩展名 / 排除条件。
        assert_eq!(found(&searcher, "deux zorglub"), ["deux.md"]);
        assert_eq!(
            found(&searcher, "zorglub path:copie"),
            ["deux.md", "trois.txt"]
        );
        assert_eq!(found(&searcher, "remplissage NOT zorglub"), ["autre.md"]);
        assert_eq!(found(&searcher, "NOT zorglub"), ["autre.md"]);
        assert_eq!(found(&searcher, "zorglub OR fantasio").len(), 5);

        for hit in searcher.search("remplissage zorglub", 10)? {
            assert!(hit.snippet.contains("zorglub"), "{}", hit.snippet);
            assert!(!hit.highlighted.is_empty());
        }
        let copy = root.join("copie").join("deux.md");
        let copy = copy.to_string_lossy();
        let preview = searcher.preview(&copy, "dernier")?.unwrap();
        assert!(preview.snippet.contains("dernier") && !preview.highlighted.is_empty());
        let chunk = searcher
            .read_indexed_content_chunk(&copy, 0, 100_000)?
            .unwrap();
        assert_eq!(chunk.content, long("zorglub"));
        let recent = searcher.recent_files(&crate::RecentFilesOptions {
            excerpt_chars: 20,
            ..Default::default()
        })?;
        assert_eq!(recent.total, 5);
        assert!(recent.hits.iter().all(|h| h.excerpt.is_some()));
        Ok(())
    }

    #[test]
    fn copies_are_found_by_both_spellings_and_by_chinese_text() -> Result<()> {
        let index_dir = tempfile::tempdir()?;
        let root = tempfile::Builder::new().prefix("dowse-share-").tempdir()?;
        let root = root.path().canonicalize()?;
        for name in ["a.md", "b.md"] {
            std::fs::write(root.join(name), long("déclaration reçue 财务报告"))?;
        }
        std::fs::write(root.join("c.md"), long("autre"))?;
        crate::rebuild_index(index_dir.path(), &root)?;
        assert_eq!(blobs(index_dir.path()), 2);

        let searcher = Dowse::open(index_dir.path())?;
        for query in [
            "déclaration",
            "declaration",
            "décl",
            "\"declaration recue\"",
            "\"déclaration reçue\"",
            "text:reçue",
            "text:recue",
            "财务报",
            "text:财务报",
            "declaration 财务报",
        ] {
            assert_eq!(found(&searcher, query), ["a.md", "b.md"], "{query}");
        }
        for query in ["remplissage -reçue", "remplissage -财务报"] {
            assert_eq!(found(&searcher, query), ["c.md"], "{query}");
        }
        Ok(())
    }

    #[test]
    fn deleting_and_changing_copies_keeps_the_others_searchable() -> Result<()> {
        let index_dir = tempfile::tempdir()?;
        let root = tempfile::Builder::new().prefix("dowse-share-").tempdir()?;
        let root = root.path().canonicalize()?;
        for name in ["a.md", "b.md", "c.md"] {
            std::fs::write(root.join(name), long("zorglub"))?;
        }
        crate::rebuild_index(index_dir.path(), &root)?;
        let searcher = Dowse::open(index_dir.path())?;
        let mut updater = IndexUpdater::open(index_dir.path())?;
        let change = |name: &str, op| PendingChange {
            path: root.join(name),
            op,
        };

        std::fs::remove_file(root.join("a.md"))?;
        std::fs::write(root.join("b.md"), long("fantasio"))?;
        updater.apply(&[
            change("a.md", PendingOp::Remove),
            change("b.md", PendingOp::Upsert),
        ])?;
        assert_eq!(found(&searcher, "zorglub"), ["c.md"]);
        assert_eq!(found(&searcher, "fantasio"), ["b.md"]);
        assert_eq!(updater.drop_unused_contents()?, 0);

        std::fs::remove_file(root.join("c.md"))?;
        updater.apply(&[change("c.md", PendingOp::Remove)])?;
        assert_eq!(updater.drop_unused_contents()?, 1);
        assert_eq!(blobs(index_dir.path()), 1);

        // 回收过的正文再次出现时要重新写入，而不是引用已经不存在的那份。
        std::fs::write(root.join("d.md"), long("zorglub"))?;
        updater.apply(&[change("d.md", PendingOp::Upsert)])?;
        assert_eq!(found(&searcher, "zorglub"), ["d.md"]);
        Ok(())
    }

    #[test]
    fn rolled_back_contents_are_written_again() -> Result<()> {
        let index_dir = tempfile::tempdir()?;
        let root = tempfile::Builder::new().prefix("dowse-share-").tempdir()?;
        let root = root.path().canonicalize()?;
        std::fs::write(root.join("seed.md"), "seed")?;
        crate::rebuild_index(index_dir.path(), &root)?;
        let mut updater = IndexUpdater::open(index_dir.path())?;

        std::fs::write(root.join("a.md"), long("zorglub"))?;
        updater.stage_without_commit(&root.join("a.md"))?;
        updater.reopen_writer()?;
        updater.apply(&[PendingChange {
            path: root.join("a.md"),
            op: PendingOp::Upsert,
        }])?;
        assert_eq!(found(&Dowse::open(index_dir.path())?, "zorglub"), ["a.md"]);
        Ok(())
    }
}
