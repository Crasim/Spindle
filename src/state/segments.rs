//! In-memory copy-on-write blocks. Absolute row numbers match the journal.
//! Snapshots share the directory via Shared. A writer detaches the directory
//! and only the blocks it visits mutably. Serde still sees flat arrays/maps.
use super::{Message, pages::ROWS};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
#[cfg(test)]
mod tests;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    ops::{Index, IndexMut, Range, RangeBounds},
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Messages {
    pages: Vec<Arc<Vec<Message>>>,
    len: usize,
}

impl Messages {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, index: usize) -> Option<&Message> {
        self.pages.get(index / ROWS)?.get(index % ROWS)
    }
    pub fn first(&self) -> Option<&Message> {
        self.get(0)
    }
    pub fn last(&self) -> Option<&Message> {
        self.pages.last()?.last()
    }

    pub fn iter(&self) -> Rows<'_> {
        Rows {
            history: self,
            indices: 0..self.len,
        }
    }

    pub fn to_vec(&self) -> Vec<Message> {
        self.iter().cloned().collect()
    }

    /// Coalesced snapshots may have missed a direct-parent hint. Skip shared
    /// pages before comparing the records in the first different page.
    pub fn common_prefix(&self, other: &Self, known: usize) -> usize {
        let end = self.len.min(other.len);
        let mut start = known.min(end);
        while start < end {
            let page = start / ROWS;
            let next = end.min((page + 1) * ROWS);
            if !Arc::ptr_eq(&self.pages[page], &other.pages[page]) {
                let mut pairs = self.page(start..next).iter().zip(other.page(start..next));
                if let Some(i) = pairs.position(|(a, b)| a != b) {
                    return start + i;
                }
            }
            start = next;
        }
        end
    }

    pub(super) fn append_page(&mut self, rows: Vec<Message>) {
        assert!(self.len.is_multiple_of(ROWS) && (1..=ROWS).contains(&rows.len()));
        self.len += rows.len();
        self.pages.push(Arc::new(rows));
    }

    /// Borrow one journal page directly, even for a short final page.
    pub(super) fn page(&self, range: Range<usize>) -> &[Message] {
        let offset = range.start % ROWS;
        &self.pages[range.start / ROWS][offset..offset + range.len()]
    }

    pub(super) fn push(&mut self, message: Message) {
        if self.len.is_multiple_of(ROWS) {
            self.pages.push(Arc::new(Vec::new()));
        }
        let tail = Arc::make_mut(self.pages.last_mut().unwrap());
        tail.push(message);
        self.len += 1;
    }

    pub(super) fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        self.pages.truncate(len.div_ceil(ROWS));
        if !len.is_multiple_of(ROWS) {
            Arc::make_mut(self.pages.last_mut().unwrap()).truncate(len % ROWS);
        }
        self.len = len;
    }

    pub fn iter_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Message> {
        self.pages
            .iter_mut()
            .flat_map(|p| Arc::make_mut(p).iter_mut())
    }
}

impl Index<usize> for Messages {
    type Output = Message;
    fn index(&self, i: usize) -> &Message {
        &self.pages[i / ROWS][i % ROWS]
    }
}
impl IndexMut<usize> for Messages {
    fn index_mut(&mut self, i: usize) -> &mut Message {
        &mut Arc::make_mut(&mut self.pages[i / ROWS])[i % ROWS]
    }
}

impl FromIterator<Message> for Messages {
    fn from_iter<I: IntoIterator<Item = Message>>(items: I) -> Self {
        let mut out = Self::default();
        for message in items {
            out.push(message);
        }
        out
    }
}

/// Seek on the integer range before resolving a row. Mapping every index
/// before a skip still executes the mapping closure for discarded messages.
#[derive(Clone)]
pub struct Rows<'a> {
    history: &'a Messages,
    indices: Range<usize>,
}

