//! A `#[test]` for crates with thousands of daily tests (`#[ignore = "daily"]`, `tools/ci/ignored-tests/README.md`).
//!
//! It is the standard `#[test]`, unless the build sets `HORIZON_SKIP_DAILY_TESTS=1`, as the pull request checks do: they
//! never run a daily test. The compiler still checks a daily test then, so a change that breaks one fails as before, but
//! generates no code for it. The test stays listed as ignored, and one run anyway fails and says how to build it. The
//! daily run doesn't set the variable.
#![forbid(unsafe_code)]

use proc_macro::{Delimiter, TokenStream, TokenTree};

/// The standard `#[test]`, or a stand-in for a daily one when the build leaves those out.
///
/// Either way a daily test needs a test's signature:
///
/// ```compile_fail,test_harness
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// fn takes_an_argument(_: i32) {}
/// ```
///
/// ```compile_fail,test_harness
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// fn returns_a_number() -> u32 {
///     0
/// }
/// ```
///
/// ```compile_fail,test_harness
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// #[should_panic]
/// fn panics_with_a_result() -> Result<(), String> {
///     panic!()
/// }
/// ```
///
/// ```compile_fail,test_harness
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// #[should_panic]
/// fn panics_and_never_returns() -> ! {
///     panic!()
/// }
/// ```
///
/// ```test_harness
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// fn returns_a_result() -> Result<(), String> {
///     Ok(())
/// }
/// ```
#[proc_macro_attribute]
pub fn test(_: TokenStream, item: TokenStream) -> TokenStream {
    if cfg!(skip_daily_tests)
        && let Some(stand_in) = daily_stand_in(item.clone())
    {
        return stand_in;
    }
    let mut out = parsed("#[::core::prelude::v1::test]");
    out.extend(item);
    out
}

fn parsed(source: &str) -> TokenStream {
    source.parse().expect("valid tokens")
}

fn group(delimiter: Delimiter, tokens: TokenStream) -> TokenTree {
    TokenTree::Group(proc_macro::Group::new(delimiter, tokens))
}

/// For an `item` with `#[ignore = "daily"]`: an ignored test of its name that holds it as an unused function, and fails.
/// A second unused function uses it as the test harness would, so its signature is still a test's.
fn daily_stand_in(item: TokenStream) -> Option<TokenStream> {
    let mut daily = false;
    let mut should_panic = false;
    // A `#[cfg]` decides about the stand-in too.
    let mut conditions = Vec::new();
    let mut function = Vec::new();
    let mut tokens = item.into_iter().peekable();
    while tokens
        .peek()
        .is_some_and(|token| matches!(token, TokenTree::Punct(mark) if mark.as_char() == '#'))
    {
        let attribute = [tokens.next()?, tokens.next()?];
        let words: Vec<String> = match &attribute[1] {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket => group
                .stream()
                .into_iter()
                .map(|token| token.to_string())
                .collect(),
            _ => return None,
        };
        match words.first().map(String::as_str) {
            Some("ignore") => daily |= words[1..] == ["=", "\"daily\""],
            // Only a test may have it, and the stand-in's panic must not pass.
            Some("should_panic") => should_panic = true,
            Some("cfg") => conditions.extend(attribute),
            _ => function.extend(attribute),
        }
    }
    if !daily {
        return None;
    }
    let mut name = None;
    while let Some(token) = tokens.next() {
        let is_fn = matches!(&token, TokenTree::Ident(word) if word.to_string() == "fn");
        function.push(token);
        if is_fn {
            name = tokens.peek().cloned();
            break;
        }
    }
    function.extend(tokens);

    let mut body = parsed("#[allow(dead_code)]");
    body.extend(function);
    // As for the standard `#[test]`: a `#[should_panic]` test returns `()`, any other what a `main` may.
    let (signature, call) = if should_panic {
        ("-> fn()", "")
    } else {
        ("-> impl ::std::process::Termination", "()")
    };
    body.extend(parsed("#[allow(dead_code)] fn __used_as_a_test()"));
    body.extend(parsed(signature));
    let mut usage = TokenStream::from(name.clone()?);
    usage.extend(parsed(call));
    body.extend([group(Delimiter::Brace, usage)]);
    body.extend(parsed(
        "::core::panic!(\"this build left the daily tests out: set HORIZON_SKIP_DAILY_TESTS=0 to build and run them\")",
    ));
    let mut out: TokenStream = conditions.into_iter().collect();
    out.extend(parsed(
        "#[::core::prelude::v1::test] #[ignore = \"daily\"] fn",
    ));
    out.extend([name?]);
    out.extend(parsed("()"));
    out.extend([group(Delimiter::Brace, body)]);
    Some(out)
}
