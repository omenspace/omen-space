use super::{en, es, it, tr, zh};

// The GUI substitutes both {} and named tokens using str::replace.
// Translations may reorder tokens but must preserve their spelling and count.
fn placeholders(mut text: &str) -> Result<Vec<&str>, &'static str> {
    let mut tokens = Vec::new();
    while let Some(pos) = text.find(['{', '}']) {
        let tail = &text[pos..];
        let body = tail.strip_prefix('{').ok_or("unexpected closing brace")?;
        let (name, rest) = body.split_once('}').ok_or("unclosed placeholder")?;
        if name.contains('{') {
            return Err("nested placeholder");
        }
        tokens.push(name);
        text = rest;
    }
    tokens.sort_unstable();
    Ok(tokens)
}

#[test]
fn check_gui_translations() {
    let mut errors = Vec::new();
    for (lang, entries) in [
        ("tr", tr::ENTRIES),
        ("es", es::ENTRIES),
        ("it", it::ENTRIES),
        ("zh", zh::ENTRIES),
    ] {
        let mut review = Vec::new();
        for &(key, value) in entries {
            // The existing parity test reports missing, extra and duplicate keys.
            let Some(source) = en::translate(key) else {
                continue;
            };
            let expected = placeholders(source);
            let actual = placeholders(value);
            if expected.is_err() || actual != expected {
                errors.push(format!(
                    "{lang}/{key}: English {expected:?}, translation {actual:?}"
                ));
            }
            // Product names and technical terms legitimately match, so report
            // identical phrases for human review without failing the build.
            if value.trim() == source.trim() && source.split_whitespace().count() >= 3 {
                review.push(key);
            }
        }
        if !review.is_empty() {
            println!(
                "{lang}: review phrases identical to English: {}",
                review.join(", ")
            );
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn tokens_preserve_multiplicity_and_allow_reordering() {
    assert_eq!(placeholders("{} {x} {x}"), Ok(vec!["", "x", "x"]));
    assert_eq!(placeholders("{b} {a}"), placeholders("{a} {b}"));
    assert_ne!(placeholders("{time}"), placeholders("{t}"));
    assert_ne!(placeholders("{} {}"), placeholders("{}"));
    for bad in ["{x", "x}", "{{x}", "{x}}"] {
        assert!(placeholders(bad).is_err());
    }
}
