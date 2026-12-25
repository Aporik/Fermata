//! Embeddings of a channel's chunks and lines as 8-bit integers, in four files per channel beside
//! the Workspace. A search holds the chunks in memory and reads only the lines it needs.
//!
//! `<channel>.chunks.meta` and `<channel>.lines.meta` list an item, row and scale per vector in
//! ascending order, and the `.i8` file beside each holds the vectors in the same order. All
//! numbers are little-endian. The four headers name one save, so files that a crash left of two
//! saves count as no vectors. So do files of another version, since they can be made again.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::archive::{ChannelId, ItemId};

const MAGIC: [u8; 4] = *b"FMEM";
const VERSION: u16 = 1;
/// Bytes of an [`Entry`].
const ENTRY: usize = 24;
const TABLES: [&str; 2] = ["chunks", "lines"];

/// Scales `vector` to length 1, then to integers from -127 to 127. An integer times the returned
/// scale is the value it stands for. A zero vector stays zero with scale 0.
pub fn quantize_l2(vector: &[f32]) -> (Vec<i8>, f32) {
    let unit = normalized(vector);
    let largest = unit
        .iter()
        .fold(0.0_f32, |most, value| most.max(value.abs()));
    if largest == 0.0 {
        return (vec![0; vector.len()], 0.0);
    }
    let scale = largest / 127.0;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "no value is larger than 127 scales"
    )]
    let values = (unit.iter()).map(|value| (value / scale).round() as i8);
    (values.collect(), scale)
}

/// `vector` at length 1, or all zeros when it has no direction.
pub(super) fn normalized(vector: &[f32]) -> Vec<f32> {
    let length = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if length > 0.0 && length.is_finite() {
        vector.iter().map(|value| value / length).collect()
    } else {
        vec![0.0; vector.len()]
    }
}

/// Cosine similarity of a query of length 1 and a vector of [`quantize_l2`].
pub fn dot_i8(query_f32: &[f32], qvec: &[i8], scale: f32) -> f32 {
    // Separate sums let the compiler use vector instructions.
    let mut sums = [0.0_f32; 8];
    let (queries, query_rest) = query_f32.as_chunks::<8>();
    let (values, value_rest) = qvec.as_chunks::<8>();
    for (query, value) in queries.iter().zip(values) {
        for lane in 0..8 {
            sums[lane] += query[lane] * f32::from(value[lane]);
        }
    }
    let rest = (query_rest.iter().zip(value_rest)).map(|(query, value)| query * f32::from(*value));
    (sums.iter().sum::<f32>() + rest.sum::<f32>()) * scale
}

/// The embedding of one chunk or line, by its index in the item.
#[derive(Clone, Debug, PartialEq)]
pub struct RowVector {
    row: u32,
    values: Vec<i8>,
    scale: f32,
}

impl RowVector {
    pub fn new(row: u32, embedding: &[f32]) -> Self {
        let (values, scale) = quantize_l2(embedding);
        Self { row, values, scale }
    }
}

/// Every embedding of one item. Lyrics have none.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemVectors {
    pub item: ItemId,
    pub chunks: Vec<RowVector>,
    pub lines: Vec<RowVector>,
}

#[derive(Clone, Debug, PartialEq)]
struct Header {
    /// Random for each save.
    save: Uuid,
    dim: u16,
    count: u64,
    model: String,
}

impl Header {
    fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let model = u16::try_from(self.model.len()).map_err(|_| refused("a long model name"))?;
        to.write_all(&MAGIC)?;
        to.write_all(&VERSION.to_le_bytes())?;
        to.write_all(&self.dim.to_le_bytes())?;
        to.write_all(self.save.as_bytes())?;
        to.write_all(&self.count.to_le_bytes())?;
        to.write_all(&model.to_le_bytes())?;
        to.write_all(self.model.as_bytes())
    }

    fn read(from: &mut impl Read) -> io::Result<Self> {
        if array(from)? != MAGIC || u16::from_le_bytes(array(from)?) != VERSION {
            return Err(ErrorKind::InvalidData.into());
        }
        let dim = u16::from_le_bytes(array(from)?);
        let save = Uuid::from_bytes(array(from)?);
        let count = u64::from_le_bytes(array(from)?);
        let mut model = vec![0; u16::from_le_bytes(array(from)?).into()];
        from.read_exact(&mut model)?;
        Ok(Self {
            save,
            dim,
            count,
            model: String::from_utf8(model).map_err(|_| ErrorKind::InvalidData)?,
        })
    }

    /// Bytes that the header takes.
    fn len(&self) -> u64 {
        34 + self.model.len() as u64
    }
}

