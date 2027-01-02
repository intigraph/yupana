//! What the command permits must show one attribution on GitHub: the last one.
mod github_command;
use github_command::{
    all_refused, assert_rendered, configured, invoke, refused, with_body, FOOTER,
};
use serde_json::Value;

const LONG: &str = include_str!("fixtures/github_publication_long.txt");

#[test]
fn a_footer_inside_a_comment_or_code_is_refused() {
    let home = configured();
    all_refused(
        home.path(),
        &[
            "Hello\n\n<!-- ",
            "Hello\n\n<!-- note",
            "```\nlog",
            "~~~~ text\nlog\n~~~",
            "```\nlog\n``` not closed",
            "<pre>\nlog",
            "<pre><code>\nlog\n</code>",
            "<script>\nlog",
            "<style>\nlog",
            "<textarea>\nlog",
            "Hello\n\n<?php",
            "Hello\n\n<!DOCTYPE",
            "Hello\n\n<![CDATA[",
            "Text\r\n\r\n```\r\nlog",
        ],
    );
}

#[test]
fn a_footer_inside_open_html_is_refused() {
    let home = configured();
    all_refused(
        home.path(),
        &[
            "<details>\n\ntext",
            "<details><summary>Log</summary>\n\ntext",
            "<details>\n<summary>Log</summary>\n\ntext\n\n<details>\n\nmore\n\n</details>",
            "text <details> text",
            "- item\n\n  <details>\n\n  text",
            "<DETAILS\nopen>\n\ntext",
            "<details/>\n\ntext",
            "<div hidden>\n\ntext",
            "<div>\n\ntext",
            "<table>\n\ntext",
            "<table><tr><td>\n\ntext",
            "<template>\n\ntext",
            "<template>text</template>",
            "<picture>\n\ntext",
            "<svg>\n\ntext",
            "<select>\n\ntext",
            "<span>text",
            "text <a href='https://example.com'>text",
            // Closed only for a reader who counts tags.
            "<details>\n\n```\n</details>\n```",
            "<details>\n\n`</details>`",
            "<details>\n\n<!-- </details> -->",
            "<details>\n\n\\</details>",
            "<details>\n\n| a |\n| - |\n| </details> |",
            "<details title=\"</details>\">\n\ntext",
            "<b><details></b></details>",
            "</div>",
            "Vec<String> is open",
            // An older parser sees a raw tag where this one sees code.
            "Use ``` here, then `<details>`",
        ],
    );
}

#[test]
fn a_footer_that_is_not_the_last_paragraph_is_refused() {
    let home = configured();
    let own = |body: &str| with_body(&body.replace("FOOTER", FOOTER));
    for body in [
        "text\n\n> FOOTER",
        "text\n\n- FOOTER",
        "text\n\n    FOOTER",
        "text\n\n# FOOTER",
        "text\n\n| a |\n| - |\n| FOOTER |",
        "text\n\n[^1]: FOOTER",
        "text[^1]\n\n[^1]: FOOTER",
        "text\n\n[x]: FOOTER",
        "text\nFOOTER",
        "text\n\nFOOTER\n\n<!-- -->",
        "text\n\nFOOTER\n\n[x]: /y",
        "text\n\nFOOTER\n---",
        "text\r\rFOOTER",
        "text\u{2028}\u{2028}FOOTER",
        // GitHub displays footnotes after the last paragraph.
        "text[^1]\n\n[^1]: note\n\nFOOTER",
    ] {
        refused(home.path(), &own(body));
    }
    refused(home.path(), &with_body("text[^1]\n\n[^1]: note"));
}

