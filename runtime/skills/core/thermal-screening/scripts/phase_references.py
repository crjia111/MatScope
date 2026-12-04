"""Allocate and check the reference relaxations for candidate chemical systems."""
from collections import defaultdict
from itertools import chain, zip_longest

from common import workspace_path


def chemical_system(formula):
    from pymatgen.core import Composition

    return tuple(sorted(Composition(formula).get_el_amt_dict()))


def round_robin(groups):
    return (value for batch in zip_longest(*groups) for value in batch if value is not None)


def select_references(systems, limit):
    from pymatgen.analysis.structure_matcher import ElementComparator, StructureMatcher
    from pymatgen.core import Structure

    matcher = StructureMatcher(comparator=ElementComparator(), attempt_supercell=True)
    by_hash, by_id, by_formula = {}, {}, defaultdict(list)
    pools = {}
    for system, query in sorted(systems.items()):
        formulas = defaultdict(list)
        for row in sorted(query["references"], key=lambda ref: (ref["formula"], ref["id"])):
            formula, ref = row["formula"], row["structure"]
            digest = ref["sha256"]
            if digest not in by_hash:
                structure = Structure.from_file(workspace_path(ref["path"]))
                match = next((ident for other, ident in by_formula[formula]
                              if matcher.fit(other, structure, symmetric=True)), None)
                if match is None:
                    match = "db-" + digest[:16]
                    by_formula[formula].append((structure, match))
                    by_id[match] = dict(row, candidate_id=match, origin_type="database")
                by_hash[digest] = match
            ident = by_hash[digest]
            if ident not in formulas[formula]:
                formulas[formula].append(ident)
        pools[system] = formulas

    endpoints, compounds, polymorphs = [], [], []
    for formulas in pools.values():
        endpoints.append([ids[0] for formula, ids in formulas.items() if len(chemical_system(formula)) == 1])
        compounds.append([ids[0] for formula, ids in formulas.items() if len(chemical_system(formula)) > 1])
        polymorphs.append(round_robin([ids[1:] for ids in formulas.values()]))
    ordered = dict.fromkeys(chain(round_robin(endpoints), round_robin(compounds), round_robin(polymorphs)))
    planned = {system: {ident: formula for formula, ids in formulas.items() for ident in ids}
               for system, formulas in pools.items()}
    return [by_id[ident] for ident in list(ordered)[:limit]], planned


def assess_references(system, query, planned, selected, *, finite_temperature):
    from pymatgen.core import Composition

    gaps = []
    if not query or query["coverage"] != "complete":
        detail = query or {}
        gaps.append({"reason": "reference_query_incomplete", "detail": detail.get("reason", "search_unavailable"),
                     **({"http_status": detail["http_status"]} if "http_status" in detail else {})})
    if query and query.get("missing_structure_count"):
        gaps.append({"reason": "reference_structures_missing", "formulas": query["missing_structures"],
                     "count": query["missing_structure_count"]})
    if planned is None and query and query["references"]:
        gaps.append({"reason": "reference_selection_missing", "formulas": query["formulas"]})
    key = "relaxation" if finite_temperature else "zero_pressure_relaxation"
    missing = defaultdict(set)
    usable = []
    available = set()
    for ident, formula in (planned or {}).items():
        if ident not in selected:
            missing["reference_budget_exhausted"].add(formula)
            continue
        ref = selected[ident]
        if not ref.get(key) or (finite_temperature and ref.get("pressure_failure")):
            missing["reference_relaxation_failed"].add(formula)
            continue
        usable.append({"id": ident, "formula": formula, "relaxation": ref[key]})
        available.add(formula)
    endpoints = {Composition(element).reduced_formula for element in system}
    if endpoints - available:
        missing["elemental_endpoints_missing"] = endpoints - available
    gaps.extend({"reason": reason, "formulas": sorted(formulas)} for reason, formulas in missing.items())
    return usable, gaps
