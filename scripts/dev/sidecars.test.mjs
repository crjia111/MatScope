import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

async function fixture() {
  const root = mkdtempSync(join(tmpdir(), "matscope-\u542f\u52a8-"));
  const put = (path, content = "fixture") => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), content);
  };
  put("scripts/dev/sidecars.mjs");
  copyFileSync(new URL("./sidecars.mjs", import.meta.url), join(root, "scripts/dev/sidecars.mjs"));
  const api = await import(pathToFileURL(join(root, "scripts/dev/sidecars.mjs")).href);
  for (const name of api.sidecarNames) {
    put(`apps/desktop/src-tauri/binaries/${name}-test${api.executableSuffix}`);
  }
  for (const path of [
    "runtime/osd-plugin", "runtime/computer",
    "runtime/skills/external/ai4s-skills", "runtime/skills/external/anthropic-skills",
    "runtime/skills/external/agent-browser", "runtime/agent-profile/agent",
    "runtime/agent-profile/command", "runtime/harness", "runtime/workflow", "runtime/acp-server",
    "examples/climate-trends",
  ]) put(`${path}/fixture.txt`);
  put("runtime/skills/core/literature-search/SKILL.md", "original skill");
  return { root, api, put, cleanup: () => rmSync(root, { recursive: true, force: true }) };
}

test("gateway launches stage fresh core skills without replacing another launch", async () => {
  const f = await fixture();
  try {
    const first = f.api.stageGatewayRuntime("test");
    f.put("runtime/skills/core/literature-search/SKILL.md", "updated skill");
    f.put("runtime/skills/core/materials-search/SKILL.md", "new skill");
    const second = f.api.stageGatewayRuntime("test");
    assert.notEqual(first.binaries, second.binaries);
    assert.equal(readFileSync(join(first.resources, "skills-core/literature-search/SKILL.md"), "utf8"), "original skill");
    assert.equal(readFileSync(join(second.resources, "skills-core/literature-search/SKILL.md"), "utf8"), "updated skill");
    assert.equal(readFileSync(join(second.resources, "skills-core/materials-search/SKILL.md"), "utf8"), "new skill");
    assert.equal(readFileSync(join(second.resources, "workflow/fixture.txt"), "utf8"), "fixture");
    for (const name of f.api.sidecarNames) {
      assert.ok(existsSync(join(second.binaries, `${name}${f.api.executableSuffix}`)));
    }
    second.cleanup();
    assert.ok(!existsSync(second.resources));
    assert.ok(existsSync(first.resources));
    first.cleanup();
    assert.ok(!existsSync(first.binaries));
  } finally {
    f.cleanup();
  }
});

test("missing core resources fail staging and remove the incomplete snapshot", async () => {
  const f = await fixture();
  try {
    const core = join(f.root, "runtime/skills/core");
    rmSync(core, { recursive: true });
    const before = readdirSync(f.api.binariesDir);
    assert.throws(() => f.api.stageGatewayRuntime("test"), /development resource is missing: .*core/);
    assert.deepEqual(readdirSync(f.api.binariesDir), before);
  } finally {
    f.cleanup();
  }
});
