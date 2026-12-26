//! Canonical formatter for `.sl` files.
//!
//! Parses with `slang_syntax` and re-emits in one style: 4-space indent,
//! `;`-terminated statements, spaces around operators, `//` comments kept
//! on their own line or trailed on the statement they share a line with.
//! Formatting is idempotent: `format(format(x)) == format(x)`.
//!
//! The result is parsed again and compared with the source: if the program
//! is not the same one, or a comment is gone, `format` returns an error and
//! the file is left as it was.

use slang_syntax::{
    lex_with_comments, lifetime_prefix, parse, Block, Else, EnumDecl, Expr, ExprKind, File, FnDecl,
    ImplDecl, Item, SelectCase, Stmt, StructDecl, SwitchBody, SwitchCase, Type, TypeKind,
};

#[derive(Debug, Clone)]
pub struct FormatOptions {
    pub indent_width: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self { indent_width: 4 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    pub message: String,
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for FormatError {}

struct Printer<'a> {
    /// The source: literals are copied from it as written.
    src: &'a str,
    out: String,
    indent: usize,
    opt: FormatOptions,
    comments: Vec<slang_syntax::Comment>,
    cursor: usize,
}

impl Printer<'_> {
    fn pad(&mut self) {
        for _ in 0..self.indent * self.opt.indent_width {
            self.out.push(' ');
        }
    }

    fn drain_leading(&mut self, line: u32) {
        while self.cursor < self.comments.len() && self.comments[self.cursor].line < line {
            let c = self.comments[self.cursor].clone();
            self.cursor += 1;
            self.pad();
            self.out.push_str(c.text.trim());
            self.out.push('\n');
        }
    }

    fn drain_trailing(&mut self, line: u32) {
        while self.cursor < self.comments.len() && self.comments[self.cursor].line == line {
            let c = self.comments[self.cursor].clone();
            self.cursor += 1;
            self.out.push(' ');
            self.out.push_str(c.text.trim());
        }
    }
}

/// Format `.sl` source into canonical style.
pub fn format(src: &str) -> Result<String, FormatError> {
    format_with(&FormatOptions::default(), src)
}

pub fn format_with(opt: &FormatOptions, src: &str) -> Result<String, FormatError> {
    let (toks, comments) = lex_with_comments(src).map_err(|e| FormatError {
        message: e.to_string(),
    })?;
    let (file, errors) = parse(toks);
    if let Some(first) = errors.first() {
        return Err(FormatError {
            message: first.to_string(),
        });
    }
    let written = comments.len();
    let mut p = Printer {
        src,
        out: String::new(),
        indent: 0,
        opt: opt.clone(),
        comments,
        cursor: 0,
    };
    fmt_file(&mut p, &file);
    // Any leftover comments (trailing file comments) flush at column 0.
    while p.cursor < p.comments.len() {
        let c = p.comments[p.cursor].clone();
        p.cursor += 1;
        p.out.push_str(c.text.trim());
        p.out.push('\n');
    }
    if !same_program(&file, written, &p.out) {
        return Err(FormatError {
            message: "not formatted: the result would not be the same program".into(),
        });
    }
    Ok(p.out)
}

/// `out` parses to `file`, places aside, and has all `comments` of them.
fn same_program(file: &File, comments: usize, out: &str) -> bool {
    let Ok((toks, kept)) = lex_with_comments(out) else {
        return false;
    };
    let (again, errors) = parse(toks);
    errors.is_empty() && kept.len() == comments && shape(file) == shape(&again)
}

/// The tree as text, without its spans.
fn shape(file: &File) -> String {
    let all = format!("{:?}", in_order(file));
    let mut parts = all.split("Span { offset: ");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.push_str(part.split_once('}').map_or(part, |(_, rest)| rest));
    }
    out
}

