//! DAX evaluation: filter context, row context and context transition.
//!
//! This follows the documented formula-engine semantics:
//! * a **filter context** is a set of column/table filters; a filter on one
//!   table reaches another along relationships (`ModelIndex::flow_path`);
//! * a **row context** is created by iterators (`SUMX`, `FILTER`, calculated
//!   columns) and is *not* a filter until **context transition** turns it into
//!   one (`CALCULATE`, or any measure reference);
//! * `CALCULATE` evaluates its filter arguments in the outer context, then
//!   performs context transition, applies modifiers (`ALL`, `REMOVEFILTERS`,
//!   `ALLEXCEPT`, `ALLSELECTED`) and finally applies the filters, each of which
//!   overrides existing filters on the same column (or the whole table for
//!   table filters and marked date tables).
//!
//! Column predicates are evaluated once per *distinct* value through the
//! column dictionary and mapped back to rows, the way VertiPaq scans encoded
//! data instead of decoded cells.

use crate::dataset::{Dataset, Measure};
use crate::dax::{BinOp, Expr};
use crate::model::ModelIndex;
use crate::query::Filter;
use crate::value::{Value, ValueKey, format_value};
use chrono::{Datelike, NaiveDate};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::Cell;
use std::sync::{Arc, Mutex, OnceLock};

static NULL: Value = Value::Null;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Page / visual filters: survive `ALLSELECTED`.
    Query,
    /// The current group of a visual: cleared by `ALLSELECTED`.
    Group,
    /// Created inside a formula.
    Calc,
}

#[derive(Clone, Debug)]
pub enum CfKind {
    Pred(Arc<Filter>),
    Values(Arc<FxHashSet<ValueKey>>),
    Rows(Arc<Vec<bool>>),
}

/// One filter of a filter context. Masks are memoised per target table and
/// shared by every clone, so constant page filters cost one scan per query.
#[derive(Clone, Debug)]
pub struct Cf {
    pub table: usize,
    pub col: Option<usize>,
    pub kind: CfKind,
    pub origin: Origin,
    source: Arc<OnceLock<(Arc<Vec<bool>>, bool)>>,
    memo: Arc<Mutex<FxHashMap<usize, Arc<Vec<bool>>>>>,
}

impl Cf {
    pub fn new(table: usize, col: Option<usize>, kind: CfKind, origin: Origin) -> Cf {
        Cf {
            table,
            col,
            kind,
            origin,
            source: Arc::new(OnceLock::new()),
            memo: Arc::new(Mutex::new(FxHashMap::default())),
        }
    }
}

#[derive(Clone, Debug)]
pub enum RowCtx {
    Row(usize, u32),
    /// Iterating the values of one column (`VALUES(T[c])`, `{1,2,3}`).
    Value(usize, usize, Value),
}

#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub filters: Vec<Cf>,
    pub rows: Vec<RowCtx>,
    vars: Vec<(String, Val)>,
}

#[derive(Clone, Debug)]
pub enum Val {
    S(Value),
    T(Tab),
}

/// Sentinel table index for constructed (model-less) one-column tables.
const NO_TABLE: usize = usize::MAX;

#[derive(Clone, Debug)]
pub enum Tab {
    Rows {
        t: usize,
        rows: Vec<u32>,
    },
    Col {
        t: usize,
        c: usize,
        values: Vec<Value>,
        /// Time intelligence: replaces every filter on the date table.
        replace_table: bool,
    },
}

impl Tab {
    fn len(&self) -> usize {
        match self {
            Tab::Rows { rows, .. } => rows.len(),
            Tab::Col { values, .. } => values.len(),
        }
    }
}

pub struct Eval<'a> {
    pub ds: &'a Dataset,
    pub idx: &'a ModelIndex,
    depth: Cell<u32>,
}

type R<T> = Result<T, String>;

impl<'a> Eval<'a> {
    pub fn new(ds: &'a Dataset, idx: &'a ModelIndex) -> Self {
        Eval {
            ds,
            idx,
            depth: Cell::new(0),
        }
    }

    // -- context construction -------------------------------------------------

    pub fn query_filter(&self, f: &Filter, origin: Origin) -> Option<Cf> {
        let field = f.field();
        let (t, c) = self.idx.field(&field.table, &field.column)?;
        Some(Cf::new(t, Some(c), CfKind::Pred(Arc::new(f.clone())), origin))
    }

    pub fn group_filter(&self, table: &str, column: &str, value: &Value) -> Option<Cf> {
        let (t, c) = self.idx.field(table, column)?;
        let mut set = FxHashSet::default();
        set.insert(ValueKey(value.clone()));
        Some(Cf::new(t, Some(c), CfKind::Values(Arc::new(set)), Origin::Group))
    }

    pub fn ctx(&self, filters: Vec<Cf>) -> Ctx {
        Ctx {
            filters,
            rows: vec![],
            vars: vec![],
        }
    }

    pub fn row_ctx(&self, table: usize, row: u32) -> Ctx {
        Ctx {
            filters: vec![],
            rows: vec![RowCtx::Row(table, row)],
            vars: vec![],
        }
    }

    // -- filter propagation ---------------------------------------------------

    fn cf_source(&self, f: &Cf) -> (Arc<Vec<bool>>, bool) {
        f.source
            .get_or_init(|| {
                let rows = &self.ds.tables[f.table].rows;
                match (&f.kind, f.col) {
                    (CfKind::Rows(m), _) => (m.clone(), false),
                    (kind, Some(c)) => {
                        let dict = self.idx.dict(self.ds, f.table, c);
                        let test = |v: &Value| match kind {
                            CfKind::Pred(p) => p.matches(v),
                            CfKind::Values(s) => s.contains(&ValueKey(v.clone())),
                            CfKind::Rows(_) => true,
                        };
                        let dmask: Vec<bool> = dict.values.iter().map(test).collect();
                        let mask = dict.codes.iter().map(|&k| dmask[k as usize]).collect();
                        (Arc::new(mask), test(&NULL))
                    }
                    _ => (Arc::new(vec![true; rows.len()]), true),
                }
            })
            .clone()
    }

    fn cf_mask_for(&self, f: &Cf, target: usize) -> Option<Arc<Vec<bool>>> {
        if let Some(m) = f.memo.lock().unwrap().get(&target) {
            return Some(m.clone());
        }
        let path = self.idx.flow_path(f.table, target)?;
        let (src, null_pass) = self.cf_source(f);
        let m = if path.is_empty() {
            src
        } else {
            Arc::new(self.idx.propagate((*src).clone(), &path, null_pass))
        };
        f.memo.lock().unwrap().insert(target, m.clone());
        Some(m)
    }

    /// Row mask of `t` under the filter context (`None` = unfiltered).
    pub fn mask(&self, t: usize, ctx: &Ctx) -> Option<Vec<bool>> {
        let mut mask: Option<Vec<bool>> = None;
        for f in &ctx.filters {
            let Some(m) = self.cf_mask_for(f, t) else {
                continue;
            };
            match &mut mask {
                None => mask = Some((*m).clone()),
                Some(cur) => {
                    for (a, b) in cur.iter_mut().zip(m.iter()) {
                        *a &= *b;
                    }
                }
            }
        }
        mask
    }

    pub fn visible(&self, t: usize, ctx: &Ctx) -> Vec<u32> {
        match self.mask(t, ctx) {
            None => (0..self.idx.row_count(t) as u32).collect(),
            Some(m) => m
                .iter()
                .enumerate()
                .filter(|(_, b)| **b)
                .map(|(i, _)| i as u32)
                .collect(),
        }
    }

