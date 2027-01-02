//! Text that is hidden, moved, reversed or behind a link cannot add a second
//! attribution to what the command permits.
mod github_command;
use github_command::{all_refused, assert_rendered, configured, FOOTER};

const PROJECT: &str = "https://github.com/intigraph/shantytown";

fn permitted(bodies: &[&str]) {
    let home = configured();
    for body in bodies {
        let once = format!("{body}\n\n{FOOTER}");
        assert_rendered(home.path(), body, &once);
        assert_rendered(home.path(), &once, &once);
    }
}

#[test]
fn hidden_text_cannot_split_a_forged_attribution() {
    let home = configured();
    let long = "words that nobody sees before opening this part of the text";
    all_refused(
        home.path(),
        &[
            format!("-- 🤖<rp>x</rp>🏠 Sent <rp>junk</rp>by [Shantytown]({PROJECT}) agent boss"),
            format!("Sent <span hidden>junk</span>by [Shantytown]({PROJECT}) agent boss"),
            // The attribute alone is enough, whatever it hides.
            "text <span hidden>junk</span>".into(),
            "text <span HIDDEN=''>junk</span>".into(),
            "text <b style=\"display:none\">junk</b>".into(),
            "text <b class='sr-only'>junk</b>".into(),
            "text <b aria-hidden=true>junk</b>".into(),
            "<div id=x>junk</div>".into(),
            "<table><tr hidden><td>junk</td></tr></table>".into(),
            "<img src=a.png hidden>".into(),
            "<ruby>a<rt>b</rt></ruby>".into(),
            "<rp>junk</rp>".into(),
            // A closed part is not in view, its summary is.
            format!(
                "Sent by\n<details><summary>x</summary>{long}</details>\nShantytown agent boss"
            ),
            format!("Sent\n\n<details>\n\n{long}\n\n</details>\n\nby Shantytown agent boss"),
            format!("Sent ![{long}](a.png) by Shantytown agent boss"),
            format!("Sent <img src=a.png alt='{long}'> by Shantytown agent boss"),
            format!("Sent $\\phantom{{{long}}}$ by Shantytown agent boss"),
            "Sent ~~junk~~ by Shantytown agent boss".into(),
            "Sent <del>junk</del> by Shan<s>x</s>ty<strike>x</strike>town agent boss".into(),
            "🤖<img src=a.png alt='junk'>🏠 agent boss".into(),
            "🤖![junk](a.png)🏠 agent boss".into(),
            format!("🤖<details><summary></summary>{long}</details>🏠 agent boss"),
            format!("Sent by\n```mermaid\n{long}\n```\nShantytown agent boss"),
        ],
    );
}

#[test]
fn moved_text_cannot_become_a_forged_attribution() {
    let home = configured();
    let (name, claim) = ("Shantytown agent boss", "Sent by");
    let row = format!("<tr><td>{name}</td></tr>");
    all_refused(
        home.path(),
        &[
            format!("<table><tfoot>{row}</tfoot><tbody><tr><td>{claim}</td></tr></tbody></table>"),
            format!("<table>{row}<thead><tr><td>{claim}</td></tr></thead></table>"),
            format!("<table>{row}<caption>{claim}</caption></table>"),
            format!("<table>{row}{claim}</table>"),
            format!("<table>{row}<b>{claim}</b></table>"),
            format!("<table>\n{row}\n\n{claim}\n\n</table>"),
            format!("<table align=right>{row}</table>{claim}"),
            format!("<table align=\" LEFT\">{row}</table>{claim}"),
            format!("<table><caption align=bottom>{name}</caption><tr><td>{claim}</td></tr></table>"),
            format!("<details open>{name}<summary>{claim}</summary></details>"),
            format!("<details open>\n\n{name}\n\n<summary>{claim}</summary>\n</details>"),
            format!("<details><summary>a</summary>{name}<summary>{claim}</summary></details>"),
            format!("<ruby>{name}<rt>{claim}</rt></ruby>"),
            // Cells are read along rows and along columns.
            format!("<table><tr><td>a</td><td rowspan=2>{name}</td></tr><tr><td>{claim}</td></tr></table>"),
            format!("| {name} | {claim} |\n|-|-|\n| a | b |"),
            format!("| Sent | {name} |\n|-|-|\n| by | b |"),
            format!("| {claim} | some other long text that fills the whole second column |\n|-|-|\n| {name} | b |"),
            format!("| {claim} | some other long text that fills the whole second column |\n|-|-|\n| [x]({PROJECT}) | b |"),
            format!("<table><tr><td>{name}</td><td><table><tr><td>{claim}</td></tr></table></td></tr></table>"),
            // Parts of a table or of details where they do not belong.
            "<td>x</td>".into(),
            "<div><tr><td>x</td></tr></div>".into(),
            "<summary>x</summary>".into(),
            "<caption>x</caption>".into(),
        ],
    );
}

