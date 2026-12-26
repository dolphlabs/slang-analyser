//! Lexical scopes: which local bindings are visible at a byte offset.
//!
//! One walker serves both name lookup (hover / goto-definition / type
//! inference) and completion, so the two can never disagree about what
//! is in scope. Rules mirror slangc (`src/codegen/stmt.c` scoping, and
//! `src/codegen/program.c` `emit_globals` for top-level `let`s, checked
//! against slang `ec4a417f`; `else |e|` against `39b3840b`):
//!
//! - A binding is never visible inside its own initializer: in
//!   `let x = x.y;` the right-hand `x` is the *previous* `x`. Besides
//!   being the language rule, this makes type inference terminate: every
//!   lookup made while inferring an initializer lands strictly earlier in
//!   the file, so self-referential `let`s can no longer recurse forever.
//! - Block-scoped names (`if`/`while`/`for` bodies, `guard`/`if let`
//!   bindings, `select` case binds) are visible only inside their block,
//!   at any nesting depth.
//! - Top-level `let`s of the entry (root) package are locals of `main()`:
//!   functions cannot see them. Top-level `let`s of any other package are
//!   package globals, visible inside every function of that package.

use crate::{
    bracket_content, fn_end, map_value, result_parts, type_string, unwrap_single, Db, FileData,
};
use slang_syntax::{
    Block, Else, Expr, ExprKind, FnDecl, Item, Span, Stmt, SwitchBody, SwitchCase, Type,
};