/// A top-level item or statement. The parser keeps the two apart, but a
/// `let` runs where it stands among the statements.
#[derive(Debug)]
enum Top<'a> {
    Item(&'a Item),
    Stmt(&'a Stmt),
}

/// Everything at the top level, in source order.
fn in_order(f: &File) -> Vec<Top<'_>> {
    let mut all: Vec<(usize, Top)> = Vec::new();
    all.extend(f.items.iter().map(|i| (item_span(i).offset, Top::Item(i))));
    all.extend(f.body.iter().map(|s| (stmt_span(s).offset, Top::Stmt(s))));
    all.sort_by_key(|(at, _)| *at);
    all.into_iter().map(|(_, t)| t).collect()
}

fn fmt_file(p: &mut Printer, f: &File) {
    let mut after_decl = false;
    for top in in_order(f) {
        let line = match &top {
            Top::Item(i) => item_span(i).line,
            Top::Stmt(s) => stmt_line(s),
        };
        if after_decl && matches!(top, Top::Stmt(_)) {
            p.out.push('\n');
        }
        after_decl = matches!(&top, Top::Item(i) if !matches!(i, Item::Let { .. }));
        p.drain_leading(line);
        match top {
            Top::Item(i) => fmt_item(p, i),
            Top::Stmt(s) => fmt_stmt(p, s),
        }
        p.drain_trailing(line);
        p.out.push('\n');
    }
    // Blank line between consecutive top-level statements is normalized
    // away; one item per line keeps diffs minimal for agents.
}

fn item_span(item: &Item) -> Span {
    match item {
        Item::Import { span, .. }
        | Item::Link { span, .. }
        | Item::Include { span, .. }
        | Item::Let { span, .. } => *span,
        Item::Fn(f) => f.span,
        Item::Struct(s) => s.span,
        Item::Impl(i) => i.span,
        Item::Enum(e) => e.span,
    }
}

fn fmt_item(p: &mut Printer, item: &Item) {
    match item {
        Item::Import { path, alias, .. } => {
            p.out.push_str(&format!("import \"{path}\""));
            if let Some(a) = alias {
                p.out.push_str(&format!(" as {a}"));
            }
            p.out.push(';');
        }
        Item::Link { lib, .. } => {
            p.out.push_str(&format!("link \"{lib}\";"));
        }
        Item::Include { header, .. } => {
            p.out.push_str(&format!("include \"{header}\";"));
        }
        Item::Let {
            pub_,
            name,
            ty,
            init,
            ..
        } => {
            if *pub_ {
                p.out.push_str("pub ");
            }
            p.out.push_str("let ");
            p.out.push_str(name);
            if let Some(t) = ty {
                p.out.push_str(": ");
                fmt_type(p, t);
            }
            p.out.push_str(" = ");
            fmt_expr(p, init, 0);
            p.out.push(';');
        }
        Item::Fn(f) => fmt_fn(p, f),
        Item::Struct(s) => fmt_struct(p, s),
        Item::Impl(i) => fmt_impl(p, i),
        Item::Enum(e) => fmt_enum(p, e),
    }
}

fn fmt_fn(p: &mut Printer, f: &FnDecl) {
    if f.pub_ {
        p.out.push_str("pub ");
    }
    if f.blocking {
        p.out.push_str("blocking ");
    }
    if f.extern_ {
        p.out.push_str("extern ");
    }
    p.out.push_str("fn ");
    p.out.push_str(&f.name);
    if !f.tparams.is_empty() {
        p.out.push_str(&format!("[{}]", f.tparams.join(", ")));
    }
    fmt_lifetimes(p, &f.lifetimes);
    p.out.push('(');
    for (i, param) in f.params.iter().enumerate() {
        if i > 0 {
            p.out.push_str(", ");
        }
        p.out.push_str(&param.name);
        p.out.push_str(": ");
        fmt_type(p, &param.ty);
    }
    p.out.push(')');
    if let Some(ret) = &f.ret {
        p.out.push_str(" -> ");
        fmt_type(p, ret);
    }
    if f.extern_ && f.body.is_none() {
        p.out.push(';');
        return;
    }
    p.out.push(' ');
    if let Some(body) = &f.body {
        fmt_block(p, body);
    } else {
        p.out.push_str("{}");
    }
}

