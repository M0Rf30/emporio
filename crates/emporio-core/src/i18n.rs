//! Translations: Fluent files in the workspace-root `i18n/<lang>/emporio.ftl`, embedded in the
//! binary. [`fl!`](crate::fl) looks a message up in the language picked by [`select`].

use std::sync::LazyLock;

use i18n_embed::{
    DefaultLocalizer, LanguageLoader, Localizer,
    fluent::{FluentLanguageLoader, fluent_language_loader},
};
use rust_embed::RustEmbed;

/// Selects `language` (a tag such as `it`), or with `None` the desktop's preferred languages
/// (the locale environment). English is the fallback either way.
pub fn select(language: Option<&str>) {
    let requested = match language.map(str::parse::<i18n_embed::unic_langid::LanguageIdentifier>) {
        Some(Ok(tag)) => vec![tag],
        Some(Err(e)) => {
            log::warn!("unknown language {language:?}: {e}");
            i18n_embed::DesktopLanguageRequester::requested_languages()
        }
        None => i18n_embed::DesktopLanguageRequester::requested_languages(),
    };
    if let Err(e) = localizer().select(&requested) {
        log::error!("loading translations: {e}");
    }
    // Newly loaded bundles start with isolation marks; see `LANGUAGE_LOADER`.
    LANGUAGE_LOADER.set_use_isolating(false);
}

/// The tags of the embedded translations, English first.
pub fn available_languages() -> Vec<String> {
    let mut tags: Vec<String> = LANGUAGE_LOADER
        .available_languages(&Localizations)
        .unwrap_or_default()
        .iter()
        .map(ToString::to_string)
        .collect();
    tags.sort_by_key(|t| (t != "en", t.clone()));
    tags
}

/// A language's own name, which is what a language picker shows whatever the current
/// language is; the tag when there is no name for it.
pub fn language_name(tag: &str) -> String {
    match tag {
        "en" => "English",
        "it" => "Italiano",
        other => other,
    }
    .to_owned()
}

fn localizer() -> Box<dyn Localizer> {
    Box::from(DefaultLocalizer::new(&*LANGUAGE_LOADER, &Localizations))
}

#[derive(RustEmbed)]
#[folder = "../../i18n/"]
struct Localizations;

pub static LANGUAGE_LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader: FluentLanguageLoader = fluent_language_loader!();
    loader
        .load_fallback_language(&Localizations)
        .expect("the English messages are embedded");
    // Values go into labels painted as plain text, where isolation marks show as stray glyphs.
    loader.set_use_isolating(false);
    loader
});

/// A translated message by id, with optional `name = value` arguments.
#[macro_export]
macro_rules! fl {
    ($id:literal) => {{
        i18n_embed_fl::fl!($crate::i18n::LANGUAGE_LOADER, $id)
    }};
    ($id:literal, $($args:expr),*) => {{
        i18n_embed_fl::fl!($crate::i18n::LANGUAGE_LOADER, $id, $($args),*)
    }};
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fluent_syntax::{ast, parser};
    use i18n_embed::LanguageLoader;

    use super::*;

    /// Message id → its `$variables`; panics on a syntax error, which the loader would skip.
    fn messages(tag: &str) -> BTreeMap<String, Vec<String>> {
        fn pattern(p: &ast::Pattern<&str>, out: &mut Vec<String>) {
            for el in &p.elements {
                if let ast::PatternElement::Placeable { expression } = el {
                    expr(expression, out);
                }
            }
        }
        fn expr(e: &ast::Expression<&str>, out: &mut Vec<String>) {
            match e {
                ast::Expression::Inline(ast::InlineExpression::VariableReference { id }) => {
                    out.push(id.name.to_owned())
                }
                ast::Expression::Inline(ast::InlineExpression::Placeable { expression }) => {
                    expr(expression, out)
                }
                ast::Expression::Select { selector, variants } => {
                    expr(&ast::Expression::Inline(selector.clone()), out);
                    for v in variants {
                        pattern(&v.value, out);
                    }
                }
                ast::Expression::Inline(_) => {}
            }
        }
        let file = Localizations::get(&format!("{tag}/emporio.ftl")).unwrap();
        let text = std::str::from_utf8(&file.data).unwrap();
        let resource = parser::parse(text).unwrap_or_else(|(_, e)| panic!("{tag}: {e:?}"));
        resource
            .body
            .iter()
            .filter_map(|entry| match entry {
                ast::Entry::Message(m) => {
                    let mut v = Vec::new();
                    if let Some(p) = &m.value {
                        pattern(p, &mut v);
                    }
                    v.sort();
                    v.dedup();
                    Some((m.id.name.to_owned(), v))
                }
                _ => None,
            })
            .collect()
    }

    /// A dropped message or placeholder shows English, or nothing, to the user.
    #[test]
    fn every_translation_has_the_english_messages_and_placeholders() {
        let en = messages("en");
        let langs = LANGUAGE_LOADER.available_languages(&Localizations).unwrap();
        assert!(langs.len() > 1, "only {langs:?}");
        for lang in langs.iter().map(ToString::to_string).filter(|t| t != "en") {
            let tr = messages(&lang);
            for (id, vars) in &en {
                assert_eq!(tr.get(id), Some(vars), "{lang}: `{id}`");
            }
            assert_eq!(tr.len(), en.len(), "{lang} has extra messages");
        }
    }

    fn rust_sources(dir: &std::path::Path, out: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }

    /// A message no code references is dead translation work.
    #[test]
    fn every_english_message_is_referenced_from_rust() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut src = String::new();
        rust_sources(&crates.join("emporio-core/src"), &mut src);
        rust_sources(&crates.join("emporio-gpui/src"), &mut src);
        let unused: Vec<_> = messages("en")
            .into_keys()
            .filter(|id| !src.contains(&format!("\"{id}\"")))
            .collect();
        assert!(unused.is_empty(), "unreferenced: {unused:?}");
    }
}
