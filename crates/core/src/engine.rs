//! Storage-engine query path (no join materialisation).
//!
//! Mirrors how Power BI's VertiPaq answers a visual query:
//! 1. pick the *base* table: the table every referenced table is reachable
//!    from through many-to-one relationships (normally the fact table);
//! 2. resolve each referenced column to `(dictionary, base row -> row map)`;
//! 3. evaluate every filter once per **distinct value** of its column, then
//!    scan base rows through the relationship map (a bitmap AND);
//! 4. group by tuples of dictionary codes (`[u32; 4]`, no strings, no
//!    per-row allocation);
//! 5. aggregate each group by streaming the mapped cells.
//!
//! Anything it cannot plan returns `Ok(None)` and the caller falls back to
//! the legacy join path, so behaviour never regresses.

use crate::dataset::{Dataset, FieldRef};
use crate::model::{ColumnDict, ModelIndex, NO_ROW};
use crate::query::{Agg, Filter, Grouped, MeasureRef, OrderBy, Query, aggregate, eval_classic};
use crate::value::Value;
use rustc_hash::FxHashMap;
use std::sync::Arc;

static NULL: Value = Value::Null;
const MAX_GROUP_COLS: usize = 4;
const BLANK_CODE: u32 = u32::MAX;

/// A column as seen from base rows.
struct Acc {
    t: usize,
    c: usize,
    map: Option<Arc<Vec<u32>>>,
}

impl Acc {
    #[inline]
    fn row(&self, r: u32) -> u32 {
        match &self.map {
            None => r,
            Some(m) => m[r as usize],
        }
    }

    #[inline]
    fn get<'a>(&self, ds: &'a Dataset, r: u32) -> &'a Value {
        let ur = self.row(r);
        if ur == NO_ROW {
            return &NULL;
        }
        ds.tables[self.t]
            .rows
            .get(ur as usize)
            .and_then(|row| row.get(self.c))
            .unwrap_or(&NULL)
    }
}

/// Choose the base table: a referenced table that reaches all the others, or
/// failing that the smallest model table that does (a bridging fact table).
pub fn plan_base(idx: &ModelIndex, tables: &[usize]) -> Option<usize> {
    let reaches_all = |b: usize| tables.iter().all(|&t| idx.reaches(b, t));
    if let Some(&b) = tables.iter().find(|&&b| reaches_all(b)) {
        return Some(b);
    }
    (0..idx.table_count())
        .filter(|&b| reaches_all(b))
        .min_by_key(|&b| idx.row_count(b))
}