fn array<const N: usize>(from: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn refused(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, reason)
}

/// An item's ID as its files hold it, and a row.
type Key = (u128, u32);

fn raw(item: ItemId) -> u128 {
    Uuid::parse_str(&item.to_string())
        .expect("an item ID is a UUID")
        .as_u128()
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    key: Key,
    scale: f32,
}

/// One kind of vectors, open for reading.
#[derive(Debug)]
struct Table {
    header: Header,
    /// By key.
    entries: Vec<Entry>,
    values: File,
}

impl Table {
    fn open(meta: &Path, values: &Path) -> io::Result<Self> {
        let file = File::open(meta)?;
        let length = file.metadata()?.len();
        let mut meta = BufReader::new(file);
        let header = Header::read(&mut meta)?;
        let sized = |entry: u64| {
            let data = header.count.checked_mul(entry);
            data.and_then(|data| data.checked_add(header.len()))
        };
        let mut values = File::open(values)?;
        if Header::read(&mut values)? != header
            || sized(ENTRY as u64) != Some(length)
            || sized(header.dim.into()) != Some(values.metadata()?.len())
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let entries = (0..header.count)
            .map(|_| {
                Ok(Entry {
                    key: (
                        u128::from_be_bytes(array(&mut meta)?),
                        u32::from_le_bytes(array(&mut meta)?),
                    ),
                    scale: f32::from_le_bytes(array(&mut meta)?),
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            header,
            entries,
            values,
        })
    }

    /// The vectors of consecutive entries from `first`.
    fn read(&mut self, first: usize, count: usize) -> io::Result<Vec<i8>> {
        let dim = usize::from(self.header.dim);
        let at = self.header.len() + (first * dim) as u64;
        self.values.seek(SeekFrom::Start(at))?;
        let mut bytes = vec![0; count * dim];
        self.values.read_exact(&mut bytes)?;
        Ok(bytes.into_iter().map(u8::cast_signed).collect())
    }
}

/// The vector files of every channel, in a folder such as `<archive-id>.memory` beside the
/// Workspace. One writer at a time.
#[derive(Clone, Debug)]
pub struct VectorStore {
    folder: PathBuf,
}

impl VectorStore {
    /// The first save creates `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    fn path(&self, channel: ChannelId, table: &str, extension: &str) -> PathBuf {
        self.folder.join(format!("{channel}.{table}.{extension}"))
    }

    /// Whether the channel has files, which [`Self::open`] may still find to be of no use.
    pub fn exists(&self, channel: ChannelId) -> bool {
        TABLES.iter().all(|table| {
            ["meta", "i8"]
                .iter()
                .all(|extension| self.path(channel, table, extension).is_file())
        })
    }

    /// The channel's vectors, or `None` when there are none to use.
    pub fn open(&self, channel: ChannelId) -> io::Result<Option<ChannelVectors>> {
        let Some([mut chunks, lines]) = self.tables(channel)? else {
            return Ok(None);
        };
        let held = chunks.read(0, chunks.entries.len())?;
        Ok(Some(ChannelVectors {
            chunks: chunks.entries,
            values: held,
            lines,
        }))
    }

    fn tables(&self, channel: ChannelId) -> io::Result<Option<[Table; 2]>> {
        let open = |table| {
            let paths = ["meta", "i8"].map(|extension| self.path(channel, table, extension));
            Table::open(&paths[0], &paths[1])
        };
        match open(TABLES[0]).and_then(|chunks| Ok([chunks, open(TABLES[1])?])) {
            Ok([chunks, lines]) if chunks.header.save == lines.header.save => {
                Ok(Some([chunks, lines]))
            }
            Ok(_) => Ok(None),
            Err(error) => match error.kind() {
                ErrorKind::NotFound | ErrorKind::InvalidData | ErrorKind::UnexpectedEof => Ok(None),
                _ => Err(error),
            },
        }
    }

    /// Adds `items` to the channel's vectors in place of what it held of them, and drops every
    /// other item outside `keep`. Vectors of another model or length are dropped too.
    pub fn save(
        &self,
        channel: ChannelId,
        model: &str,
        items: &[ItemVectors],
        keep: &BTreeSet<ItemId>,
    ) -> io::Result<()> {
        let mut old = self.tables(channel)?;
        let mut lengths = (items.iter())
            .flat_map(|item| item.chunks.iter().chain(&item.lines))
            .map(|vector| vector.values.len());
        let dim = match (lengths.next(), &old) {
            (Some(length), _) if lengths.any(|other| other != length) => {
                return Err(refused("vectors of different lengths"));
            }
            (Some(0), _) => return Err(refused("an empty vector")),
            (Some(length), _) => {
                u16::try_from(length).map_err(|_| refused("a vector is too long"))?
            }
            (None, Some([chunks, _])) => chunks.header.dim,
            (None, None) => return Ok(()),
        };
        old = old.filter(|[chunks, _]| chunks.header.model == model && chunks.header.dim == dim);
        let replaced: BTreeSet<u128> = items.iter().map(|item| raw(item.item)).collect();
        let kept: BTreeSet<u128> = (keep.iter().map(|item| raw(*item)))
            .filter(|item| !replaced.contains(item))
            .collect();
        let old = old.map_or([None, None], |tables| tables.map(Some));
        let new: [fn(&ItemVectors) -> &[RowVector]; 2] = [|item| &item.chunks, |item| &item.lines];
        let save = Uuid::new_v4();
        fs::create_dir_all(&self.folder)?;
        let mut written = Vec::new();
        for ((table, old), rows) in TABLES.into_iter().zip(old).zip(new) {
            let rows = (items.iter())
                .flat_map(|item| {
                    let id = raw(item.item);
                    rows(item).iter().map(move |row| ((id, row.row), row))
                })
                .collect();
            let paths = ["meta", "i8"].map(|extension| {
                let path = self.path(channel, table, extension);
                (self.path(channel, table, &format!("{extension}.tmp")), path)
            });
            let header = Header {
                save,
                dim,
                count: 0,
                model: model.to_owned(),
            };
            write([&paths[0].0, &paths[1].0], header, old, &kept, rows)?;
            written.extend(paths);
        }
        for (temporary, path) in written {
            fs::rename(temporary, path)?;
        }
        Ok(())
    }

    /// Deletes the channel's vectors, if any.
    pub fn remove(&self, channel: ChannelId) -> io::Result<()> {
        for table in TABLES {
            for extension in ["meta", "i8", "meta.tmp", "i8.tmp"] {
                match fs::remove_file(self.path(channel, table, extension)) {
                    Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

enum From<'a> {
    Old(usize),
    New(&'a [i8]),
}

/// Writes one table: the entries of `old` whose items are in `kept`, and `new`.
fn write(
    [meta, values]: [&Path; 2],
    mut header: Header,
    mut old: Option<Table>,
    kept: &BTreeSet<u128>,
    new: Vec<(Key, &RowVector)>,
) -> io::Result<()> {
    let before = old.as_ref().map_or(&[][..], |old| &old.entries);
    let mut rows: Vec<(Entry, From)> = (before.iter().enumerate())
        .filter(|(_, entry)| kept.contains(&entry.key.0))
        .map(|(at, entry)| (*entry, From::Old(at)))
        .chain(new.into_iter().map(|(key, vector)| {
            let scale = vector.scale;
            (Entry { key, scale }, From::New(&vector.values))
        }))
        .collect();
    rows.sort_by_key(|(entry, _)| entry.key);
    header.count = rows.len() as u64;

    let mut to = BufWriter::new(File::create(meta)?);
    header.write(&mut to)?;
    for (Entry { key, scale }, _) in &rows {
        to.write_all(&key.0.to_be_bytes())?;
        to.write_all(&key.1.to_le_bytes())?;
        to.write_all(&scale.to_le_bytes())?;
    }
    to.into_inner()?.sync_data()?;

    let mut to = BufWriter::new(File::create(values)?);
    header.write(&mut to)?;
    // Runs of old vectors are copied as they are, so a channel of any size fits in memory.
    let dim = u64::from(header.dim);
    let mut copied = 0;
    while let Some((_, from)) = rows.get(copied) {
        let run = match (from, &mut old) {
            (From::Old(first), Some(old)) => {
                let follows = |(n, row): &(usize, &(Entry, From))| matches!(row.1, From::Old(at) if at == first + n);
                let run = (rows[copied..].iter().enumerate())
                    .take_while(follows)
                    .count();
                let at = old.header.len() + *first as u64 * dim;
                old.values.seek(SeekFrom::Start(at))?;
                let bytes = run as u64 * dim;
                if io::copy(&mut (&old.values).take(bytes), &mut to)? != bytes {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                run
            }
            (From::New(values), _) => {
                let bytes: Vec<u8> = values.iter().map(|value| value.cast_unsigned()).collect();
                to.write_all(&bytes)?;
                1
            }
            (From::Old(_), None) => unreachable!("an old entry comes from the old table"),
        };
        copied += run;
    }
    to.into_inner()?.sync_data()
}

/// A channel's vectors as one save left them, also after a later one replaces the files.
#[derive(Debug)]
pub struct ChannelVectors {
    chunks: Vec<Entry>,
    /// The vectors of `chunks`, one after another.
    values: Vec<i8>,
    lines: Table,
}

impl ChannelVectors {
    pub fn model(&self) -> &str {
        &self.lines.header.model
    }

    /// The length of a vector.
    pub fn dim(&self) -> usize {
        self.lines.header.dim.into()
    }

    /// The similarity of each chunk of `asked` to `query`, which has length 1. `None` without a
    /// vector.
    pub(super) fn chunks(
        &self,
        query: &[f32],
        asked: impl Iterator<Item = (ItemId, u32)>,
    ) -> Vec<Option<f32>> {
        let mut last = None;
        asked
            .map(|(item, chunk)| {
                // Reading an ID costs more than a comparison, and a run of chunks shares one.
                let id = match last {
                    Some((known, id)) if known == item => id,
                    _ => raw(item),
                };
                last = Some((item, id));
                let key = (id, chunk);
                let at = (self.chunks.binary_search_by_key(&key, |entry| entry.key)).ok()?;
                let values = &self.values[at * self.dim()..][..self.dim()];
                Some(dot_i8(query, values, self.chunks[at].scale))
            })
            .collect()
    }

    /// The line of `rows` most similar to `query`, read from the disk.
    pub(super) fn best_line(
        &mut self,
        query: &[f32],
        item: ItemId,
        rows: RangeInclusive<u32>,
    ) -> io::Result<Option<(u32, f32)>> {
        let id = raw(item);
        let entries = &self.lines.entries;
        let first = entries.partition_point(|entry| entry.key < (id, *rows.start()));
        let end = entries.partition_point(|entry| entry.key <= (id, *rows.end()));
        if first >= end {
            return Ok(None);
        }
        let values = self.lines.read(first, end - first)?;
        let scored = (self.lines.entries[first..end].iter())
            .zip(values.chunks_exact(query.len()))
            .map(|(entry, values)| (entry.key.1, dot_i8(query, values, entry.scale)));
        Ok(scored.max_by(|a, b| a.1.total_cmp(&b.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Channel, Item};
    use crate::memory::search::tests::embedding;

    fn vectors(item: ItemId, seed: u64) -> ItemVectors {
        let row = |row: u32, seed: u64| RowVector::new(row, &embedding(seed));
        ItemVectors {
            item,
            chunks: vec![row(0, seed), row(1, seed + 1)],
            lines: vec![row(0, seed + 2), row(3, seed + 3), row(4, seed + 4)],
        }
    }

    /// The similarity of what the store holds at `item` to the embedding of `seed`.
    fn chunk(found: &ChannelVectors, item: ItemId, row: u32, seed: u64) -> Option<f32> {
        found.chunks(&normalized(&embedding(seed)), [(item, row)].into_iter())[0]
    }

    #[test]
    fn quantized_similarity_stays_within_a_hundredth() {
        for seed in 0..50 {
            let (a, b) = (embedding(seed), embedding(seed + 1000));
            let (query, unit) = (normalized(&a), normalized(&b));
            let exact: f32 = query.iter().zip(&unit).map(|(a, b)| a * b).sum();
            let (values, scale) = quantize_l2(&b);
            assert!((dot_i8(&query, &values, scale) - exact).abs() < 0.01);
            let (values, scale) = quantize_l2(&a);
            assert!((dot_i8(&query, &values, scale) - 1.0).abs() < 0.01);
        }
        assert_eq!(quantize_l2(&[0.0; 3]), (vec![0; 3], 0.0));
        assert_eq!(quantize_l2(&[3.0, -6.0]).0, [64, -127]);
        assert!((dot_i8(&[1.0; 9], &[1; 9], 0.5) - 4.5).abs() < 1e-6);
    }

    #[test]
    fn a_save_adds_replaces_keeps_and_drops_items() {
        let dir = tempfile::tempdir().unwrap();
        let store = VectorStore::new(dir.path().join("memory"));
        let channel = Channel::new("Creator", vec![]).id();
        let items = [(); 4].map(|()| Item::new("Video", None).id());
        let [kept, replaced, dropped, added] = items;
        assert!(store.open(channel).unwrap().is_none());
        let first = [
            vectors(kept, 10),
            vectors(replaced, 20),
            vectors(dropped, 30),
        ];
        store.save(channel, "m", &first, &BTreeSet::new()).unwrap();
        let mut before = store.open(channel).unwrap().unwrap();

        let second = [vectors(added, 40), vectors(replaced, 50)];
        let keep = BTreeSet::from([kept, replaced]);
        store.save(channel, "m", &second, &keep).unwrap();
        let mut found = store.open(channel).unwrap().unwrap();
        assert_eq!((found.model(), found.dim()), ("m", embedding(0).len()));
        for (item, seed) in [(kept, 10), (replaced, 50), (added, 40)] {
            assert!(chunk(&found, item, 1, seed + 1).unwrap() > 0.99);
            let line = normalized(&embedding(seed + 3));
            let (row, near) = found.best_line(&line, item, 0..=4).unwrap().unwrap();
            assert_eq!(row, 3);
            assert!(near > 0.99);
            let (row, _) = found.best_line(&line, item, 4..=9).unwrap().unwrap();
            assert_eq!(row, 4);
            assert_eq!(found.best_line(&line, item, 1..=2).unwrap(), None);
        }
        assert_eq!(chunk(&found, dropped, 0, 30), None);
        assert_eq!(chunk(&found, kept, 2, 10), None);

        // Vectors opened before the save still read their own lines.
        let line = normalized(&embedding(33));
        let (row, near) = before.best_line(&line, dropped, 0..=4).unwrap().unwrap();
        assert_eq!(row, 3);
        assert!(near > 0.99);

        // Another model shares nothing with this one.
        let other = [vectors(added, 60)];
        store.save(channel, "n", &other, &keep).unwrap();
        let found = store.open(channel).unwrap().unwrap();
        assert_eq!(chunk(&found, kept, 0, 10), None);
        assert!(chunk(&found, added, 0, 60).unwrap() > 0.99);

        store.remove(channel).unwrap();
        store.remove(channel).unwrap();
        assert!(store.open(channel).unwrap().is_none());
        assert!(
            fs::read_dir(dir.path().join("memory"))
                .unwrap()
                .next()
                .is_none()
        );
    }

    #[test]
    fn damaged_files_and_files_of_two_saves_hold_no_vectors() {
        let dir = tempfile::tempdir().unwrap();
        let store = VectorStore::new(dir.path());
        let channel = Channel::new("Creator", vec![]).id();
        let item = Item::new("Video", None).id();
        let save = || {
            (store.save(channel, "m", &[vectors(item, 1)], &BTreeSet::new())).unwrap();
            assert!(store.open(channel).unwrap().is_some());
        };
        save();
        for table in TABLES {
            for extension in ["meta", "i8"] {
                let path = store.path(channel, table, extension);
                let whole = fs::read(&path).unwrap();
                fs::write(&path, &whole[..whole.len() - 1]).unwrap();
                assert!(store.open(channel).unwrap().is_none(), "{path:?}");
                save();
                fs::write(&path, &whole).unwrap();
                assert!(store.open(channel).unwrap().is_none(), "{path:?}");
                save();
            }
        }
    }

    #[test]
    fn vectors_of_different_lengths_are_refused_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = VectorStore::new(dir.path());
        let channel = Channel::new("Creator", vec![]).id();
        let item = Item::new("Video", None).id();
        (store.save(channel, "m", &[vectors(item, 1)], &BTreeSet::new())).unwrap();
        let mut uneven = vectors(item, 2);
        uneven.lines.push(RowVector::new(5, &[1.0]));
        let error = (store.save(channel, "m", &[uneven], &BTreeSet::new())).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        let found = store.open(channel).unwrap().unwrap();
        assert!(chunk(&found, item, 0, 1).unwrap() > 0.99);
    }
}
