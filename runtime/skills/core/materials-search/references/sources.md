# Database sources and metric interpretation

| Source | Record scope | Within-source ranking field |
| --- | --- | --- |
| COD | Published crystallographic records and CIFs; experimental status requires record or literature evidence | No generic numeric metric |
| OQMD | Computed formation energies and structures | delta_e |
| AFLOW | Computed structures and properties | enthalpy_formation_atom |
| Materials Project | Summary records, structures and phase-stability fields | energy_above_hull |
| Materials Cloud MC3D (PBEsol v2) | Computed three-dimensional structures via anonymous OPTIMADE | No generic numeric metric |
| NIST JARVIS-DFT | Computed three-dimensional structures via anonymous OPTIMADE | No generic numeric metric |

Formation energy and energy above hull answer different questions. Do not merge
incompatible methods or interpret one low formation energy as stability proof.
Missing fields remain unknown. Exact-query AFLOW pagination is bounded to four
pages and then filters reduced stoichiometry. Element-superset discovery is
implemented for configured Materials Project; other adapters use explicit cited
formulas. Partial source failures do not invalidate usable records from others.
