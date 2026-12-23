//! The `yupana hook` event surface — split from `cli.rs` for file size when
//! the `session-start` event landed. The enum is the CLI contract; dispatch
//! stays a thin adapter over `crate::hook`.

use clap::ValueEnum;

/// Supported agent-harness hook events.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum HookEvent {
    /// DP signpost followed by the optional read legend, within one shared byte budget.
    PostReadPipeline,
    /// Completed reads: optional resident entity legend within the pipeline's remaining context budget.
    PostRead,
    /// Claude Code `PostToolUse` on Edit/Write: advise on cross-file blast radius.
    PostEdit,
    /// Claude Code `PreToolUse` on Edit/Write: deny an edit that exceeds the
    /// tenant's capability scope. Opt-in, and always fails open.
    PreEdit,
    /// Claude Code `PostToolUse` / `PostToolUseFailure` on Bash: record the
    /// action's OUTCOME, joined to its `pre-bash` record by the harness's
    /// `tool_use_id`. Wire it on BOTH events — the event name IS the outcome.
    /// Never denies, never prints (aegis-368cu.10).
    PostBash,
    /// Claude Code `PreToolUse` on Bash: record the action and evaluate governed
    /// command policies. Advises first; denial requires enforce mode.
    PreBash,
    /// Evaluate governed MCP writes.
    PreMcp,
    /// Claude Code `SessionStart`: print the work-item briefing — the graph's
    /// knowledge of the tracked item's ground, related work, and governed
    /// rules — so it reaches the agent BEFORE its first edit, not at the
    /// first denial (quipu feature; silent without it).
    SessionStart,
    /// `Stop`: report the repositories this session touched that still hold
    /// uncommitted or unpushed work. Off by default; never holds a stop.
    Stop,
    /// Internal: the detached writer `pre-bash` hands its one-command-late disk
    /// delta to, so the quipu `/update` runs off the hook path (aegis-u4f).
    #[value(hide = true)]
    DiskRecord,
}

/// Dispatch a hook event.
pub(crate) fn run(
    event: HookEvent,
    tenant: Option<&str>,
    config: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    // OPEN THE TOTAL PROJECTION BUDGET FOR THIS INVOCATION (aegis-h9c0no).
    //
    // A hook is the only yupana entry point with a PARENT THAT KILLS IT — it
    // runs as a harness PreToolUse hook, while the daemon is a service and the
    // CLI is a shell command. `projection_budget::http_timeout` bounds one call at 10s and
    // nothing bounded their sum, so a pre-edit making 7-9 serial queries could
    // run for 71.87s (measured) and be killed mid-request, leaving quipu holding
    // a read for a caller that no longer exists. Measured the same day:
    // `yupana-hook` abandoned 26.4% of 424 reads, `yupana-daemon` 0.0% of 42.
    //
    // Deliberately set HERE and not in `cli_use::declare_quipu_caller`: that
    // function's job is attribution, and folding an unrelated policy into it
    // would hide this one from anybody reading either.
    #[cfg(feature = "quipu")]
    crate::projection_budget::open_budget(crate::projection_budget::default_total_budget());
    match event {
        #[cfg(feature = "quipu")]
        HookEvent::PostReadPipeline => crate::hook::run_post_read_pipeline(config),
        #[cfg(not(feature = "quipu"))]
        HookEvent::PostReadPipeline => Ok(()),
        #[cfg(feature = "quipu")]
        HookEvent::PostRead => crate::hook::run_post_read(config),
        #[cfg(not(feature = "quipu"))]
        HookEvent::PostRead => Ok(()),
        HookEvent::PostEdit => crate::hook::run_post_edit(tenant),
        HookEvent::PostBash => crate::hook::run_post_bash(),
        #[cfg(feature = "quipu")]
        HookEvent::PreMcp => {
            crate::hook::private_graph::run();
            Ok(())
        }
        #[cfg(not(feature = "quipu"))]
        HookEvent::PreMcp => Ok(()),
        HookEvent::PreBash => crate::hook::run_pre_bash(),
        #[cfg(feature = "quipu")]
        HookEvent::DiskRecord => crate::hook::run_disk_record(),
        #[cfg(not(feature = "quipu"))]
        HookEvent::DiskRecord => Ok(()),
        HookEvent::PreEdit => crate::hook::run_pre_edit(tenant, config),
        HookEvent::Stop => crate::hook::run_stop(config),
        #[cfg(feature = "quipu")]
        HookEvent::SessionStart => crate::hook::run_session_start(config),
        // Without the projection there is no briefing to print; stay silent
        // and exit 0 — a session must open whatever this build can say.
        #[cfg(not(feature = "quipu"))]
        HookEvent::SessionStart => Ok(()),
    }
}
