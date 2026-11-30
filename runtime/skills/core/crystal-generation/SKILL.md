---
name: crystal-generation
description: Generate bounded candidate crystal structures with CrystaLLM from explicit compositions, validate CIFs and reject known or repeated structures.
metadata:
  version: "2.1"
---

# Crystal candidate generation

Use generate-crystals with --formula, --num-samples, --seed and --device. Optional --spacegroup is checked against actual parsed symmetry. Pass --known-structures paths from the retrieved pool to reject equivalent structures. The pinned local ckpt.pt must pass SHA-256 verification; there is no silent model installation.

The generator uses composition and symmetry, not a target conductivity. Explain composition choices from chemical constraints, cited hypotheses or documented substitutions. Output generation.json records actual accepted CIFs, stable candidate IDs, structure hashes, model hash, parameters and rejection reasons. Preserve origin_type=generated and novelty_status=unverified. Reduced formula matching does not enforce a requested atom count; check it separately if needed.

validate-cif checks parseability, coordinates, composition and volume. Further ordered-site and periodic checks are required before simulation. Generation and plausibility do not establish stability, synthesizability, target performance or novelty. All-rejected output means no usable candidate was generated.

See [model provenance and platform requirements](references/model.md) when preparing the environment or citing the method.

## Execution

Discover and use run_science_skill with this skill ID, operation, argv args,
workflowId and taskId. doctor checks the workspace .venv and model assets without
installation or service calls. run submits a local tracked job; use its runId
with status until it ends, then read actual returned artifact paths. Credentials
come from the trusted host's configured services and OS-store references, never
workspace .env files or tool arguments. Approval gates remain in force.

For direct source execution, run scripts/runtime.py from the workspace root with
its .venv interpreter: doctor <operation> --json or run <operation> <arguments>.
Windows uses .venv/Scripts/python.exe; macOS/Linux use .venv/bin/python. An explicit
SCIMESH_WORKSPACE_ROOT from the host determines the workspace independently of
skill installation location. Outputs stay under results; passed output paths
are honored after boundary checks. Install requirements into the project .venv
only through an approved dependency action. No automatic installation occurs.