pub(crate) fn group(
    ds: &Dataset,
    idx: &ModelIndex,
    q: &Query,
    highlight: Option<&[Filter]>,
    dax_mask: &[bool],
) -> Result<Option<Grouped>, String> {
    if q.group_by.len() > MAX_GROUP_COLS {
        return Ok(None);
    }
    let resolve = |f: &FieldRef| idx.field(&f.table, &f.column);
    let mut fields: Vec<(usize, usize)> = Vec::new();
    let want = |f: &FieldRef, fields: &mut Vec<(usize, usize)>| -> Option<(usize, usize)> {
        let tc = resolve(f)?;
        if !fields.contains(&tc) {
            fields.push(tc);
        }
        Some(tc)
    };

    let mut group_cols = Vec::new();
    for f in &q.group_by {
        let Some(tc) = want(f, &mut fields) else { return Ok(None) };
        group_cols.push(tc);
    }
    let mut filter_cols = Vec::new();
    for f in &q.filters {
        let Some(tc) = want(f.field(), &mut fields) else { return Ok(None) };
        filter_cols.push(tc);
    }
    let mut hl_cols = Vec::new();
    for f in highlight.unwrap_or(&[]) {
        let Some(tc) = want(f.field(), &mut fields) else { return Ok(None) };
        hl_cols.push(tc);
    }
    for (v, dax) in q.values.iter().zip(dax_mask) {
        if *dax {
            continue;
        }
        let mut deps = Vec::new();
        v.dependencies(ds, &mut deps);
        for d in &deps {
            if want(d, &mut fields).is_none() {
                return Ok(None);
            }
        }
    }
    let order_col = match &q.order_by {
        Some(OrderBy::CategoryValue { field, .. }) => match want(field, &mut fields) {
            Some(tc) => Some(tc),
            None => return Ok(None),
        },
        _ => None,
    };

    let mut tables: Vec<usize> = fields.iter().map(|(t, _)| *t).collect();
    tables.dedup();
    tables.sort_unstable();
    tables.dedup();
    if tables.is_empty() {
        if q.values.is_empty() {
            return Ok(None);
        }
        // Measures only, all DAX: one group evaluated by `fill_dax`.
        return Ok(Some(Grouped {
            group_values: vec![vec![]],
            values: vec![vec![Value::Null]; q.values.len()],
            highlights: if highlight.is_some() {
                vec![vec![None]; q.values.len()]
            } else {
                vec![]
            },
            cat_key: vec![],
            rows: 0,
            scanned: 0,
        }));
    }
    let Some(base) = plan_base(idx, &tables) else {
        return Ok(None);
    };
    let n = idx.row_count(base);
    let acc = |(t, c): (usize, usize)| Acc {
        t,
        c,
        map: if t == base { None } else { idx.lookup_map(base, t) },
    };

    // 1. Filters: predicate per distinct value, then a bitmap scan.
    let mask_for = |filters: &[Filter], cols: &[(usize, usize)]| -> Option<Vec<bool>> {
        if filters.is_empty() {
            return None;
        }
        let mut pass = vec![true; n];
        for (f, &tc) in filters.iter().zip(cols) {
            let a = acc(tc);
            let dict = idx.dict(ds, tc.0, tc.1);
            let dmask: Vec<bool> = dict.values.iter().map(|v| f.matches(v)).collect();
            let null_pass = f.matches(&Value::Null);
            for (r, p) in pass.iter_mut().enumerate() {
                if *p {
                    let ur = a.row(r as u32);
                    *p = if ur == NO_ROW {
                        null_pass
                    } else {
                        dmask[dict.codes[ur as usize] as usize]
                    };
                }
            }
        }
        Some(pass)
    };
    let rows: Vec<u32> = match mask_for(&q.filters, &filter_cols) {
        None => (0..n as u32).collect(),
        Some(m) => (0..n as u32).filter(|&r| m[r as usize]).collect(),
    };

    // 2. Group by dictionary-code tuples.
    let gdicts: Vec<(Arc<ColumnDict>, Acc)> = group_cols
        .iter()
        .map(|&tc| (idx.dict(ds, tc.0, tc.1), acc(tc)))
        .collect();
    let code_of = |gi: usize, r: u32| -> u32 {
        let (d, a) = &gdicts[gi];
        let ur = a.row(r);
        if ur == NO_ROW {
            BLANK_CODE
        } else {
            d.codes[ur as usize]
        }
    };
    let mut keys: Vec<[u32; MAX_GROUP_COLS]> = Vec::new();
    let mut members: Vec<Vec<u32>> = Vec::new();
    if gdicts.is_empty() {
        keys.push([0; MAX_GROUP_COLS]);
        members.push(rows.clone());
    } else if gdicts.len() == 1 {
        // Dense slot table indexed by code: no hashing at all.
        let (d, _) = &gdicts[0];
        let mut slot = vec![u32::MAX; d.values.len() + 1];
        for &r in &rows {
            let code = code_of(0, r);
            let s = if code == BLANK_CODE { d.values.len() } else { code as usize };
            if slot[s] == u32::MAX {
                slot[s] = keys.len() as u32;
                let mut k = [0; MAX_GROUP_COLS];
                k[0] = code;
                keys.push(k);
                members.push(Vec::new());
            }
            members[slot[s] as usize].push(r);
        }
    } else {
        let mut lookup: FxHashMap<[u32; MAX_GROUP_COLS], u32> = FxHashMap::default();
        for &r in &rows {
            let mut k = [0; MAX_GROUP_COLS];
            for (gi, slot) in k.iter_mut().enumerate().take(gdicts.len()) {
                *slot = code_of(gi, r);
            }
            let gi = *lookup.entry(k).or_insert_with(|| {
                keys.push(k);
                members.push(Vec::new());
                (keys.len() - 1) as u32
            });
            members[gi as usize].push(r);
        }
    }
    let group_values: Vec<Vec<Value>> = keys
        .iter()
        .map(|k| {
            gdicts
                .iter()
                .enumerate()
                .map(|(gi, (d, _))| {
                    if k[gi] == BLANK_CODE {
                        Value::Null
                    } else {
                        d.values[k[gi] as usize].clone()
                    }
                })
                .collect()
        })
        .collect();

    // 3. Aggregate.
    let mut accs: FxHashMap<(usize, usize), Acc> = FxHashMap::default();
    for &tc in &fields {
        accs.insert(tc, acc(tc));
    }
    let eval_group = |v: &MeasureRef, members: &[u32]| -> Value {
        let mut agg_fn = |f: &FieldRef, agg: Agg| -> Value {
            let Some(tc) = resolve(f) else { return Value::Null };
            let Some(a) = accs.get(&tc) else { return Value::Null };
            if agg == Agg::CountDistinct {
                // Distinct over dictionary codes: a bitmap, not a hash set.
                let dict = idx.dict(ds, tc.0, tc.1);
                let mut seen = vec![false; dict.values.len()];
                let mut count = 0usize;
                for &r in members {
                    let ur = a.row(r);
                    if ur == NO_ROW {
                        continue;
                    }
                    let code = dict.codes[ur as usize] as usize;
                    if !seen[code] && !dict.values[code].is_null() {
                        seen[code] = true;
                        count += 1;
                    }
                }
                return Value::Number(count as f64);
            }
            aggregate(members.iter().map(|&r| a.get(ds, r)), agg)
        };
        match v {
            MeasureRef::Inline(i) => agg_fn(&i.field, i.agg),
            MeasureRef::Named(name) => match ds.measure(name) {
                Some(m) => eval_classic(&m.expr, &mut agg_fn),
                None => Value::Null,
            },
        }
    };
    let mut values: Vec<Vec<Value>> = vec![Vec::with_capacity(members.len()); q.values.len()];
    for m in &members {
        for (si, v) in q.values.iter().enumerate() {
            values[si].push(if dax_mask[si] {
                Value::Null
            } else {
                eval_group(v, m)
            });
        }
    }

    let mut highlights = Vec::new();
    if let Some(hf) = highlight {
        highlights = vec![vec![None; members.len()]; q.values.len()];
        let hmask = mask_for(hf, &hl_cols);
        for (gi, m) in members.iter().enumerate() {
            let filtered: Vec<u32> = match &hmask {
                None => m.clone(),
                Some(h) => m.iter().copied().filter(|&r| h[r as usize]).collect(),
            };
            if filtered.is_empty() {
                continue;
            }
            for (si, v) in q.values.iter().enumerate() {
                if !dax_mask[si] {
                    highlights[si][gi] = eval_group(v, &filtered).as_f64();
                }
            }
        }
    }

    let cat_key = match order_col {
        Some(tc) => {
            let a = acc(tc);
            members
                .iter()
                .map(|m| m.first().map(|&r| a.get(ds, r).clone()).unwrap_or(Value::Null))
                .collect()
        }
        None => vec![],
    };

    Ok(Some(Grouped {
        group_values,
        values,
        highlights,
        cat_key,
        rows: rows.len(),
        scanned: n,
    }))
}

