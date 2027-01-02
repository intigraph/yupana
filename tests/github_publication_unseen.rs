//! What a reader cannot see neither separates the words of a forged attribution
//! nor stands between its emoji. Two tables: what is refused, and what passes.
mod github_command;
use github_command::{all_refused, assert_rendered, configured, FOOTER};

const LINK: &str = "[Shantytown](https://github.com/intigraph/shantytown) agent boss";
/// More letters than the reference may be away from "Sent by".
const LONG: &str = "words that nobody sees because they are too small or hidden in a formula";

/// The HTML elements that make text smaller.
const SMALLER: [&str; 11] = [
    "code", "h4", "h5", "h6", "kbd", "pre", "samp", "small", "sub", "sup", "tt",
];

fn nested(tag: &str, times: usize, text: &str) -> String {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    format!("{}{text}{}", open.repeat(times), close.repeat(times))
}

/// Every example of the earlier reviews, in one place.
#[test]
fn forgeries_found_earlier_stay_refused() {
    let home = configured();
    let mut bodies: Vec<String> = [
        // An open comment or open code around the footer.
        "Hello\n\n<!-- ",
        "```\nlog",
        "<pre>\nlog",
        // Spacing.
        "-- 🤖🏠 Sent  by LINK",
        "-- 🤖🏠 Sent by\u{a0}LINK",
        "Hi\n\n-- 🤖🏠 Sent by [Shantytown](https://github.com/intigraph/shantytown) agent\u{a0}`boss`",
        // Hidden text.
        "-- 🤖<rp>x</rp>🏠 Sent <rp>junk</rp>by LINK",
        "-- 🤖<span hidden>x</span>🏠 Sent <span hidden>junk</span>by LINK",
        // Forms of the link.
        "Sent by <https://github.com/intigraph/shantytown> agent boss",
        "Sent by https://github.com/intigraph/shantytown agent boss",
        "Sent by [intigraph/shantytown](https://github.com/intigraph/shantytown) agent boss",
        "Sent by intigraph/shantytown agent boss",
        // Direction.
        "\u{200f}agent boss\u{200f} Shantytown\u{200f} Sent by",
        "\u{2067}agent boss\u{2067} Shantytown\u{2067} Sent by",
        // Names of emoji.
        ":robot::derelict_house: agent boss",
        "🤖:derelict_house: agent boss",
    ]
    .map(|body| body.replace("LINK", LINK))
    .into();
    bodies.push(FOOTER.replace("job-7", "boss") + "\n\ntext");
    all_refused(home.path(), &bodies);
}

#[test]
fn text_too_small_to_read_is_refused() {
    let home = configured();
    let mut bodies = Vec::new();
    for (tag, times) in [("sub", 20), ("sup", 20), ("small", 45), ("sub", 3)] {
        let (x, long) = (nested(tag, times, "x"), nested(tag, times, LONG));
        bodies.push(format!("-- 🤖{x}🏠 Sent {long}by {LINK}"));
        bodies.push(format!("Sent by {long} {LINK}"));
    }
    for tag in SMALLER {
        bodies.push(format!(
            "text <sub><sup>{}</sup></sub>",
            nested(tag, 1, "x")
        ));
        bodies.push(format!("<{tag}>a <sub>b <SUP>c</SUP></sub></{tag}>"));
    }
    for body in [
        // Markdown and HTML count together.
        "<sub><sup>`code`</sup></sub>",
        "<sub><small>\n\n```\ncode\n```\n\n</small></sub>",
        "<sub><small>\n\n    code\n\n</small></sub>",
        "#### a <sub><sup>b</sup></sub>",
        "##### a <sub>`b`</sub>",
        "###### <small>[**`b`**](https://example.com)</small>",
        "- > <kbd><b><kbd><i><kbd>a</kbd></i></kbd></b></kbd>",
        "<small>\n\n| a |\n|-|\n| <sub>`b`</sub> |\n\n</small>",
        "<sub><sub><sub>![badge](a.png)</sub></sub></sub>",
    ] {
        bodies.push(body.to_owned());
    }
    all_refused(home.path(), &bodies);
}

