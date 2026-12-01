---
name: phase-stability
description: Compare MatterSim-relaxed candidate and competing phases on a consistent energy or harmonic free-energy convex hull.
---

Run `calculate-hull --manifest <path>` for the static energy hull. Include the reference elemental endpoints and competing phases with checked relaxation artifacts from a common MatterSim checkpoint, settings and pressure. Output the scope of the reference set, decomposition, and energy above hull per atom.

Use `calculate-free-energy-hull` at a specified temperature and pressure. It adds harmonic vibrational free energies at the supplied relaxed volumes. An unstable harmonic reference or incomplete reference set leaves the stability assessment unresolved.
