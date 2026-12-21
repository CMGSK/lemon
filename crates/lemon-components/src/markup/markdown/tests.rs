//! What messages parse to, written as an outline of the tree.

use super::*;

fn outline(source: &str) -> String {
    let blocks = parse(source);
    let parts: Vec<String> = blocks
        .iter()
        .map(|block| show_block(source, block))
        .collect();
    parts.join(" ")
}

fn line(source: &str) -> String {
    show_inlines(source, &inline(source))
}

fn show_blocks(source: &str, blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(|block| show_block(source, block))
        .collect::<Vec<_>>()
        .join(" ")
}

fn show_block(source: &str, block: &Block) -> String {
    match block {
        Block::Paragraph(content) => format!("p({})", show_inlines(source, content)),
        Block::Blank(count) => format!("blank{count}"),
        Block::Heading { level, content, .. } => {
            format!("h{level}({})", show_inlines(source, content))
        }
        Block::Subtext { content, .. } => format!("sub({})", show_inlines(source, content)),
        Block::Quote { blocks, .. } => format!("quote({})", show_blocks(source, blocks)),
        Block::Alert { kind, blocks, .. } => format!("{kind:?}({})", show_blocks(source, blocks)),
        Block::List { ordered, items } => {
            let items: Vec<String> = items
                .iter()
                .map(|item| match item.ordinal {
                    Some(ordinal) => format!("{ordinal}.({})", show_blocks(source, &item.blocks)),
                    None => format!("-({})", show_blocks(source, &item.blocks)),
                })
                .collect();
            format!(
                "{}({})",
                if *ordered { "ol" } else { "ul" },
                items.join(" ")
            )
        }
        Block::Code(code) => format!(
            "code:{}({:?})",
            code.language.as_deref().unwrap_or(""),
            code.text
        ),
        Block::Spoiler { blocks, .. } => format!("hidden({})", show_blocks(source, blocks)),
        Block::Table(table) => {
            let row = |cells: &[Vec<Inline>]| {
                cells
                    .iter()
                    .map(|cell| show_inlines(source, cell))
                    .collect::<Vec<_>>()
                    .join("|")
            };
            let rows: Vec<String> = table.rows.iter().map(|cells| row(cells)).collect();
            format!(
                "table({} / {:?} / {})",
                row(&table.header),
                table.align,
                rows.join(" / ")
            )
        }
    }
}

fn show_inlines(source: &str, nodes: &[Inline]) -> String {
    nodes.iter().map(|node| show_inline(source, node)).collect()
}

fn show_inline(source: &str, node: &Inline) -> String {
    match node {
        Inline::Text(range) | Inline::CustomEmoji { span: range, .. } => {
            source[range.clone()].to_owned()
        }
        Inline::Break(_) => "⏎".to_owned(),
        Inline::Escape(range) => source[range.start + 1..range.end].to_owned(),
        Inline::Format(format) => {
            let name = match format.style {
                Style::Strong => "b",
                Style::Emphasis => "i",
                Style::Underline => "u",
                Style::Strike => "s",
                Style::Spoiler => "spoiler",
            };
            format!("{name}[{}]", show_inlines(source, &format.children))
        }
        Inline::Code { text, .. } => format!("code[{text}]"),
        Inline::Link { label, url, .. } => format!("link[{}→{url}]", show_inlines(source, label)),
        Inline::AutoLink { url, .. } => format!("url[{}]", &source[url.clone()]),
        Inline::Mention(range) => format!("mention[{}]", &source[range.clone()]),
        Inline::Timestamp { unix, style, .. } => format!("time[{unix} {style:?}]"),
    }
}

#[test]
fn reads_emphasis_and_its_kin() {
    assert_eq!(
        line("**bold** *it* _it_ __under__ ~~gone~~"),
        "b[bold] i[it] i[it] u[under] s[gone]"
    );
    assert_eq!(line("***both***"), "i[b[both]]");
    assert_eq!(line("___both___"), "i[b[both]]");
    assert_eq!(line("||secret|| out"), "spoiler[secret] out");
}

