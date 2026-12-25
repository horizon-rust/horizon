//! A source with its function bodies emptied: what a reader of declarations parses.

/// `source` with the body of every declared `fn` as `{}`. A trait keeps its default bodies, which its
/// uses are read from. A type, a value or a macro call is kept whole, with any `fn` inside it. Lines
/// move: spans into the result aren't spans into the file. An error in a body goes unseen; the
/// compiler reports it.
pub(crate) fn outline(source: &str) -> String {
    let mut out = String::with_capacity(source.len() / 2);
    let (mut at, mut copied) = (shebang_end(source), 0);
    while at < source.len() {
        let end = token_end(source, at);
        let body = match &source[at..end] {
            "(" | "[" | "{" => {
                at = group_end(source, at);
                continue;
            }
            "fn" | "trait" | "mod" if !names_an_item(source, end) => None,
            "fn" | "trait" | "mod" | "impl" => body(source, end),
            "extern" => foreign_items(source, end),
            _ => None,
        };
        let Some(open) = body else {
            at = end;
            continue;
        };
        at = match &source[at..end] {
            // Attributes in the body are the function's own.
            "fn" if !has_inner_attributes(source, open + 1) => {
                out.push_str(&source[copied..open]);
                out.push_str("{}");
                copied = group_end(source, open);
                copied
            }
            "fn" | "trait" => group_end(source, open),
            // What this body holds is declared too.
            _ => open + 1,
        };
    }
    out.push_str(&source[copied..]);
    out
}

/// Whether a module walk needs `source` parsed: an item of the file is an `include!` or a module
/// other than a `#[cfg(test)]` one, or the file has inner attributes.
pub(crate) fn shapes_a_walk(source: &str) -> bool {
    let (mut at, mut test_only) = (0, false);
    while at < source.len() {
        let end = token_end(source, at);
        // Names and white space past ASCII are left to the parser.
        if !(is_literal(source, at) || source[at..end].is_ascii()) {
            return true;
        }
        match &source[at..end] {
            "mod" if !test_only => return true,
            "include" => return true,
            "#" => {
                let next = significant(source, end);
                if source[next..].starts_with('!') {
                    return true;
                }
                at = group_end(source, next);
                test_only |= &source[next..at] == "[cfg(test)]";
                continue;
            }
            // The item ends here, or its attributes are forgotten early and the file is parsed.
            ";" | "{" => test_only = false,
            _ => {}
        }
        at = match &source[at..end] {
            "(" | "[" | "{" => group_end(source, at),
            _ => end,
        };
    }
    false
}

/// Whether a comment or a string starts at `at`.
fn is_literal(source: &str, at: usize) -> bool {
    source[at..].starts_with(['/', '"', '\''])
}

/// The end of a `#!/bin/sh` line, whose quotes aren't Rust's.
fn shebang_end(source: &str) -> usize {
    let start = source.find(|c| c != '\u{feff}').unwrap_or(source.len());
    match source[start..].strip_prefix("#!") {
        Some(rest) if !rest[significant(rest, 0)..].starts_with('[') => {
            source.find('\n').unwrap_or(source.len())
        }
        _ => start,
    }
}

/// Whether the function body whose text starts at `at` opens with a `#![..]` or a `//!`.
fn has_inner_attributes(source: &str, mut at: usize) -> bool {
    loop {
        at += source[at..].len() - source[at..].trim_start_matches(is_blank).len();
        let rest = &source[at..];
        if rest.starts_with("//!") || rest.starts_with("/*!") {
            return true;
        }
        if !(rest.starts_with("//") || rest.starts_with("/*")) {
            return rest
                .strip_prefix('#')
                .is_some_and(|rest| rest[significant(rest, 0)..].starts_with('!'));
        }
        at = token_end(source, at);
    }
}

/// Whether a name follows, as in `fn name` but not in the type `fn(u8)`.
fn names_an_item(source: &str, at: usize) -> bool {
    source[significant(source, at)..].starts_with(is_word_char)
}