/// Where a binding's type comes from. Resolved lazily so that a lookup
/// by name only infers the one binding it returns.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TypeSrc<'a> {
    /// Explicit annotation (`let x: T`, parameters).
    Declared(&'a Type),
    /// Unannotated `let x = init` (also `else let e = err_of(x)`).
    Init(&'a Expr),
    /// Fixed by the construct (`for i in 0..n` binds `int`).
    Fixed(&'static str),
    /// `guard let` / `if let`: the `T` of `opt[T]` / `result[T, E]`.
    Unwrap(&'a Expr),
    /// `else |e|`: the `E` of the matched `result[T, E]`.
    UnwrapErr(&'a Expr),
    /// First `for` name: the element (or map key) of the iterable.
    Elem(&'a Expr),
    /// Second `for` name over a map: the value type.
    MapVal(&'a Expr),
    /// `select` receive bind: the element type of the channel.
    ChanElem(&'a Expr),
    /// `case Shape.Rect(w, h)`: a type of the variant's payload, by index.
    Payload(&'a Expr, usize),
}

#[derive(Debug, Clone)]
pub(crate) struct Binding<'a> {
    pub name: &'a str,
    /// 1-based definition line.
    pub line: u32,
    pub src: TypeSrc<'a>,
}

/// How the visibility window is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Name lookup: also counts the declaration site itself (the name and
    /// annotation before the initializer), so hovering `x` in `let x = 1`
    /// resolves.
    Lookup,
    /// Completion: only names already usable at the cursor.
    Complete,
}

fn end(span: &Span) -> usize {
    span.offset + span.len
}

fn within(span: &Span, offset: usize) -> bool {
    span.offset <= offset && offset <= end(span)
}

/// In scope at the declaration site: from the statement start up to (not
/// including) the expression the binding is computed from.
fn at_decl_site(mode: Mode, stmt: &Span, rhs: &Expr, offset: usize) -> bool {
    mode == Mode::Lookup && stmt.offset <= offset && offset < rhs.span.offset
}

/// `at_decl_site` for an error name. `else |e|` has no initializer of its
/// own, so only the name itself counts.
fn at_err_site(mode: Mode, stmt: &Span, name: &Span, init: Option<&Expr>, offset: usize) -> bool {
    match init {
        Some(ee) => at_decl_site(mode, stmt, ee, offset),
        None => mode == Mode::Lookup && within(name, offset),
    }
}

/// The binding made by `else |name|` or `else let name = init`, where
/// `matched` is the value the `guard let` / `if let` unwraps.
fn err_binding<'a>(
    name: &'a str,
    span: &Span,
    init: Option<&'a Expr>,
    matched: &'a Expr,
) -> Binding<'a> {
    Binding {
        name,
        line: span.line,
        src: init.map_or(TypeSrc::UnwrapErr(matched), TypeSrc::Init),
    }
}

pub(crate) fn stmt_span(s: &Stmt) -> &Span {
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
        | Stmt::Unsafe { span, .. } => span,
    }
}

impl Db {
    /// True when `fd` belongs to the entry package (the workspace root
    /// directory), whose top-level `let`s are `main()` locals.
    pub(crate) fn is_entry_file(&self, fd: &FileData) -> bool {
        fd.path.parent() == Some(self.root.as_path())
    }

    /// The function or method whose body contains `offset`, if any.
    pub(crate) fn enclosing_fn<'a>(&self, fd: &'a FileData, offset: usize) -> Option<&'a FnDecl> {
        let contains = |f: &FnDecl| f.span.offset <= offset && offset <= fn_end(f);
        for item in &fd.file.items {
            match item {
                Item::Fn(f) if contains(f) => return Some(f),
                Item::Impl(i) => {
                    if let Some(m) = i.methods.iter().find(|m| contains(m)) {
                        return Some(m);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Every local binding visible at `offset`, outermost first. When a
    /// name appears more than once, the last entry is the one in effect
    /// (inner scopes and later `let`s shadow earlier ones).
    pub(crate) fn bindings_at<'a>(
        &self,
        fd: &'a FileData,
        offset: usize,
        mode: Mode,
    ) -> Vec<Binding<'a>> {
        let mut out = Vec::new();
        let enclosing = self.enclosing_fn(fd, offset);
        let library = !self.is_entry_file(fd);
        for item in &fd.file.items {
            let Item::Let {
                name,
                ty,
                init,
                span,
                ..
            } = item
            else {
                continue;
            };
            let declared_before = end(span) <= offset;
            let visible = match enclosing {
                // Globals are visible in every function of a library
                // package. Inference of a global's own initializer runs at
                // top level, where only earlier globals count, so globals
                // cannot form a lookup cycle.
                Some(_) => library,
                None => declared_before || at_decl_site(mode, span, init, offset),
            };
            if visible {
                out.push(Binding {
                    name,
                    line: span.line,
                    src: ty.as_ref().map_or(TypeSrc::Init(init), TypeSrc::Declared),
                });
            }
        }
        match enclosing {
            Some(f) => {
                for p in &f.params {
                    out.push(Binding {
                        name: &p.name,
                        line: p.span.line,
                        src: TypeSrc::Declared(&p.ty),
                    });
                }
                if let Some(body) = &f.body {
                    walk_stmts(&body.stmts, offset, mode, &mut out);
                }
            }
            None => {
                for item in &fd.file.items {
                    if let Item::Let { init, .. } = item {
                        walk_expr(init, offset, mode, &mut out);
                    }
                }
                walk_stmts(&fd.file.body, offset, mode, &mut out);
            }
        }
        out
    }
}

fn walk_block<'a>(b: &'a Block, offset: usize, mode: Mode, out: &mut Vec<Binding<'a>>) {
    if within(&b.span, offset) {
        walk_stmts(&b.stmts, offset, mode, out);
    }
}

fn walk_stmts<'a>(stmts: &'a [Stmt], offset: usize, mode: Mode, out: &mut Vec<Binding<'a>>) {
    for s in stmts {
        // Statements are in source order: nothing past the cursor binds.
        if stmt_span(s).offset > offset {
            break;
        }
        walk_stmt(s, offset, mode, out);
    }
}

/// The expressions a statement holds directly, not those in its blocks.
fn stmt_exprs(s: &Stmt) -> Vec<&Expr> {
    match s {
        Stmt::Let { init: e, .. }
        | Stmt::If { cond: e, .. }
        | Stmt::While { cond: e, .. }
        | Stmt::ForIn { iter: e, .. }
        | Stmt::Expr { expr: e, .. }
        | Stmt::Guard { cond: e, .. }
        | Stmt::Spawn { call: e, .. }
        | Stmt::Defer { call: e, .. }
        | Stmt::Switch { scrut: e, .. } => vec![e],
        Stmt::Assign { target, value, .. } => vec![target, value],
        Stmt::ForRange { start, end, .. } => vec![start, end],
        Stmt::Return { value, .. } => value.iter().collect(),
        Stmt::GuardLet { expr, err_expr, .. } | Stmt::IfLet { expr, err_expr, .. } => {
            std::iter::once(expr).chain(err_expr).collect()
        }
        Stmt::Select { cases, .. } => cases
            .iter()
            .flat_map(|c| std::iter::once(&c.ch).chain(&c.val).chain(&c.guard))
            .collect(),
        Stmt::Break { .. } | Stmt::Continue { .. } | Stmt::Unsafe { .. } => Vec::new(),
    }
}

/// The expressions directly inside `e`.
fn sub_exprs(e: &Expr) -> Vec<&Expr> {
    match &e.kind {
        ExprKind::Int { .. }
        | ExprKind::Float(_)
        | ExprKind::String(_)
        | ExprKind::Bytes(_)
        | ExprKind::Bool(_)
        | ExprKind::Ident(_) => Vec::new(),
        ExprKind::Binary { lhs, rhs, .. } => vec![lhs, rhs],
        ExprKind::Unary { operand, .. } | ExprKind::Cast { operand, .. } => vec![operand],
        ExprKind::Call { callee, args, .. } => callee.as_deref().into_iter().chain(args).collect(),
        ExprKind::MethodCall { recv, args, .. } => std::iter::once(&**recv).chain(args).collect(),
        ExprKind::Index { base, index } => vec![base, index],
        ExprKind::Slice {
            base, start, end, ..
        } => std::iter::once(&**base)
            .chain(start.as_deref())
            .chain(end.as_deref())
            .collect(),
        ExprKind::List(items) => items.iter().collect(),
        ExprKind::MapLit(pairs) => pairs.iter().flat_map(|(k, v)| [k, v]).collect(),
        ExprKind::Field { base, .. } => vec![base],
        ExprKind::StructLit { fields, .. } => fields.iter().map(|(_, v)| v).collect(),
        ExprKind::Spawn(call) => vec![call],
        ExprKind::Switch {
            scrut,
            cases,
            default,
        } => std::iter::once(&**scrut)
            .chain(cases.iter().filter_map(|c| arm_value(&c.body)))
            .chain(default.as_deref().and_then(arm_value))
            .collect(),
    }
}

fn arm_value(b: &SwitchBody) -> Option<&Expr> {
    match b {
        SwitchBody::Expr(e) => Some(e),
        SwitchBody::Block(_) => None,
    }
}

/// Names bound inside an expression: the payload names of a `switch`
/// value's arms. Follows the one path of nested expressions down to
/// `offset`, in a loop because a long `a + b + ..` nests deeply.
fn walk_expr<'a>(e: &'a Expr, offset: usize, mode: Mode, out: &mut Vec<Binding<'a>>) {
    let mut next = Some(e).filter(|e| within(&e.span, offset));
    while let Some(e) = next {
        if let ExprKind::Switch { cases, .. } = &e.kind {
            for c in cases {
                bind_payload(c, offset, mode, out);
            }
        }
        next = sub_exprs(e).into_iter().find(|s| within(&s.span, offset));
    }
}

/// `case Shape.Rect(w, h)` binds `w` and `h` in its own arm.
fn bind_payload<'a>(c: &'a SwitchCase, offset: usize, mode: Mode, out: &mut Vec<Binding<'a>>) {
    let [label] = c.vals.as_slice() else {
        return;
    };
    let Some((_, names)) = label.variant_pattern() else {
        return;
    };
    let in_arm = end(&label.span) < offset && within(&c.span, offset);
    for (i, n) in names.iter().enumerate() {
        let ExprKind::Ident(name) = &n.kind else {
            continue;
        };
        if name != "_" && (in_arm || (mode == Mode::Lookup && within(&n.span, offset))) {
            out.push(Binding {
                name,
                line: n.span.line,
                src: TypeSrc::Payload(label, i),
            });
        }
    }
}