fn fmt_struct(p: &mut Printer, s: &StructDecl) {
    if s.pub_ {
        p.out.push_str("pub ");
    }
    if s.gc {
        p.out.push_str("gc ");
    }
    if s.extern_ {
        p.out.push_str("extern ");
    }
    p.out.push_str("struct ");
    p.out.push_str(&s.name);
    if !s.tparams.is_empty() {
        p.out.push_str(&format!("[{}]", s.tparams.join(", ")));
    }
    fmt_lifetimes(p, &s.lifetimes);
    fmt_tag(p, &s.tag);
    p.out.push_str(" { ");
    for (i, f) in s.fields.iter().enumerate() {
        if i > 0 {
            p.out.push_str(", ");
        }
        p.out.push_str(&f.name);
        p.out.push_str(": ");
        fmt_type(p, &f.ty);
        fmt_tag(p, &f.tag);
    }
    p.out.push_str(" }");
}

fn fmt_lifetimes(p: &mut Printer, lts: &[String]) {
    if !lts.is_empty() {
        p.out.push_str(&format!("<'{}>", lts.join(", '")));
    }
}

fn fmt_tag(p: &mut Printer, tag: &Option<String>) {
    if let Some(t) = tag {
        p.out.push_str(&format!(" `{t}`"));
    }
}

fn fmt_impl(p: &mut Printer, i: &ImplDecl) {
    p.out.push_str("impl ");
    p.out.push_str(&i.type_name);
    if !i.tparams.is_empty() {
        p.out.push_str(&format!("[{}]", i.tparams.join(", ")));
    }
    p.out.push_str(" {\n");
    p.indent += 1;
    for m in &i.methods {
        p.pad();
        fmt_fn(p, m);
        p.out.push('\n');
    }
    p.indent -= 1;
    p.pad();
    p.out.push('}');
}

fn fmt_enum(p: &mut Printer, e: &EnumDecl) {
    if e.pub_ {
        p.out.push_str("pub ");
    }
    p.out.push_str("enum ");
    p.out.push_str(&e.name);
    p.out.push_str(" { ");
    for (i, v) in e.variants.iter().enumerate() {
        if i > 0 {
            p.out.push_str(", ");
        }
        p.out.push_str(&v.name);
        if !v.payload.is_empty() {
            p.out.push('(');
            for (i, t) in v.payload.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                fmt_type(p, t);
            }
            p.out.push(')');
        }
        if let Some(n) = v.value {
            // Only print explicit values; the parser resolves default
            // ordinals too, so re-derive: explicit iff it breaks the run.
            let expected = if i == 0 { 0 } else { i as i64 };
            if n != expected {
                p.out.push_str(&format!(" = {n}"));
            }
        }
    }
    p.out.push_str(" }");
}

fn fmt_block(p: &mut Printer, b: &Block) {
    p.out.push_str("{\n");
    p.indent += 1;
    for s in &b.stmts {
        let line = stmt_line(s);
        p.drain_leading(line);
        p.pad();
        fmt_stmt_inline(p, s);
        p.drain_trailing(line);
        p.out.push('\n');
    }
    p.indent -= 1;
    p.pad();
    p.out.push('}');
}