#[cfg(test)]
mod tests {
    use crate::dataset::{FieldRef, demo_dataset};
    use crate::query::{Agg, Filter, InlineMeasure, MeasureRef, Query, execute};
    use crate::value::Value;

    /// The storage-engine path and the legacy join must agree exactly.
    #[test]
    fn engine_matches_join_path() {
        let ds = demo_dataset();
        let q = Query {
            group_by: vec![
                FieldRef::new("Product", "Product Category"),
                FieldRef::new("Calendar", "Year"),
            ],
            values: vec![
                MeasureRef::Named("Sales.Total Margin %".into()),
                MeasureRef::Inline(InlineMeasure {
                    field: FieldRef::new("Sales", "Order Id"),
                    agg: Agg::CountDistinct,
                    format: None,
                }),
            ],
            filters: vec![Filter::In {
                field: FieldRef::new("Territory", "Continent"),
                values: vec![Value::Text("europe".into()), Value::Text("Asia Pacific".into())],
            }],
            ..Default::default()
        };
        let idx = ds.index();
        let fast = super::group(&ds, &idx, &q, None, &[false, false]).unwrap().unwrap();
        let slow = crate::query::tests_support::legacy(&ds, &q);
        assert_eq!(fast.group_values.len(), slow.group_values.len());
        for (gi, key) in fast.group_values.iter().enumerate() {
            let sj = slow
                .group_values
                .iter()
                .position(|k| k.iter().zip(key).all(|(a, b)| a.loose_eq(b)))
                .expect("group present in both paths");
            for m in 0..2 {
                let a = fast.values[m][gi].as_f64().unwrap();
                let b = slow.values[m][sj].as_f64().unwrap();
                assert!((a - b).abs() < 1e-9, "{a} vs {b}");
            }
        }
        // And the full pipeline still answers through `execute`.
        let dv = execute(&ds, &q, None).unwrap();
        assert_eq!(dv.categories.len(), 8);
    }

