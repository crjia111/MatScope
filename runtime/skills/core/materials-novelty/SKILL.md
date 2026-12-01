---
name: materials-novelty
description: Compare a generated CIF with literature, four material databases and generated peers, with explicit coverage and versioned structural evidence.
---

Run `check-novelty --manifest <path>` on both the original and relaxed generated CIF. The manifest identifies the candidate, structure, check stage, formula-matched sources and comparable CIFs with workspace paths and SHA-256 digests. The result records matcher settings, evidence and equivalent records. COD, Materials Project, OQMD, AFLOW and the literature survey must all be checked to qualify for the thermal workflow's shortlist.

Report the recorded search scope alongside the finding. A missing, truncated or unreadable source is incomplete coverage.