    fn cell(&self, t: usize, r: u32, c: usize) -> &'a Value {
        self.ds.tables[t]
            .rows
            .get(r as usize)
            .and_then(|row| row.get(c))
            .unwrap_or(&NULL)
    }

    fn distinct(&self, t: usize, c: usize, rows: &[u32]) -> Vec<Value> {
        let dict = self.idx.dict(self.ds, t, c);
        let mut seen = vec![false; dict.values.len()];
        let mut out = Vec::new();
        for &r in rows {
            let k = dict.codes[r as usize] as usize;
            if !seen[k] {
                seen[k] = true;
                out.push(dict.values[k].clone());
            }
        }
        out
    }

    // -- evaluation -------------------------------------------------------------

    pub fn scalar(&self, e: &Expr, ctx: &Ctx) -> R<Value> {
        match self.eval(e, ctx)? {
            Val::S(v) => Ok(v),
            Val::T(t) => self.tab_to_scalar(&t),
        }
    }

    fn tab_to_scalar(&self, t: &Tab) -> R<Value> {
        match t {
            Tab::Col { values, .. } if values.len() <= 1 => {
                Ok(values.first().cloned().unwrap_or(Value::Null))
            }
            Tab::Rows { rows, .. } if rows.is_empty() => Ok(Value::Null),
            _ => Err("a table of multiple values was supplied where a single value was expected".into()),
        }
    }

    pub fn table(&self, e: &Expr, ctx: &Ctx) -> R<Tab> {
        match self.eval(e, ctx)? {
            Val::T(t) => Ok(t),
            Val::S(v) => Ok(Tab::Col {
                t: NO_TABLE,
                c: 0,
                values: vec![v],
                replace_table: false,
            }),
        }
    }

    fn col_ref(&self, e: &Expr) -> R<(usize, usize)> {
        match e {
            Expr::Col { table, column } => self
                .idx
                .field(table, column)
                .ok_or_else(|| format!("unknown column '{table}'[{column}]")),
            other => Err(format!("expected a column reference, found {other:?}")),
        }
    }

    fn table_ref(&self, e: &Expr) -> Option<usize> {
        match e {
            Expr::Name(n) => self.idx.table(n),
            _ => None,
        }
    }

    pub fn eval(&self, e: &Expr, ctx: &Ctx) -> R<Val> {
        let d = self.depth.get();
        if d > 96 {
            return Err("expression is too deeply nested (circular measure reference?)".into());
        }
        self.depth.set(d + 1);
        let out = self.eval_inner(e, ctx);
        self.depth.set(d);
        out
    }

    fn eval_inner(&self, e: &Expr, ctx: &Ctx) -> R<Val> {
        Ok(match e {
            Expr::Num(n) => Val::S(Value::Number(*n)),
            Expr::Str(s) => Val::S(Value::Text(s.clone())),
            Expr::Bool(b) => Val::S(Value::Bool(*b)),
            Expr::Name(n) => {
                if let Some((_, v)) = ctx.vars.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(n)) {
                    return Ok(v.clone());
                }
                if let Some(t) = self.idx.table(n) {
                    return Ok(Val::T(Tab::Rows {
                        t,
                        rows: self.visible(t, ctx),
                    }));
                }
                return Err(format!("unknown name {n:?}"));
            }
            Expr::Col { table, column } => {
                let Some((t, c)) = self.idx.field(table, column) else {
                    // Table[Measure] syntax.
                    if let Some(m) = self.ds.measure(&format!("{table}.{column}")) {
                        return Ok(Val::S(self.measure(m, ctx)?));
                    }
                    return Err(format!("unknown column '{table}'[{column}]"));
                };
                Val::S(self.row_value(t, c, ctx, 0)?)
            }
            Expr::Bracket(name) => {
                if let Some(m) = self.ds.measure(name) {
                    return Ok(Val::S(self.measure(m, ctx)?));
                }
                for rc in ctx.rows.iter().rev() {
                    match rc {
                        RowCtx::Row(t, r) => {
                            if let Some(c) = self.idx.column(*t, name) {
                                return Ok(Val::S(self.cell(*t, *r, c).clone()));
                            }
                        }
                        RowCtx::Value(t, c, v) => {
                            if *t == NO_TABLE && name.eq_ignore_ascii_case("value") {
                                return Ok(Val::S(v.clone()));
                            }
                            if *t != NO_TABLE
                                && self.ds.tables[*t].columns[*c].name.eq_ignore_ascii_case(name)
                            {
                                return Ok(Val::S(v.clone()));
                            }
                        }
                    }
                }
                return Err(format!("unknown measure or column [{name}]"));
            }
            Expr::Neg(x) => {
                let v = self.scalar(x, ctx)?;
                Val::S(match v {
                    Value::Null => Value::Null,
                    other => Value::Number(-num(&other)?),
                })
            }
            Expr::Not(x) => Val::S(Value::Bool(!self.scalar(x, ctx)?.truthy())),
            Expr::Bin { op, l, r } => {
                // Short circuit the logical operators.
                if *op == BinOp::And {
                    let a = self.scalar(l, ctx)?.truthy();
                    return Ok(Val::S(Value::Bool(a && self.scalar(r, ctx)?.truthy())));
                }
                if *op == BinOp::Or {
                    let a = self.scalar(l, ctx)?.truthy();
                    return Ok(Val::S(Value::Bool(a || self.scalar(r, ctx)?.truthy())));
                }
                let a = self.scalar(l, ctx)?;
                let b = self.scalar(r, ctx)?;
                Val::S(binop(*op, &a, &b)?)
            }
            Expr::In { e, list } => {
                let v = self.scalar(e, ctx)?;
                let mut hit = false;
                for item in list {
                    if compare(&v, &self.scalar(item, ctx)?) == std::cmp::Ordering::Equal {
                        hit = true;
                        break;
                    }
                }
                Val::S(Value::Bool(hit))
            }
            Expr::Var { bindings, body } => {
                let mut c = ctx.clone();
                for (name, value) in bindings {
                    let v = self.eval(value, &c)?;
                    c.vars.push((name.clone(), v));
                }
                return self.eval(body, &c);
            }
            Expr::Call { name, args } => return self.call(name, args, ctx),
        })
    }

    /// Column value in the row context; `skip` > 0 implements `EARLIER`.
    fn row_value(&self, t: usize, c: usize, ctx: &Ctx, mut skip: usize) -> R<Value> {
        for rc in ctx.rows.iter().rev() {
            let hit = match rc {
                RowCtx::Row(t2, r) if *t2 == t => Some(self.cell(t, *r, c).clone()),
                RowCtx::Row(t2, r) => self.idx.lookup_map(*t2, t).map(|m| {
                    let mr = m[*r as usize];
                    if mr == crate::model::NO_ROW {
                        Value::Null
                    } else {
                        self.cell(t, mr, c).clone()
                    }
                }),
                RowCtx::Value(t2, c2, v) if *t2 == t && *c2 == c => Some(v.clone()),
                _ => None,
            };
            if let Some(v) = hit {
                if skip == 0 {
                    return Ok(v);
                }
                skip -= 1;
            }
        }
        Err(format!(
            "a single value for column '{}'[{}] cannot be determined here; wrap it in an aggregation such as SUM or use it inside an iterator",
            self.ds.tables[t].name, self.ds.tables[t].columns[c].name
        ))
    }

    /// Evaluate a model measure with context transition.
    pub fn measure(&self, m: &Measure, ctx: &Ctx) -> R<Value> {
        let src = m.expr.to_dax();
        let expr = self.ds.cache.parsed(&src)?;
        let c = self.transition(ctx);
        self.scalar(&expr, &c)
            .map_err(|e| format!("in measure [{}]: {e}", m.display()))
    }

    /// Context transition: every row context becomes an equivalent filter.
    pub fn transition(&self, ctx: &Ctx) -> Ctx {
        let mut c = Ctx {
            filters: ctx.filters.clone(),
            rows: vec![],
            vars: vec![],
        };
        for rc in &ctx.rows {
            match rc {
                RowCtx::Row(t, r) => {
                    let mut m = vec![false; self.idx.row_count(*t)];
                    if let Some(slot) = m.get_mut(*r as usize) {
                        *slot = true;
                    }
                    c.filters.retain(|f| f.table != *t || f.origin != Origin::Calc || f.col.is_some());
                    c.filters
                        .push(Cf::new(*t, None, CfKind::Rows(Arc::new(m)), Origin::Calc));
                }
                RowCtx::Value(t, col, v) if *t != NO_TABLE => {
                    c.filters.retain(|f| !(f.table == *t && f.col == Some(*col)));
                    let mut set = FxHashSet::default();
                    set.insert(ValueKey(v.clone()));
                    c.filters.push(Cf::new(
                        *t,
                        Some(*col),
                        CfKind::Values(Arc::new(set)),
                        Origin::Calc,
                    ));
                }
                RowCtx::Value(..) => {}
            }
        }
        c
    }

    // -- CALCULATE ----------------------------------------------------------------

    fn calc_ctx(&self, filter_args: &[Expr], ctx: &Ctx) -> R<Ctx> {
        // 1. Filter arguments are evaluated in the original context.
        let mut evaluated = Vec::new();
        let mut modifiers = Vec::new();
        for a in filter_args {
            match a {
                Expr::Call { name, args } if is_modifier(name) => modifiers.push((name.as_str(), args)),
                Expr::Call { name, args } if name == "KEEPFILTERS" && args.len() == 1 => {
                    evaluated.push((self.filter_arg(&args[0], ctx)?, true));
                }
                other => evaluated.push((self.filter_arg(other, ctx)?, false)),
            }
        }
        // 2. Context transition.
        let mut c = self.transition(ctx);
        c.vars = ctx.vars.clone();
        // 3. Modifiers.
        for (name, args) in modifiers {
            self.modifier(name, args, &mut c)?;
        }
        // 4. Filters override existing filters on the same columns / table.
        for ((cf, removal), keep) in evaluated {
            if !keep {
                match removal {
                    Removal::Column(t, col) => c.filters.retain(|f| !(f.table == t && f.col == Some(col))),
                    Removal::Columns(t, cols) => c
                        .filters
                        .retain(|f| !(f.table == t && f.col.is_some_and(|x| cols.contains(&x)))),
                    Removal::Table(t) => c.filters.retain(|f| f.table != t),
                }
            }
            c.filters.push(cf);
        }
        Ok(c)
    }

    fn modifier(&self, name: &str, args: &[Expr], c: &mut Ctx) -> R<()> {
        match name {
            "ALL" | "REMOVEFILTERS" | "ALLNOBLANKROW" | "ALLCROSSFILTERED" => {
                if args.is_empty() {
                    c.filters.clear();
                }
                for a in args {
                    if let Some(t) = self.table_ref(a) {
                        let tables = self.idx.expanded(t);
                        c.filters.retain(|f| !tables.contains(&f.table));
                    } else {
                        let (t, col) = self.col_ref(a)?;
                        c.filters.retain(|f| !(f.table == t && f.col == Some(col)));
                    }
                }
            }
            "ALLEXCEPT" => {
                let t = args
                    .first()
                    .and_then(|a| self.table_ref(a))
                    .ok_or("ALLEXCEPT needs a table as its first argument")?;
                let keep: Vec<(usize, usize)> = args[1..]
                    .iter()
                    .map(|a| self.col_ref(a))
                    .collect::<R<_>>()?;
                let tables = self.idx.expanded(t);
                c.filters.retain(|f| {
                    !tables.contains(&f.table)
                        || f.col.is_some_and(|col| keep.contains(&(f.table, col)))
                });
            }
            "ALLSELECTED" => {
                if args.is_empty() {
                    c.filters.retain(|f| f.origin != Origin::Group);
                }
                for a in args {
                    if let Some(t) = self.table_ref(a) {
                        let tables = self.idx.expanded(t);
                        c.filters
                            .retain(|f| !(f.origin == Origin::Group && tables.contains(&f.table)));
                    } else {
                        let (t, col) = self.col_ref(a)?;
                        c.filters.retain(|f| {
                            !(f.origin == Origin::Group && f.table == t && f.col == Some(col))
                        });
                    }
                }
            }
            other => return Err(format!("{other} is not supported as a CALCULATE modifier yet")),
        }
        Ok(())
    }

    fn filter_arg(&self, a: &Expr, ctx: &Ctx) -> R<(Cf, Removal)> {
        if returns_table(a, self) {
            let tab = self.table(a, ctx)?;
            return Ok(match tab {
                Tab::Rows { t, rows } => {
                    let mut m = vec![false; self.idx.row_count(t)];
                    for r in rows {
                        m[r as usize] = true;
                    }
                    (
                        Cf::new(t, None, CfKind::Rows(Arc::new(m)), Origin::Calc),
                        Removal::Table(t),
                    )
                }
                Tab::Col {
                    t,
                    c,
                    values,
                    replace_table,
                } => {
                    if t == NO_TABLE {
                        return Err("a constructed table cannot be used as a filter".into());
                    }
                    let set: FxHashSet<ValueKey> = values.into_iter().map(ValueKey).collect();
                    let date_table = self.ds.tables[t]
                        .date_column
                        .as_deref()
                        .is_some_and(|d| d.eq_ignore_ascii_case(&self.ds.tables[t].columns[c].name));
                    (
                        Cf::new(t, Some(c), CfKind::Values(Arc::new(set)), Origin::Calc),
                        if replace_table || date_table {
                            Removal::Table(t)
                        } else {
                            Removal::Column(t, c)
                        },
                    )
                }
            });
        }
        // Boolean filter: FILTER(ALL(column), predicate).
        let mut cols = Vec::new();
        a.columns(&mut cols);
        let resolved: Vec<(usize, usize)> = cols
            .iter()
            .filter_map(|f| self.idx.field(&f.table, &f.column))
            .collect();
        let Some(&(t, _)) = resolved.first() else {
            return Err("a CALCULATE filter must reference a column".into());
        };
        if resolved.iter().any(|(t2, _)| *t2 != t) {
            return Err("a boolean CALCULATE filter can only reference columns of one table".into());
        }
        let mut distinct_cols: Vec<usize> = resolved.iter().map(|(_, c)| *c).collect();
        distinct_cols.dedup();
        if distinct_cols.len() == 1 {
            let c = distinct_cols[0];
            let dict = self.idx.dict(self.ds, t, c);
            let mut set = FxHashSet::default();
            let mut inner = ctx.clone();
            for v in &dict.values {
                inner.rows.push(RowCtx::Value(t, c, v.clone()));
                if self.scalar(a, &inner)?.truthy() {
                    set.insert(ValueKey(v.clone()));
                }
                inner.rows.pop();
            }
            return Ok((
                Cf::new(t, Some(c), CfKind::Values(Arc::new(set)), Origin::Calc),
                Removal::Column(t, c),
            ));
        }
        let n = self.idx.row_count(t);
        let mut m = vec![false; n];
        let mut inner = ctx.clone();
        for (r, slot) in m.iter_mut().enumerate() {
            inner.rows.push(RowCtx::Row(t, r as u32));
            *slot = self.scalar(a, &inner)?.truthy();
            inner.rows.pop();
        }
        Ok((
            Cf::new(t, None, CfKind::Rows(Arc::new(m)), Origin::Calc),
            Removal::Columns(t, distinct_cols),
        ))
    }

    // -- iteration helpers ------------------------------------------------------

    fn iterate<F: FnMut(&Ctx) -> R<()>>(&self, tab: &Tab, ctx: &Ctx, mut f: F) -> R<()> {
        let mut inner = ctx.clone();
        match tab {
            Tab::Rows { t, rows } => {
                for &r in rows {
                    inner.rows.push(RowCtx::Row(*t, r));
                    f(&inner)?;
                    inner.rows.pop();
                }
            }
            Tab::Col { t, c, values, .. } => {
                for v in values {
                    inner.rows.push(RowCtx::Value(*t, *c, v.clone()));
                    f(&inner)?;
                    inner.rows.pop();
                }
            }
        }
        Ok(())
    }

    fn column_values(&self, arg: &Expr, ctx: &Ctx) -> R<Vec<&'a Value>> {
        let (t, c) = self.col_ref(arg)?;
        let rows = self.visible(t, ctx);
        Ok(rows.iter().map(|&r| self.cell(t, r, c)).collect())
    }

    fn arg<'e>(&self, args: &'e [Expr], i: usize, fname: &str) -> R<&'e Expr> {
        args.get(i)
            .ok_or_else(|| format!("{fname} expects at least {} argument(s)", i + 1))
    }

    // -- time intelligence --------------------------------------------------------

    fn dates(&self, arg: &Expr, ctx: &Ctx) -> R<(usize, usize, Vec<i64>, Vec<i64>)> {
        let (t, c) = self.col_ref(arg)?;
        let all_rows: Vec<u32> = (0..self.idx.row_count(t) as u32).collect();
        let mut all: Vec<i64> = self
            .distinct(t, c, &all_rows)
            .iter()
            .filter_map(as_ms)
            .collect();
        all.sort_unstable();
        let vis_rows = self.visible(t, ctx);
        let mut vis: Vec<i64> = self
            .distinct(t, c, &vis_rows)
            .iter()
            .filter_map(as_ms)
            .collect();
        vis.sort_unstable();
        Ok((t, c, all, vis))
    }

    fn date_tab(&self, t: usize, c: usize, dates: impl IntoIterator<Item = i64>) -> Tab {
        Tab::Col {
            t,
            c,
            values: dates.into_iter().map(Value::Date).collect(),
            replace_table: true,
        }
    }

    fn period_to_date(&self, arg: &Expr, ctx: &Ctx, unit: Unit) -> R<Tab> {
        let (t, c, all, vis) = self.dates(arg, ctx)?;
        let Some(&last) = vis.last() else {
            return Ok(self.date_tab(t, c, []));
        };
        let start = from_date(period_start(to_date(last), unit));
        Ok(self.date_tab(t, c, all.into_iter().filter(|d| *d >= start && *d <= last)))
    }

    fn shifted(&self, arg: &Expr, ctx: &Ctx, n: i32, unit: Unit) -> R<Tab> {
        let (t, c, all, vis) = self.dates(arg, ctx)?;
        let present: FxHashSet<i64> = all.iter().copied().collect();
        let mut out: Vec<i64> = vis
            .iter()
            .filter_map(|&d| shift(to_date(d), n, unit))
            .map(from_date)
            .filter(|d| present.contains(d))
            .collect();
        // A shifted full month/quarter/year should cover the whole period,
        // e.g. Feb 2024 (29 days) shifted from Feb 2023 (28 days).
        if unit != Unit::Day && !vis.is_empty() {
            let first = to_date(vis[0]);
            let last = to_date(*vis.last().unwrap());
            if period_start(first, Unit::Month) == first && period_end(last, Unit::Month) == last {
                if let (Some(a), Some(b)) = (shift(first, n, unit), shift(last, n, unit)) {
                    let (a, b) = (from_date(a), from_date(period_end(b, Unit::Month)));
                    out = all.iter().copied().filter(|d| *d >= a && *d <= b).collect();
                }
            }
        }
        out.dedup();
        Ok(self.date_tab(t, c, out))
    }

    fn whole_period(&self, arg: &Expr, ctx: &Ctx, n: i32, unit: Unit, use_last: bool) -> R<Tab> {
        let (t, c, all, vis) = self.dates(arg, ctx)?;
        let anchor = if use_last { vis.last() } else { vis.first() };
        let Some(&anchor) = anchor else {
            return Ok(self.date_tab(t, c, []));
        };
        let Some(d) = shift(to_date(anchor), n, unit) else {
            return Ok(self.date_tab(t, c, []));
        };
        let (a, b) = (from_date(period_start(d, unit)), from_date(period_end(d, unit)));
        Ok(self.date_tab(t, c, all.into_iter().filter(|x| *x >= a && *x <= b)))
    }

    fn parallel_period(&self, arg: &Expr, ctx: &Ctx, n: i32, unit: Unit) -> R<Tab> {
        let (t, c, all, vis) = self.dates(arg, ctx)?;
        let (Some(&first), Some(&last)) = (vis.first(), vis.last()) else {
            return Ok(self.date_tab(t, c, []));
        };
        let (Some(a), Some(b)) = (shift(to_date(first), n, unit), shift(to_date(last), n, unit)) else {
            return Ok(self.date_tab(t, c, []));
        };
        let (a, b) = (from_date(period_start(a, unit)), from_date(period_end(b, unit)));
        Ok(self.date_tab(t, c, all.into_iter().filter(|x| *x >= a && *x <= b)))
    }

    // -- functions ------------------------------------------------------------------

    fn call(&self, name: &str, args: &[Expr], ctx: &Ctx) -> R<Val> {
        let s = |v: Value| Ok(Val::S(v));
        let n = |v: f64| Ok(Val::S(Value::Number(v)));
        let arg = |i: usize| self.arg(args, i, name);
        let sc = |i: usize| -> R<Value> { self.scalar(self.arg(args, i, name)?, ctx) };
        let opt = |i: usize| -> R<Option<Value>> {
            match args.get(i) {
                Some(e) => Ok(Some(self.scalar(e, ctx)?)),
                None => Ok(None),
            }
        };
        let fnum = |i: usize| -> R<f64> { num(&sc(i)?) };
        match name {
            // ---- aggregations over a column
            "SUM" => n(self.column_values(arg(0)?, ctx)?.iter().filter_map(|v| v.as_f64()).sum()),
            "AVERAGE" => {
                let v: Vec<f64> = self.column_values(arg(0)?, ctx)?.iter().filter_map(|v| v.as_f64()).collect();
                if v.is_empty() { s(Value::Null) } else { n(v.iter().sum::<f64>() / v.len() as f64) }
            }
            "MIN" | "MAX" if args.len() == 2 => {
                let (a, b) = (sc(0)?, sc(1)?);
                let ord = compare(&a, &b);
                let pick_a = if name == "MIN" { ord != std::cmp::Ordering::Greater } else { ord != std::cmp::Ordering::Less };
                s(if pick_a { a } else { b })
            }
            "MIN" | "MAX" => {
                let vals = self.column_values(arg(0)?, ctx)?;
                let mut best: Option<&Value> = None;
                for v in vals.into_iter().filter(|v| !v.is_null()) {
                    best = Some(match best {
                        None => v,
                        Some(b) => {
                            let o = v.cmp_value(b);
                            if (name == "MIN" && o.is_lt()) || (name == "MAX" && o.is_gt()) { v } else { b }
                        }
                    });
                }
                s(best.cloned().unwrap_or(Value::Null))
            }
            "COUNT" => n(self.column_values(arg(0)?, ctx)?.iter().filter(|v| v.as_f64().is_some() || matches!(v, Value::Date(_))).count() as f64),
            "COUNTA" => n(self.column_values(arg(0)?, ctx)?.iter().filter(|v| !v.is_null()).count() as f64),
            "COUNTBLANK" => n(self.column_values(arg(0)?, ctx)?.iter().filter(|v| v.is_null() || matches!(v, Value::Text(t) if t.is_empty())).count() as f64),
            "DISTINCTCOUNT" | "DISTINCTCOUNTNOBLANK" => {
                let (t, c) = self.col_ref(arg(0)?)?;
                let rows = self.visible(t, ctx);
                let vals = self.distinct(t, c, &rows);
                n(vals.iter().filter(|v| name == "DISTINCTCOUNT" || !v.is_null()).count() as f64)
            }
            "MEDIAN" => {
                let mut v: Vec<f64> = self.column_values(arg(0)?, ctx)?.iter().filter_map(|v| v.as_f64()).collect();
                s(median(&mut v))
            }
            "COUNTROWS" => {
                if args.is_empty() {
                    return Err("COUNTROWS needs a table".into());
                }
                n(self.table(arg(0)?, ctx)?.len() as f64)
            }
            // ---- iterators
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "PRODUCTX" | "MEDIANX" => {
                let tab = self.table(arg(0)?, ctx)?;
                let body = arg(1)?;
                let mut vals: Vec<Value> = Vec::with_capacity(tab.len());
                self.iterate(&tab, ctx, |c| {
                    vals.push(self.scalar(body, c)?);
                    Ok(())
                })?;
                let nums: Vec<f64> = vals.iter().filter_map(|v| v.as_f64()).collect();
                match name {
                    "SUMX" => n(nums.iter().sum()),
                    "PRODUCTX" => n(nums.iter().product()),
                    "AVERAGEX" => if nums.is_empty() { s(Value::Null) } else { n(nums.iter().sum::<f64>() / nums.len() as f64) },
                    "COUNTX" => n(nums.len() as f64),
                    "COUNTAX" => n(vals.iter().filter(|v| !v.is_null()).count() as f64),
                    "MEDIANX" => { let mut v = nums; s(median(&mut v)) }
                    _ => {
                        let mut best: Option<Value> = None;
                        for v in vals.into_iter().filter(|v| !v.is_null()) {
                            best = Some(match best {
                                None => v,
                                Some(b) => {
                                    let o = v.cmp_value(&b);
                                    if (name == "MINX" && o.is_lt()) || (name == "MAXX" && o.is_gt()) { v } else { b }
                                }
                            });
                        }
                        s(best.unwrap_or(Value::Null))
                    }
                }
            }
            "CONCATENATEX" => {
                let tab = self.table(arg(0)?, ctx)?;
                let body = arg(1)?;
                let delim = opt(2)?.map(|v| v.as_text()).unwrap_or_default();
                let mut parts = Vec::new();
                self.iterate(&tab, ctx, |c| {
                    parts.push(self.scalar(body, c)?.as_text());
                    Ok(())
                })?;
                s(Value::Text(parts.join(&delim)))
            }
            "RANKX" => {
                let tab = self.table(arg(0)?, ctx)?;
                let body = arg(1)?;
                let mut vals = Vec::new();
                self.iterate(&tab, ctx, |c| {
                    vals.push(self.scalar(body, c)?);
                    Ok(())
                })?;
                let current = match args.get(2) {
                    Some(e) => self.scalar(e, ctx)?,
                    None => self.scalar(body, ctx)?,
                };
                let asc = opt(3)?.is_some_and(|v| v.as_text().eq_ignore_ascii_case("ASC") || v.as_f64() == Some(1.0));
                let cur = current.as_f64().unwrap_or(f64::NEG_INFINITY);
                let better = vals
                    .iter()
                    .filter_map(|v| v.as_f64())
                    .filter(|v| if asc { *v < cur } else { *v > cur })
                    .count();
                n((better + 1) as f64)
            }
            // ---- filter functions
            "CALCULATE" => {
                let c = self.calc_ctx(&args[1.min(args.len())..], ctx)?;
                s(self.scalar(arg(0)?, &c)?)
            }
            "CALCULATETABLE" => {
                let c = self.calc_ctx(&args[1.min(args.len())..], ctx)?;
                Ok(Val::T(self.table(arg(0)?, &c)?))
            }
            "FILTER" => {
                let tab = self.table(arg(0)?, ctx)?;
                let cond = arg(1)?;
                let out = match &tab {
                    Tab::Rows { t, rows } => {
                        let mut keep = Vec::new();
                        let mut inner = ctx.clone();
                        for &r in rows {
                            inner.rows.push(RowCtx::Row(*t, r));
                            if self.scalar(cond, &inner)?.truthy() {
                                keep.push(r);
                            }
                            inner.rows.pop();
                        }
                        Tab::Rows { t: *t, rows: keep }
                    }
                    Tab::Col { t, c, values, replace_table } => {
                        let mut keep = Vec::new();
                        let mut inner = ctx.clone();
                        for v in values {
                            inner.rows.push(RowCtx::Value(*t, *c, v.clone()));
                            if self.scalar(cond, &inner)?.truthy() {
                                keep.push(v.clone());
                            }
                            inner.rows.pop();
                        }
                        Tab::Col { t: *t, c: *c, values: keep, replace_table: *replace_table }
                    }
                };
                Ok(Val::T(out))
            }
            "ALL" | "REMOVEFILTERS" | "ALLNOBLANKROW" | "ALLCROSSFILTERED" => {
                let a = arg(0)?;
                if let Some(t) = self.table_ref(a) {
                    return Ok(Val::T(Tab::Rows { t, rows: (0..self.idx.row_count(t) as u32).collect() }));
                }
                let (t, c) = self.col_ref(a)?;
                let rows: Vec<u32> = (0..self.idx.row_count(t) as u32).collect();
                let mut values = self.distinct(t, c, &rows);
                if name == "ALLNOBLANKROW" {
                    values.retain(|v| !v.is_null());
                }
                Ok(Val::T(Tab::Col { t, c, values, replace_table: false }))
            }
            "ALLSELECTED" | "ALLEXCEPT" => {
                let a = arg(0)?;
                let mut c = ctx.clone();
                self.modifier(name, args, &mut c)?;
                if let Some(t) = self.table_ref(a) {
                    return Ok(Val::T(Tab::Rows { t, rows: self.visible(t, &c) }));
                }
                let (t, col) = self.col_ref(a)?;
                let rows = self.visible(t, &c);
                Ok(Val::T(Tab::Col { t, c: col, values: self.distinct(t, col, &rows), replace_table: false }))
            }
            "VALUES" | "DISTINCT" => {
                let a = arg(0)?;
                if let Some(t) = self.table_ref(a) {
                    return Ok(Val::T(Tab::Rows { t, rows: self.visible(t, ctx) }));
                }
                if !matches!(a, Expr::Col { .. }) {
                    return Ok(Val::T(self.table(a, ctx)?));
                }
                let (t, c) = self.col_ref(a)?;
                let rows = self.visible(t, ctx);
                Ok(Val::T(Tab::Col { t, c, values: self.distinct(t, c, &rows), replace_table: false }))
            }
            "RELATEDTABLE" => {
                let t = self.table_ref(arg(0)?).ok_or("RELATEDTABLE needs a table")?;
                let c = self.transition(ctx);
                Ok(Val::T(Tab::Rows { t, rows: self.visible(t, &c) }))
            }
            "TOPN" => {
                let count = fnum(0)?.max(0.0) as usize;
                let tab = self.table(arg(1)?, ctx)?;
                let body = arg(2)?;
                let asc = opt(3)?.is_some_and(|v| v.as_text().eq_ignore_ascii_case("ASC") || v.as_f64() == Some(1.0));
                let mut scored: Vec<(f64, usize)> = Vec::new();
                let mut i = 0;
                self.iterate(&tab, ctx, |c| {
                    scored.push((self.scalar(body, c)?.as_f64().unwrap_or(f64::NEG_INFINITY), i));
                    i += 1;
                    Ok(())
                })?;
                scored.sort_by(|a, b| {
                    let o = a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal);
                    if asc { o } else { o.reverse() }
                });
                let keep: Vec<usize> = scored.into_iter().take(count).map(|(_, i)| i).collect();
                Ok(Val::T(match tab {
                    Tab::Rows { t, rows } => Tab::Rows { t, rows: keep.iter().map(|&i| rows[i]).collect() },
                    Tab::Col { t, c, values, replace_table } => Tab::Col { t, c, values: keep.iter().map(|&i| values[i].clone()).collect(), replace_table },
                }))
            }
            "SELECTEDVALUE" => {
                let (t, c) = self.col_ref(arg(0)?)?;
                let rows = self.visible(t, ctx);
                let vals = self.distinct(t, c, &rows);
                if vals.len() == 1 { s(vals[0].clone()) } else { s(opt(1)?.unwrap_or(Value::Null)) }
            }
            "HASONEVALUE" | "HASONEFILTER" => {
                let (t, c) = self.col_ref(arg(0)?)?;
                let rows = self.visible(t, ctx);
                s(Value::Bool(self.distinct(t, c, &rows).len() == 1))
            }
            "ISFILTERED" => {
                let a = arg(0)?;
                if let Some(t) = self.table_ref(a) {
                    return s(Value::Bool(ctx.filters.iter().any(|f| f.table == t)));
                }
                let (t, c) = self.col_ref(a)?;
                s(Value::Bool(ctx.filters.iter().any(|f| f.table == t && (f.col == Some(c) || f.col.is_none()))))
            }
            "ISCROSSFILTERED" => {
                let a = arg(0)?;
                let t = match self.table_ref(a) { Some(t) => t, None => self.col_ref(a)?.0 };
                s(Value::Bool(ctx.filters.iter().any(|f| self.idx.flow_path(f.table, t).is_some())))
            }
            "RELATED" => {
                let (t, c) = self.col_ref(arg(0)?)?;
                s(self.row_value(t, c, ctx, 0)?)
            }
            "EARLIER" => {
                let (t, c) = self.col_ref(arg(0)?)?;
                let skip = opt(1)?.and_then(|v| v.as_f64()).unwrap_or(1.0) as usize;
                s(self.row_value(t, c, ctx, skip)?)
            }
            "{}" => {
                let mut values = Vec::new();
                for a in args {
                    values.push(self.scalar(a, ctx)?);
                }
                Ok(Val::T(Tab::Col { t: NO_TABLE, c: 0, values, replace_table: false }))
            }
            // ---- time intelligence
            "DATESYTD" => Ok(Val::T(self.period_to_date(arg(0)?, ctx, Unit::Year)?)),
            "DATESQTD" => Ok(Val::T(self.period_to_date(arg(0)?, ctx, Unit::Quarter)?)),
            "DATESMTD" => Ok(Val::T(self.period_to_date(arg(0)?, ctx, Unit::Month)?)),
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => {
                let unit = match name { "TOTALYTD" => "DATESYTD", "TOTALQTD" => "DATESQTD", _ => "DATESMTD" };
                let mut fargs = vec![Expr::Call { name: unit.into(), args: vec![arg(1)?.clone()] }];
                fargs.extend(args.iter().skip(2).filter(|a| !matches!(a, Expr::Str(_))).cloned());
                let c = self.calc_ctx(&fargs, ctx)?;
                s(self.scalar(arg(0)?, &c)?)
            }
            "SAMEPERIODLASTYEAR" => Ok(Val::T(self.shifted(arg(0)?, ctx, -1, Unit::Year)?)),
            "DATEADD" => {
                let k = fnum(1)? as i32;
                let unit = Unit::parse(&sc(2)?.as_text())?;
                Ok(Val::T(self.shifted(arg(0)?, ctx, k, unit)?))
            }
            "PARALLELPERIOD" => {
                let k = fnum(1)? as i32;
                let unit = Unit::parse(&sc(2)?.as_text())?;
                Ok(Val::T(self.parallel_period(arg(0)?, ctx, k, unit)?))
            }
            "PREVIOUSYEAR" => Ok(Val::T(self.whole_period(arg(0)?, ctx, -1, Unit::Year, false)?)),
            "PREVIOUSQUARTER" => Ok(Val::T(self.whole_period(arg(0)?, ctx, -1, Unit::Quarter, false)?)),
            "PREVIOUSMONTH" => Ok(Val::T(self.whole_period(arg(0)?, ctx, -1, Unit::Month, false)?)),
            "PREVIOUSDAY" => Ok(Val::T(self.whole_period(arg(0)?, ctx, -1, Unit::Day, false)?)),
            "NEXTYEAR" => Ok(Val::T(self.whole_period(arg(0)?, ctx, 1, Unit::Year, true)?)),
            "NEXTQUARTER" => Ok(Val::T(self.whole_period(arg(0)?, ctx, 1, Unit::Quarter, true)?)),
            "NEXTMONTH" => Ok(Val::T(self.whole_period(arg(0)?, ctx, 1, Unit::Month, true)?)),
            "NEXTDAY" => Ok(Val::T(self.whole_period(arg(0)?, ctx, 1, Unit::Day, true)?)),
            "FIRSTDATE" | "LASTDATE" | "STARTOFMONTH" | "STARTOFQUARTER" | "STARTOFYEAR" | "ENDOFMONTH" | "ENDOFQUARTER" | "ENDOFYEAR" => {
                let (t, c, all, vis) = self.dates(arg(0)?, ctx)?;
                let pick = match name {
                    "FIRSTDATE" => vis.first().copied(),
                    "LASTDATE" => vis.last().copied(),
                    _ => {
                        let unit = if name.ends_with("MONTH") { Unit::Month } else if name.ends_with("QUARTER") { Unit::Quarter } else { Unit::Year };
                        let start = name.starts_with("START");
                        let anchor = if start { vis.first() } else { vis.last() };
                        anchor.and_then(|&d| {
                            let (a, b) = (from_date(period_start(to_date(d), unit)), from_date(period_end(to_date(d), unit)));
                            let mut inside = all.iter().copied().filter(|x| *x >= a && *x <= b);
                            if start { inside.next() } else { inside.last() }
                        })
                    }
                };
                Ok(Val::T(Tab::Col { t, c, values: pick.into_iter().map(Value::Date).collect(), replace_table: true }))
            }
            "DATESBETWEEN" => {
                let (t, c, all, _) = self.dates(arg(0)?, ctx)?;
                let a = sc(1)?;
                let b = sc(2)?;
                let lo = as_ms(&a).unwrap_or(i64::MIN);
                let hi = as_ms(&b).unwrap_or(i64::MAX);
                Ok(Val::T(self.date_tab(t, c, all.into_iter().filter(|x| *x >= lo && *x <= hi))))
            }
            "DATESINPERIOD" => {
                let (t, c, all, _) = self.dates(arg(0)?, ctx)?;
                let start = as_ms(&sc(1)?).ok_or("DATESINPERIOD needs a start date")?;
                let k = fnum(2)? as i32;
                let unit = Unit::parse(&sc(3)?.as_text())?;
                let other = shift(to_date(start), k, unit).map(from_date).unwrap_or(start);
                let (lo, hi) = if k < 0 { (other + DAY_MS, start) } else { (start, other - DAY_MS) };
                Ok(Val::T(self.date_tab(t, c, all.into_iter().filter(|x| *x >= lo && *x <= hi))))
            }
            // ---- logical
            "IF" => {
                let cond = sc(0)?.truthy();
                if cond { s(sc(1)?) } else { s(opt(2)?.unwrap_or(Value::Null)) }
            }
            "IF.EAGER" => {
                let (c, a, b) = (sc(0)?.truthy(), sc(1)?, opt(2)?.unwrap_or(Value::Null));
                s(if c { a } else { b })
            }
            "SWITCH" => {
                let v = sc(0)?;
                let mut i = 1;
                while i + 1 < args.len() {
                    if compare(&v, &sc(i)?) == std::cmp::Ordering::Equal {
                        return s(sc(i + 1)?);
                    }
                    i += 2;
                }
                s(if i < args.len() { sc(i)? } else { Value::Null })
            }
            "AND" => s(Value::Bool(sc(0)?.truthy() && sc(1)?.truthy())),
            "OR" => s(Value::Bool(sc(0)?.truthy() || sc(1)?.truthy())),
            "ISBLANK" => s(Value::Bool(sc(0)?.is_null())),
            "ISNUMBER" => s(Value::Bool(matches!(sc(0)?, Value::Number(_)))),
            "ISTEXT" => s(Value::Bool(matches!(sc(0)?, Value::Text(_)))),
            "ISERROR" => s(Value::Bool(self.scalar(arg(0)?, ctx).is_err())),
            "BLANK" => s(Value::Null),
            "IFERROR" => match self.scalar(arg(0)?, ctx) {
                Ok(v) => s(v),
                Err(_) => s(sc(1)?),
            },
            "COALESCE" => {
                for i in 0..args.len() {
                    let v = sc(i)?;
                    if !v.is_null() {
                        return s(v);
                    }
                }
                s(Value::Null)
            }
            // ---- math
            "DIVIDE" => {
                let (a, b) = (sc(0)?, sc(1)?);
                match (a.as_f64(), b.as_f64()) {
                    (Some(a), Some(b)) if b != 0.0 => n(a / b),
                    _ => s(opt(2)?.unwrap_or(Value::Null)),
                }
            }
            "ABS" => n(fnum(0)?.abs()),
            "SIGN" => n(fnum(0)?.signum()),
            "SQRT" => n(fnum(0)?.sqrt()),
            "EXP" => n(fnum(0)?.exp()),
            "LN" => n(fnum(0)?.ln()),
            "LOG10" => n(fnum(0)?.log10()),
            "LOG" => n(fnum(0)?.log(opt(1)?.and_then(|v| v.as_f64()).unwrap_or(10.0))),
            "POWER" => n(fnum(0)?.powf(fnum(1)?)),
            "MOD" => { let (a, b) = (fnum(0)?, fnum(1)?); n(a - b * (a / b).floor()) }
            "QUOTIENT" => n((fnum(0)? / fnum(1)?).trunc()),
            "INT" => n(fnum(0)?.floor()),
            "TRUNC" => n(fnum(0)?.trunc()),
            "PI" => n(std::f64::consts::PI),
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
                let v = fnum(0)?;
                let digits = opt(1)?.and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
                let f = 10f64.powi(digits);
                n(match name {
                    "ROUND" => (v * f).round() / f,
                    "ROUNDUP" => (v * f).abs().ceil().copysign(v) / f,
                    _ => (v * f).trunc() / f,
                })
            }
            "CEILING" => { let sig = opt(1)?.and_then(|v| v.as_f64()).unwrap_or(1.0); n((fnum(0)? / sig).ceil() * sig) }
            "FLOOR" => { let sig = opt(1)?.and_then(|v| v.as_f64()).unwrap_or(1.0); n((fnum(0)? / sig).floor() * sig) }
            "VALUE" => {
                let v = sc(0)?;
                n(v.as_f64().or_else(|| v.as_text().trim().replace(',', "").parse().ok()).ok_or_else(|| format!("cannot convert {:?} to a number", v.as_text()))?)
            }
            // ---- text
            "CONCATENATE" => s(Value::Text(format!("{}{}", sc(0)?.as_text(), sc(1)?.as_text()))),
            "LEN" => n(sc(0)?.as_text().chars().count() as f64),
            "UPPER" => s(Value::Text(sc(0)?.as_text().to_uppercase())),
            "LOWER" => s(Value::Text(sc(0)?.as_text().to_lowercase())),
            "TRIM" => s(Value::Text(sc(0)?.as_text().split_whitespace().collect::<Vec<_>>().join(" "))),
            "LEFT" | "RIGHT" => {
                let t: Vec<char> = sc(0)?.as_text().chars().collect();
                let k = (opt(1)?.and_then(|v| v.as_f64()).unwrap_or(1.0) as usize).min(t.len());
                let part: String = if name == "LEFT" { t[..k].iter().collect() } else { t[t.len() - k..].iter().collect() };
                s(Value::Text(part))
            }
            "MID" => {
                let t: Vec<char> = sc(0)?.as_text().chars().collect();
                let start = (fnum(1)? as usize).saturating_sub(1).min(t.len());
                let k = (fnum(2)? as usize).min(t.len() - start);
                s(Value::Text(t[start..start + k].iter().collect()))
            }
            "SUBSTITUTE" => s(Value::Text(sc(0)?.as_text().replace(&sc(1)?.as_text(), &sc(2)?.as_text()))),
            "REPT" => s(Value::Text(sc(0)?.as_text().repeat(fnum(1)?.max(0.0) as usize))),
            "SEARCH" | "FIND" => {
                let needle = sc(0)?.as_text();
                let hay = sc(1)?.as_text();
                let pos = if name == "SEARCH" { hay.to_lowercase().find(&needle.to_lowercase()) } else { hay.find(&needle) };
                match pos {
                    Some(p) => n((hay[..p].chars().count() + 1) as f64),
                    None => match opt(3)? { Some(v) => s(v), None => Err(format!("{name}: text {needle:?} not found")) },
                }
            }
            "CONTAINSSTRING" => s(Value::Bool(sc(0)?.as_text().to_lowercase().contains(&sc(1)?.as_text().to_lowercase()))),
            "CONTAINSSTRINGEXACT" => s(Value::Bool(sc(0)?.as_text().contains(&sc(1)?.as_text()))),
            "EXACT" => s(Value::Bool(sc(0)?.as_text() == sc(1)?.as_text())),
            "FORMAT" => {
                let v = sc(0)?;
                let f = sc(1)?.as_text();
                let pattern = match f.to_lowercase().as_str() {
                    "percent" => "0.00%".to_string(),
                    "currency" => "\\$#,0.00".to_string(),
                    "standard" => "#,0.00".to_string(),
                    "general number" => "0.##".to_string(),
                    _ => f,
                };
                s(Value::Text(format_value(&v, Some(&pattern), v.type_of())))
            }
            // ---- dates
            "DATE" => {
                let (y, m, dd) = (fnum(0)? as i32, fnum(1)? as i32, fnum(2)? as i64);
                let d = NaiveDate::from_ymd_opt(y, 1, 1)
                    .and_then(|d| shift(d, m - 1, Unit::Month))
                    .map(|d| d + chrono::Duration::days(dd - 1))
                    .ok_or("invalid DATE")?;
                s(Value::Date(from_date(d)))
            }
            "TODAY" | "NOW" | "UTCTODAY" | "UTCNOW" => s(Value::Date(from_date(chrono::Utc::now().date_naive()))),
            "YEAR" | "MONTH" | "DAY" | "QUARTER" | "WEEKDAY" | "WEEKNUM" => {
                let v = sc(0)?;
                let Some(ms) = as_ms(&v) else { return s(Value::Null) };
                let d = to_date(ms);
                n(match name {
                    "YEAR" => d.year() as f64,
                    "MONTH" => d.month() as f64,
                    "DAY" => d.day() as f64,
                    "QUARTER" => ((d.month() - 1) / 3 + 1) as f64,
                    "WEEKNUM" => d.iso_week().week() as f64,
                    _ => {
                        let kind = opt(1)?.and_then(|v| v.as_f64()).unwrap_or(1.0) as u32;
                        let w = d.weekday();
                        match kind {
                            2 => w.number_from_monday() as f64,
                            3 => w.num_days_from_monday() as f64,
                            _ => w.number_from_sunday() as f64,
                        }
                    }
                })
            }
            "EOMONTH" | "EDATE" => {
                let ms = as_ms(&sc(0)?).ok_or_else(|| format!("{name} needs a date"))?;
                let d = shift(to_date(ms), fnum(1)? as i32, Unit::Month).ok_or("date out of range")?;
                s(Value::Date(from_date(if name == "EOMONTH" { period_end(d, Unit::Month) } else { d })))
            }
            "DATEDIFF" => {
                let a = to_date(as_ms(&sc(0)?).ok_or("DATEDIFF needs dates")?);
                let b = to_date(as_ms(&sc(1)?).ok_or("DATEDIFF needs dates")?);
                let unit = Unit::parse(&sc(2)?.as_text())?;
                let months = (b.year() - a.year()) * 12 + b.month() as i32 - a.month() as i32;
                n(match unit {
                    Unit::Day => (b - a).num_days() as f64,
                    Unit::Week => ((b - a).num_days() / 7) as f64,
                    Unit::Month => months as f64,
                    Unit::Quarter => (((b.year() * 4) + (b.month0() as i32 / 3)) - ((a.year() * 4) + (a.month0() as i32 / 3))) as f64,
                    Unit::Year => (b.year() - a.year()) as f64,
                })
            }
            "CALENDAR" => {
                let a = as_ms(&sc(0)?).ok_or("CALENDAR needs dates")?;
                let b = as_ms(&sc(1)?).ok_or("CALENDAR needs dates")?;
                let mut values = Vec::new();
                let mut d = a;
                while d <= b && values.len() < 100_000 {
                    values.push(Value::Date(d));
                    d += DAY_MS;
                }
                Ok(Val::T(Tab::Col { t: NO_TABLE, c: 0, values, replace_table: false }))
            }
            "USERELATIONSHIP" | "CROSSFILTER" => Err(format!("{name} is only valid as a CALCULATE argument and is not supported yet")),
            other => Err(format!("function {other} is not supported yet")),
        }
    }
}