impl<'a> Iterator for Rows<'a> {
    type Item = &'a Message;
    fn next(&mut self) -> Option<Self::Item> {
        Some(&self.history[self.indices.next()?])
    }
    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        Some(&self.history[self.indices.nth(n)?])
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.indices.size_hint()
    }
}
impl DoubleEndedIterator for Rows<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        Some(&self.history[self.indices.next_back()?])
    }
    fn nth_back(&mut self, n: usize) -> Option<Self::Item> {
        Some(&self.history[self.indices.nth_back(n)?])
    }
}
impl ExactSizeIterator for Rows<'_> {}
impl<'a> IntoIterator for &'a Messages {
    type Item = &'a Message;
    type IntoIter = Rows<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &'a mut Messages {
    type Item = &'a mut Message;
    type IntoIter = Box<dyn DoubleEndedIterator<Item = Self::Item> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter_mut())
    }
}
impl IntoIterator for Messages {
    type Item = Message;
    type IntoIter = Box<dyn DoubleEndedIterator<Item = Message>>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.pages.into_iter().flat_map(Arc::unwrap_or_clone))
    }
}
impl Serialize for Messages {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}
impl<'de> Deserialize<'de> for Messages {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Vec::<Message>::deserialize(d)?.into_iter().collect())
    }
}

// Sparse metadata uses wider blocks so even a busy thread needs only a small
// directory. Keep keys absolute to preserve ordered and reverse range queries.
const SPAN: usize = 4 * ROWS;

#[derive(Clone, Debug, PartialEq)]
pub struct RowMap<V>(BTreeMap<usize, Arc<BTreeMap<usize, V>>>);

impl<V> Default for RowMap<V> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

fn bounds(
    range: impl RangeBounds<usize>,
) -> (
    std::ops::RangeInclusive<usize>,
    (std::ops::Bound<usize>, std::ops::Bound<usize>),
) {
    use std::ops::Bound::*;
    let (start, end) = (range.start_bound().cloned(), range.end_bound().cloned());
    let first = match start {
        Included(i) | Excluded(i) => i / SPAN,
        Unbounded => 0,
    };
    let last = match end {
        Included(i) | Excluded(i) => i / SPAN,
        Unbounded => usize::MAX / SPAN,
    };
    (first..=last, (start, end))
}

impl<V> RowMap<V> {
    pub fn get(&self, i: &usize) -> Option<&V> {
        self.0.get(&(i / SPAN))?.get(i)
    }
    pub fn contains_key(&self, i: &usize) -> bool {
        self.get(i).is_some()
    }
    pub fn len(&self) -> usize {
        self.0.values().map(|p| p.len()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn last_key_value(&self) -> Option<(&usize, &V)> {
        self.iter().next_back()
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&usize, &V)> + Clone {
        self.0.values().flat_map(|p| p.iter())
    }
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &usize> + Clone {
        self.iter().map(|(i, _)| i)
    }
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + Clone {
        self.iter().map(|(_, v)| v)
    }
    pub fn range(
        &self,
        r: impl RangeBounds<usize>,
    ) -> impl DoubleEndedIterator<Item = (&usize, &V)> + Clone {
        let (pages, rows) = bounds(r);
        self.0.range(pages).flat_map(move |(_, p)| p.range(rows))
    }
}

impl<V: Clone> RowMap<V> {
    pub fn entry(&mut self, i: usize) -> Entry<'_, usize, V> {
        Arc::make_mut(self.0.entry(i / SPAN).or_default()).entry(i)
    }
    pub fn insert(&mut self, i: usize, v: V) -> Option<V> {
        Arc::make_mut(self.0.entry(i / SPAN).or_default()).insert(i, v)
    }
    pub fn get_mut(&mut self, i: &usize) -> Option<&mut V> {
        Arc::make_mut(self.0.get_mut(&(i / SPAN))?).get_mut(i)
    }
    #[cfg(test)]
    fn remove(&mut self, i: &usize) -> Option<V> {
        let key = i / SPAN;
        let page = self.0.get_mut(&key)?;
        let value = Arc::make_mut(page).remove(i);
        if page.is_empty() {
            self.0.remove(&key);
        }
        value
    }
    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut V> {
        self.0
            .values_mut()
            .flat_map(|p| Arc::make_mut(p).values_mut())
    }
    pub fn range_mut(
        &mut self,
        r: impl RangeBounds<usize>,
    ) -> impl DoubleEndedIterator<Item = (&usize, &mut V)> {
        let (pages, rows) = bounds(r);
        self.0
            .range_mut(pages)
            .flat_map(move |(_, p)| Arc::make_mut(p).range_mut(rows))
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&usize, &mut V) -> bool) {
        self.0.retain(|_, p| {
            Arc::make_mut(p).retain(&mut keep);
            !p.is_empty()
        });
    }
}

