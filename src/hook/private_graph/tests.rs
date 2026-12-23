use super::*;
use std::{hint::black_box, time::Instant};

#[test]
fn unrelated_latency() {
    const N: u32 = 10000;
    for (label, check) in [
        (
            "bash",
            (|| check_bash("{}", "git status --short")) as fn() -> Outcome,
        ),
        (
            "mcp",
            (|| {
                check_mcp(
                    r#"{"tool_name":"mcp__sample__quipu_query","tool_input":{"query":"ASK {}"}}"#,
                )
            }) as fn() -> Outcome,
        ),
    ] {
        let start = Instant::now();
        for _ in 0..N {
            assert!(matches!(black_box(check()), Outcome::Allow));
        }
        eprintln!("{label} mean routing time {:?}", start.elapsed() / N);
    }
}
