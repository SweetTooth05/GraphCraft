//! DAX: lexer and Pratt parser.
//!
//! Supports the DAX surface Power BI authors actually write in measures and
//! calculated columns: `'Table'[Column]` / `Table[Column]` / `[Measure]`
//! references, numbers, strings, `TRUE`/`FALSE`, the full operator table
//! (`^`, unary `-`, `* /`, `+ -`, `&`, comparisons, `IN { … }`, `NOT`, `&&`,
//! `||`), `VAR … RETURN`, and function calls. `//`, `--` and `/* */`
//! comments are skipped. Evaluation lives in `dax_eval`.

use crate::dataset::FieldRef;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    /// `Table[Column]` (table may be quoted).
    Col { table: String, column: String },
    /// `[Name]`: a measure, or a column of the current row context.
    Bracket(String),
    /// Bare identifier: a table reference or a `VAR` name.
    Name(String),
    Call { name: String, args: Vec<Expr> },
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin { op: BinOp, l: Box<Expr>, r: Box<Expr> },
    In { e: Box<Expr>, list: Vec<Expr> },
    Var { bindings: Vec<(String, Expr)>, body: Box<Expr> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    StrictEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl Expr {
    /// Every `Table[Column]` reference, for dependency analysis.
    pub fn columns(&self, out: &mut Vec<FieldRef>) {
        match self {
            Expr::Col { table, column } => {
                let f = FieldRef::new(table, column);
                if !out.contains(&f) {
                    out.push(f);
                }
            }
            Expr::Call { args, .. } => args.iter().for_each(|a| a.columns(out)),
            Expr::Neg(e) | Expr::Not(e) => e.columns(out),
            Expr::Bin { l, r, .. } => {
                l.columns(out);
                r.columns(out);
            }
            Expr::In { e, list } => {
                e.columns(out);
                list.iter().for_each(|a| a.columns(out));
            }
            Expr::Var { bindings, body } => {
                bindings.iter().for_each(|(_, e)| e.columns(out));
                body.columns(out);
            }
            _ => {}
        }
    }

    /// Bracket references (`[Measure]`), for dependency display.
    pub fn brackets(&self, out: &mut Vec<String>) {
        match self {
            Expr::Bracket(n) => {
                if !out.contains(n) {
                    out.push(n.clone())
                }
            }
            Expr::Call { args, .. } => args.iter().for_each(|a| a.brackets(out)),
            Expr::Neg(e) | Expr::Not(e) => e.brackets(out),
            Expr::Bin { l, r, .. } => {
                l.brackets(out);
                r.brackets(out);
            }
            Expr::In { e, list } => {
                e.brackets(out);
                list.iter().for_each(|a| a.brackets(out));
            }
            Expr::Var { bindings, body } => {
                bindings.iter().for_each(|(_, e)| e.brackets(out));
                body.brackets(out);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Quoted(String),
    Bracket(String),
    Op(&'static str),
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // Comments.
        if (c == '/' && chars.get(i + 1) == Some(&'/')) || (c == '-' && chars.get(i + 1) == Some(&'-')) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let s: String = chars[start..i].iter().collect();
            out.push(Tok::Num(s.parse().map_err(|_| format!("bad number {s:?}"))?));
            continue;
        }
        if c == '"' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return Err("unterminated string".into()),
                    Some('"') if chars.get(i + 1) == Some(&'"') => {
                        s.push('"');
                        i += 2;
                    }
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some(ch) => {
                        s.push(*ch);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Str(s));
            continue;
        }
        if c == '\'' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return Err("unterminated table name".into()),
                    Some('\'') if chars.get(i + 1) == Some(&'\'') => {
                        s.push('\'');
                        i += 2;
                    }
                    Some('\'') => {
                        i += 1;
                        break;
                    }
                    Some(ch) => {
                        s.push(*ch);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Quoted(s));
            continue;
        }
        if c == '[' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return Err("unterminated [reference]".into()),
                    Some(']') if chars.get(i + 1) == Some(&']') => {
                        s.push(']');
                        i += 2;
                    }
                    Some(']') => {
                        i += 1;
                        break;
                    }
                    Some(ch) => {
                        s.push(*ch);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Bracket(s));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '.') {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        let op2 = match two.as_str() {
            "<=" => Some("<="),
            ">=" => Some(">="),
            "<>" => Some("<>"),
            "==" => Some("=="),
            "&&" => Some("&&"),
            "||" => Some("||"),
            _ => None,
        };
        if let Some(op) = op2 {
            out.push(Tok::Op(op));
            i += 2;
            continue;
        }
        let op = match c {
            '+' => "+",
            '-' => "-",
            '*' => "*",
            '/' => "/",
            '^' => "^",
            '&' => "&",
            '=' => "=",
            '<' => "<",
            '>' => ">",
            '(' => "(",
            ')' => ")",
            ',' => ",",
            '{' => "{",
            '}' => "}",
            ';' => ",",
            other => return Err(format!("unexpected character {other:?}")),
        };
        out.push(Tok::Op(op));
        i += 1;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

pub fn parse(src: &str) -> Result<Expr, String> {
    let src = src.trim();
    // Accept "Name = expression" the way Power BI's formula bar shows it.
    let body = strip_definition(src);
    let mut p = Parser {
        toks: lex(body)?,
        pos: 0,
    };
    if p.toks.is_empty() {
        return Err("empty expression".into());
    }
    let e = p.expr(0)?;
    if p.pos < p.toks.len() {
        return Err(format!("unexpected {:?} after the expression", p.toks[p.pos]));
    }
    Ok(e)
}

/// `Total Sales = SUM(...)` -> `SUM(...)`. Only strips when the left side is
/// a plain name (no operators), so `a = b` comparisons survive.
fn strip_definition(src: &str) -> &str {
    if let Some(eq) = src.find('=') {
        let (lhs, rhs) = src.split_at(eq);
        let rhs = &rhs[1..];
        let lhs = lhs.trim();
        let bad = |c: char| "()[]'\"<>!&|+-*/,{}".contains(c);
        if !lhs.is_empty()
            && !lhs.contains(bad)
            && !rhs.starts_with('=')
            && !lhs.eq_ignore_ascii_case("var")
            && !lhs.to_uppercase().contains("VAR ")
            && !lhs.to_uppercase().contains("RETURN")
        {
            return rhs.trim();
        }
    }
    src
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(o)) if *o == op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_op(&mut self, op: &str) -> Result<(), String> {
        if self.eat_op(op) {
            Ok(())
        } else {
            Err(format!("expected '{op}', found {:?}", self.peek()))
        }
    }

    fn peek_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s.eq_ignore_ascii_case(kw))
    }

    fn infix(&self) -> Option<(BinOp, u8)> {
        match self.peek()? {
            Tok::Op("||") => Some((BinOp::Or, 1)),
            Tok::Op("&&") => Some((BinOp::And, 2)),
            Tok::Op("=") => Some((BinOp::Eq, 4)),
            Tok::Op("==") => Some((BinOp::StrictEq, 4)),
            Tok::Op("<>") => Some((BinOp::Ne, 4)),
            Tok::Op("<") => Some((BinOp::Lt, 4)),
            Tok::Op("<=") => Some((BinOp::Le, 4)),
            Tok::Op(">") => Some((BinOp::Gt, 4)),
            Tok::Op(">=") => Some((BinOp::Ge, 4)),
            Tok::Op("&") => Some((BinOp::Concat, 5)),
            Tok::Op("+") => Some((BinOp::Add, 6)),
            Tok::Op("-") => Some((BinOp::Sub, 6)),
            Tok::Op("*") => Some((BinOp::Mul, 7)),
            Tok::Op("/") => Some((BinOp::Div, 7)),
            Tok::Op("^") => Some((BinOp::Pow, 9)),
            _ => None,
        }
    }

    fn expr(&mut self, min_bp: u8) -> Result<Expr, String> {
        let mut lhs = self.prefix()?;
        loop {
            if self.peek_kw("IN") && min_bp <= 4 {
                self.pos += 1;
                self.expect_op("{")?;
                let mut list = Vec::new();
                if !self.eat_op("}") {
                    loop {
                        list.push(self.expr(0)?);
                        if self.eat_op("}") {
                            break;
                        }
                        self.expect_op(",")?;
                    }
                }
                lhs = Expr::In {
                    e: Box::new(lhs),
                    list,
                };
                continue;
            }
            let Some((op, bp)) = self.infix() else { break };
            if bp < min_bp {
                break;
            }
            self.pos += 1;
            // `^` is right associative; everything else is left associative.
            let next_bp = if op == BinOp::Pow { bp } else { bp + 1 };
            let rhs = self.expr(next_bp)?;
            lhs = Expr::Bin {
                op,
                l: Box::new(lhs),
                r: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn prefix(&mut self) -> Result<Expr, String> {
        match self.next() {
            None => Err("unexpected end of expression".into()),
            Some(Tok::Num(n)) => Ok(Expr::Num(n)),
            Some(Tok::Str(s)) => Ok(Expr::Str(s)),
            Some(Tok::Bracket(b)) => Ok(Expr::Bracket(b)),
            Some(Tok::Quoted(t)) => {
                if let Some(Tok::Bracket(c)) = self.peek().cloned() {
                    self.pos += 1;
                    Ok(Expr::Col {
                        table: t,
                        column: c,
                    })
                } else {
                    Ok(Expr::Name(t))
                }
            }
            Some(Tok::Op("-")) => Ok(Expr::Neg(Box::new(self.expr(8)?))),
            Some(Tok::Op("+")) => self.expr(8),
            Some(Tok::Op("(")) => {
                let e = self.expr(0)?;
                self.expect_op(")")?;
                Ok(e)
            }
            Some(Tok::Op("{")) => {
                // Table constructor { a, b, c } -> a one column table.
                let mut args = Vec::new();
                if !self.eat_op("}") {
                    loop {
                        args.push(self.expr(0)?);
                        if self.eat_op("}") {
                            break;
                        }
                        self.expect_op(",")?;
                    }
                }
                Ok(Expr::Call {
                    name: "{}".into(),
                    args,
                })
            }
            Some(Tok::Ident(id)) => {
                let upper = id.to_uppercase();
                if upper == "VAR" {
                    return self.var_block(id);
                }
                if upper == "NOT" && !matches!(self.peek(), Some(Tok::Op("("))) {
                    return Ok(Expr::Not(Box::new(self.expr(3)?)));
                }
                if let Some(Tok::Bracket(c)) = self.peek().cloned() {
                    self.pos += 1;
                    return Ok(Expr::Col {
                        table: id,
                        column: c,
                    });
                }
                if self.eat_op("(") {
                    let mut args = Vec::new();
                    if !self.eat_op(")") {
                        loop {
                            args.push(self.expr(0)?);
                            if self.eat_op(")") {
                                break;
                            }
                            self.expect_op(",")?;
                        }
                    }
                    return Ok(match upper.as_str() {
                        "TRUE" if args.is_empty() => Expr::Bool(true),
                        "FALSE" if args.is_empty() => Expr::Bool(false),
                        "NOT" if args.len() == 1 => Expr::Not(Box::new(args.remove(0))),
                        _ => Expr::Call { name: upper, args },
                    });
                }
                Ok(match upper.as_str() {
                    "TRUE" => Expr::Bool(true),
                    "FALSE" => Expr::Bool(false),
                    // Interval keywords used by DATEADD / DATEDIFF.
                    "DAY" | "MONTH" | "QUARTER" | "YEAR" | "WEEK" | "HOUR" | "MINUTE" | "SECOND"
                    | "ASC" | "DESC" => Expr::Str(upper),
                    _ => Expr::Name(id),
                })
            }
            Some(t) => Err(format!("unexpected {t:?}")),
        }
    }

    fn var_block(&mut self, _kw: String) -> Result<Expr, String> {
        let mut bindings = Vec::new();
        loop {
            let name = match self.next() {
                Some(Tok::Ident(n)) => n,
                other => return Err(format!("expected a variable name after VAR, found {other:?}")),
            };
            self.expect_op("=")?;
            let value = self.expr(0)?;
            bindings.push((name, value));
            if self.peek_kw("VAR") {
                self.pos += 1;
                continue;
            }
            if self.peek_kw("RETURN") {
                self.pos += 1;
                break;
            }
            return Err("expected VAR or RETURN".into());
        }
        let body = self.expr(0)?;
        Ok(Expr::Var {
            bindings,
            body: Box::new(body),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_references_and_precedence() {
        let e = parse("SUM('Sales'[Total Sales]) - SUM(Sales[Total Cost]) * 2").unwrap();
        match e {
            Expr::Bin { op: BinOp::Sub, r, .. } => {
                assert!(matches!(*r, Expr::Bin { op: BinOp::Mul, .. }))
            }
            other => panic!("{other:?}"),
        }
        let e = parse("Margin = [Total Sales] - [Total Cost]").unwrap();
        assert!(matches!(e, Expr::Bin { op: BinOp::Sub, .. }));
    }

    #[test]
    fn parses_var_return_in_and_comments() {
        let e = parse(
            "VAR a = 1 // first\nVAR b = 2 /* second */\nRETURN IF(a IN {1, 2} && NOT b = 3, a + b, BLANK())",
        )
        .unwrap();
        assert!(matches!(e, Expr::Var { .. }));
        let mut cols = vec![];
        parse("CALCULATE([X], Product[Category] = \"Hardware\", 'Calendar'[Year] >= 2024)")
            .unwrap()
            .columns(&mut cols);
        assert_eq!(cols.len(), 2);
    }

    #[test]
    fn reports_errors() {
        assert!(parse("SUM(").is_err());
        assert!(parse("1 +").is_err());
        assert!(parse("\"open").is_err());
    }
}