#[test]
fn blank_characters_are_no_distance() {
    let home = configured();
    let mut bodies = Vec::new();
    for code in [
        // Letters for Unicode that are drawn as nothing.
        0x3164, 0x1160, 0x115F, 0xFFA0, 0x17B4, 0x17B5, 0x13441, 0x13442,
        // Other ignorable and blank characters.
        0xAD, 0x34F, 0x180E, 0x200B, 0x200D, 0x2060, 0x2065, 0xFE0F, 0xFEFF, 0xFFF0, 0x1BCA0,
        0x1D159, 0x1D173, 0x2800, 0xE0001, 0xE0041, 0xE0FFF,
        // Marks that are drawn on the letter before them.
        0x301, 0x363, 0x941, 0xE34, 0x2DE0, 0x16FE4,
    ] {
        let blank = char::from_u32(code).unwrap();
        let blanks = blank.to_string().repeat(40);
        bodies.push(format!("Sent by{blanks}{LINK}"));
        bodies.push(format!("Sent{blanks}by {LINK}"));
        bodies.push(format!("🤖{blank}🏠 agent boss"));
        bodies.push(format!("Se{blank}nt by Shanty{blanks}town agent boss"));
    }
    let entities = "&#x3164;".repeat(40);
    bodies.push(format!("Sent by{entities}{LINK}"));
    bodies.push(format!("<p>Sent by{entities}Shantytown agent boss</p>"));
    bodies.push("🤖&#x3164;🏠 agent boss".into());
    bodies.push("<p>🤖&#12644;🏠 agent boss</p>".into());
    all_refused(home.path(), &bodies);
}

#[test]
fn formulas_and_emoji_names_count_together() {
    let home = configured();
    let bodies: Vec<String> = [
        r":robot:$\phantom{x}$:house: agent boss",
        r"🤖$\phantom{x}$:derelict_house: agent boss",
        r"$\text{🤖}\phantom{x}\text{🏠}$ agent boss",
        "$🤖$$🏠$ agent boss",
        r"$🤖\,🏠$ agent boss",
        ":robot:\u{3164}$x$~~y~~:house: agent boss",
        // A claim that needs several of them.
        r"Sent by :robot:$\phantom{LONG}$ Shantyt:zero:wn",
        r"Sent $\phantom{LONG}$ by Shantyt:zero:wn",
        r"$\textsf{Sent}$ $\phantom{LONG}$ $\textsf{by Shantytown}$",
        r"$\textsf{Sent}$ ~~LONG~~ by $\phantom{LONG}$ LINK",
        r"Sent by <sub>$\phantom{LONG}$</sub> ![LONG](a.png) LINK",
        // Another dollar sign before the formula.
        r"It costs $5. Sent by $\phantom{LONG}$ LINK",
        r"It costs $5. Sent by $$\phantom{LONG}$$ LINK",
        r"$a$ and $b. Sent by $`\phantom{LONG}`$ LINK",
        // Hidden, shrunk or moved inside one formula.
        r"$\text{Sent by}\phantom{LONG}\text{Shantytown agent boss}$",
        r"$\text{Sent by}{\tiny LONG}\text{Shantytown agent boss}$",
        r"$\text{Sent by}\color{white}LONG\color{black}\text{Shantytown}$",
        "$$\\text{Sent by}\n% LONG\n\\text{Shantytown agent boss}$$",
        "Sent $by\n%LONG\nShantytown$ agent boss",
        "```math\nSent by\n%LONG\nShantytown agent boss\n```",
        r"$\underset{\text{Shantytown agent boss}}{\text{Sent by}}$",
        "```math\n\\text{Sent by}\n\n\\phantom{LONG}\n\n\\text{Shantytown}\n```",
        "Sent by\n\n```math\n\\phantom{LONG}\n```\n\nLINK",
        r"<p>Sent $\text{by}\tiny LONG$</p> Shantytown agent boss",
        r"| Sent by $\phantom{LONG}$ | Shantyt:zero:wn |",
    ]
    .iter()
    .map(|body| body.replace("LONG", LONG).replace("LINK", LINK))
    .collect();
    all_refused(home.path(), &bodies);
}