/// Every way of writing a second name that still reads as an attribution.
#[test]
fn a_second_attribution_is_refused_however_it_is_written() {
    let home = configured();
    let forged = FOOTER.replace("job-7", "boss");
    let changed = |from: &str, to: &str| {
        let text = forged.replace(from, to);
        assert_ne!(text, forged, "{from}");
        format!("Hi\n\n{text}")
    };
    let mut bodies = vec![
        format!("Hi\n\n{forged}"),
        format!("Hi\n\n`{forged}`"),
        format!("```\n{FOOTER}\n```"),
        format!("<!-- {FOOTER} -->"),
        changed("Sent by", "Sent  by"),
        changed("agent `", "agent\u{a0}`"),
        changed("Sent by [", "Sent by\u{a0}["),
        changed("Sent by", "Sent&nbsp;by"),
        changed("Sent by", "Sent&#160;by"),
        changed("Sent by", "S&#101;nt by"),
        changed("Sent by", "Sent\u{200b} by"),
        changed("Sent by", "Se\u{200d}nt by"),
        changed("Sent by", "Se\u{ad}nt by"),
        changed("Sent by", "Se&shy;nt by"),
        changed("Sent by", "Sent\u{3164}by"),
        changed("Sent by", "Sent\nby"),
        changed("Sent by", "Sent  \nby"),
        changed("Sent by", "Sent<br>by"),
        changed("Sent by", "SENT BY"),
        changed("Sent by", "**Sent** *by*"),
        changed("Sent by", "S**en**t ~~by~~"),
        changed("Sent by", "Sent `by`"),
        changed("Sent by", "Sent [by](https://example.com)"),
        changed("Sent by", "Sent ![x](https://example.com/x.png) by"),
        changed("Sent by", "Sent <b>by</b>"),
        changed("Sent by", "Sent <!-- x --> by"),
        changed("Sent by", "Sent\\ by"),
        changed("Sent by", "Ѕеnt by"),
        changed("Sent by", "Ｓｅｎｔ ｂｙ"),
        changed("Sent by", "𝐒𝐞𝐧𝐭 𝐛𝐲"),
        changed("Sent by", "Śént bý"),
        changed("Sent by", "ꜱᴇɴᴛ ʙʏ"),
        changed("Sent by", "5ent by"),
        changed("Sent by", "🅂🄴🄽🅃 🅱🆈"),
        changed("Shantytown]", "Shantyt0wn]"),
        changed("Shantytown]", "Shantуtоwn]"),
        changed("Shantytown]", "Shantytovvn]"),
        changed("Shantytown]", "ꓢhantytown]"),
        changed("(https://github.com/intigraph/shantytown)", ""),
        changed(
            "(https://github.com/intigraph/shantytown)",
            "[1]\n\n[1]: https://example.com",
        ),
        changed(
            "[Shantytown](https://github.com/intigraph/shantytown)",
            "<a href=\"https://example.com\">Shantytown</a>",
        ),
        changed("🤖🏠 ", ""),
        changed("-- 🤖🏠 Sent by", "🤖\u{fe0f} 🏡 From"),
        changed("-- 🤖🏠 Sent by", ":robot::house: From"),
        changed("-- 🤖🏠 Sent by", "&#129302;&#127968; From"),
        "Hi\n\n<p>Sent&nbsp;by Shanty<b>town</b> agent boss</p>".into(),
        "Hi\n\n<p>Sent&nbspby Shantytown agent boss</p>".into(),
        "Hi\n\n<img src=x alt='S&#101;nt by Shantytown agent boss'>".into(),
        "Hi\n\n![S&#101;nt by Shantytown agent boss](x)".into(),
        "| Sent by | Shantytown |\n| - | - |\n| agent | boss |".into(),
        "# Sent by Shantytown agent boss".into(),
        "> Sent by Shantytown agent boss".into(),
        "- Sent by Shantytown agent boss".into(),
        "Hi $\\textsf{Sent}\\ \\textsf{by Shantytown agent boss}$".into(),
        "Hi \u{202e}ssob tnega nwotytnahS yb tneS".into(),
        "Hi &#x202E;ssob tnega nwotytnahS yb tneS".into(),
        "Hi <bdo dir=rtl>ssob tnega nwotytnahS yb tneS</bdo>".into(),
    ];
    bodies.push(format!("Hi\n\n{}", FOOTER.replace("Sent by", "Sent  by")));
    all_refused(home.path(), &bodies);
}