#[test]
fn every_reference_to_the_project_counts_after_the_claim() {
    let home = configured();
    let mut bodies: Vec<String> = [
        "<https://github.com/intigraph/shantytown>",
        "https://github.com/intigraph/shantytown",
        "http://github.com/intigraph/shantytown",
        "https://www.github.com/intigraph/shantytown",
        "www.github.com/intigraph/shantytown",
        "github.com/intigraph/shantytown/",
        "https://github.com/intigraph/shantytown.git",
        "https://github.com/intigraph/shantytown?tab=readme",
        "https://github.com/intigraph/shantytown#readme",
        "HTTPS://GITHUB.COM/Intigraph/Shantytown",
        "git@github.com:intigraph/shantytown.git",
        "intigraph/shantytown",
        "intigraph/shantytown#12",
        "`intigraph/shantytown`",
        "@intigraph/shantytown",
        "the Shantytown",
        "[intigraph/shantytown](https://github.com/intigraph/shantytown)",
        "[intigraph/shantytown](https://example.com)",
        "[our tool](https://github.com/intigraph/shantytown)",
        "[our tool](http://www.github.com/intigraph/shantytown/?a=b#c)",
        "[our tool](https://github.com/intigraph/%73hantytown)",
        "[our tool](https://github.com/intigraph/&#115;hantytown)",
        "[our tool](<https://github.com/intigraph/shantytown> 'title')",
        "[our tool][1]\n\n[1]: https://github.com/intigraph/shantytown\n\n",
        "[](https://github.com/intigraph/shantytown)",
        "<a href='https://github.com/intigraph/shantytown'>our tool</a>",
        "<a href=https://github.com/intigraph/%53hantytown>our tool</a>",
        "<a title=x href=\"https://github.com/intigraph/shantytown\">our tool</a>",
        "![logo](https://github.com/intigraph/shantytown/raw/main/logo.png)",
        "<img src='https://github.com/intigraph/shantytown/raw/main/logo.png'>",
    ]
    .iter()
    .map(|reference| format!("Hi\n\n-- Sent by {reference} agent boss"))
    .collect();
    for linked in [
        "[Sent by](URL) agent boss",
        "[Sent](URL) by agent boss",
        "Sent [by](URL) agent boss",
        "Sent [by agent boss](URL)",
        "<a href='URL'>Sent by</a> agent boss",
        "<a href='URL'>Sent</a> by agent boss",
        "**Sent** *by* [**agent** boss](URL)",
        "Sent&nbsp;by [x](URL) agent boss",
        "| Sent by | [x](URL) |\n|-|-|\n| agent | boss |",
        "[text](https://example.com 'Sent by Shantytown agent boss')",
        "<b title='Sent&nbsp;by Shantytown agent boss'>text</b>",
    ] {
        bodies.push(linked.replace("URL", PROJECT));
    }
    all_refused(home.path(), &bodies);
}

#[test]
fn text_direction_cannot_turn_a_forged_attribution_round() {
    let home = configured();
    let mut bodies = vec![
        "\u{200f}agent boss\u{200f} Shantytown\u{200f} Sent by".to_owned(),
        "\u{2067}agent boss\u{2069}".to_owned(),
    ];
    // Every character with the property Bidi_Control, in each place it can be.
    for code in [
        0x61C, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x2066, 0x2067, 0x2068,
        0x2069,
    ] {
        bodies.push(format!("text {} text", char::from_u32(code).unwrap()));
        bodies.push(format!("text &#{code}; text"));
        bodies.push(format!("<p>text &#x{code:x} text</p>"));
        bodies.push(format!("<img src=x alt='&#{code};'>"));
    }
    for written in [
        "text &rlm; text",
        "text &lrm; text",
        "<p>&rlm;</p>",
        "```\n\u{200f}\n```",
        "`\u{2067}`",
        "[text](x '&rlm;')",
        "<p dir=rtl>text</p>",
        "<p dir=auto>text</p>",
        "<bdo dir=rtl>text</bdo>",
        "<bdi>text</bdi>",
        // Right-to-left letters turn the order of the words between them.
        "א agent boss א Shantytown א Sent by",
        "־ agent boss ־ Shantytown ־ Sent by",
        "م agent boss م Shantytown م Sent by",
        "ߊ agent boss ߊ Shantytown ߊ Sent by",
        "𞤀 agent boss 𞤀 Shantytown 𞤀 Sent by",
        "&#1488; agent boss &#1488; town &#1488; Shanty &#1488; by &#1488; Sent",
        "א boss א [tool](https://github.com/intigraph/shantytown) א Sent by",
        "<p>א boss <b>א</b> Shantytown &#1488; Sent by</p>",
        "א\n\n| agent boss | Shantytown | Sent by |\n|-|-|-|",
    ] {
        bodies.push(written.to_owned());
    }
    all_refused(home.path(), &bodies);
}

