//! Code blocks coloured by tree-sitter, in the theme's tints.

use std::collections::HashMap;

use gpui_kit::base::input::HighlightStyleResolver;
use gpui_kit::component::Rope;
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::{App, Global, HighlightStyle, Hsla, SharedString};

use super::rich::{Rich, RichBuilder, SpanKind};
use crate::design::tokens::Tokens;

/// Blocks kept per generation of the cache.
const GENERATION_LIMIT: usize = 256;

/// The grammar a fence's language names, by the names people write.
pub fn grammar(language: &str) -> Option<&'static str> {
    Some(match language.to_ascii_lowercase().as_str() {
        "rust" | "rs" => "rust",
        "javascript" | "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "typescript" | "ts" | "mts" | "cts" => "typescript",
        "python" | "py" | "python3" => "python",
        "bash" | "sh" | "shell" | "zsh" | "console" => "bash",
        "json" | "jsonc" | "json5" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "c" | "h" => "c",
        "go" | "golang" => "go",
        _ => return None,
    })
}

/// The colour of each kind of token.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub keyword: Hsla,
    pub string: Hsla,
    pub comment: Hsla,
    pub function: Hsla,
    pub kind: Hsla,
    pub number: Hsla,
    pub property: Hsla,
    pub tag: Hsla,
}

impl Palette {
    pub fn new(tokens: &Tokens) -> Self {
        let tint = |hue| tokens.tint(hue).1;
        Self {
            keyword: tint(280.),
            string: tint(100.),
            comment: tokens.ink_faint,
            function: tint(210.),
            kind: tint(35.),
            number: tint(15.),
            property: tint(190.),
            tag: tint(340.),
        }
    }

    fn color(&self, capture: &str) -> Option<Hsla> {
        let class = capture.split('.').next().unwrap_or(capture);
        Some(match class {
            "keyword" | "operator" | "conditional" | "repeat" | "include" | "exception" => {
                self.keyword
            }
            "string" | "char" | "character" | "escape" => self.string,
            "comment" => self.comment,
            "function" | "method" | "constructor" => self.function,
            "type" | "namespace" | "module" => self.kind,
            "number" | "float" | "boolean" | "constant" => self.number,
            "property" | "field" | "label" => self.property,
            "attribute" | "tag" | "label.tag" => self.tag,
            _ => return None,
        })
    }
}

impl HighlightStyleResolver for Palette {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        self.color(name).map(|color| HighlightStyle {
            color: Some(color),
            ..Default::default()
        })
    }
}

/// `code` with its tokens coloured, or plain when the language has no grammar.
pub fn highlight(language: Option<&str>, code: &str, palette: &Palette) -> Rich {
    let Some(grammar) = language.and_then(grammar) else {
        return Rich::plain(code.to_owned());
    };
    let rope = Rope::from_str(code);
    let mut highlighter = SyntaxHighlighter::new(grammar);
    highlighter.update(None, &rope, None);
    let mut out = RichBuilder::default();
    let mut at = 0;
    for (range, style) in highlighter.styles(&(0..code.len()), palette) {
        let range = range.start.max(at)..range.end.min(code.len());
        if range.is_empty()
            || !code.is_char_boundary(range.start)
            || !code.is_char_boundary(range.end)
        {
            continue;
        }
        out.push_str(&code[at..range.start]);
        let start = out.len();
        out.push_str(&code[range.clone()]);
        if let Some(color) = style.color {
            out.span(start, SpanKind::Color(color));
        }
        at = range.end;
    }
    out.push_str(&code[at..]);
    out.finish()
}

/// [`highlight`] once per block of code and theme.
pub fn cached(language: Option<&SharedString>, code: &SharedString, cx: &mut App) -> Rich {
    let palette = Palette::new(Tokens::get(cx));
    let key = (language.cloned(), code.clone());
    let cache = cx.default_global::<Cache>();
    if let Some((cached, rich)) = cache.current.get(&key)
        && *cached == palette
    {
        return rich.clone();
    }
    let rich = match cache.previous.remove(&key) {
        Some((cached, rich)) if cached == palette => rich,
        _ => highlight(language.map(|language| language.as_ref()), code, &palette),
    };
    if cache.current.len() >= GENERATION_LIMIT {
        cache.previous = std::mem::take(&mut cache.current);
    }
    cache.current.insert(key, (palette, rich.clone()));
    rich
}

type Key = (Option<SharedString>, SharedString);

#[derive(Default)]
struct Cache {
    current: HashMap<Key, (Palette, Rich)>,
    previous: HashMap<Key, (Palette, Rich)>,
}

impl Global for Cache {}

#[cfg(test)]
mod tests {
    use gpui_kit::{blue, green, red};

    use super::*;

    fn palette() -> Palette {
        let gray = gpui_kit::hsla(0., 0., 0.5, 1.);
        Palette {
            keyword: red(),
            string: green(),
            comment: gray,
            function: blue(),
            kind: gray,
            number: gray,
            property: gray,
            tag: gray,
        }
    }

    fn colored(rich: &Rich, color: Hsla) -> Vec<&str> {
        rich.spans
            .iter()
            .filter(|span| span.kind == SpanKind::Color(color))
            .map(|span| &rich.text[span.range.clone()])
            .collect()
    }

    #[test]
    fn a_known_language_gets_coloured_tokens() {
        let code = "fn main() { let s = \"hi\"; }";
        let rich = highlight(Some("rs"), code, &palette());

        assert_eq!(rich.text.as_ref(), code);
        assert!(colored(&rich, red()).contains(&"fn"), "{rich:?}");
        assert!(colored(&rich, green()).contains(&"\"hi\""), "{rich:?}");
    }

    #[test]
    fn aliases_name_their_grammar() {
        for (alias, name) in [
            ("py", "python"),
            ("TS", "typescript"),
            ("shell", "bash"),
            ("yml", "yaml"),
        ] {
            assert_eq!(grammar(alias), Some(name));
        }
    }

    #[test]
    fn an_unknown_or_missing_language_stays_plain() {
        for language in [Some("brainfuck"), None] {
            let rich = highlight(language, "fn main() {}", &palette());
            assert_eq!(rich, Rich::plain("fn main() {}"));
        }
    }
}
