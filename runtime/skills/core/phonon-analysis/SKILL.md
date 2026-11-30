---
name: phonon-analysis
description: Calculate harmonic phonon dispersion with MatterSim forces and Phonopy finite displacements for a converged periodic crystal.
metadata:
  version: "2.1"
---

# Harmonic phonon checks

Use calculate-phonon with a converged --input CIF, --supercell and --amplitude. Defaults are 2 2 2 and 0.01 angstrom. Optional --relax-first performs a preliminary fixed-cell relaxation and rejects nonconvergence. It writes dispersion.png, dispersion.csv and phonon.json; frequencies are THz.

Report actual negative frequencies and sampled path locations. Near-zero modes require numerical sensitivity checks rather than a universal cutoff. The sampled harmonic dispersion does not establish all-wavevector, finite-temperature or thermodynamic stability and does not calculate conductivity. Phonons remain optional during initial screening, but the final materials report requires a checked analysis for each selected candidate; only candidates with no negative frequencies on the sampled path may be recommended. If none qualify or the environment cannot provide the analysis, make no final recommendation and keep the report partial.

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