fn stmt_line(s: &Stmt) -> u32 {
    stmt_span(s).line
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Let { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::If { span, .. }
        | Stmt::While { span, .. }
        | Stmt::ForRange { span, .. }
        | Stmt::ForIn { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::Expr { span, .. }
        | Stmt::Guard { span, .. }
        | Stmt::GuardLet { span, .. }
        | Stmt::Spawn { span, .. }
        | Stmt::Defer { span, .. }
        | Stmt::IfLet { span, .. }
        | Stmt::Select { span, .. }
        | Stmt::Switch { span, .. }
        | Stmt::Unsafe { span, .. } => *span,
    }
}

/// ` |e|` or ` let e = err_of(x)`, whichever the source wrote.
fn fmt_else_binding(p: &mut Printer, name: Option<&str>, expr: Option<&Expr>) {
    match (name, expr) {
        (Some(e), Some(ee)) => {
            p.out.push_str(&format!(" let {e} = "));
            fmt_expr(p, ee, 0);
        }
        (Some(e), None) => p.out.push_str(&format!(" |{e}|")),
        (None, _) => {}
    }
}

fn fmt_stmt(p: &mut Printer, s: &Stmt) {
    p.pad();
    fmt_stmt_inline(p, s);
}

fn fmt_stmt_inline(p: &mut Printer, s: &Stmt) {
    match s {
        Stmt::Let { name, ty, init, .. } => {
            p.out.push_str("let ");
            p.out.push_str(name);
            if let Some(t) = ty {
                p.out.push_str(": ");
                fmt_type(p, t);
            }
            p.out.push_str(" = ");
            fmt_expr(p, init, 0);
            p.out.push(';');
        }
        Stmt::Assign {
            target, op, value, ..
        } => {
            fmt_expr(p, target, 0);
            p.out.push_str(&format!(" {op} "));
            fmt_expr(p, value, 0);
            p.out.push(';');
        }
        Stmt::If {
            cond, then, else_, ..
        } => {
            p.out.push_str("if ");
            fmt_expr(p, cond, 0);
            p.out.push(' ');
            fmt_block(p, then);
            match else_ {
                Some(Else::Block(b)) => {
                    p.out.push_str(" else ");
                    fmt_block(p, b);
                }
                Some(Else::If(nested)) => {
                    p.out.push_str(" else ");
                    fmt_stmt_inline(p, nested);
                }
                None => {}
            }
        }
        Stmt::While { cond, body, .. } => {
            p.out.push_str("while ");
            fmt_expr(p, cond, 0);
            p.out.push(' ');
            fmt_block(p, body);
        }
        Stmt::ForRange {
            name,
            start,
            end,
            inclusive,
            body,
            ..
        } => {
            p.out.push_str(&format!("for {name} in "));
            fmt_expr(p, start, 0);
            p.out.push_str(if *inclusive { "..=" } else { ".." });
            fmt_expr(p, end, 0);
            p.out.push(' ');
            fmt_block(p, body);
        }
        Stmt::ForIn {
            name,
            name2,
            iter,
            body,
            ..
        } => {
            p.out.push_str(&format!("for {name}"));
            if let Some(n2) = name2 {
                p.out.push_str(&format!(", {n2}"));
            }
            p.out.push_str(" in ");
            fmt_expr(p, iter, 0);
            p.out.push(' ');
            fmt_block(p, body);
        }
        Stmt::Return { value, .. } => {
            p.out.push_str("return");
            if let Some(v) = value {
                p.out.push(' ');
                fmt_expr(p, v, 0);
            }
            p.out.push(';');
        }
        Stmt::Break { .. } => p.out.push_str("break;"),
        Stmt::Continue { .. } => p.out.push_str("continue;"),
        Stmt::Expr { expr, semi, .. } => {
            fmt_expr(p, expr, 0);
            if *semi {
                p.out.push(';');
            }
        }
        Stmt::Guard { cond, body, .. } => {
            p.out.push_str("guard ");
            fmt_expr(p, cond, 0);
            p.out.push_str(" else ");
            fmt_block(p, body);
        }
        Stmt::GuardLet {
            name,
            expr,
            err_name,
            err_expr,
            body,
            ..
        } => {
            p.out.push_str(&format!("guard let {name} = "));
            fmt_expr(p, expr, 0);
            p.out.push_str(" else");
            fmt_else_binding(p, err_name.as_deref(), err_expr.as_ref());
            p.out.push(' ');
            fmt_block(p, body);
        }
        Stmt::Defer { call, .. } => {
            p.out.push_str("defer ");
            fmt_expr(p, call, 0);
            p.out.push(';');
        }
        Stmt::Spawn { call, .. } => {
            p.out.push_str("spawn ");
            fmt_expr(p, call, 0);
            p.out.push(';');
        }
        Stmt::IfLet {
            name,
            expr,
            then,
            err_name,
            err_expr,
            else_,
            ..
        } => {
            p.out.push_str(&format!("if let {name} = "));
            fmt_expr(p, expr, 0);
            p.out.push(' ');
            fmt_block(p, then);
            if err_name.is_some() || else_.is_some() {
                p.out.push_str(" else");
                fmt_else_binding(p, err_name.as_deref(), err_expr.as_ref());
                p.out.push(' ');
                if let Some(b) = else_ {
                    fmt_block(p, b);
                }
            }
        }
        Stmt::Select { cases, default, .. } => {
            p.out.push_str("select {\n");
            p.indent += 1;
            for c in cases {
                fmt_select_case(p, c);
            }
            if let Some(d) = default {
                p.pad();
                p.out.push_str("default ");
                fmt_block(p, d);
                p.out.push('\n');
            }
            p.indent -= 1;
            p.pad();
            p.out.push('}');
        }
        Stmt::Switch {
            scrut,
            cases,
            default,
            ..
        } => {
            p.out.push_str("switch ");
            fmt_expr(p, scrut, 0);
            p.out.push_str(" {\n");
            p.indent += 1;
            for c in cases {
                fmt_switch_case_block(p, c);
            }
            if let Some(d) = default {
                p.pad();
                p.out.push_str("default ");
                fmt_block(p, d);
                p.out.push('\n');
            }
            p.indent -= 1;
            p.pad();
            p.out.push('}');
        }
        Stmt::Unsafe { body, .. } => {
            p.out.push_str("unsafe ");
            fmt_block(p, body);
        }
    }
}

fn fmt_select_case(p: &mut Printer, c: &SelectCase) {
    p.pad();
    if c.is_send {
        p.out.push_str("case ");
        if let Some(v) = &c.val {
            p.out.push_str("chan_send(");
            fmt_expr(p, &c.ch, 0);
            p.out.push_str(", ");
            fmt_expr(p, v, 0);
            p.out.push(')');
        } else {
            fmt_expr(p, &c.ch, 0);
        }
    } else {
        p.out.push_str("case let ");
        p.out.push_str(c.bind.as_deref().unwrap_or("_"));
        p.out.push_str(" = ");
        fmt_expr(p, &c.ch, 0);
    }
    if let Some(g) = &c.guard {
        p.out.push_str(" when ");
        fmt_expr(p, g, 0);
    }
    p.out.push(' ');
    fmt_block(p, &c.body);
    p.out.push('\n');
}

fn fmt_switch_case_block(p: &mut Printer, c: &SwitchCase) {
    p.pad();
    p.out.push_str("case ");
    for (i, v) in c.vals.iter().enumerate() {
        if i > 0 {
            p.out.push_str(", ");
        }
        fmt_expr(p, v, 0);
    }
    p.out.push(' ');
    match &c.body {
        SwitchBody::Block(b) => fmt_block(p, b),
        SwitchBody::Expr(e) => {
            p.out.push_str("{ ");
            fmt_expr(p, e, 0);
            p.out.push_str("; }");
        }
    }
    p.out.push('\n');
}

fn fmt_type(p: &mut Printer, t: &Type) {
    match &t.kind {
        TypeKind::Named(n) => p.out.push_str(n),
        TypeKind::Array(i) => {
            p.out.push('[');
            fmt_type(p, i);
            p.out.push(']');
        }
        TypeKind::Fixed(i, n) => {
            p.out.push('[');
            fmt_type(p, i);
            p.out.push_str(&format!("; {n}]"));
        }
        TypeKind::Map { key, val } => {
            p.out.push_str("map[");
            fmt_type(p, key);
            p.out.push(']');
            fmt_type(p, val);
        }
        TypeKind::Opt(i) => {
            p.out.push_str("opt[");
            fmt_type(p, i);
            p.out.push(']');
        }
        TypeKind::Result { ok, err } => {
            p.out.push_str("result[");
            fmt_type(p, ok);
            p.out.push_str(", ");
            fmt_type(p, err);
            p.out.push(']');
        }
        TypeKind::Chan(i) => {
            p.out.push_str("chan[");
            fmt_type(p, i);
            p.out.push(']');
        }
        TypeKind::Join(i) => {
            p.out.push_str("join[");
            fmt_type(p, i);
            p.out.push(']');
        }
        TypeKind::Ref(lt, i) => {
            p.out.push('&');
            p.out.push_str(&lifetime_prefix(lt));
            fmt_type(p, i);
        }
        TypeKind::RefMut(lt, i) => {
            p.out.push('&');
            p.out.push_str(&lifetime_prefix(lt));
            p.out.push_str("mut ");
            fmt_type(p, i);
        }
        TypeKind::Own(i) => {
            p.out.push_str("own ");
            fmt_type(p, i);
        }
        TypeKind::Gc(i) => {
            p.out.push_str("gc ");
            fmt_type(p, i);
        }
        TypeKind::Ptr(i) => {
            p.out.push('*');
            fmt_type(p, i);
        }
        TypeKind::PtrMut(i) => {
            p.out.push_str("*mut ");
            fmt_type(p, i);
        }
        TypeKind::Fn {
            extern_,
            params,
            ret,
        } => {
            if *extern_ {
                p.out.push_str("extern ");
            }
            p.out.push_str("fn(");
            for (i, q) in params.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                fmt_type(p, q);
            }
            p.out.push(')');
            if let Some(r) = ret {
                p.out.push_str(" -> ");
                fmt_type(p, r);
            }
        }
    }
}