enum Removal {
    Column(usize, usize),
    Columns(usize, Vec<usize>),
    Table(usize),
}

fn is_modifier(name: &str) -> bool {
    matches!(
        name,
        "ALL" | "REMOVEFILTERS" | "ALLEXCEPT" | "ALLSELECTED" | "ALLNOBLANKROW" | "ALLCROSSFILTERED"
            | "USERELATIONSHIP" | "CROSSFILTER"
    )
}

/// Syntactic check: does this filter argument produce a table?
fn returns_table(e: &Expr, ev: &Eval) -> bool {
    match e {
        Expr::Name(n) => ev.idx.table(n).is_some(),
        Expr::Call { name, .. } => matches!(
            name.as_str(),
            "FILTER" | "ALL" | "VALUES" | "DISTINCT" | "ALLEXCEPT" | "ALLSELECTED" | "CALCULATETABLE"
                | "RELATEDTABLE" | "TOPN" | "DATESYTD" | "DATESQTD" | "DATESMTD" | "SAMEPERIODLASTYEAR"
                | "DATEADD" | "PARALLELPERIOD" | "PREVIOUSYEAR" | "PREVIOUSQUARTER" | "PREVIOUSMONTH"
                | "PREVIOUSDAY" | "NEXTYEAR" | "NEXTQUARTER" | "NEXTMONTH" | "NEXTDAY" | "FIRSTDATE"
                | "LASTDATE" | "STARTOFMONTH" | "STARTOFQUARTER" | "STARTOFYEAR" | "ENDOFMONTH"
                | "ENDOFQUARTER" | "ENDOFYEAR" | "DATESBETWEEN" | "DATESINPERIOD" | "ALLNOBLANKROW"
                | "{}"
        ),
        _ => false,
    }
}