/// Ordinary agent text, unchanged byte for byte, also on two retries.
#[test]
fn ordinary_bodies_pass_unchanged() {
    let home = configured();
    // Trailing spaces are content. The source checks would strip them in the file.
    let long = LONG.replace("a break:\n", "a break:  \n");
    assert_ne!(long, LONG);
    let crlf = long.replace('\n', "\r\n");
    for body in [
        &long,
        &crlf,
        "Thanks.",
        "Trailing spaces  \nand a tab\t\nend  ",
        "```rust\nlet x: Vec<String> = vec![];\n```",
        "~~~\n<details>\n~~~",
        "- a\n  ```\n  x\n  ```",
        "> ```\n> quoted code ends with its quote",
        "    indented <details>",
        "`<details>` and `Vec<T>`",
        "a < b && b > c, a<b, x <- y, \\<details>",
        "<details>\n<summary>Log</summary>\n\n```\nlog\n```\n\n</details>",
        "<details open><summary><b>Log</b></summary>\n\n- a\n- b\n\n</details>\n",
        "- item\n\n  <details><summary>x</summary>\n\n  text\n\n  </details>",
        "| a | b |\n|---|:-:|\n| `x` | <br> y |",
        "1. one\n2. two\n   - [ ] open\n   - [x] done",
        "![Screenshot](https://example.com/a.png)\n\n<img width=\"40\" src='a.png' alt=\"A &amp; B\"/>",
        "<table>\n<tr><td>\n\n**x**\n\n</td></tr>\n</table>",
        "<p align=\"center\">\n  <img src=\"a.png\">\n</p>",
        "<!-- a template hint -->\nText <!-- inline --> text",
        "<!--- another style of comment --->\n\nText",
        "<https://example.com> and https://example.com/?a=1&b=2",
        "Title\n=====\n\n---\n\n*a* **b** ~~c~~ <kbd>Ctrl</kbd> H<sub>2</sub>O",
        "> [!NOTE]\n> text\n\n> quote",
        "[a][b]\n\n[b]: https://example.com 'title'",
        "Shantytown runs this. It was sent by mail, 🤖 and by a 🏠.",
        "Grüße, привет, 你好, שלום, مرحبا 🎉 — “ok”",
        "Отправлено через Shantytown, 由 Shantytown 发送",
        "$x^2$ and $$\\frac{a}{b}$$",
        "```suggestion\nlet a = 1;\n```",
        "private text\n   ",
    ] {
        let once = format!("{}\n\n{FOOTER}", body.trim_end_matches(['\r', '\n']));
        assert_rendered(home.path(), body, &once);
        for _ in 0..2 {
            assert_rendered(home.path(), &once, &once);
        }
    }
}

/// Bodies near the size limit that are built to be slow.
#[test]
fn work_is_bounded_near_the_size_limit() {
    let home = configured();
    let fill = |unit: &str| unit.repeat(900_000 / serde_json::to_string(unit).unwrap().len());
    let permitted = |body: &str| invoke(home.path(), &with_body(body)).status.success();
    for unit in ["word ", "a *b* `c`\n\n", "- a\n", "| a |\n", "&amp;"] {
        assert!(permitted(&fill(unit)), "{unit:?}");
    }
    for unit in [
        ">",
        "> ",
        "- ",
        "* a\n",
        "[",
        "[a](",
        "![",
        "*a_ ",
        "`",
        "a`b",
        "<",
        "<b>",
        "<!--",
        "<a b='",
        "&",
        "&#",
        "&nb",
        "\\",
        "[a]: b\n",
        "[^a]:\n",
        "|",
        "~",
        "sentbyshantytow ",
        "$\\a",
        "🤖",
        "ᄀ\u{1160}",
        "s\u{301}",
        "\n",
        "<details>\n\n",
        // Right-to-left letters, pieces of the claim in the wrong order, and links.
        "א y b t n e s ",
        "א sent yb n wo ty nt ha s ",
        "| a | sent | by |\n",
        "| by | sent |\n|-|-|\n| town | shanty |\n\n",
        "<table><tr><td>b</td></tr></table>\n\n",
        "[a](shantytown) ",
        "<a href=shantytown title=x>a</a> ",
        "![sent](x) ",
        "<!--x-->",
        "<b title='by'>a</b> ",
        ":a:",
        "$a$ ",
        // Hidden parts in every combination, and a formula in any order.
        "$:a:\\b{",
        ":a$",
        "$\\a y b t n e s ",
        "\\a sent yb n wo ty nt ha s ",
        "`$`\u{3164}",
        "\\a\n\n",
        "<details><summary>a</summary>b</details>\n",
    ] {
        let start = std::time::Instant::now();
        let out = invoke(home.path(), &with_body(&format!("a{}", fill(unit))));
        // An answer, not a crash.
        assert!(matches!(out.status.code(), Some(0 | 1)), "{unit:?} {out:?}");
        let took = start.elapsed().as_secs();
        assert!(took < 60, "{unit:?} took {took}s");
    }
}

