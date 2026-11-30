from datetime import datetime, timezone
import hashlib

from common import file_identity, redact
from .query import PROVIDERS, IDENTIFIERS
from .cif_export import export_cif


def normalize_elements(values):
    from pymatgen.core import Element

    # Standard Chinese names through lawrencium; names and symbols are aliases.
    chinese = "\u6c22 \u6c26 \u9502 \u94cd \u787c \u78b3 \u6c2e \u6c27 \u6c1f \u6c16 \u94a0 \u9541 \u94dd \u7845 \u78f7 \u786b \u6c2f \u6c29 \u94be \u9499 \u94aa \u949b \u9492 \u94ec \u9530 \u94c1 \u94b4 \u954d \u94dc \u950c \u9553 \u9517 \u7837 \u7852 \u6eb4 \u6c2a \u94f7 \u9536 \u9487 \u9506 \u94cc \u94bc \u951d \u948c \u94d1 \u94af \u94f6 \u9549 \u94df \u9521 \u9511 \u78b2 \u7898 \u6c19 \u94ef \u94a1 \u9567 \u94c8 \u9568 \u9495 \u94b7 \u9490 \u94d5 \u9486 \u94fd \u955d \u94ac \u94d2 \u94e5 \u9571 \u9565 \u94ea \u94bd \u94a8 \u94fc \u9507 \u94f1 \u94c2 \u91d1 \u6c5e \u94ca \u94c5 \u94cb \u948b \u7839 \u6c21 \u94ab \u956d \u9515 \u948d \u9564 \u94c0 \u954e \u949a \u9545 \u9514 \u952b \u950e \u953f \u9544 \u9494 \u9518 \u94f9".split()
    aliases = {name: Element.from_Z(index).symbol for index, name in enumerate(chinese, 1)}
    for element in Element:
        aliases[element.symbol.casefold()] = element.symbol
        aliases[element.long_name.casefold()] = element.symbol
    result = []
    for value in values:
        symbol = aliases.get(value.strip().casefold())
        if symbol is None:
            raise ValueError("Unknown element name: " + value)
        if symbol not in result:
            result.append(symbol)
    return result


def discover(required, excluded, sources, formulas, limit, directory):
    from pymatgen.core import Composition
    from pymatgen.analysis.structure_matcher import StructureMatcher

    records, failures, warnings, structures = [], [], [], []
    matcher = StructureMatcher()
    retrieved = datetime.now(timezone.utc).isoformat()
    directory.mkdir(parents=True, exist_ok=True)
    for source in dict.fromkeys(sources):
        provider = PROVIDERS[source]
        try:
            if source == "mp":
                entries = provider.query_elements(required, excluded, limit)
            elif formulas:
                entries = []
                for formula in dict.fromkeys(formulas):
                    composition = Composition(formula, strict=True)
                    symbols = {element.symbol for element in composition.elements}
                    if not set(required) <= symbols or set(excluded) & symbols:
                        continue
                    entries.extend(provider.query(composition, limit))
            else:
                warnings.append({"source": source, "reason": "Element discovery is unsupported by this adapter; supply formulas with literature evidence"})
                continue
        except Exception as exc:
            failures.append({"source": source, "reason": redact(str(exc))})
            continue
        for entry in entries[:100]:
            identifier = str(entry[IDENTIFIERS[source]])
            candidate_id = "db-" + hashlib.sha256((source + ":" + identifier).encode()).hexdigest()[:16]
            try:
                if source == "cod":
                    from pymatgen.core import Structure
                    structure = Structure.from_str(provider.cif(entry), fmt="cif")
                else:
                    structure = provider.structure(entry)
                elements = {element.symbol for element in structure.composition.elements}
                if not set(required) <= elements or set(excluded) & elements:
                    warnings.append({"source": source, "source_id": identifier, "reason": "Structure violates the element constraint"})
                    continue
                duplicate = next((index for index, previous in enumerate(structures) if matcher.fit(previous, structure)), None)
                origin = {"source": source, "source_id": identifier, "retrieved_at": retrieved}
                if duplicate is not None:
                    records[duplicate]["origins"].append(origin)
                    continue
                if len(records) >= limit:
                    continue
                destination = directory / "structures" / f"{candidate_id}.cif"
                export_cif(source, provider, entry, structure.composition, destination)
                experimental = not entry["theoretical"] if isinstance(entry.get("theoretical"), bool) else None
                records.append({"candidate_id": candidate_id, "origin_type": "database", "origins": [origin],
                    "formula": structure.composition.reduced_formula, "elements": sorted(elements),
                    "additional_elements": sorted(elements - set(required)), "structure": file_identity(destination),
                    "ordered": structure.is_ordered, "experimental_structure_record": experimental,
                    "synthesis_evidence": [], "measurement_evidence": [], "structure_version": 1,
                    "metadata": {key: value for key, value in entry.items() if key not in {"structure", "sites", "positions_fractional"}}})
                structures.append(structure)
            except Exception as exc:
                warnings.append({"source": source, "source_id": identifier, "reason": redact(str(exc))})
    status = "partial" if records and (failures or warnings) else "completed" if records else "blocked" if failures else "no_results"
    return {"schema_version": 1, "status": status, "required_elements": required, "excluded_elements": excluded,
            "allow_additional_elements": True, "candidates": records, "failures": failures, "warnings": warnings,
            "coverage": {"sources": sources, "unique_structure_limit": limit, "exhaustive": False}}