/// Precedence levels mirroring `parse_*` (higher binds tighter).
fn precedence(op: &str) -> u8 {
    match op {
        "??" => 1,
        "||" => 2,
        "&&" => 3,
        "|" => 4,
        "^" => 5,
        "&" => 6,
        "==" | "!=" => 7,
        "<" | ">" | "<=" | ">=" => 8,
        "<<" | ">>" => 9,
        ".." | "..=" => 10,
        "+" | "-" => 11,
        "*" | "/" | "%" => 12,
        _ => 0,
    }
}

fn fmt_expr(p: &mut Printer, e: &Expr, parent_prec: u8) {
    match &e.kind {
        // As written: 3.0 stays a float, 0xff stays hex, escapes stay.
        ExprKind::Int { .. } | ExprKind::Float(_) | ExprKind::String(_) | ExprKind::Bytes(_) => {
            let end = e.span.offset + e.span.len;
            p.out
                .push_str(p.src.get(e.span.offset..end).unwrap_or_default());
        }
        ExprKind::Bool(b) => p.out.push_str(if *b { "true" } else { "false" }),
        ExprKind::Ident(n) => p.out.push_str(n),
        ExprKind::Binary { op, lhs, rhs } => {
            let prec = precedence(op);
            let need = prec < parent_prec;
            if need {
                p.out.push('(');
            }
            // `??` groups from the right, the others from the left
            let right = u8::from(op == "??");
            fmt_expr(p, lhs, prec + right);
            p.out.push_str(&format!(" {op} "));
            fmt_expr(p, rhs, prec + 1 - right);
            if need {
                p.out.push(')');
            }
        }
        ExprKind::Unary { op, operand } => {
            // A cast binds tighter, and a call, field or index tighter yet.
            let need = parent_prec > 13;
            if need {
                p.out.push('(');
            }
            p.out.push_str(op);
            if op == "&mut" {
                p.out.push(' ');
            }
            fmt_expr(p, operand, 13);
            if need {
                p.out.push(')');
            }
        }
        ExprKind::Call { name, callee, args } => {
            if let Some(n) = name {
                p.out.push_str(n);
            } else if let Some(c) = callee {
                fmt_expr(p, c, 14);
            }
            p.out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                fmt_expr(p, a, 0);
            }
            p.out.push(')');
        }
        ExprKind::Cast { operand, ty } => {
            let need = parent_prec > 13;
            if need {
                p.out.push('(');
            }
            let chained = matches!(operand.kind, ExprKind::Cast { .. });
            fmt_expr(p, operand, if chained { 13 } else { 14 });
            p.out.push_str(" as ");
            fmt_type(p, ty);
            if need {
                p.out.push(')');
            }
        }
        ExprKind::Index { base, index } => {
            fmt_expr(p, base, 14);
            p.out.push('[');
            fmt_expr(p, index, 0);
            p.out.push(']');
        }
        ExprKind::Slice {
            base,
            start,
            end,
            inclusive,
        } => {
            fmt_expr(p, base, 14);
            p.out.push('[');
            if let Some(s) = start {
                fmt_expr(p, s, 0);
            }
            p.out.push_str(if *inclusive { "..=" } else { ".." });
            if let Some(e) = end {
                fmt_expr(p, e, 0);
            }
            p.out.push(']');
        }
        ExprKind::List(items) => {
            p.out.push('[');
            for (i, e) in items.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                fmt_expr(p, e, 0);
            }
            p.out.push(']');
        }
        ExprKind::MapLit(pairs) => {
            p.out.push('{');
            for (i, (k, v)) in pairs.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                fmt_expr(p, k, 0);
                p.out.push_str(": ");
                fmt_expr(p, v, 0);
            }
            p.out.push('}');
        }
        ExprKind::Field { base, name } => {
            fmt_expr(p, base, 14);
            p.out.push('.');
            p.out.push_str(name);
        }
        ExprKind::MethodCall { recv, name, args } => {
            fmt_expr(p, recv, 14);
            p.out.push('.');
            p.out.push_str(name);
            p.out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                fmt_expr(p, a, 0);
            }
            p.out.push(')');
        }
        ExprKind::StructLit { tyname, fields } => {
            p.out.push_str(tyname);
            p.out.push_str(" { ");
            for (i, (n, v)) in fields.iter().enumerate() {
                if i > 0 {
                    p.out.push_str(", ");
                }
                p.out.push_str(n);
                p.out.push_str(": ");
                fmt_expr(p, v, 0);
            }
            p.out.push_str(" }");
        }
        ExprKind::Spawn(call) => {
            p.out.push_str("spawn ");
            fmt_expr(p, call, 0);
        }
        ExprKind::Switch {
            scrut,
            cases,
            default,
        } => {
            p.out.push_str("switch ");
            fmt_expr(p, scrut, 0);
            p.out.push_str(" { ");
            for c in cases {
                p.out.push_str("case ");
                for (i, v) in c.vals.iter().enumerate() {
                    if i > 0 {
                        p.out.push_str(", ");
                    }
                    fmt_expr(p, v, 0);
                }
                p.out.push_str(" { ");
                match &c.body {
                    SwitchBody::Expr(e) => fmt_expr(p, e, 0),
                    SwitchBody::Block(_) => p.out.push_str("..."),
                }
                p.out.push_str(" } ");
            }
            if let Some(d) = default {
                p.out.push_str("default { ");
                if let SwitchBody::Expr(e) = &**d {
                    fmt_expr(p, e, 0);
                }
                p.out.push_str(" } ");
            }
            p.out.push('}');
        }
    }
}

