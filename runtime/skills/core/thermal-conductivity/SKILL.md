---
name: thermal-conductivity
description: Predict ordered-crystal lattice thermal conductivity at 300 K with AI4Kappa moduli and separate Kappa-P and Kappa-MTP expressions.
metadata:
  version: "2.1"
---

# Lattice conductivity predictions

Use predict-conductivity with actual --input CIF paths and --method both, kappa_p or kappa_mtp. The current released model supports only --temperature 300. It requires ordered periodic structures and the pinned bulk/shear checkpoints plus atom_init.json in the selected skill's models directory.

For transport, run `calculate-transport --input <relaxed.cif> --temperature <K>`. This uses MatterSim displacement forces and Phono3py's linearized Boltzmann equation in the relaxation-time approximation. The result retains the conductivity tensor, force constant hashes, and a mesh and supercell convergence check. Prepare MatterSim through structure-optimization and install the compatible Phono3py and Phonopy versions recorded in this skill's requirements.

`calculate-transport` accepts `--timeout-seconds` from 1 to 86400 and defaults to 7200 seconds per structure. `doctor calculate-transport` reports missing or incompatible packages. The job records `timed_out` if the budget expires. Completed `transport.json` files include `convergence_status` and the measured mesh and supercell differences.

thermal_conductivity.json and the CSV retain each structure, method, input hash, element set, actual model hashes and package versions. Report finite positive modulus and conductivity values, individual failures and units W/(m K). Kappa-P is the default target-ranking method; Kappa-MTP is a separate sensitivity estimate, not a confidence interval. Do not average the methods to hide disagreement.

These are model estimates, not measured total conductivity, a DFT/BTE transport calculation or proof of synthesizability. Use thermal-screening to join predictions to converged structure evidence and target constraints. Preserve applicability limits, sample differences and unknown model coverage.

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