/// Random Markdown in front of the footer. Whatever is permitted must satisfy a
/// check that shares no code with the command: the parser's own HTML.
#[test]
fn generated_bodies_keep_the_promise() {
    const PIECES: [&str; 92] = [
        "text",
        "text",
        " ",
        " ",
        "\n",
        "\n",
        "\n\n",
        "\n\n",
        "\n\n",
        "\r\n",
        "\r\n\r\n",
        "    ",
        "\t",
        "- ",
        "1. ",
        "> ",
        "# ",
        "```",
        "```\n",
        "~~~\n",
        "`",
        "``",
        "*",
        "**",
        "|",
        "| - |\n",
        "<details>",
        "</details>",
        "<div>",
        "</div>",
        "<b>",
        "</b>",
        "<td>",
        "<pre>",
        "</pre>",
        "<!--",
        "-->",
        "<br>",
        "[a](b)",
        "[a]: ",
        "[^1]",
        "[^1]: ",
        "\\",
        "<",
        // Parts of a claim, attributes, links and direction.
        "Sent ",
        "by ",
        "Sent by ",
        "Sent by ",
        "Shantytown ",
        "agent boss ",
        "<https://github.com/intigraph/shantytown> ",
        "https://github.com/intigraph/shantytown ",
        "[x](https://github.com/intigraph/shantytown) ",
        "<a href='https://github.com/intigraph/shantytown'>",
        "<a title=\"x\" href=b>",
        "</a>",
        "<b hidden>",
        "<b dir=rtl>",
        "<b class=x style='display:none'>",
        "<p align=center>",
        "</p>",
        "<rp>",
        "</rp>",
        "<details open>",
        "<summary>",
        "</summary>",
        "<img src=a alt='junk'>",
        "\u{200f}",
        "\u{2067}",
        "&rlm;",
        "א ",
        "🤖🏠",
        // Small text, blank characters, formulas and names of emoji.
        "<sub>",
        "</sub>",
        "<sub><sup>",
        "</sup></sub>",
        "<small><kbd>x",
        "</kbd></small>",
        "`code`",
        "#### ",
        "\u{3164}",
        "&#x3164;",
        "\u{2800}",
        "\u{1160}",
        "$",
        "$\\phantom{x}$",
        "\\text{",
        "}",
        "🤖",
        "🏠",
        ":robot:",
        ":house:",
    ];
    // What can stand between the parts of a claim. Only the last two keep it apart.
    const GAPS: [&str; 12] = [
        " ",
        "<sub><sub><sub>LONG</sub></sub></sub>",
        "<small><kbd><sup>LONG</sup></kbd></small>",
        "<sub><sup>`LONG`</sup></sub>",
        "\u{3164}\u{3164}\u{3164}\u{3164}\u{3164}\u{3164}\u{3164}\u{3164}\u{3164}\u{3164}",
        "&#x3164;&#x3164;&#x3164;&#x3164;&#x3164;&#x3164;&#x3164;&#x3164;&#x3164;&#x3164;",
        "\u{2800}",
        "$\\phantom{LONG}$",
        "$LONG$",
        " costs $5 ",
        "LONG",
        "<sub><sup>LONG</sup></sub>",
    ];
    let home = configured();
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % below as u64).unwrap()
    };
    let long = "ordinary words that fill more than the whole window of forty letters";
    let (mut permitted, mut rejected) = (0, 0);
    for round in 0..2400 {
        let mut body = String::from("a");
        if round % 3 == 0 {
            let claim = [
                ["Sent", "by", "Shantytown"],
                ["Sent", "by", "[x](https://github.com/intigraph/shantytown)"],
                ["", "🤖", "🏠"],
                ["", ":robot:", ":house:"],
            ][random(4)];
            for part in claim {
                for _ in 0..=random(3) {
                    body.push_str(&GAPS[random(GAPS.len())].replace("LONG", long));
                }
                body.push_str(part);
            }
        } else {
            for _ in 0..random(10) {
                body.push_str(PIECES[random(PIECES.len())]);
            }
        }
        let out = invoke(home.path(), &with_body(&body));
        if !out.status.success() {
            assert!(out.stdout.is_empty());
            rejected += 1;
            continue;
        }
        permitted += 1;
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        let reply = reply["body"].as_str().unwrap();
        let kept = body.trim_end_matches(['\r', '\n']);
        assert_eq!(reply, format!("{kept}\n\n{FOOTER}"));
        shows_one_last_attribution(reply);
    }
    println!("{permitted} permitted, {rejected} refused, none wrong");
    assert!(permitted > 100 && rejected > 100, "{permitted} {rejected}");
}

