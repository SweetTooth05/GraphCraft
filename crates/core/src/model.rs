//! Model index: the GraphCraft analogue of the VertiPaq storage engine.
//!
//! Power BI never materialises a joined table to answer a visual. It keeps
//! every column dictionary encoded, resolves each relationship once into a
//! row-to-row map, and propagates filters along those maps (one side to many
//! side, plus the many-to-one direction for bidirectional relationships).
//!
//! `ModelIndex` does the same for a `Dataset`:
//! * `rels` holds one `many row -> one row` map per active relationship, with
//!   the cardinality detected from key uniqueness, like Power BI does on load;
//! * `dict` lazily dictionary-encodes a column (`codes` + distinct `values`);
//! * `lookup_map` composes relationship maps along a many-to-one chain so a
//!   fact row can read a dimension cell in O(1);
//! * `flow_path` finds how a filter on one table reaches another.
//!
//! The index is cached on the dataset and rebuilt only when the dataset's
//! fingerprint changes.

use crate::dataset::Dataset;
use crate::value::{VKey, Value};
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

pub const NO_ROW: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cardinality {
    ManyToOne,
    OneToOne,
    ManyToMany,
}

impl Cardinality {
    pub fn label(self) -> &'static str {
        match self {
            Cardinality::ManyToOne => "*:1",
            Cardinality::OneToOne => "1:1",
            Cardinality::ManyToMany => "*:*",
        }
    }
}

#[derive(Clone, Debug)]
pub struct RelIndex {
    /// Index into `Dataset::relationships`.
    pub source: usize,
    pub many: usize,
    pub many_col: usize,
    pub one: usize,
    pub one_col: usize,
    pub cardinality: Cardinality,
    pub both: bool,
    /// `many` row -> `one` row (or `NO_ROW`, the blank row).
    pub map: Arc<Vec<u32>>,
}

/// Dictionary encoded column, VertiPaq style.
#[derive(Debug)]
pub struct ColumnDict {
    pub codes: Vec<u32>,
    pub values: Vec<Value>,
}

/// One step of a filter propagation path.
#[derive(Clone, Copy, Debug)]
pub struct Hop {
    pub rel: usize,
    /// `true`: one side -> many side (the natural direction).
    pub down: bool,
}

#[derive(Debug, Default)]
pub struct ModelIndex {
    table_lookup: FxHashMap<String, usize>,
    col_lookup: Vec<FxHashMap<String, usize>>,
    pub rels: Vec<RelIndex>,
    /// Relationships that could not be indexed (many-to-many, bad keys).
    pub skipped: Vec<(usize, String)>,
    row_counts: Vec<usize>,
    dicts: Mutex<FxHashMap<(usize, usize), Arc<ColumnDict>>>,
    lookups: Mutex<FxHashMap<(usize, usize), Option<Arc<Vec<u32>>>>>,
    flows: Mutex<FxHashMap<(usize, usize), Option<Arc<Vec<Hop>>>>>,
}

impl ModelIndex {
    pub fn build(ds: &Dataset) -> ModelIndex {
        let mut idx = ModelIndex::default();
        for (ti, t) in ds.tables.iter().enumerate() {
            idx.table_lookup.insert(t.name.to_lowercase(), ti);
            let mut cols = FxHashMap::default();
            for (ci, c) in t.columns.iter().enumerate() {
                cols.insert(c.name.to_lowercase(), ci);
            }
            idx.col_lookup.push(cols);
            idx.row_counts.push(t.rows.len());
        }
        for (ri, r) in ds.relationships.iter().enumerate() {
            if !r.active {
                continue;
            }
            let (Some(ft), Some(tt)) = (idx.table(&r.from_table), idx.table(&r.to_table)) else {
                idx.skipped.push((ri, "unknown table".into()));
                continue;
            };
            let (Some(fc), Some(tc)) = (
                idx.column(ft, &r.from_column),
                idx.column(tt, &r.to_column),
            ) else {
                idx.skipped.push((ri, "unknown column".into()));
                continue;
            };
            let unique = |t: usize, c: usize| {
                let rows = &ds.tables[t].rows;
                let mut seen: FxHashSet<VKey> = FxHashSet::default();
                seen.reserve(rows.len());
                rows.iter()
                    .filter_map(|r| r.get(c))
                    .filter(|v| !v.is_null())
                    .all(|v| seen.insert(VKey(v)))
            };
            let to_unique = unique(tt, tc);
            let from_unique = unique(ft, fc);
            let (many, many_col, one, one_col, cardinality) = if to_unique {
                let card = if from_unique {
                    Cardinality::OneToOne
                } else {
                    Cardinality::ManyToOne
                };
                (ft, fc, tt, tc, card)
            } else if from_unique {
                (tt, tc, ft, fc, Cardinality::ManyToOne)
            } else {
                idx.skipped
                    .push((ri, "many-to-many: neither key column is unique".into()));
                continue;
            };
            let one_rows = &ds.tables[one].rows;
            let mut lookup: FxHashMap<VKey, u32> = FxHashMap::default();
            lookup.reserve(one_rows.len());
            for (i, row) in one_rows.iter().enumerate() {
                if let Some(v) = row.get(one_col) {
                    if !v.is_null() {
                        lookup.insert(VKey(v), i as u32);
                    }
                }
            }
            let map: Vec<u32> = ds.tables[many]
                .rows
                .iter()
                .map(|row| {
                    row.get(many_col)
                        .and_then(|v| lookup.get(&VKey(v)).copied())
                        .unwrap_or(NO_ROW)
                })
                .collect();
            idx.rels.push(RelIndex {
                source: ri,
                many,
                many_col,
                one,
                one_col,
                cardinality,
                both: r.cross_filter == crate::dataset::CrossFilter::Both,
                map: Arc::new(map),
            });
        }
        idx
    }

