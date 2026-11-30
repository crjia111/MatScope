import { join } from "node:path";
import "../sync-brand.mjs";
import {
  ensureOsdSidecar,
  executableSuffix,
  hostTriple,
  run,
  stageGatewayRuntime,
} from "./sidecars.mjs";

let stage;
try {
  const triple = hostTriple();
  ensureOsdSidecar(triple);
  stage = stageGatewayRuntime(triple);
  const osd = join(stage.binaries, `osd${executableSuffix}`);
  run(osd, ["server", "--resources", stage.resources]);
} catch (error) {
  console.error(`\n${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
} finally {
  try {
    stage?.cleanup();
  } catch (error) {
    console.error(`Failed to clean up development runtime: ${error.message}`);
    process.exitCode = 1;
  }
}