impl<V> Index<&usize> for RowMap<V> {
    type Output = V;
    fn index(&self, i: &usize) -> &V {
        self.get(i).expect("missing turn")
    }
}

impl<V: Clone> FromIterator<(usize, V)> for RowMap<V> {
    fn from_iter<I: IntoIterator<Item = (usize, V)>>(items: I) -> Self {
        let mut out = Self::default();
        // Journal indexes arrive sorted. Build each block in bulk without
        // acquiring its Arc for every row. Imports can revisit a prior block.
        let mut rows = items.into_iter().peekable();
        while let Some(&(i, _)) = rows.peek() {
            let page = i / SPAN;
            let run = std::iter::from_fn(|| rows.next_if(|(row, _)| row / SPAN == page));
            match out.0.entry(page) {
                Entry::Vacant(slot) => {
                    slot.insert(Arc::new(run.collect()));
                }
                Entry::Occupied(mut slot) => Arc::make_mut(slot.get_mut()).extend(run),
            }
        }
        out
    }
}
impl<'a, V> IntoIterator for &'a RowMap<V> {
    type Item = (&'a usize, &'a V);
    type IntoIter = Box<dyn DoubleEndedIterator<Item = Self::Item> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}
impl<'a, V: Clone> IntoIterator for &'a mut RowMap<V> {
    type Item = (&'a usize, &'a mut V);
    type IntoIter = Box<dyn DoubleEndedIterator<Item = Self::Item> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.range_mut(..))
    }
}
impl<V: Clone + 'static> IntoIterator for RowMap<V> {
    type Item = (usize, V);
    type IntoIter = Box<dyn DoubleEndedIterator<Item = Self::Item>>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.0.into_values().flat_map(Arc::unwrap_or_clone))
    }
}
impl<V: Serialize> Serialize for RowMap<V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter())
    }
}
impl<'de, V: Deserialize<'de> + Clone> Deserialize<'de> for RowMap<V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(BTreeMap::<usize, V>::deserialize(d)?.into_iter().collect())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultSet(RowMap<()>);

impl ResultSet {
    pub fn contains(&self, i: &usize) -> bool {
        self.0.contains_key(i)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn insert(&mut self, i: usize) -> bool {
        self.0.insert(i, ()).is_none()
    }
    #[cfg(test)]
    pub fn remove(&mut self, i: &usize) -> bool {
        self.0.remove(i).is_some()
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&usize) -> bool) {
        self.0.retain(|i, _| keep(i));
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &usize> + Clone {
        self.0.keys()
    }
    pub fn range(
        &self,
        r: impl RangeBounds<usize>,
    ) -> impl DoubleEndedIterator<Item = &usize> + Clone {
        self.0.range(r).map(|(i, _)| i)
    }
}
impl Extend<usize> for ResultSet {
    fn extend<I: IntoIterator<Item = usize>>(&mut self, rows: I) {
        for i in rows {
            self.insert(i);
        }
    }
}
impl FromIterator<usize> for ResultSet {
    fn from_iter<I: IntoIterator<Item = usize>>(rows: I) -> Self {
        Self(rows.into_iter().map(|i| (i, ())).collect())
    }
}
impl IntoIterator for ResultSet {
    type Item = usize;
    type IntoIter = Box<dyn DoubleEndedIterator<Item = usize>>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.0.into_iter().map(|(i, _)| i))
    }
}
impl<'a> IntoIterator for &'a ResultSet {
    type Item = &'a usize;
    type IntoIter = Box<dyn DoubleEndedIterator<Item = &'a usize> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}
impl Serialize for ResultSet {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}
impl<'de> Deserialize<'de> for ResultSet {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Vec::<usize>::deserialize(d)?.into_iter().collect())
    }
}
