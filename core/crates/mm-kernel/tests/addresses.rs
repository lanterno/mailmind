//! Addresses split and validated as Python's `email.utils.getaddresses` (strict) and `kernel.addresses` did: each
//! case's answer is what Python 3.14 gave.

use mm_kernel::addresses::{clean, getaddresses, idna_decode, idna_domain, parse_addr_list};

fn pairs(found: &[(String, String)]) -> Vec<(&str, &str)> {
    found.iter().map(|(n, a)| (n.as_str(), a.as_str())).collect()
}

#[test]
fn getaddresses_splits_as_python_strict_mode_does() {
    let none: &[(&str, &str)] = &[("", "")];
    for (given, want) in [
        ("lin@example.test", &[("", "lin@example.test")][..]),
        ("Lin Mori <lin@example.test>", &[("Lin Mori", "lin@example.test")]),
        ("not an address", &[("", "not")]),
        ("\"Mori, Lin\" <lin@example.test>", &[("Mori, Lin", "lin@example.test")]),
        ("a@b.c, d@e.f", &[("", "a@b.c"), ("", "d@e.f")]),
        ("alice@example.test <bob@example.test>", none),
        ("(comment) x@y.z", &[("comment", "x@y.z")]),
        ("x@y.z (Lin)", &[("Lin", "x@y.z")]),
        ("group: a@b.c, d@e.f;", &[("", "a@b.c"), ("", "d@e.f")]),
        ("<@route:x@y.z>", &[("", "x@y.z")]),
        ("\"q\\\"x\" <x@y.z>", &[("q\"x", "x@y.z")]),
        ("x@[1.2.3.4]", none),
        ("a@b@c.d", none),
        ("  spaced @ example.test ", &[("", "spaced@example.test")]),
        ("x.@y.z", &[("", "x.@y.z")]),
        ("Ünïcode <x@y.z>", &[("Ünïcode", "x@y.z")]),
        ("(unbalanced <x@y.z>", none),
    ] {
        assert_eq!(pairs(&getaddresses(&[given])), want, "{given:?}");
    }
}

#[test]
fn parse_addr_list_validates_and_normalizes_the_domain() {
    let ok = |given: &str| parse_addr_list(&[given]).map(|p| p.into_iter().map(|(_, a)| a).collect::<Vec<_>>());
    assert_eq!(ok("x@bücher.example"), Some(vec!["x@xn--bcher-kva.example".to_owned()]));
    assert_eq!(ok("x@xn--bcher-kva.example"), Some(vec!["x@xn--bcher-kva.example".to_owned()]));
    assert_eq!(ok("x@localhost"), Some(vec!["x@localhost".to_owned()]));
    assert_eq!(ok("a@b.c, A@B.C"), Some(vec!["a@b.c".to_owned()]), "the first of each, whatever its case");
    assert_eq!(ok(""), Some(vec![]));
    for refused in ["not an address", "x@nodot", "x@[1.2.3.4]", "a@b@c.d", "alice@example.test <bob@example.test>"] {
        assert_eq!(ok(refused), None, "{refused:?}");
    }
}

#[test]
fn idna_and_clean() {
    assert_eq!(idna_domain(Some(" Example.TEST. ")).as_deref(), Some("Example.TEST"));
    assert_eq!(idna_domain(Some("a..b")), None);
    assert_eq!(idna_domain(Some(&format!("{}.test", "a".repeat(64)))), None);
    assert_eq!(idna_decode("xn--bcher-kva.example").as_deref(), Some("bücher.example"));
    assert_eq!(clean(Some("\tLin\u{202e} Mori\u{0} ")), "Lin Mori");
}

/// #33, stated as intended: a domain that isn't ASCII is lowered and Punycode-encoded label by label, with no
/// nameprep (no NFKC, no table of prohibited characters).
///
/// A domain as keyboards, browsers and address books give it is composed already, and for those lowering is all
/// nameprep did: `BÜCHER.example` and `bücher.example` are one domain. Where the two differ, what is typed is
/// encoded as typed. A decomposed spelling (`u` and a combining diaeresis) or fullwidth letters make a name no
/// registry holds, since a registered label is normalized, so the send fails as one to any mistyped domain does and
/// nothing is delivered elsewhere. `ß` stays `ß`, as today's IDNA (2008) and the registries that take it have it,
/// where nameprep made it `ss`, another domain. Doing more would take Unicode's normalization tables, which is a
/// dependency this crate doesn't have for the sake of a spelling people don't type.
#[test]
fn a_domain_that_isnt_ascii_is_lowered_and_encoded_as_typed_with_no_nameprep() {
    let ascii = |domain: &str| idna_domain(Some(domain));
    assert_eq!(ascii("bücher.example").as_deref(), Some("xn--bcher-kva.example"));
    assert_eq!(ascii("BÜCHER.Example").as_deref(), Some("xn--bcher-kva.Example"), "lowered where it isn't ASCII");
    // Decomposed, it is another name, and says so when read back: never the composed domain's.
    let decomposed = ascii("bu\u{308}cher.example").unwrap();
    assert!(decomposed.starts_with("xn--") && decomposed != "xn--bcher-kva.example", "{decomposed}");
    assert_eq!(idna_decode(&decomposed).as_deref(), Some("bu\u{308}cher.example"));
    // Fullwidth letters are not folded to ASCII's.
    let fullwidth = ascii("\u{ff45}\u{ff58}.example").unwrap();
    assert!(fullwidth.starts_with("xn--") && fullwidth != "ex.example", "{fullwidth}");
    // The sharp s is kept, as IDNA 2008 keeps it.
    assert_eq!(ascii("straße.example").as_deref(), Some("xn--strae-oqa.example"));
    // What can't be a label is still refused.
    assert_eq!(ascii("bücher..example"), None);
    assert_eq!(ascii("xn--bücher.example"), None);
}