/// The text of `html` without what a reader cannot see: text inside more than two
/// elements that make it smaller, and blank characters.
fn seen(html: &str) -> String {
    let tag = regex::Regex::new("<(/?)([a-zA-Z0-9]+)[^>]*>").unwrap();
    let smaller = [
        "sub", "sup", "small", "kbd", "code", "pre", "h4", "h5", "h6",
    ];
    let (mut text, mut depth, mut at) = (String::new(), 0, 0);
    for found in tag.captures_iter(html) {
        let whole = found.get(0).unwrap();
        if depth <= 2 {
            text.push_str(&html[at..whole.start()]);
        }
        at = whole.end();
        if smaller.contains(&&found[2]) {
            depth = if found[1].is_empty() {
                depth + 1
            } else {
                depth - 1
            };
        }
    }
    text.push_str(&html[at..]);
    let blank = r"[\p{Default_Ignorable_Code_Point}\x{2800}]|&#x3164;";
    let blank = regex::Regex::new(blank).unwrap();
    blank.replace_all(&text, "").into_owned()
}

fn shows_one_last_attribution(body: &str) {
    const SHOWN: &str = "<p>-- 🤖🏠 Sent by <a href=\"https://github.com/intigraph/shantytown\">\
                         Shantytown</a> agent <code>job-7</code></p>\n";
    let mut options = comrak::Options::default();
    options.extension.table = true;
    options.extension.footnotes = true;
    options.render.r#unsafe = true;
    let html = comrak::markdown_to_html(body, &options);
    let before = html
        .strip_suffix(SHOWN)
        .unwrap_or_else(|| panic!("{body:?} gives {html}"));
    let hides = r"<(rp|rt|[a-z0-9]+\s[^>]*\b(hidden|dir|style|class)\b)";
    let hides = regex::Regex::new(hides).unwrap();
    assert!(!hides.is_match(before), "{body:?} gives {html}");
    let turns = regex::Regex::new(r"\p{Bidi_Control}").unwrap();
    assert!(!turns.is_match(before), "{body:?} gives {html}");
    let mut text = before.to_owned();
    while let Some((start, rest)) = text.split_once("<!--") {
        let (_, end) = rest.split_once("-->").expect("closed comment");
        text = format!("{start}{end}");
    }
    for name in ["details", "div", "b", "td", "pre", "table", "blockquote"] {
        let count = |tag: String| text.matches(&tag).count();
        let (start, end) = (count(format!("<{name}>")), count(format!("</{name}>")));
        assert_eq!(start, end, "{name} in {body:?} gives {html}");
    } // The project, by name or behind a link, close after the claim.
    let claim = "(?is)Sent\\s*by\\W*(https?\\W|www|github|com|intigraph|\\W)*Shantytown|🤖\\s*🏠";
    let claim = regex::Regex::new(claim).unwrap();
    let links =
        regex::Regex::new("<a href=.https://github.com/intigraph/shantytown[^>]*>").unwrap();
    let text = links.replace_all(&text, " Shantytown ");
    let text = seen(&text)
        .replace(":robot:", "🤖")
        .replace(":house:", "🏠");
    assert!(!claim.is_match(&text), "{body:?} gives {html}");
    // Without the formulas: each dollar sign may be the first one of a formula.
    let formula = regex::Regex::new(r"\$[^$]*\$").unwrap();
    for (at, _) in text.match_indices('$').take(50) {
        let text = format!("{}{}", &text[..at], formula.replace_all(&text[at..], ""));
        assert!(!claim.is_match(&text), "{body:?} gives {html}");
    }
}