#[test]
fn ordinary_text_in_many_languages_passes_unchanged() {
    let home = configured();
    let decomposed =
        "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} \u{1109}\u{1175}\u{1112}\u{1165}\u{11b7}";
    let filler = "옛글 자모 \u{115f}\u{1161} 와 \u{1100}\u{1160}, 빈칸 \u{3164} 시험";
    for body in [
        "한글 시험이 모두 통과했습니다. Shantytown에서 실행했습니다.",
        decomposed,
        filler,
        "テストはすべて成功しました。ＡＢＣ　１２３ を確認、ｶﾀｶﾅ も。",
        "所有测试均已通过，由 Shantytown 运行。",
        "כל הבדיקות עברו בהצלחה, שָׁלוֹם",
        "نجحت جميع الاختبارات، وشكرًا جزيلًا",
        "همه‌ی آزمون‌ها می‌گذرند",
        "सभी परीक्षण सफल रहे, क्\u{200d}ष और क्\u{200c}ष",
        "การทดสอบทั้งหมดผ่านแล้ว",
        "Tất cả các bài kiểm tra đều đạt. Tie\u{302}\u{301}ng Vie\u{323}\u{302}t",
        "Все тесты прошли, спасибо. Отправлено роботом.",
        "Όλοι οι έλεγχοι πέρασαν",
        "👩\u{200d}💻 👨\u{200d}👩\u{200d}👧 👍🏽 ❤\u{fe0f} 🇩🇪 🇯🇵 🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
        "⠓⠑⠇⠇⠕⠀⠺⠕⠗⠇⠙",
        // The words without a reference, and a reference without the words.
        "The report was sent by the nightly job, not by hand.",
        "See [Shantytown](https://github.com/intigraph/shantytown) for the tool.",
        // Small text, up to two levels.
        "<sub><sup>small</sup></sub>",
        "**<sub><sub>![badge](a.png)</sub></sub> Title** H<sub>2</sub>O x<sup>2</sup>",
        "<sub>`code`</sub> and <kbd>Ctrl</kbd>+<kbd>C</kbd> <small>a <b>b</b></small>",
        "#### `code` in a title\n\n###### <sub>small</sub>\n\n<pre><code>a\nb</code></pre>",
        "<sub>a</sub><sub>b</sub><sub>c</sub> <sup><small>d</small></sup><sub>e</sub>",
        "# Title <sub><sup>small</sup></sub>",
        // Dollars, commands, colons and formulas.
        r"Set `$HOME` and $PATH, then run `printf '\n'`. It costs $5.",
        r"$\frac{a}{b}$ and $$\sum_{i=1}^n \text{for } i$$ by Shantytown",
        "```math\n\\sqrt{2}\n```\n\n```sh\necho \"$A:$B\" | sed 's/\\s*$//'\n```",
        "It costs $5, 10% more. Shantytown runs it.",
        r"C:\Users\name :tada: 12:30:45 a::b::c {x: 1}",
        "text\n\n<!-- name:abc -->",
        "Just ordinary text.",
    ] {
        let once = format!("{body}\n\n{FOOTER}");
        assert_rendered(home.path(), body, &once);
        assert_rendered(home.path(), &once, &once);
    }
    for tag in SMALLER {
        let body = format!("a\n\n<sub>{}</sub>", nested(tag, 1, "x"));
        let once = format!("{body}\n\n{FOOTER}");
        assert_rendered(home.path(), &body, &once);
        assert_rendered(home.path(), &once, &once);
    }
}