// -- scalar helpers ---------------------------------------------------------------

fn num(v: &Value) -> R<f64> {
    match v {
        Value::Null => Ok(0.0),
        Value::Number(n) => Ok(*n),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Date(ms) => Ok(*ms as f64 / DAY_MS as f64),
        Value::Text(s) => s
            .trim()
            .parse()
            .map_err(|_| format!("cannot convert text {s:?} to a number")),
    }
}

fn as_ms(v: &Value) -> Option<i64> {
    match v {
        Value::Date(ms) => Some(*ms),
        Value::Text(s) => crate::value::parse_date(s).map(|(ms, _)| ms),
        _ => None,
    }
}

fn median(v: &mut [f64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = v.len() / 2;
    Value::Number(if v.len() % 2 == 0 {
        (v[mid - 1] + v[mid]) / 2.0
    } else {
        v[mid]
    })
}

/// DAX comparison: blank equals 0 / "" / FALSE, text compares case-insensitively.
fn compare(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Text(x), Value::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (Value::Text(x), Value::Null) | (Value::Null, Value::Text(x)) => {
            let o = if x.is_empty() { Ordering::Equal } else { Ordering::Greater };
            if matches!(a, Value::Null) { o.reverse() } else { o }
        }
        (Value::Date(x), Value::Date(y)) => x.cmp(y),
        (Value::Text(_), _) | (_, Value::Text(_)) => a.as_text().to_lowercase().cmp(&b.as_text().to_lowercase()),
        _ => {
            let x = num(a).unwrap_or(0.0);
            let y = num(b).unwrap_or(0.0);
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
    }
}

fn binop(op: BinOp, a: &Value, b: &Value) -> R<Value> {
    use std::cmp::Ordering;
    Ok(match op {
        BinOp::Concat => Value::Text(format!("{}{}", a.as_text(), b.as_text())),
        BinOp::Eq => Value::Bool(compare(a, b) == Ordering::Equal),
        BinOp::StrictEq => Value::Bool(a.hkey() == b.hkey()),
        BinOp::Ne => Value::Bool(compare(a, b) != Ordering::Equal),
        BinOp::Lt => Value::Bool(compare(a, b) == Ordering::Less),
        BinOp::Le => Value::Bool(compare(a, b) != Ordering::Greater),
        BinOp::Gt => Value::Bool(compare(a, b) == Ordering::Greater),
        BinOp::Ge => Value::Bool(compare(a, b) != Ordering::Less),
        BinOp::And => Value::Bool(a.truthy() && b.truthy()),
        BinOp::Or => Value::Bool(a.truthy() || b.truthy()),
        BinOp::Add | BinOp::Sub => {
            if a.is_null() && b.is_null() {
                return Ok(Value::Null);
            }
            match (a, b, op) {
                (Value::Date(d), other, _) if !matches!(other, Value::Date(_)) => {
                    let days = num(other)?;
                    let delta = (days * DAY_MS as f64) as i64;
                    Value::Date(if op == BinOp::Add { d + delta } else { d - delta })
                }
                (Value::Date(x), Value::Date(y), BinOp::Sub) => Value::Number((x - y) as f64 / DAY_MS as f64),
                _ => {
                    let (x, y) = (num(a)?, num(b)?);
                    Value::Number(if op == BinOp::Add { x + y } else { x - y })
                }
            }
        }
        BinOp::Mul => {
            if a.is_null() || b.is_null() {
                return Ok(Value::Null);
            }
            Value::Number(num(a)? * num(b)?)
        }
        BinOp::Div => {
            if a.is_null() {
                return Ok(Value::Null);
            }
            let d = num(b)?;
            if d == 0.0 {
                // DAX yields infinity; a blank renders far better in visuals.
                Value::Null
            } else {
                Value::Number(num(a)? / d)
            }
        }
        BinOp::Pow => Value::Number(num(a)?.powf(num(b)?)),
    })
}

// -- dates ----------------------------------------------------------------------------

const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Unit {
    fn parse(s: &str) -> R<Unit> {
        Ok(match s.to_uppercase().as_str() {
            "DAY" => Unit::Day,
            "WEEK" => Unit::Week,
            "MONTH" => Unit::Month,
            "QUARTER" => Unit::Quarter,
            "YEAR" => Unit::Year,
            other => return Err(format!("unknown interval {other:?} (use DAY, MONTH, QUARTER or YEAR)")),
        })
    }
}

fn to_date(ms: i64) -> NaiveDate {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.date_naive())
        .unwrap_or_default()
}

