import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

test("offline thermal screening, preparation and reporting contracts", () => {
  const script = fileURLToPath(new URL("test_thermal_workflow.py", import.meta.url));
  const python = process.env.SCIMESH_TEST_PYTHON || (process.platform === "win32" ? "python" : "python3");
  const result = spawnSync(python, ["-B", script], { encoding: "utf8", windowsHide: true, timeout: 60000 });
  assert.equal(result.status, 0, `${result.error?.message ?? ""}\n${result.stdout ?? ""}\n${result.stderr ?? ""}`);
});