    pub fn table(&self, name: &str) -> Option<usize> {
        self.table_lookup.get(&name.to_lowercase()).copied()
    }

    pub fn column(&self, table: usize, name: &str) -> Option<usize> {
        self.col_lookup.get(table)?.get(&name.to_lowercase()).copied()
    }

    pub fn field(&self, table: &str, column: &str) -> Option<(usize, usize)> {
        let t = self.table(table)?;
        Some((t, self.column(t, column)?))
    }

    pub fn row_count(&self, table: usize) -> usize {
        self.row_counts.get(table).copied().unwrap_or(0)
    }

    pub fn table_count(&self) -> usize {
        self.row_counts.len()
    }

    pub fn rel_for_source(&self, source: usize) -> Option<&RelIndex> {
        self.rels.iter().find(|r| r.source == source)
    }

    /// Dictionary encoding of one column, built on first use.
    pub fn dict(&self, ds: &Dataset, table: usize, col: usize) -> Arc<ColumnDict> {
        if let Some(d) = self.dicts.lock().unwrap().get(&(table, col)) {
            return d.clone();
        }
        let rows = &ds.tables[table].rows;
        let mut lookup: FxHashMap<VKey, u32> = FxHashMap::default();
        let mut values = Vec::new();
        let mut codes = Vec::with_capacity(rows.len());
        static NULL: Value = Value::Null;
        for row in rows {
            let v = row.get(col).unwrap_or(&NULL);
            let code = *lookup.entry(VKey(v)).or_insert_with(|| {
                values.push(v.clone());
                (values.len() - 1) as u32
            });
            codes.push(code);
        }
        let d = Arc::new(ColumnDict { codes, values });
        self.dicts.lock().unwrap().insert((table, col), d.clone());
        d
    }

    /// Composite `from row -> to row` map along a many-to-one chain.
    /// `None` when `to` is not on the one side of `from`.
    pub fn lookup_map(&self, from: usize, to: usize) -> Option<Arc<Vec<u32>>> {
        if from == to {
            return None;
        }
        if let Some(hit) = self.lookups.lock().unwrap().get(&(from, to)) {
            return hit.clone();
        }
        let result = self.compute_lookup(from, to);
        self.lookups
            .lock()
            .unwrap()
            .insert((from, to), result.clone());
        result
    }

    /// True when every row of `from` maps to at most one row of `to`.
    pub fn reaches(&self, from: usize, to: usize) -> bool {
        from == to || self.lookup_map(from, to).is_some()
    }

    fn compute_lookup(&self, from: usize, to: usize) -> Option<Arc<Vec<u32>>> {
        // BFS over many -> one edges.
        let mut prev: FxHashMap<usize, usize> = FxHashMap::default(); // table -> rel
        let mut queue = std::collections::VecDeque::from([from]);
        let mut seen = FxHashSet::default();
        seen.insert(from);
        while let Some(t) = queue.pop_front() {
            if t == to {
                break;
            }
            for (ri, r) in self.rels.iter().enumerate() {
                if r.many == t && seen.insert(r.one) {
                    prev.insert(r.one, ri);
                    queue.push_back(r.one);
                }
            }
        }
        if !seen.contains(&to) {
            return None;
        }
        let mut chain = Vec::new();
        let mut t = to;
        while t != from {
            let ri = prev[&t];
            chain.push(ri);
            t = self.rels[ri].many;
        }
        chain.reverse();
        let mut map: Vec<u32> = (*self.rels[chain[0]].map).clone();
        for &ri in &chain[1..] {
            let next = &self.rels[ri].map;
            for m in map.iter_mut() {
                if *m != NO_ROW {
                    *m = next[*m as usize];
                }
            }
        }
        Some(Arc::new(map))
    }

