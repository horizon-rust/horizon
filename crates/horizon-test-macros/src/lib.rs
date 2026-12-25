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
/// ```compile_fail,test_harness
/// type Nothing = ();
///
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// #[should_panic]
/// fn panics_and_returns_an_alias() -> Nothing {
///     panic!()
/// }
/// ```
///
/// ```test_harness
/// #[horizon_test_macros::test]
/// #[ignore = "daily"]
/// #[should_panic]
/// extern "C-unwind" fn panics_with_another_abi() {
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

/// Whether `#[should_panic]` with these `words` after its name is a form the standard `#[test]` surely takes.
fn is_expectation(words: &[String]) -> bool {
    match words {
        [] => true,
        [equals, message] => equals == "=" && message.starts_with('"'),
        [list] => list.starts_with("(expected = \""),
        _ => false,
    }
}

/// For an `item` with `#[ignore = "daily"]`: an ignored test of its name that holds it as an unused function, and fails.
/// A second unused function calls it as the test harness would, so its return type is still a test's.
///
/// Only for a plain `fn name()`, with any return type but for a `#[should_panic]` test. The rest is `None`, so that the
/// standard `#[test]` accepts or refuses it: a daily test built for nothing is better than one judged differently here.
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
            Some("ignore") if !daily && words[1..] == ["=", "\"daily\""] => daily = true,
            // Only a test may have it, and the stand-in's panic must not pass.
            Some("should_panic") if !should_panic && is_expectation(&words[1..]) => {
                should_panic = true;
            }
            Some("ignore" | "should_panic") => return None,
            Some("cfg") => conditions.extend(attribute),
            _ => function.extend(attribute),
        }
    }
    if !daily {
        return None;
    }
    let signature: Vec<TokenTree> = tokens.collect();
    let [
        TokenTree::Ident(keyword),
        name @ TokenTree::Ident(_),
        TokenTree::Group(arguments),
        rest @ ..,
    ] = signature.as_slice()
    else {
        return None;
    };
    let returns_nothing =
        matches!(rest, [TokenTree::Group(body)] if body.delimiter() == Delimiter::Brace);
    if keyword.to_string() != "fn"
        || arguments.delimiter() != Delimiter::Parenthesis
        || !arguments.stream().is_empty()
        || should_panic && !returns_nothing
    {
        return None;
    }
    let name = name.clone();
    function.extend(signature);

    let mut body = parsed("#[allow(dead_code)]");
    body.extend(function);
    body.extend(parsed(
        "#[allow(dead_code)] fn __called_as_a_test() -> impl ::std::process::Termination",
    ));
    let call = [
        name.clone(),
        group(Delimiter::Parenthesis, TokenStream::new()),
    ];
    body.extend([group(Delimiter::Brace, call.into_iter().collect())]);
    body.extend(parsed(
        "::core::panic!(\"this build left the daily tests out: set HORIZON_SKIP_DAILY_TESTS=0 to build and run them\")",
    ));
    let mut out: TokenStream = conditions.into_iter().collect();
    out.extend(parsed(
        "#[::core::prelude::v1::test] #[ignore = \"daily\"] fn",
    ));
    out.extend([name]);
    out.extend(parsed("()"));
    out.extend([group(Delimiter::Brace, body)]);
    Some(out)
}