fn from_date(d: NaiveDate) -> i64 {
    d.and_hms_opt(0, 0, 0)
        .map(|t| t.and_utc().timestamp_millis())
        .unwrap_or(0)
}

fn shift(d: NaiveDate, n: i32, unit: Unit) -> Option<NaiveDate> {
    let months = |m: i32| {
        if m >= 0 {
            d.checked_add_months(chrono::Months::new(m as u32))
        } else {
            d.checked_sub_months(chrono::Months::new((-m) as u32))
        }
    };
    match unit {
        Unit::Day => d.checked_add_signed(chrono::Duration::days(n as i64)),
        Unit::Week => d.checked_add_signed(chrono::Duration::days(7 * n as i64)),
        Unit::Month => months(n),
        Unit::Quarter => months(3 * n),
        Unit::Year => months(12 * n),
    }
}

fn period_start(d: NaiveDate, unit: Unit) -> NaiveDate {
    match unit {
        Unit::Day | Unit::Week => d,
        Unit::Month => d.with_day(1).unwrap_or(d),
        Unit::Quarter => NaiveDate::from_ymd_opt(d.year(), (d.month0() / 3) * 3 + 1, 1).unwrap_or(d),
        Unit::Year => NaiveDate::from_ymd_opt(d.year(), 1, 1).unwrap_or(d),
    }
}