/// Where the body opens of the item whose header goes on at `at`; none if it ends without one.
fn body(source: &str, mut at: usize) -> Option<usize> {
    // `Grid<{ N }>`: braces inside angle brackets are an argument, not the body.
    let mut angles = 0_usize;
    while at < source.len() {
        match source.as_bytes()[at] {
            b'{' if angles == 0 => return Some(at),
            b'(' | b'[' | b'{' => {
                at = group_end(source, at);
                continue;
            }
            b';' | b')' | b']' | b'}' => return None,
            b'-' if source[at..].starts_with("->") => at += 1,
            b'<' => angles += 1,
            b'>' => angles = angles.checked_sub(1)?,
            _ => {}
        }
        at = token_end(source, at);
    }
    None
}

/// Where an `extern` block opens, whose ABI may follow at `at`; none for an `extern "C" fn`.
fn foreign_items(source: &str, at: usize) -> Option<usize> {
    let mut open = significant(source, at);
    if source[open..].starts_with(['"', 'r']) {
        open = significant(source, token_end(source, open));
    }
    source[open..].starts_with('{').then_some(open)
}

/// The end of the group that opens at `at`.
fn group_end(source: &str, mut at: usize) -> usize {
    let mut depth = 0_usize;
    while at < source.len() {
        match source.as_bytes()[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        at = token_end(source, at);
        if depth == 0 {
            break;
        }
    }
    at
}

/// The next place that is neither white space nor a comment.
fn significant(source: &str, mut at: usize) -> usize {
    loop {
        let rest = &source[at..];
        let blank = rest.len() - rest.trim_start_matches(is_blank).len();
        at += blank;
        let rest = &rest[blank..];
        if !(rest.starts_with("//") || rest.starts_with("/*")) {
            return at;
        }
        at = token_end(source, at);
    }
}

/// Whether `c` may go on a name. Past ASCII that is all but white space and a byte order mark: a
/// name may hold marks that aren't alphanumeric.
fn is_word_char(c: char) -> bool {
    if c.is_ascii() {
        c == '_' || c.is_ascii_alphanumeric()
    } else {
        !is_blank(c) && c != '\u{feff}'
    }
}

/// Rust's white space, which holds two marks `char::is_whitespace` leaves out.
fn is_blank(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}')
}

/// The end of what starts at `at`: a comment, a literal, a word (`r#fn` is one), or one character.
fn token_end(source: &str, at: usize) -> usize {
    let rest = &source[at..];
    let first = rest.chars().next().expect("a character");
    match first {
        '/' if rest.starts_with("//") => rest.find('\n').map_or(source.len(), |end| at + end),
        '/' if rest.starts_with("/*") => comment_end(source, at),
        '"' => string_end(source, at + 1),
        '\'' => quote_end(source, at),
        _ if is_word_char(first) => {
            let word = at + rest.find(|c| !is_word_char(c)).unwrap_or(rest.len());
            match (&source[at..word], source[word..].chars().next()) {
                ("r" | "br" | "cr", Some('"' | '#')) => raw_end(source, word),
                ("b" | "c", Some('"')) => string_end(source, word + 1),
                ("b", Some('\'')) => quote_end(source, word),
                _ => word,
            }
        }
        _ => at + first.len_utf8(),
    }
}

/// The end of the block comment at `at`; they nest.
fn comment_end(source: &str, at: usize) -> usize {
    let bytes = source.as_bytes();
    let (mut depth, mut end) = (0_usize, at);
    while end + 1 < bytes.len() {
        match &bytes[end..end + 2] {
            b"/*" => {
                depth += 1;
                end += 2;
            }
            b"*/" => {
                depth -= 1;
                end += 2;
                if depth == 0 {
                    return end;
                }
            }
            _ => end += 1,
        }
    }
    source.len()
}

/// The end of the string whose text starts at `at`.
fn string_end(source: &str, mut at: usize) -> usize {
    let bytes = source.as_bytes();
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'"' => return at + 1,
            _ => at += 1,
        }
    }
    source.len()
}