fn walk_stmt<'a>(s: &'a Stmt, offset: usize, mode: Mode, out: &mut Vec<Binding<'a>>) {
    for e in stmt_exprs(s) {
        walk_expr(e, offset, mode, out);
    }
    match s {
        Stmt::Let {
            name,
            ty,
            init,
            span,
        } => {
            if end(span) <= offset || at_decl_site(mode, span, init, offset) {
                out.push(Binding {
                    name,
                    line: span.line,
                    src: ty.as_ref().map_or(TypeSrc::Init(init), TypeSrc::Declared),
                });
            }
        }
        Stmt::If { then, else_, .. } => {
            walk_block(then, offset, mode, out);
            match else_ {
                Some(Else::Block(b)) => walk_block(b, offset, mode, out),
                Some(Else::If(inner)) if within(stmt_span(inner), offset) => {
                    walk_stmt(inner, offset, mode, out);
                }
                Some(Else::If(_)) | None => {}
            }
        }
        Stmt::While { body, .. } | Stmt::Unsafe { body, .. } | Stmt::Guard { body, .. } => {
            walk_block(body, offset, mode, out)
        }
        Stmt::ForRange {
            name,
            start,
            body,
            span,
            ..
        } => {
            if within(&body.span, offset) || at_decl_site(mode, span, start, offset) {
                out.push(Binding {
                    name,
                    line: span.line,
                    src: TypeSrc::Fixed("int"),
                });
            }
            walk_block(body, offset, mode, out);
        }
        Stmt::ForIn {
            name,
            name2,
            iter,
            body,
            span,
        } => {
            if within(&body.span, offset) || at_decl_site(mode, span, iter, offset) {
                out.push(Binding {
                    name,
                    line: span.line,
                    src: TypeSrc::Elem(iter),
                });
                if let Some(n2) = name2 {
                    out.push(Binding {
                        name: n2,
                        line: span.line,
                        src: TypeSrc::MapVal(iter),
                    });
                }
            }
            walk_block(body, offset, mode, out);
        }
        Stmt::GuardLet {
            name,
            expr,
            err_name,
            err_span,
            err_expr,
            body,
            span,
        } => {
            // The diverging else block sees the error binding only; the
            // unwrapped value is bound after the whole guard statement.
            if let (Some(en), Some(es)) = (err_name, err_span) {
                if within(&body.span, offset)
                    || at_err_site(mode, span, es, err_expr.as_ref(), offset)
                {
                    out.push(err_binding(en, es, err_expr.as_ref(), expr));
                }
            }
            if within(&body.span, offset) {
                walk_stmts(&body.stmts, offset, mode, out);
            } else if end(span) <= offset || at_decl_site(mode, span, expr, offset) {
                out.push(Binding {
                    name,
                    line: span.line,
                    src: TypeSrc::Unwrap(expr),
                });
            }
        }
        Stmt::IfLet {
            name,
            expr,
            then,
            err_name,
            err_span,
            err_expr,
            else_,
            span,
        } => {
            if within(&then.span, offset) || at_decl_site(mode, span, expr, offset) {
                out.push(Binding {
                    name,
                    line: span.line,
                    src: TypeSrc::Unwrap(expr),
                });
                walk_block(then, offset, mode, out);
            }
            if let (Some(en), Some(es)) = (err_name, err_span) {
                let in_else = else_.as_ref().is_some_and(|eb| within(&eb.span, offset));
                if in_else || at_err_site(mode, span, es, err_expr.as_ref(), offset) {
                    out.push(err_binding(en, es, err_expr.as_ref(), expr));
                }
            }
            if let Some(eb) = else_ {
                walk_block(eb, offset, mode, out);
            }
        }
        Stmt::Select { cases, default, .. } => {
            for c in cases {
                if within(&c.body.span, offset) {
                    if let (Some(b), false) = (&c.bind, c.is_send) {
                        out.push(Binding {
                            name: b,
                            line: c.span.line,
                            src: TypeSrc::ChanElem(&c.ch),
                        });
                    }
                    walk_stmts(&c.body.stmts, offset, mode, out);
                }
            }
            if let Some(d) = default {
                walk_block(d, offset, mode, out);
            }
        }
        Stmt::Switch { cases, default, .. } => {
            for c in cases {
                bind_payload(c, offset, mode, out);
                if let SwitchBody::Block(b) = &c.body {
                    walk_block(b, offset, mode, out);
                }
            }
            if let Some(d) = default {
                walk_block(d, offset, mode, out);
            }
        }
        Stmt::Assign { .. }
        | Stmt::Return { .. }
        | Stmt::Break { .. }
        | Stmt::Continue { .. }
        | Stmt::Expr { .. }
        | Stmt::Spawn { .. }
        | Stmt::Defer { .. } => {}
    }
}