// Re-exported for the LSP layer: statement span lines.
pub use slang_syntax::Span;

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(src: &str) -> String {
        format(src).unwrap()
    }

    #[test]
    fn should_format_hello() {
        let out = fmt("fn fib(n:int)->int{return n;}\n");
        assert_eq!(out, "fn fib(n: int) -> int {\n    return n;\n}\n");
    }

    #[test]
    fn should_be_idempotent() {
        let once = fmt("let   x=1+2*3;\nfor k in 1..=3{println(\"tick ${k}\");}\n");
        let twice = format(&once).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn should_keep_comments() {
        let out = fmt("// top\nlet x = 1; // trailing\n");
        assert!(out.contains("// top"));
        assert!(out.contains("// trailing"));
    }

    #[test]
    fn should_format_blocking_extern_fn() {
        let out = fmt("pub blocking  extern fn f(n:i32)->i32;\nlet blocking=1;\n");
        assert!(
            out.starts_with("pub blocking extern fn f(n: i32) -> i32;\n"),
            "{out}"
        );
        assert_eq!(format(&out).unwrap(), out);
    }

    #[test]
    fn should_format_c_declarations() {
        let out = fmt(
            "include   \"sys/time.h\";\npub extern struct T `c:\"struct t\"` {a:i64 `c:\"t_a\"`,b:[u8;16],\
             f:extern fn(rawptr)->i32}\nextern fn g(n:int)->int{return n;}\n",
        );
        assert_eq!(
            out,
            "include \"sys/time.h\";\npub extern struct T `c:\"struct t\"` { a: i64 `c:\"t_a\"`, \
             b: [u8; 16], f: extern fn(rawptr) -> i32 }\nextern fn g(n: int) -> int {\n    return n;\n}\n"
        );
        assert_eq!(format(&out).unwrap(), out);
    }

    #[test]
    fn should_keep_field_tags() {
        let out = fmt("struct U { id: int `json:\"userId,omitempty\"` }\n");
        assert!(
            out.contains("id: int `json:\"userId,omitempty\"` }"),
            "{out}"
        );
    }

    #[test]
    fn should_keep_the_program() {
        for src in [
            "fn f() {\n    defer c.drop(h);\n    set(&mut s, &t, *p);\n}\n",
            "let a = 3.0 + 1.50 + 0xff + 1_000;\n",
            "let s = \"a\\t${x + 1}\\\"\";\n",
            "fn f() {\n    select {\n        case chan_send(ch, 1) {\n            g();\n        }\n    }\n}\n",
            "let a = (-x) as u32;\nlet b = -x as u32;\nlet c = (x as u32).max(1);\nlet d = (*p).name;\n",
            "fn f(n: int) -> int {\n    g();\n    n * 2\n}\n",
            "fn f() {\n    guard x < 4 else {\n        return;\n    }\n}\n",
            "for i in 0..n - 3 {\n    g(i);\n}\n",
            "let a = f();\ng(a);\nlet b = 1;\nh(b);\n",
            "let a = b ?? c ?? d;\nlet e = (b ?? c) ?? d;\n",
            "let a = x as i64 as u32;\nlet b = x - (y - z);\n",
        ] {
            assert_eq!(fmt(src), src);
        }
    }

    #[test]
    fn should_leave_a_program_it_would_change() {
        let (file, _) = parse(lex_with_comments("let a = 1;\n").unwrap().0);
        assert!(same_program(&file, 0, "let   a = 1"));
        assert!(!same_program(&file, 0, "let a = 2;"));
        assert!(!same_program(&file, 1, "let a = 1;"));
        assert!(!same_program(&file, 0, "let a = ;"));
        let (file, _) = parse(lex_with_comments("f(); let a = 1;").unwrap().0);
        assert!(!same_program(&file, 0, "let a = 1; f();"));
    }

    #[test]
    fn should_format_enums_lifetimes_and_guards() {
        let out = fmt(
            "enum E{A,B(int,[str],),C=9}\nstruct V<'a,>{r:&'a int,m:&'a mut int,p:*mut int}\n\
             fn f<'a,'b>(x:&'a int)->&'a int{return x;}\n\
             select{case chan_send(c,1e-9)when n>0{}}\nlet s=\"\\x1b\\u{e9}\";\n",
        );
        assert_eq!(
            out,
            "enum E { A, B(int, [str]), C = 9 }\n\
             struct V<'a> { r: &'a int, m: &'a mut int, p: *mut int }\n\
             fn f<'a, 'b>(x: &'a int) -> &'a int {\n    return x;\n}\n\n\
             select {\n    case chan_send(c, 1e-9) when n > 0 {\n    }\n}\n\
             let s = \"\\x1b\\u{e9}\";\n"
        );
        assert_eq!(format(&out).unwrap(), out);
    }

    #[test]
    fn should_keep_the_else_binding_form() {
        let out = fmt(
            "guard let a=r else|e|{panic(e);}\nif let b=r{f(b);}else |e|{f(e);}\n\
             guard let c=r else let e=err_of(r){panic(e);}\n",
        );
        assert_eq!(
            out,
            "guard let a = r else |e| {\n    panic(e);\n}\n\
             if let b = r {\n    f(b);\n} else |e| {\n    f(e);\n}\n\
             guard let c = r else let e = err_of(r) {\n    panic(e);\n}\n"
        );
        assert_eq!(format(&out).unwrap(), out);
    }

    #[test]
    fn should_reject_broken_code() {
        assert!(format("fn broken( {").is_err());
    }
}