fn period_end(d: NaiveDate, unit: Unit) -> NaiveDate {
    match unit {
        Unit::Day | Unit::Week => d,
        Unit::Month | Unit::Quarter | Unit::Year => {
            let months = match unit {
                Unit::Month => 1,
                Unit::Quarter => 3,
                _ => 12,
            };
            period_start(d, unit)
                .checked_add_months(chrono::Months::new(months))
                .and_then(|x| x.pred_opt())
                .unwrap_or(d)
        }
    }
}

// -- public entry points ---------------------------------------------------------------

/// Evaluate a free-standing DAX scalar expression (the DAX query view).
pub fn evaluate(ds: &Dataset, src: &str, filters: &[Filter]) -> R<Value> {
    let idx = ds.index();
    let ev = Eval::new(ds, &idx);
    let expr = ds.cache.parsed(src)?;
    let cfs = filters
        .iter()
        .filter_map(|f| ev.query_filter(f, Origin::Query))
        .collect();
    ev.scalar(&expr, &ev.ctx(cfs))
}

/// Evaluate a calculated column for every row of `table`.
pub fn calculated_column(ds: &Dataset, table: usize, src: &str) -> R<Vec<Value>> {
    let idx = ds.index();
    let ev = Eval::new(ds, &idx);
    let expr = crate::dax::parse(src)?;
    (0..ds.tables[table].rows.len() as u32)
        .map(|r| ev.scalar(&expr, &ev.row_ctx(table, r)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::demo_dataset;

    fn eval(src: &str) -> Value {
        evaluate(&demo_dataset(), src, &[]).unwrap_or_else(|e| panic!("{src}: {e}"))
    }

    #[test]
    fn scalars_and_operators() {
        assert_eq!(eval("1 + 2 * 3"), Value::Number(7.0));
        assert_eq!(eval("2 ^ 3 ^ 2"), Value::Number(512.0));
        assert_eq!(eval("\"a\" & 1"), Value::Text("a1".into()));
        assert_eq!(eval("IF(3 > 2, \"y\", \"n\")"), Value::Text("y".into()));
        assert_eq!(eval("SWITCH(TRUE(), 1 > 2, \"a\", 2 > 1, \"b\", \"c\")"), Value::Text("b".into()));
        assert_eq!(eval("DIVIDE(1, 0, -1)"), Value::Number(-1.0));
        assert_eq!(eval("VAR x = 4 RETURN x * x"), Value::Number(16.0));
        assert_eq!(eval("2 IN {1, 2, 3}"), Value::Bool(true));
        assert_eq!(eval("YEAR(DATE(2024, 3, 7))"), Value::Number(2024.0));
        assert_eq!(eval("LEFT(\"Contoso\", 3)"), Value::Text("Con".into()));
    }

    #[test]
    fn aggregations_match_the_classic_engine() {
        let ds = demo_dataset();
        let classic: f64 = ds.table("Sales").unwrap().rows.iter().filter_map(|r| r[5].as_f64()).sum();
        let dax = eval("SUM(Sales[Total Sales])").as_f64().unwrap();
        assert!((classic - dax).abs() < 1e-6);
        let via_measure = eval("[Total Sales]").as_f64().unwrap();
        assert!((classic - via_measure).abs() < 1e-6);
        let sumx = eval("SUMX(Sales, Sales[Total Sales])").as_f64().unwrap();
        assert!((classic - sumx).abs() < 1e-6);
        assert_eq!(eval("COUNTROWS(Product)"), Value::Number(12.0));
        assert_eq!(eval("DISTINCTCOUNT(Territory[Continent])"), Value::Number(4.0));
    }

    #[test]
    fn calculate_overrides_and_propagates_filters() {
        let ds = demo_dataset();
        let europe = evaluate(&ds, "CALCULATE([Total Sales], Territory[Continent] = \"Europe\")", &[]).unwrap();
        let filtered = evaluate(
            &ds,
            "[Total Sales]",
            &[Filter::Eq {
                field: crate::dataset::FieldRef::new("Territory", "Continent"),
                value: Value::Text("Europe".into()),
            }],
        )
        .unwrap();
        assert!((europe.as_f64().unwrap() - filtered.as_f64().unwrap()).abs() < 1e-6);
        // ALL removes the page filter again.
        let all = evaluate(
            &ds,
            "CALCULATE([Total Sales], ALL(Territory))",
            &[Filter::Eq {
                field: crate::dataset::FieldRef::new("Territory", "Continent"),
                value: Value::Text("Europe".into()),
            }],
        )
        .unwrap();
        assert!((all.as_f64().unwrap() - eval("[Total Sales]").as_f64().unwrap()).abs() < 1e-6);
        // Iterator + context transition: sum over continents equals the total.
        let by_continent = eval("SUMX(VALUES(Territory[Continent]), [Total Sales])").as_f64().unwrap();
        assert!((by_continent - eval("[Total Sales]").as_f64().unwrap()).abs() < 1e-3);
        // FILTER over a dimension.
        let big = eval("COUNTROWS(FILTER(Product, Product[List Price] > 1000))");
        assert_eq!(big, Value::Number(5.0));
    }

    #[test]
    fn time_intelligence() {
        let ds = demo_dataset();
        let in_year = |src: &str, y: f64| {
            evaluate(
                &ds,
                src,
                &[Filter::Eq {
                    field: crate::dataset::FieldRef::new("Calendar", "Year"),
                    value: Value::Number(y),
                }],
            )
            .unwrap()
            .as_f64()
            .unwrap_or(0.0)
        };
        let y2023 = in_year("[Total Sales]", 2023.0);
        let py = in_year("[Sales PY]", 2024.0);
        assert!((y2023 - py).abs() < 1e-3, "{y2023} vs {py}");
        let ytd = in_year("[Sales YTD]", 2024.0);
        assert!((ytd - in_year("[Total Sales]", 2024.0)).abs() < 1e-3);
        let yoy = in_year("[Sales YoY %]", 2024.0);
        assert!(yoy > 0.05 && yoy < 0.3, "{yoy}");
        let prev = in_year("CALCULATE([Total Sales], PREVIOUSYEAR('Calendar'[Date]))", 2024.0);
        assert!((prev - y2023).abs() < 1e-3);
    }

    #[test]
    fn errors_are_reported() {
        let ds = demo_dataset();
        assert!(evaluate(&ds, "SUM(Nope[x])", &[]).is_err());
        assert!(evaluate(&ds, "Sales[Total Sales]", &[]).is_err());
        assert!(evaluate(&ds, "NOSUCH(1)", &[]).is_err());
    }
}