impl Db {
    /// Resolve a binding's type. Inference of the binding's own expression
    /// runs at that expression, where the binding itself is not yet
    /// visible, so resolution always moves strictly earlier in the file.
    pub(crate) fn binding_type(&self, fd: &FileData, b: &Binding<'_>) -> String {
        match b.src {
            TypeSrc::Declared(t) => type_string(t),
            TypeSrc::Init(e) => self.infer_expr(fd, e, e.span.offset),
            TypeSrc::Fixed(t) => t.to_string(),
            TypeSrc::Unwrap(e) => {
                let t = self.infer_expr(fd, e, e.span.offset);
                unwrap_single(&self.chase(fd, t, b.name, e.span.offset))
            }
            TypeSrc::UnwrapErr(e) => {
                let t = self.infer_expr(fd, e, e.span.offset);
                let t = self.chase(fd, t, b.name, e.span.offset);
                result_parts(&t).map_or_else(|| "{unknown}".to_string(), |(_, err)| err)
            }
            TypeSrc::Elem(e) => self.iter_elem_type(fd, e, e.span.offset),
            TypeSrc::MapVal(e) => {
                let t = self.infer_expr(fd, e, e.span.offset);
                let t = self.chase(fd, t, b.name, e.span.offset);
                map_value(&t).unwrap_or_else(|| "str".to_string())
            }
            TypeSrc::Payload(label, i) => label
                .variant_pattern()
                .and_then(|(path, _)| self.find_variant(&fd.package, &path))
                .and_then(|(s, v)| s.payloads.get(v)?.get(i).cloned())
                .unwrap_or_else(|| "{unknown}".to_string()),
            TypeSrc::ChanElem(e) => {
                let t = self.infer_expr(fd, e, e.span.offset);
                let t = self.chase(fd, t, b.name, e.span.offset);
                bracket_content(&t, "chan").unwrap_or_else(|| "{unknown}".to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Db;
    use std::path::PathBuf;

    fn hover_ty(src: &str, needle: &str, delta: usize) -> Option<String> {
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, src).unwrap();
        let off = src.find(needle).unwrap() + delta;
        db.hover(&path, off).map(|h| h.ty)
    }

    #[test]
    fn should_not_overflow_stack_on_self_referential_let() {
        // Used to recurse forever (stack overflow aborts the server):
        // inferring `x.x` looked `x` up and found this very `let`.
        let src = "struct P { x: P }\nfn f() {\n    let x = x.x;\n}\n";
        assert_eq!(hover_ty(src, "let x", 4).as_deref(), Some("field"));
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, src).unwrap();
        let _ = db.inlay_hints(&path);
    }

    #[test]
    fn should_resolve_shadowed_let_from_previous_binding() {
        let src = "struct P { x: int }\nfn f(p: P) {\n    let p = p.x;\n    println(p);\n}\n";
        assert_eq!(hover_ty(src, "println(p", 8).as_deref(), Some("int"));
    }

    #[test]
    fn should_hover_let_inside_nested_block() {
        let src = "fn f(n: int) {\n    if n > 1 {\n        for i in 0..n {\n            let inner = \"s\";\n            println(inner);\n        }\n    }\n}\n";
        assert_eq!(hover_ty(src, "println(inner", 9).as_deref(), Some("str"));
        assert_eq!(hover_ty(src, "for i", 4).as_deref(), Some("int"));
    }

    #[test]
    fn should_hover_method_receiver_and_its_fields() {
        let src = "struct P { x: int }\nimpl P {\n    fn get(self: P) -> int {\n        return self.x;\n    }\n}\n";
        assert_eq!(hover_ty(src, "self.x", 1).as_deref(), Some("P"));
        assert_eq!(hover_ty(src, "self.x", 5).as_deref(), Some("int"));
    }

    #[test]
    fn should_attach_doc_comment_to_method() {
        let src = "struct P { x: int }\nimpl P {\n    // Reads x.\n    fn get(self: P) -> int {\n        return self.x;\n    }\n}\nfn f(p: P) -> int {\n    return p.get();\n}\n";
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, src).unwrap();
        let h = db.hover(&path, src.find("p.get").unwrap() + 3).unwrap();
        assert_eq!(h.docs, "Reads x.");
    }

    #[test]
    fn should_scope_guard_binding_after_statement_only() {
        let src = "fn g() -> opt[int] {\n    return none;\n}\nfn f() -> int {\n    guard let v = g() else {\n        return 0;\n    }\n    return v;\n}\n";
        assert_eq!(hover_ty(src, "return v", 7).as_deref(), Some("int"));
    }

    const ELSE_BIND: &str = "struct Bad { code: int }
fn g() -> result[int, Bad] {
    return ok(1);
}
fn f() -> int {
    if let v = g() {
        println(v);
    }
    else |why| {
        println(why.code);
    }
    guard let n = g() else |e| {
        panic(e.code);
    }
    return n;
}
";

    #[test]
    fn should_type_else_binding_as_the_result_error() {
        for (needle, delta, want) in [
            ("|why|", 1, "Bad"),
            ("println(why", 8, "Bad"),
            ("why.code", 4, "int"),
            ("|e|", 1, "Bad"),
            ("panic(e", 6, "Bad"),
            ("return n", 7, "int"),
        ] {
            assert_eq!(
                hover_ty(ELSE_BIND, needle, delta).as_deref(),
                Some(want),
                "{needle}"
            );
        }
    }

    #[test]
    fn should_scope_else_binding_to_its_block() {
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, ELSE_BIND).unwrap();
        let names = |needle: &str| {
            let off = ELSE_BIND.find(needle).unwrap();
            db.completions(&path, ELSE_BIND, off)
                .into_iter()
                .map(|c| c.label)
                .collect::<Vec<_>>()
        };
        let has = |needle: &str, name: &str| names(needle).iter().any(|n| n == name);
        assert!(has("println(why", "why") && !has("println(why", "v"));
        assert!(has("panic(e", "e") && !has("panic(e", "n"));
        assert!(!has("return n", "e") && !has("return n", "why"));
    }

