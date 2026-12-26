use slang_syntax::{lex, parse};

fn parse_src(src: &str) -> slang_syntax::File {
    let toks = lex(src).unwrap();
    let (file, errors) = parse(toks);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    file
}

#[test]
fn should_parse_hello_items() {
    let f = parse_src("fn fib(n: int) -> int { return n; }\nfor k in 1..=3 { println(\"x\"); }\n");
    assert_eq!(f.items.len(), 1);
    assert_eq!(f.body.len(), 1);
}

#[test]
fn should_parse_struct_impl_enum() {
    let f = parse_src(
        "struct Point { x: int, y: int }\nimpl Point { fn sum(self: Point) -> int { return self.x; } }\nenum Status { Pending, Paid }\n",
    );
    assert_eq!(f.items.len(), 3);
}

#[test]
fn should_parse_guard_and_if_let() {
    let f = parse_src(
        "fn f() -> int { guard let x = g() else { return -1; } if let y = h() { println(y); } return x; }\n",
    );
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_switch_and_select() {
    let f = parse_src(
        "fn f(code: int) { switch code { case 200 { println(\"ok\"); } default { println(\"x\"); } } }\n",
    );
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_generics_and_fn_values() {
    let f = parse_src(
        "struct Box[T] { v: T }\nfn first[T](xs: [T]) -> T { return xs[0]; }\nlet f: fn(int) -> int = double;\n",
    );
    assert_eq!(f.items.len(), 3);
}

#[test]
fn should_recover_from_broken_code() {
    let toks = lex("fn broken( { let x = ; } fn ok() { return 1; }").unwrap();
    let (file, errors) = parse(toks);
    assert!(!errors.is_empty());
    // Recovery still finds the second function.
    assert!(file
        .items
        .iter()
        .any(|i| matches!(i, slang_syntax::Item::Fn(f) if f.name == "ok")));
}

#[test]
fn should_parse_gc_struct_extern_and_link() {
    // Regression: the `gc`/`extern` arms once ate `struct`/`fn` and then
    // the sub-parser ate the declared name instead.
    let f = parse_src(
        "pub gc struct Value {\n    kind: int,\n    document: opt[Document],\n}\nlink \"sqlite3\";\nextern fn sqlite3_libversion() -> str;\n",
    );
    assert_eq!(f.items.len(), 3);
    assert!(
        matches!(&f.items[0], slang_syntax::Item::Struct(s) if s.name == "Value" && s.gc && s.pub_)
    );
    assert!(matches!(&f.items[1], slang_syntax::Item::Link { .. }));
    assert!(
        matches!(&f.items[2], slang_syntax::Item::Fn(f) if f.name == "sqlite3_libversion" && f.extern_)
    );
}

#[test]
fn should_parse_map_value_after_bracket() {
    let f = parse_src("struct C {\n    params: map[str]str,\n    counts: map[str]int,\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_open_slices() {
    let f = parse_src("fn f(b: bytes) -> bytes {\n    return b[4..] + b[..2] + b[1..3];\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_assignment_first_if_body() {
    // Regression: `if b { s = 1; }` was read as struct literal `b { s = 1 }`.
    let f = parse_src("fn f(b: bool) {\n    let s = \"false\";\n    if b {\n        s = \"true\";\n    }\n    while b {\n        s = \"x\";\n    }\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_still_parse_colon_struct_literals() {
    let f = parse_src(
        "fn f() {\n    let p = Point { x: 1, y: 2 };\n    let q = Box[int] { v: 3 };\n}\n",
    );
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_borrow_link_wire_until_types() {
    let f = parse_src("fn read_frame(c: &mut link, buf: wire, d: until) -> result[int, str] {\n    return ok(1);\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_generic_struct_literal_as_call_arg() {
    let f = parse_src("fn f() {\n    push(q, Job[S] { name: n, done: false });\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_dotted_struct_literal() {
    let f = parse_src("fn f() {\n    return ok(httpc.Request { method: m, url: u });\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_deref_and_borrow_mut() {
    let f = parse_src("fn f(c: Conn) {\n    send(&mut *c);\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_field_access_before_block() {
    let f = parse_src("fn f() {\n    if !peer.allow_dms {\n        return 1;\n    }\n}\n");
    assert_eq!(f.items.len(), 1);
}

#[test]
fn should_parse_blocking_extern_fn() {
    let f = parse_src(
        "blocking extern fn slow(ms: i32) -> i32;\nextern fn fast();\nlet blocking = 7;\nblocking = blocking + 1;\n",
    );
    assert!(matches!(&f.items[0], slang_syntax::Item::Fn(f) if f.extern_ && f.blocking));
    assert!(matches!(&f.items[1], slang_syntax::Item::Fn(f) if f.extern_ && !f.blocking));
    assert_eq!(f.body.len(), 1);
}

#[test]
fn should_reject_blocking_slang_fn_and_recover() {
    let toks = slang_syntax::lex("blocking fn f() {}\nfn g() {}\n").unwrap();
    let (f, errors) = slang_syntax::parse(toks);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message.contains("blocking extern fn"));
    assert_eq!(f.items.len(), 2);
}

#[test]
fn should_parse_extern_struct_tags_and_include() {
    let f = parse_src(
        "include \"time.h\";\nextern struct Tm `c:\"struct tm\"` {\n    sec: i32 `c:\"tm_sec\"`,\n    pad: [u8; 16],\n    done: extern fn(rawptr, i32),\n}\nlet include = 1;\ninclude = 2;\n",
    );
    assert!(
        matches!(&f.items[0], slang_syntax::Item::Include { header, .. } if header == "time.h")
    );
    let slang_syntax::Item::Struct(s) = &f.items[1] else {
        panic!("not a struct: {:?}", f.items[1]);
    };
    assert!(s.extern_ && s.tag.as_deref() == Some("c:\"struct tm\""));
    assert_eq!(s.fields[0].tag.as_deref(), Some("c:\"tm_sec\""));
    assert!(matches!(
        s.fields[1].ty.kind,
        slang_syntax::TypeKind::Fixed(_, 16)
    ));
    assert!(matches!(
        s.fields[2].ty.kind,
        slang_syntax::TypeKind::Fn { extern_: true, .. }
    ));
    assert_eq!(f.body.len(), 1);
}

#[test]
fn should_parse_exported_fn_with_a_body() {
    let f = parse_src("extern fn twice(n: int) -> int { return n * 2; }\nfn g() {}\n");
    assert!(matches!(&f.items[0], slang_syntax::Item::Fn(f) if f.extern_ && f.body.is_some()));
    assert_eq!(f.items.len(), 2);
}

#[test]
fn should_reject_what_slangc_rejects_and_recover() {
    for (src, want) in [
        (
            "struct S `c:\"s\"` { a: int }\nfn g() {}\n",
            "only an extern struct",
        ),
        ("extern struct S { }\nfn g() {}\n", "has no fields"),
        (
            "extern struct S[T] { a: T }\nfn g() {}\n",
            "cannot have type",
        ),
        (
            "extern struct S { a: [u8; 0] }\nfn g() {}\n",
            "from 1 to 65536",
        ),
        ("extern struct S { a: [u8; n] }\nfn g() {}\n", "a number"),
        (
            "blocking extern fn f() { }\nfn g() {}\n",
            "may wait as it is",
        ),
        ("include \"\";\nfn g() {}\n", "include takes a C header"),
    ] {
        let (f, errors) = slang_syntax::parse(slang_syntax::lex(src).unwrap());
        assert!(errors[0].message.contains(want), "{src}: {errors:?}");
        assert!(
            f.items
                .iter()
                .any(|i| matches!(i, slang_syntax::Item::Fn(f) if f.name == "g")),
            "{src}"
        );
    }
    assert!(slang_syntax::lex("struct S { a: int `json }\n").is_err());
}

#[test]
fn should_parse_defer_as_a_statement() {
    let f = parse_src("fn f() { defer c.drop(h); defer close(fd); }");
    let slang_syntax::Item::Fn(f) = &f.items[0] else {
        panic!("fn")
    };
    let body = &f.body.as_ref().unwrap().stmts;
    assert_eq!(body.len(), 2);
    assert!(body
        .iter()
        .all(|s| matches!(s, slang_syntax::Stmt::Defer { .. })));
    let (_, errors) = parse(lex("fn f() { defer x; }").unwrap());
    assert!(errors[0]
        .to_string()
        .contains("requires a function or method call"));
}

#[test]
fn should_read_a_whole_expression_after_a_range() {
    let f = parse_src("for i in a + 1..n - 1 { g(i); }\nfor i in 0..=len(xs) * 2 + 1 { g(i); }\n");
    let slang_syntax::Stmt::ForRange { end, .. } = &f.body[0] else {
        panic!("range")
    };
    assert!(matches!(&end.kind, slang_syntax::ExprKind::Binary { op, .. } if op == "-"));
    assert_eq!(f.body.len(), 2);
}

#[test]
fn should_parse_else_error_binding() {
    use slang_syntax::Stmt;
    let src = "guard let a = r else |e| { panic(e); }\n\
               if let b = r { f(b); } else |why| { f(why); }\n\
               guard let c = r else let old = err_of(r) { panic(old); }\n";
    let f = parse_src(src);
    let [Stmt::GuardLet {
        err_name: Some(e),
        err_span: Some(span),
        err_expr: None,
        ..
    }, Stmt::IfLet {
        err_name: Some(why),
        err_expr: None,
        else_: Some(_),
        ..
    }, Stmt::GuardLet {
        err_name: Some(old),
        err_expr: Some(_),
        ..
    }] = f.body.as_slice()
    else {
        panic!("{:?}", f.body);
    };
    assert_eq!(
        (e.as_str(), why.as_str(), old.as_str()),
        ("e", "why", "old")
    );
    assert_eq!(&src[span.offset..span.offset + span.len], "e");
}

#[test]
fn should_reject_malformed_else_binding_and_keep_the_statement() {
    // The same shapes as slang's `tests/fail_guard_else_bind_*`.
    for (bind, want) in [
        ("||", "empty error binding"),
        ("| |", "expected an error variable name"),
        ("|in|", "expected an error variable name"),
        ("|5|", "expected an error variable name"),
        ("|e", "expected closing '|'"),
        ("|", "expected an error variable name"),
    ] {
        for head in ["guard let x = r", "if let x = r { }"] {
            let src = format!("fn f() {{\n    {head} else {bind} {{ return; }}\n    g();\n}}\n");
            let (f, errors) = parse(lex(&src).unwrap());
            assert_eq!(errors.len(), 1, "{src}: {errors:?}");
            assert!(errors[0].message.contains(want), "{src}: {errors:?}");
            let slang_syntax::Item::Fn(func) = &f.items[0] else {
                panic!("{src}");
            };
            assert_eq!(func.body.as_ref().unwrap().stmts.len(), 2, "{src}");
        }
    }
}