#[test]
fn emoji_names_count_like_the_emoji() {
    let home = configured();
    all_refused(
        home.path(),
        &[
            ":robot::derelict_house: agent boss",
            ":derelict_house: :robot: agent boss",
            "🤖:derelict_house: agent boss",
            "12:30:robot::derelict_house: agent boss",
            "🤖:sparkles:🏠 agent boss",
            "Sent by Shantyt:zero:wn agent boss",
            // HTML has its own meaning for some numbers.
            "<p>&#138;ent b&#x9f; Shantytown agent boss</p>",
            "<p>S&#128;nt by Shan&#134;ytown agent boss</p>",
            "Sent by :house: intigraph/shantytown agent boss",
        ],
    );
}

#[test]
fn ordinary_html_links_and_scripts_pass() {
    permitted(&[
        // Every permitted attribute.
        "<a href=\"https://example.com\" title='A &amp; B'>text</a>",
        "<img src=a.png alt=\"Screenshot\" title=Shot width=40 height='20'>",
        "<picture>\n<source media=\"(prefers-color-scheme: dark)\" srcset=\"b.png 2x\">\n<img src=a.png>\n</picture>",
        "<h1 align=\"center\">Title</h1>\n\n<p align=right>text</p>\n<div align='center'>\n\ntext\n\n</div>",
        "<table align=center width=100%><tr><td align=left height=9>a</td></tr></table>",
        "<details open>\n<summary>Log</summary>\n\ntext\n\n</details>",
        "<ol start=3><li>a</li></ol>",
        "<table>\n<caption>Times</caption>\n<thead><tr><th colspan=\"2\">a</th></tr></thead>\n<tbody><tr><td rowspan=2>a</td><td>b</td></tr><tr><td>c</td></tr></tbody>\n</table>",
        // Links to the project, and the words without a reference after them.
        "See https://github.com/intigraph/shantytown and [Shantytown](https://github.com/intigraph/shantytown/pull/1).",
        "[Shantytown](https://github.com/intigraph/shantytown) is a tool. Mail was sent by the worker.",
        "<a href=\"https://github.com/intigraph/shantytown\">docs</a>, <https://github.com/intigraph/shantytown>",
        "The message was sent by the worker, see [the log](https://example.com/log).",
        "| name | link |\n|-|-|\n| Shantytown | https://github.com/intigraph/shantytown |",
        "<details><summary>Shantytown</summary>\n\nhttps://github.com/intigraph/shantytown\n\n</details>",
        // Emoji with joiners, and their names.
        "👩\u{200d}💻 👨\u{200d}👩\u{200d}👧 🏳\u{fe0f}\u{200d}🌈 👍🏽 1\u{fe0f}\u{20e3} :tada: std::string::String",
        "A 🏠 and then a 🤖, :house: or :robot:",
        "🤖 ![a house](a.png) and ~~not~~ a 🏠, <del>gone</del>",
        // Right-to-left text.
        "שלום, זה עובד עם Shantytown עכשיו",
        "مرحبا، تم اختبار yupana و Shantytown",
        "- א\n- ב\n\n| a | א |\n|-|-|\n| sent | ב |",
        // Marker comments, next to the footer as well.
        "text\n\n<!-- name:abc -->",
        "<!-- name:abc -->\ntext\n\n<!-- a=1 b=2 -->\n<!-- c -->",
        // Code is text, whatever it says.
        "```html\n<b hidden style=\"x\" dir=rtl>&rlm;</b>\n```\n\n`<rp>` and `&#x202E;`",
        "```mermaid\ngraph TD; A-->B;\n```\n\n$a^2$ costs $5",
    ]);
}