    /// How a filter placed on `source` reaches `target`. Filters always flow
    /// from the one side to the many side; bidirectional relationships also
    /// let them flow back. `None` means the filter does not reach.
    pub fn flow_path(&self, source: usize, target: usize) -> Option<Arc<Vec<Hop>>> {
        if source == target {
            return Some(Arc::new(vec![]));
        }
        if let Some(hit) = self.flows.lock().unwrap().get(&(source, target)) {
            return hit.clone();
        }
        let mut prev: FxHashMap<usize, (usize, Hop)> = FxHashMap::default();
        let mut queue = std::collections::VecDeque::from([source]);
        let mut seen = FxHashSet::default();
        seen.insert(source);
        while let Some(t) = queue.pop_front() {
            if t == target {
                break;
            }
            for (ri, r) in self.rels.iter().enumerate() {
                if r.one == t && seen.insert(r.many) {
                    prev.insert(r.many, (t, Hop { rel: ri, down: true }));
                    queue.push_back(r.many);
                } else if r.many == t && r.both && seen.insert(r.one) {
                    prev.insert(r.one, (t, Hop { rel: ri, down: false }));
                    queue.push_back(r.one);
                }
            }
        }
        let result = if seen.contains(&target) {
            let mut hops = Vec::new();
            let mut t = target;
            while t != source {
                let (p, hop) = prev[&t];
                hops.push(hop);
                t = p;
            }
            hops.reverse();
            Some(Arc::new(hops))
        } else {
            None
        };
        self.flows
            .lock()
            .unwrap()
            .insert((source, target), result.clone());
        result
    }

    /// Push a row mask on `source` through `hops`, returning the mask on the
    /// final table. `null_pass` decides whether blank (unmatched) rows pass.
    pub fn propagate(&self, mut mask: Vec<bool>, hops: &[Hop], null_pass: bool) -> Vec<bool> {
        for hop in hops {
            let r = &self.rels[hop.rel];
            mask = if hop.down {
                r.map
                    .iter()
                    .map(|&m| {
                        if m == NO_ROW {
                            null_pass
                        } else {
                            mask[m as usize]
                        }
                    })
                    .collect()
            } else {
                let mut out = vec![false; self.row_count(r.one)];
                for (many_row, &m) in r.map.iter().enumerate() {
                    if m != NO_ROW && mask[many_row] {
                        out[m as usize] = true;
                    }
                }
                out
            };
        }
        mask
    }

    /// Tables in the "expanded table" of `t`: itself plus every table on the
    /// one side of a many-to-one chain (what `ALL(Sales)` clears in DAX).
    pub fn expanded(&self, t: usize) -> Vec<usize> {
        let mut out = vec![t];
        let mut i = 0;
        while i < out.len() {
            let cur = out[i];
            for r in &self.rels {
                if r.many == cur && !out.contains(&r.one) {
                    out.push(r.one);
                }
            }
            i += 1;
        }
        out
    }
}

/// Per-dataset cache slot. Cloning a dataset gives the clone an empty cache,
/// so edits to the clone can never observe a stale index.
#[derive(Default)]
pub struct IndexCache {
    slot: Mutex<Option<(u64, Arc<ModelIndex>)>>,
    dax: Mutex<FxHashMap<String, Arc<crate::dax::Expr>>>,
}

impl Clone for IndexCache {
    fn clone(&self) -> Self {
        IndexCache::default()
    }
}

impl std::fmt::Debug for IndexCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IndexCache")
    }
}

impl IndexCache {
    pub fn get_or_build(&self, ds: &Dataset) -> Arc<ModelIndex> {
        let fp = fingerprint(ds);
        let mut slot = self.slot.lock().unwrap();
        if let Some((key, idx)) = slot.as_ref() {
            if *key == fp {
                return idx.clone();
            }
        }
        let idx = Arc::new(ModelIndex::build(ds));
        *slot = Some((fp, idx.clone()));
        idx
    }

    /// Parsed DAX, keyed by source text (so edits never need invalidation).
    pub fn parsed(&self, src: &str) -> Result<Arc<crate::dax::Expr>, String> {
        if let Some(e) = self.dax.lock().unwrap().get(src) {
            return Ok(e.clone());
        }
        let e = Arc::new(crate::dax::parse(src)?);
        let mut map = self.dax.lock().unwrap();
        if map.len() > 512 {
            map.clear();
        }
        map.insert(src.to_string(), e.clone());
        Ok(e)
    }
}

/// Cheap structural fingerprint: shapes, buffer identities and the explicit
/// edit counter. Any API that edits cells in place bumps `Dataset::version`.
pub fn fingerprint(ds: &Dataset) -> u64 {
    let mut h = FxHasher::default();
    ds.version.hash(&mut h);
    ds.tables.len().hash(&mut h);
    for t in &ds.tables {
        t.name.hash(&mut h);
        t.columns.len().hash(&mut h);
        for c in &t.columns {
            c.name.hash(&mut h);
        }
        t.rows.len().hash(&mut h);
        (t.rows.as_ptr() as usize).hash(&mut h);
    }
    for r in &ds.relationships {
        r.from_table.hash(&mut h);
        r.from_column.hash(&mut h);
        r.to_table.hash(&mut h);
        r.to_column.hash(&mut h);
        r.active.hash(&mut h);
        (r.cross_filter == crate::dataset::CrossFilter::Both).hash(&mut h);
    }
    h.finish()
}
