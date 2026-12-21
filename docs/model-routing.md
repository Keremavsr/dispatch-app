# Worker model selection

Each project starts in **Manual**. The requested template or inline model runs unchanged. Selection applies only to new workers started with `dispatch spawn`. The boss keeps its provider, model and conversation.

Turn on **Track my live usage** for the other two modes. **Suggest only** shows the recommended model and remaining quota, flags unclassified models and leaves the request intact. **Automatic** chooses the provider, model and supported effort even when the request names them. If no model qualifies, Dispatch keeps the requested model and shows a notice. Turning tracking off pauses both modes.

The boss supplies `--level` from 1 (mechanical), 2 (routine), 3 (standard, the default) or 4 (hard or high-risk). Optional `--kind` accepts `code`, `analysis`, `research`, `writing`, `ops` or `visual`.

- **Balanced** uses the lowest available tier meeting the level. **Save quota** allows one tier lower. **Prioritize quality** requires the top tier.
- Only installed, enabled Claude, Codex and Antigravity providers included in this project compete. Permission and provider-specific tool constraints still apply.
- Dispatch compares remaining quota with time until reset. A nearly spent weekly limit rules out a model even near a session reset. Working and queued agents and spawns in the past ten minutes reduce a provider’s priority.
- Antigravity routes Sonnet and Opus against its Claude/GPT limits, separate from Gemini and your Claude subscription. Refresh Antigravity manually. A refresh spends a model turn. Older readings lose priority and expire at reset. Claude and Codex readings expire after ten minutes.

**Task coordination** is a separate project setting, off by default. It enables [routine work and file isolation](routine-work.md), reviews, retries, summaries, arithmetic and four-line reports. Restart existing agents to update their startup instructions.