#[test]
fn nests_different_markers() {
    assert_eq!(line("**bold *and it* here**"), "b[bold i[and it] here]");
    assert_eq!(line("*it **bold** it*"), "i[it b[bold] it]");
    assert_eq!(line("__**a** ~~b~~__"), "u[b[a] s[b]]");
    assert_eq!(line("||**x**||"), "spoiler[b[x]]");
    assert_eq!(line("**b *c***"), "b[b i[c]]");
    assert_eq!(line("__u _i___"), "u[u i[i]]");
}

#[test]
fn leaves_unclosed_markers_as_written() {
    for text in [
        "**open",
        "*open",
        "a ~~ b",
        "`code",
        "|| x",
        "** **",
        "* not it *",
    ] {
        assert_eq!(line(text), text, "{text}");
    }
}

#[test]
fn keeps_underscores_inside_words() {
    assert_eq!(line("snake_case_name"), "snake_case_name");
    assert_eq!(line("a _b_ c"), "a i[b] c");
    let underscores = format!(" {}", "_a".repeat(500));
    assert_eq!(line(&underscores), underscores);
}

#[test]
fn escapes_markers() {
    assert_eq!(line(r"\*not it\*"), "*not it*");
    assert_eq!(line(r"\\*it*"), r"\i[it]");
    assert_eq!(line(r"a\b"), r"a\b");
    assert_eq!(line(r"years\. done"), "years. done");
    assert_eq!(line(r"\```"), "```");
    assert_eq!(line(r"\<@1>"), "<@1>");
}

#[test]
fn reads_nothing_inside_code() {
    assert_eq!(line("`**x** <@1> _y_`"), "code[**x** <@1> _y_]");
    assert_eq!(line("``a ` b``"), "code[a ` b]");
    assert_eq!(line(r"`a \` b`"), "code[a ` b]");
    assert_eq!(line("`a\nb`"), "`a⏎b`");
}

#[test]
fn reads_mentions_inside_formatting() {
    assert_eq!(line("**hi <@7>**"), "b[hi mention[<@7>]]");
    assert_eq!(
        line("*<@&3> and @everyone*"),
        "i[mention[<@&3>] and mention[@everyone]]"
    );
    assert_eq!(line("<#5> <@!6>"), "mention[<#5>] mention[<@!6>]");
    assert_eq!(line("<@abc>"), "<@abc>");
}

#[test]
fn keeps_custom_emoji_as_written() {
    assert_eq!(
        line("<:big_smile_face:123> _x_"),
        "<:big_smile_face:123> i[x]"
    );
    assert_eq!(line("<a:a_b:9>"), "<a:a_b:9>");
}

#[test]
fn reads_links() {
    assert_eq!(line("see https://a.test/x."), "see url[https://a.test/x].");
    assert_eq!(line("<https://b.test>"), "url[https://b.test]");
    assert_eq!(
        line("[**docs**](https://c.test)"),
        "link[b[docs]→https://c.test]"
    );
    assert_eq!(line(&"[a ".repeat(500)), "[a ".repeat(500));
}

#[test]
fn reads_timestamps() {
    assert_eq!(line("<t:1700000000>"), "time[1700000000 ShortDateTime]");
    assert_eq!(line("<t:1700000000:R>"), "time[1700000000 Relative]");
    assert_eq!(line("<t:1700000000:x>"), "<t:1700000000:x>");
    assert_eq!(line("<t:0:R>"), "<t:0:R>");
    assert_eq!(line("<t:1:R:extra>"), "<t:1:R:extra>");
}

#[test]
fn keeps_line_breaks() {
    assert_eq!(outline("one\ntwo"), "p(one⏎two)");
    assert_eq!(outline("one\n\ntwo"), "p(one⏎⏎two)");
    assert_eq!(outline("**a\nb**"), "p(b[a⏎b])");
}