/// The end of a raw string whose `#`s or quote start at `at`, or of the raw name (`r#fn`) there.
fn raw_end(source: &str, at: usize) -> usize {
    let rest = &source[at..];
    let hashes = rest.len() - rest.trim_start_matches('#').len();
    let text = &rest[hashes..];
    if !text.starts_with('"') {
        return at + hashes + text.find(|c| !is_word_char(c)).unwrap_or(text.len());
    }
    let close = format!("\"{}", "#".repeat(hashes));
    text[1..]
        .find(&close)
        .map_or(source.len(), |end| at + hashes + 1 + end + close.len())
}

/// The end of the character at `at`, or of a lifetime's quote.
fn quote_end(source: &str, at: usize) -> usize {
    let mut chars = source[at + 1..].char_indices();
    match (chars.next(), chars.next()) {
        // The escaped character may itself be a quote.
        (Some((_, '\\')), Some((_, escaped))) => {
            let from = at + 2 + escaped.len_utf8();
            source[from..]
                .find('\'')
                .map_or(source.len(), |end| from + end + 1)
        }
        (Some(_), Some((end, '\''))) => at + 1 + end + 1,
        _ => at + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::ToTokens;

    #[test]
    fn bodies_are_emptied_and_declarations_kept() {
        for (source, expected) in [
            (
                "fn f() { a(); { b } } struct S { f: fn(u8) }",
                "fn f() {} struct S { f: fn(u8) }",
            ),
            (
                "impl S { const fn g(&self) -> [u8; { 2 }] { [0; 2] } }",
                "impl S { const fn g(&self) -> [u8; { 2 }] {} }",
            ),
            ("fn f() -> G<{ N }> { x }", "fn f() -> G<{ N }> {}"),
            (
                "fn f<F: Fn() -> A>(f: F) -> G<{ N > 1 }, [u8; (N < 2) as usize]> { x }",
                "fn f<F: Fn() -> A>(f: F) -> G<{ N > 1 }, [u8; (N < 2) as usize]> {}",
            ),
            (
                "fn f() -> G<A, { N }, { M }> where A: B, { x }",
                "fn f() -> G<A, { N }, { M }> where A: B, {}",
            ),
            (
                "trait T { fn a(); fn b() { c() } } fn d() { e }",
                "trait T { fn a(); fn b() { c() } } fn d() {}",
            ),
            (
                "extern \"C\" { fn a(); } fn b() { c }",
                "extern \"C\" { fn a(); } fn b() {}",
            ),
            ("fn r#fn() { '}' } struct A;", "fn r#fn() {} struct A;"),
            (
                r##"fn f() { "}\"" ; r#"}"}"# ; b'}' ; '\'' ; '\\' ; '\u{7d}' } struct A;"##,
                "fn f() {} struct A;",
            ),
            (
                "fn f<'a>(x: &'a u8) { /* } /* } */ */ x // }\n } struct A;",
                "fn f<'a>(x: &'a u8) {} struct A;",
            ),
            (
                "// fn no() {\nstruct A; /* fn no() { */ enum B { C }",
                "// fn no() {\nstruct A; /* fn no() { */ enum B { C }",
            ),
            (
                "macro_rules! m { ($n:ident) => { fn $n() { x } } }",
                "macro_rules! m { ($n:ident) => { fn $n() { x } } }",
            ),
            (
                "type C = [u8; { const fn n() -> usize { 4 } n() }]; fn f() { x }",
                "type C = [u8; { const fn n() -> usize { 4 } n() }]; fn f() {}",
            ),
            (
                "const C: u8 = { fn n() -> u8 { 4 } n() }; m!(fn a() { b });",
                "const C: u8 = { fn n() -> u8 { 4 } n() }; m!(fn a() { b });",
            ),
            (
                "mod a { impl<T> B for C<{ N }> { fn d() { e } } } extern \"C\" fn f() { g }",
                "mod a { impl<T> B for C<{ N }> { fn d() {} } } extern \"C\" fn f() {}",
            ),
            ("fn q\u{301}fn() { x }", "fn q\u{301}fn() {}"),
            ("fn\u{200e}f() { x }", "fn\u{200e}f() {}"),
            ("\u{feff}fn f() { x }", "\u{feff}fn f() {}"),
            (
                "fn f() { // c\n # ![cfg(unix)] x } fn g() { //! Doc.\n x }",
                "fn f() { // c\n # ![cfg(unix)] x } fn g() { //! Doc.\n x }",
            ),
            ("#!/bin/it's \"\nfn f() { x }", "#!/bin/it's \"\nfn f() {}"),
            (
                "fn é() { 'é'; \"é\" } const T: u8 = { 1 };",
                "fn é() {} const T: u8 = { 1 };",
            ),
        ] {
            assert_eq!(outline(source), expected);
        }
    }

    #[test]
    fn a_walk_parses_only_files_that_may_declare_modules() {
        for plain in [
            "fn f() {}",
            "struct Model; fn modify(modulus: u8) {} // the mod API's own",
            "const A: &str = \"mod a;\"; /* mod b; */ m! { mod c; }",
            "#[cfg(test)]\nmod tests { fn t() {} }",
            "#[cfg(test)]\n#[path = \"t.rs\"]\nmod tests;",
            "const T: &str = include_str!(\"a.txt\");",
            "/// Où ?\nconst T: &str = \"é\"; fn f() { 'é'; }",
        ] {
            assert!(!shapes_a_walk(plain), "{plain}");
        }
        for declaring in [
            "mod a;",
            "pub(in crate::x) mod a { mod b; }",
            "mod r#type;",
            "mod /* c */ a;",
            "mod a // c\n;",
            "mod\u{200e}a;",
            "\u{feff}mod a;",
            "#[path = \"child.rs\"] mod q\u{301};",
            "#[cfg(test)] mod t; mod a;",
            "#[cfg(test)]\nmod t { fn f() {} }\nmod a;",
            "#[cfg(test)]\nuse x;\nmod a;",
            "#[doc = \"\n#[cfg(test)]\n#[x]\"]\nmod a;",
            "#[cfg(unix)]\nmod a;",
            "include!(\"a.rs\");",
            "include /* c */ !(\"a.rs\");",
            "#![cfg(test)]\nfn f() {}",
            "# ![cfg(test)]\nfn f() {}",
            "# /* c */ ![cfg(test)]\nfn f() {}",
            "#\u{200e}![cfg(test)]\nfn f() {}",
            "\u{200f}#\u{200f}!\u{200e}[cfg(test)]\nfn f() {}",
            "#[cfg(test)]\n#[path = \"é.rs\"]\nmod é;",
        ] {
            assert!(shapes_a_walk(declaring), "{declaring}");
        }
    }

    /// Empties what [`outline`] should: the bodies of declared functions without attributes in them.
    fn empty_declared(items: &mut [syn::Item]) {
        let empty = |attrs: &[syn::Attribute], body: &mut syn::Block| {
            if !attrs
                .iter()
                .any(|attr| matches!(attr.style, syn::AttrStyle::Inner(_)))
            {
                body.stmts.clear();
            }
        };
        for item in items {
            match item {
                syn::Item::Fn(item) => empty(&item.attrs, &mut item.block),
                syn::Item::Impl(item) => {
                    for item in &mut item.items {
                        if let syn::ImplItem::Fn(item) = item {
                            empty(&item.attrs, &mut item.block);
                        }
                    }
                }
                syn::Item::Mod(item) => {
                    if let Some((_, items)) = &mut item.content {
                        empty_declared(items);
                    }
                }
                _ => {}
            }
        }
    }

    /// The outline of each of this crate's own files declares what the file does.
    #[test]
    fn outlines_of_real_sources_parse_to_the_same_declarations() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(src).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let mut declared = syn::parse_file(&source).unwrap();
            empty_declared(&mut declared.items);
            let outlined = syn::parse_file(&outline(&source)).unwrap();
            assert_eq!(
                declared.to_token_stream().to_string(),
                outlined.to_token_stream().to_string(),
                "{}",
                path.display()
            );
        }
    }
}
