# Agent fixtures

Made-up home folders of Claude Code (`claude-home/`, normally `~/.claude`) and
Codex (`codex-home/`, normally `~/.codex`), in the layout and row formats
those products write. `crates/core/tests/agents.rs` asserts the exact rows
they give, and that the files next to them (settings, tool results) are not
collected. Hand-made bundles are in `examples/agent-bundles/`.