#[test]
fn reads_fenced_code() {
    assert_eq!(
        outline("```rust\nfn main() {}\n```"),
        r#"code:rust("fn main() {}\n")"#
    );
    assert_eq!(outline("```\nplain\n```"), r#"code:("plain\n")"#);
    assert_eq!(
        outline("```not a language\nx\n```"),
        r#"code:("not a language\nx\n")"#
    );
    assert_eq!(outline("```inline```"), r#"code:("inline\n")"#);
    assert_eq!(
        outline("```js\n**no** <@1>\n```"),
        r#"code:js("**no** <@1>\n")"#
    );
    assert_eq!(
        outline("look ```x``` there"),
        r#"p(look ) code:("x\n") p( there)"#
    );
    assert_eq!(outline("```\nopen"), "p(```⏎open)");
}

#[test]
fn reads_quotes() {
    assert_eq!(outline("> **a**\n> b\nc"), "quote(p(b[a]⏎b)) p(c)");
    assert_eq!(outline(">>> a\n\nb"), "quote(p(a⏎⏎b))");
    assert_eq!(outline("> > not nested"), "quote(p(> not nested))");
    assert_eq!(outline(">no space"), "p(>no space)");
}

#[test]
fn reads_alerts() {
    assert_eq!(outline("> [!NOTE]\n> read this"), "Note(p(read this))");
    assert_eq!(outline("> [!warning] careful"), "Warning(p(careful))");
    assert_eq!(outline("> [!NOPE] x"), "quote(p([!NOPE] x))");
}

#[test]
fn reads_block_spoilers() {
    assert_eq!(outline("||\nhidden **x**\n||"), "hidden(p(hidden b[x]))");
    assert_eq!(outline("||\nopen\n*x*"), "p(||⏎open⏎*x*)");
}

#[test]
fn reads_headings_and_subtext() {
    assert_eq!(
        outline("# Big\n## Less *it*\n#### Four"),
        "h1(Big) h2(Less i[it]) h4(Four)"
    );
    assert_eq!(outline("##### five"), "p(##### five)");
    assert_eq!(outline("#nospace"), "p(#nospace)");
    assert_eq!(outline("-# small print"), "sub(small print)");
    assert_eq!(
        outline("text\n# Title\n\nafter"),
        "p(text) h1(Title) p(after)"
    );
}

#[test]
fn reads_lists() {
    assert_eq!(outline("- a\n- **b**"), "ul(-(p(a)) -(p(b[b])))");
    assert_eq!(outline("3. a\n7. b"), "ol(3.(p(a)) 4.(p(b)))");
    assert_eq!(
        outline("- a\n  - b\n- c"),
        "ul(-(p(a) ul(-(p(b)))) -(p(c)))"
    );
    assert_eq!(outline("- a\n  more"), "ul(-(p(a⏎more)))");
    assert_eq!(outline(r"1\. not a list"), "p(1. not a list)");
}

#[test]
fn keeps_blank_lines_between_blocks() {
    assert_eq!(
        outline("```\nx\n```\n\n\nafter"),
        r#"code:("x\n") blank2 p(after)"#
    );
}

#[test]
fn reads_tables() {
    assert_eq!(
        outline("| a | **b** |\n|:--|--:|\n| 1 | 2 |"),
        "table(a|b[b] / [Left, Right] / 1|2)"
    );
    assert_eq!(outline("a | b\nnot a rule"), "p(a | b⏎not a rule)");
}

#[test]
fn keeps_source_offsets_inside_quotes() {
    let source = "> **bold**";
    let parsed = parse(source);
    let [Block::Quote { blocks, markers }] = parsed.as_slice() else {
        panic!("not a quote");
    };
    assert_eq!(markers, &[0..2]);
    let [Block::Paragraph(content)] = blocks.as_slice() else {
        panic!("not a paragraph");
    };
    let [Inline::Format(format)] = content.as_slice() else {
        panic!("not bold");
    };
    assert_eq!((format.span.clone(), format.inner.clone()), (2..10, 4..8));
}
