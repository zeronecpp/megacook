import assert from "node:assert/strict";
import test from "node:test";
import { clearProviderOptions, effortSettings, speedSettings } from "../src/components/ade/agentOptions.ts";

test("Codex effort and speed round trip independently", () => {
  const base = '--add-dir "D:/two  words" -c feature=true';
  const high = effortSettings("codex", base).apply("high");
  const fast = speedSettings(high).apply("fast");
  assert.equal(fast, base + " -c model_reasoning_effort=high -c service_tier=fast");
  assert.equal(effortSettings("codex", fast).value, "high");
  assert.equal(speedSettings(fast).value, "fast");
  assert.equal(speedSettings(fast).apply(""), high);
  assert.equal(speedSettings(fast).apply("default"), high + " -c service_tier=default");
  assert.equal(clearProviderOptions("codex", fast), base);
});

test("explicit flags win over older config overrides and editing removes duplicates", () => {
  const args = '--effort=xhigh --config model_reasoning_effort="medium" --service-tier fast -c=service_tier=default';
  const effort = effortSettings("codex", args, { supportedReasoningEfforts: ["low", "high"] });
  assert.equal(effort.value, "xhigh");
  assert.deepEqual(effort.levels, ["low", "high", "xhigh"]);
  assert.equal(speedSettings(args).value, "fast");
  assert.equal(speedSettings(effort.apply("low")).apply(""), "-c model_reasoning_effort=low");
  assert.equal(speedSettings("--config=service_tier=priority").value, "fast");
  assert.equal(speedSettings("--service-tier=flex").value, "flex");
  assert.equal(effortSettings("codex", "--effort high").value, "high");
});

test("no override is implicit and other providers keep their arguments", () => {
  assert.equal(effortSettings("codex").value, "");
  assert.equal(speedSettings().value, "");
  assert.equal(effortSettings("claude", "--effort low").apply("high"), "--effort high");
  assert.equal(clearProviderOptions("claude", "--effort=high -c service_tier=fast"), "-c service_tier=fast");
  assert.equal(clearProviderOptions("custom", "--effort high"), "--effort high");
});