    #[test]
    fn should_go_to_the_line_of_the_else_binding() {
        // `why` is written three lines below the `if let` it belongs to.
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, ELSE_BIND).unwrap();
        let loc = db
            .goto_def(&path, ELSE_BIND.find("why.code").unwrap())
            .unwrap();
        assert_eq!(loc.line, 9);
    }

    const SHAPES: &str = "enum Shape {
    Point,
    Rect(float, str),
}
struct P { x: int }
fn area(s: Shape, p: &'a P) -> float {
    switch s {
        case Shape.Rect(aw, _) { println(aw); }
        default { println(p.x); }
    }
    let made = Shape.Rect(1.0, \"a\");
    println(made);
    return 1.0 + switch s {
        case Shape.Point { 0.0 }
        case Shape.Rect(bw, name) { pick(name, bw) }
    };
}
let top = switch t { case Shape.Rect(cw, _) { cw } default { 0.0 } };
";

    #[test]
    fn should_type_switch_payload_bindings() {
        for (needle, delta, want) in [
            ("Rect(aw", 5, "float"),
            ("println(aw", 8, "float"),
            ("name) {", 0, "str"),
            ("pick(name", 5, "str"),
            ("bw) }", 0, "float"),
            ("{ cw }", 2, "float"),
            ("println(made", 8, "Shape"),
            ("p.x", 2, "int"),
            ("Shape.Rect(1.0", 6, "Shape.Rect(float, str)"),
            ("Shape.Point {", 6, "Shape"),
        ] {
            let got = hover_ty(SHAPES, needle, delta);
            assert_eq!(got.as_deref(), Some(want), "{needle}");
        }
    }

    #[test]
    fn should_scope_payload_bindings_to_their_arm() {
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, SHAPES).unwrap();
        let has = |needle: &str, name: &str| {
            let off = SHAPES.find(needle).unwrap();
            let items = db.completions(&path, SHAPES, off);
            items.iter().any(|c| c.label == name)
        };
        assert!(has("println(aw", "aw") && has("pick(name", "bw") && has("cw }", "cw"));
        assert!(!has("println(p.x", "aw") && !has("println(made", "aw"));
        assert!(!has("0.0 }", "bw") && !has("println(aw", "bw") && !has("pick(name", "_"));
    }

    #[test]
    fn should_go_to_the_enum_variant() {
        let path = PathBuf::from("main.sl");
        let db = Db::load_single("main", &path, SHAPES).unwrap();
        let off = SHAPES.find("Shape.Rect(1.0").unwrap() + 6;
        assert_eq!(db.goto_def(&path, off).unwrap().line, 3);
    }
}