    /// `cargo test --release -p graphcraft-core bench_ -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_engine_vs_join() {
        let ds = demo_dataset();
        let q = Query {
            group_by: vec![FieldRef::new("Territory", "Continent"), FieldRef::new("Calendar", "Year")],
            values: vec![
                MeasureRef::Named("Sales.Total Margin %".into()),
                MeasureRef::Named("Sales.Avg Order Value".into()),
            ],
            filters: vec![Filter::In {
                field: FieldRef::new("Product", "Product Subcategory"),
                values: vec![Value::Text("Hardware".into()), Value::Text("Software".into())],
            }],
            ..Default::default()
        };
        let idx = ds.index();
        let n = 300;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(crate::query::tests_support::legacy(&ds, &q));
        }
        let join = t.elapsed() / n;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(super::group(&ds, &idx, &q, None, &[false, false]).unwrap());
        }
        let engine = t.elapsed() / n;
        let ws = crate::workspace::Workspace::demo();
        let _ = ws.views();
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(ws.views());
        }
        let cached = t.elapsed() / n;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(crate::dax_eval::evaluate(&ds, "[Sales YoY %]", &[]).unwrap());
        }
        let dax = t.elapsed() / n;
        println!(
            "rows={} join path {:?} | storage engine {:?} ({:.1}x) | 7-visual page (cached) {:?} | DAX YoY {:?}",
            ds.table("Sales").unwrap().rows.len(),
            join,
            engine,
            join.as_secs_f64() / engine.as_secs_f64(),
            cached,
            dax
        );
    }

    #[test]
    fn dax_measures_flow_through_visual_queries() {
        let ds = demo_dataset();
        let dv = execute(
            &ds,
            &Query {
                group_by: vec![FieldRef::new("Calendar", "Year")],
                values: vec![
                    MeasureRef::Named("Sales.Total Sales".into()),
                    MeasureRef::Named("Sales.Sales PY".into()),
                    MeasureRef::Named("Sales.Share of Sales".into()),
                ],
                order_by: Some(crate::query::OrderBy::Category {
                    index: 0,
                    dir: crate::query::SortDir::Asc,
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(dv.warnings.is_empty(), "{:?}", dv.warnings);
        let y23 = dv.series[0].values[0].as_f64().unwrap();
        let py24 = dv.series[1].values[1].as_f64().unwrap();
        assert!((y23 - py24).abs() < 1e-3);
        let share: f64 = dv.series[2].values.iter().filter_map(|v| v.as_f64()).sum();
        assert!((share - 1.0).abs() < 1e-9, "shares sum to {share}");
    }
}
