use crate::lexer::Span;

/// A parsed type, mirroring `Type` in `src/ast.h`.
#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    Named(String),
    Array(Box<Type>),
    /// `[T; N]`, a field of an extern struct.
    Fixed(Box<Type>, i64),
    Map {
        key: Box<Type>,
        val: Box<Type>,
    },
    Opt(Box<Type>),
    Result {
        ok: Box<Type>,
        err: Box<Type>,
    },
    Chan(Box<Type>),
    Join(Box<Type>),
    /// `&T`, with its lifetime's name in `&'a T`.
    Ref(Option<String>, Box<Type>),
    RefMut(Option<String>, Box<Type>),
    Own(Box<Type>),
    Gc(Box<Type>),
    /// `*T`
    Ptr(Box<Type>),
    /// `*mut T`
    PtrMut(Box<Type>),
    Fn {
        /// `extern fn(..)`: a C function pointer.
        extern_: bool,
        params: Vec<Type>,
        ret: Option<Box<Type>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    /// The text between the backticks.
    pub tag: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Import {
        path: String,
        alias: Option<String>,
        span: Span,
    },
    Link {
        lib: String,
        span: Span,
    },
    /// `include "x.h";`: checks this file's extern declarations.
    Include {
        header: String,
        span: Span,
    },
    Let {
        pub_: bool,
        name: String,
        ty: Option<Type>,
        init: Expr,
        span: Span,
    },
    Fn(FnDecl),
    Struct(StructDecl),
    Impl(ImplDecl),
    Enum(EnumDecl),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub pub_: bool,
    /// A C function; with a body, one that C calls.
    pub extern_: bool,
    /// `blocking extern fn`: the call runs off the worker.
    pub blocking: bool,
    pub name: String,
    pub tparams: Vec<String>,
    /// `<'a, 'b>`, without the quotes.
    pub lifetimes: Vec<String>,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub body: Option<Block>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructDecl {
    pub pub_: bool,
    pub gc: bool,
    /// `extern struct`: C's layout.
    pub extern_: bool,
    /// Its own tag, `` `c:"struct tm"` ``.
    pub tag: Option<String>,
    pub name: String,
    pub tparams: Vec<String>,
    /// `<'a, 'b>`, without the quotes.
    pub lifetimes: Vec<String>,
    pub fields: Vec<Field>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImplDecl {
    pub type_name: String,
    pub tparams: Vec<String>,
    pub methods: Vec<FnDecl>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    pub pub_: bool,
    pub name: String,
    pub variants: Vec<EnumVariant>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub name: String,
    /// The types in `Rect(float, float)`; empty for a plain variant.
    pub payload: Vec<Type>,
    pub value: Option<i64>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub items: Vec<Item>,
    /// Top-level executable statements (main package body).
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<Type>,
        init: Expr,
        span: Span,
    },
    Assign {
        target: Expr,
        op: String,
        value: Expr,
        span: Span,
    },
    If {
        cond: Expr,
        then: Block,
        else_: Option<Else>,
        span: Span,
    },
    While {
        cond: Expr,
        body: Block,
        span: Span,
    },
    ForRange {
        name: String,
        start: Expr,
        end: Expr,
        inclusive: bool,
        body: Block,
        span: Span,
    },
    ForIn {
        name: String,
        name2: Option<String>,
        iter: Expr,
        body: Block,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    Expr {
        expr: Expr,
        /// Ends in `;`. A block's last expression without one is its value.
        semi: bool,
        span: Span,
    },
    /// `guard cond else { }`: the body runs when `cond` is false.
    Guard {
        cond: Expr,
        body: Block,
        span: Span,
    },
    GuardLet {
        name: String,
        expr: Expr,
        /// The error name of `else |e|` or `else let e = err_of(..)`.
        err_name: Option<String>,
        /// Where `err_name` is written.
        err_span: Option<Span>,
        /// Only the `else let` form has one; `else |e|` binds the error
        /// of `expr` itself.
        err_expr: Option<Expr>,
        body: Block,
        span: Span,
    },
    Spawn {
        call: Expr,
        span: Span,
    },
    Defer {
        call: Expr,
        span: Span,
    },
    IfLet {
        name: String,
        expr: Expr,
        then: Block,
        /// The error name of `else |e|` or `else let e = err_of(..)`.
        err_name: Option<String>,
        /// Where `err_name` is written.
        err_span: Option<Span>,
        /// Only the `else let` form has one; `else |e|` binds the error
        /// of `expr` itself.
        err_expr: Option<Expr>,
        else_: Option<Block>,
        span: Span,
    },
    Select {
        cases: Vec<SelectCase>,
        default: Option<Block>,
        span: Span,
    },
    Switch {
        scrut: Expr,
        cases: Vec<SwitchCase>,
        default: Option<Block>,
        span: Span,
    },
    Unsafe {
        body: Block,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Else {
    Block(Block),
    If(Box<Stmt>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectCase {
    pub is_send: bool,
    pub bind: Option<String>,
    pub ch: Expr,
    pub val: Option<Expr>,
    /// `when cond`: the arm takes part only if it is true.
    pub guard: Option<Expr>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    /// `Shape.Rect(w, h)` parses as a call whose arguments are the names
    /// it binds in the arm; see [`Expr::variant_pattern`].
    pub vals: Vec<Expr>,
    pub body: SwitchBody,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SwitchBody {
    Block(Block),
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int {
        value: i64,
        big_u64: bool,
    },
    Float(f64),
    String(String),
    Bytes(Vec<u8>),
    Bool(bool),
    Ident(String),
    Binary {
        op: String,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Unary {
        op: String,
        operand: Box<Expr>,
    },
    Call {
        name: Option<String>,
        callee: Option<Box<Expr>>,
        args: Vec<Expr>,
    },
    Cast {
        operand: Box<Expr>,
        ty: Type,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    Slice {
        base: Box<Expr>,
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        inclusive: bool,
    },
    List(Vec<Expr>),
    MapLit(Vec<(Expr, Expr)>),
    Field {
        base: Box<Expr>,
        name: String,
    },
    MethodCall {
        recv: Box<Expr>,
        name: String,
        args: Vec<Expr>,
    },
    StructLit {
        tyname: String,
        fields: Vec<(String, Expr)>,
    },
    Spawn(Box<Expr>),
    Switch {
        scrut: Box<Expr>,
        cases: Vec<SwitchCase>,
        default: Option<Box<SwitchBody>>,
    },
}

/// `'a ` between `&` and the type, or nothing.
pub fn lifetime_prefix(lt: &Option<String>) -> String {
    lt.as_ref().map(|l| format!("'{l} ")).unwrap_or_default()
}

impl Expr {
    /// `a.b.c` as text, when the expression is only names and dots.
    pub fn path(&self) -> Option<String> {
        match &self.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            ExprKind::Field { base, name } => Some(format!("{}.{name}", base.path()?)),
            _ => None,
        }
    }

    /// A call on a dotted name, `Shape.Rect(w, h)` or `geo.Shape.Rect(w, h)`,
    /// as the name and the arguments. As a `switch` label it is a variant
    /// and the names its payload binds (`normalize_switch_case_label` in
    /// slang's `src/parser.c`).
    pub fn variant_pattern(&self) -> Option<(String, &[Expr])> {
        match &self.kind {
            ExprKind::Call {
                name: Some(n),
                args,
                ..
            } if n.contains('.') => Some((n.clone(), args)),
            ExprKind::MethodCall { recv, name, args } => {
                Some((format!("{}.{name}", recv.path()?), args))
            }
            _ => None,
        }
    }
}
