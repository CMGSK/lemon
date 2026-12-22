mod engines;

use std::collections::{HashMap, HashSet};

use gpui_kit::base::input::HighlightStyleResolver;
use gpui_kit::component::Rope;
use gpui_kit::{App, EntityId, Global, HighlightStyle, Hsla, SharedString};

use engines::Engines;

use super::rich::{Rich, RichBuilder, SpanKind};
use lemon_theme::tokens::Tokens;

const GENERATION_LIMIT: usize = 256;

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

fn highlight(grammar: &'static str, code: &str, palette: &Palette, engines: &Engines) -> Rich {
    let styles = engines.with(grammar, |highlighter| {
        highlighter.update(None, &Rope::from_str(code), None);
        highlighter.styles(&(0..code.len()), palette)
    });
    let mut out = RichBuilder::default();
    let mut at = 0;
    for (range, style) in styles {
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

pub fn cached(
    language: Option<&SharedString>,
    code: &SharedString,
    view: EntityId,
    cx: &mut App,
) -> Rich {
    let Some(grammar) = language.and_then(|language| grammar(language)) else {
        return Rich::plain(code.clone());
    };
    let palette = Palette::new(Tokens::get(cx));
    let cache = cx.default_global::<Cache>();
    let key = (grammar, code.clone());
    let known = cache.get(&key);
    if let Some((colors, rich)) = &known
        && *colors == palette
    {
        return rich.clone();
    }
    let waiting = cache.loading.entry(key.clone()).or_default();
    let loading = !waiting.is_empty();
    waiting.insert(view);
    if !loading {
        load(key, palette, cx);
    }
    known.map_or_else(|| Rich::plain(code.clone()), |(_, rich)| rich)
}

fn load(key: Key, palette: Palette, cx: &mut App) {
    let engines = cx.default_global::<Cache>().engines.clone();
    let (grammar, code) = key.clone();
    let rich = cx
        .background_executor()
        .spawn(async move { highlight(grammar, &code, &palette, &engines) });
    cx.spawn(async move |cx| {
        let rich = rich.await;
        cx.update(|cx| {
            let cache = cx.default_global::<Cache>();
            let waiting = cache.loading.remove(&key).unwrap_or_default();
            cache.insert(key, (palette, rich));
            waiting.into_iter().for_each(|view| cx.notify(view));
        });
    })
    .detach();
}

type Key = (&'static str, SharedString);
type Colored = (Palette, Rich);

#[derive(Default)]
struct Cache {
    current: HashMap<Key, Colored>,
    previous: HashMap<Key, Colored>,
    loading: HashMap<Key, HashSet<EntityId>>,
    engines: Engines,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Colored> {
        if let Some(found) = self.current.get(key) {
            return Some(found.clone());
        }
        let found = self.previous.remove(key)?;
        self.insert(key.clone(), found.clone());
        Some(found)
    }

    fn insert(&mut self, key: Key, colored: Colored) {
        if self.current.len() >= GENERATION_LIMIT {
            self.previous = std::mem::take(&mut self.current);
        }
        self.current.insert(key, colored);
    }
}

impl Global for Cache {}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::{TestAppContext, blue, div, green, red};

    use super::*;
    use crate::test_support::show;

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
        let rich = highlight("rust", code, &palette(), &Engines::default());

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
    fn a_reused_highlighter_colours_like_a_new_one() {
        let snippets = [
            ("rust", "fn main() { let s = \"hi\"; }"),
            (
                "rust",
                "// a comment\nstruct A { b: u32 }\n\nfn long() -> bool { true }",
            ),
            ("rust", "x"),
            ("typescript", "const a: number = 1;"),
            ("rust", "fn main() { let s = \"hi\"; }"),
            (
                "typescript",
                "export class B<T> { c?: string }\nconst d = `e ${1 + 2}`;",
            ),
            ("rust", ""),
            ("rust", "fn main() { let s = 'c'; }"),
            ("javascript", "const re = /a+/g; // done"),
            ("javascript", "/** @type {x} */ let y = null"),
        ];
        let reused = Engines::default();
        for (grammar, code) in snippets {
            assert_eq!(
                highlight(grammar, code, &palette(), &reused),
                highlight(grammar, code, &palette(), &Engines::default()),
                "{grammar}: {code}"
            );
        }
    }

    fn drawn(language: Option<&'static str>, cx: &mut TestAppContext) -> Vec<Rich> {
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let seen = drawn.clone();
        let (_, cx) = show(
            move |window, cx| {
                let language = language.map(SharedString::from);
                let code = "let a = 1;".into();
                let rich = cached(language.as_ref(), &code, window.current_view(), cx);
                seen.borrow_mut().push(rich);
                div()
            },
            cx,
        );
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        drawn.take()
    }

    #[gpui_kit::test]
    fn code_is_drawn_plain_until_its_colours_are_ready(cx: &mut TestAppContext) {
        let drawn = drawn(Some("rust"), cx);
        let (first, last) = (drawn.first().unwrap(), drawn.last().unwrap());

        assert_eq!(*first, Rich::plain("let a = 1;"));
        assert_eq!(last.text, first.text);
        assert!(!last.spans.is_empty());
    }

    #[gpui_kit::test]
    fn an_unknown_or_missing_language_stays_plain(cx: &mut TestAppContext) {
        for language in [Some("brainfuck"), None] {
            for rich in drawn(language, cx) {
                assert_eq!(rich, Rich::plain("let a = 1;"));
            }
        }
    }
}
