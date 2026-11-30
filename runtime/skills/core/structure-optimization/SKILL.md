---
name: structure-optimization
description: Validate periodic CIF inputs and use a pinned MatterSim potential for energies, forces and fixed-cell or variable-cell structure relaxation.
metadata:
  version: "2.1"
---

# Structure checks and relaxation

Use validate-cif for periodicity, positive volume, finite coordinates, ordered occupancy and coincident-site checks. Disorder requires an explicitly documented ordered model; do not silently choose species.

calculate-energy writes total eV, per-atom eV/atom and forces eV/angstrom. relax-structure writes relaxed.cif, relaxation.json and logs with actual convergence, force threshold, steps, cell setting, original and output hashes. Options are --input, --device, --fmax, --max-steps and --relax-cell. The host uses the selected skill's pinned MatterSim asset.

For thermal screening default to fmax=0.03 and max-steps=500; known structures use fixed cells, generated structures use variable-cell relaxation unless the research brief overrides this. Preserve original structures. A step limit is not convergence. Model energy is not DFT, and comparison across compositions needs compatible references before inferring thermodynamic stability.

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
