use slang_syntax::{lex, TokenKind};

#[test]
fn should_lex_hello_program() {
    let toks = lex("let n = 10;\nprintln(\"hi ${n}\");\n").unwrap();
    assert_eq!(toks[0].kind, TokenKind::KwLet);
    assert_eq!(toks[1].kind, TokenKind::Ident);
    assert_eq!(toks[2].kind, TokenKind::Assign);
    assert_eq!(toks[3].kind, TokenKind::Int);
    assert_eq!(toks[3].int_val, 10);
}

#[test]
fn should_flag_big_u64_literal() {
    let toks = lex("let mask = 18446744073709551615;").unwrap();
    let int = toks.iter().find(|t| t.kind == TokenKind::Int).unwrap();
    assert!(int.big_u64);
}

#[test]
fn should_reject_overflow_literal() {
    assert!(lex("let x = 99999999999999999999999;").is_err());
}

#[test]
fn should_lex_keywords_and_types() {
    let toks = lex("fn f(a: int) -> int { return a; }").unwrap();
    assert_eq!(toks[0].kind, TokenKind::KwFn);
    assert!(toks.iter().any(|t| t.kind == TokenKind::TyInt));
    assert!(toks.iter().any(|t| t.kind == TokenKind::KwReturn));
}

#[test]
fn should_lex_ranges_and_ops() {
    let toks = lex("for k in 1..=3 { x <<= 1; y ?? 0; }").unwrap();
    assert!(toks.iter().any(|t| t.kind == TokenKind::DotDotEq));
    assert!(toks.iter().any(|t| t.kind == TokenKind::ShlEq));
    assert!(toks.iter().any(|t| t.kind == TokenKind::QuestionQuestion));
}

#[test]
fn should_lex_bytes_and_strings() {
    let toks = lex("let b = b\"hi\\x00\"; let s = \"a${x}b\";").unwrap();
    let b = toks.iter().find(|t| t.kind == TokenKind::Bytes).unwrap();
    assert_eq!(b.bytes.as_ref().unwrap(), &vec![b'h', b'i', 0]);
    let s = toks.iter().find(|t| t.kind == TokenKind::String).unwrap();
    assert!(s.text.as_ref().unwrap().contains('\x01'));
}

#[test]
fn should_skip_line_comments() {
    let toks = lex("// hello\nlet x = 1;").unwrap();
    assert_eq!(toks[0].kind, TokenKind::KwLet);
    assert_eq!(toks[0].span.line, 2);
}

#[test]
fn should_lex_reserved_type_words_as_idents() {
    // wire, until, fault, peer, trip are never produced by slang's lexer
    // (only token_type_name knows them), so they must lex as Ident and
    // stay usable as variable names.
    let toks = lex("let peer = 1; let wire = peer;").unwrap();
    assert!(toks.iter().filter(|t| t.kind == TokenKind::Ident).count() >= 3);
    assert!(!toks.iter().any(|t| t.kind == TokenKind::TyPeer));
}

#[test]
fn should_lex_float_exponents() {
    for (src, want) in [
        ("1e9", 1e9),
        ("1E-7", 1e-7),
        ("2.5e+3", 2500.0),
        ("1_000.2_5", 1000.25),
        ("1_0e1_0", 1e11),
    ] {
        let toks = lex(src).unwrap();
        assert_eq!((toks[0].kind, toks[0].float_val), (TokenKind::Float, want));
        assert_eq!((toks[0].span.len, toks.len()), (src.len(), 2), "{src}");
    }
    // `e` without digits is a name after the number, and `1..2` a range
    assert_eq!(lex("1ex").unwrap()[0].kind, TokenKind::Int);
    assert_eq!(lex("1..2").unwrap()[1].kind, TokenKind::DotDot);
    assert!(lex("1e999").unwrap_err().message.contains("too large"));
    assert!(lex("1e-999").unwrap_err().message.contains("too small"));
    assert_eq!(lex("0e-999").unwrap()[0].float_val, 0.0);
}

#[test]
fn should_lex_wide_escapes() {
    let toks = lex(r#"b"\x1b\u00e9\u{1F600}!" "\x1b[2K \u{feff}""#).unwrap();
    assert_eq!(
        toks[0].bytes.as_deref(),
        Some("\u{1b}\u{e9}\u{1F600}!".as_bytes())
    );
    assert!(toks[1].text.as_ref().unwrap().starts_with("\u{1b}[2K "));
    for (src, want) in [
        (r#""\x1""#, "two hex digits"),
        (r#""\u12""#, "four hex digits"),
        (r#""\u{}""#, "one to six"),
        (r#""\u{1234567}""#, "one to six"),
        (r#""\u{12""#, "one to six"),
        (r#""\ud800""#, "surrogate"),
        (r#""\u{110000}""#, "past U+10FFFF"),
        (r#"b"\u{"#, "one to six"),
        (r#"b"\x"#, "two hex digits"),
        (r#""\q""#, "unknown escape"),
    ] {
        let e = lex(src).unwrap_err();
        assert!(e.message.contains(want), "{src}: {}", e.message);
    }
}
