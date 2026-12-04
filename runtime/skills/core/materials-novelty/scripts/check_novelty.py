"""Check structural equivalence with explicit coverage for each required source."""
from importlib.metadata import version
from pathlib import Path
import sys

sys.path.append(str(Path(__file__).resolve().parents[2] / "thermal-screening" / "scripts"))
from common import execute, file_identity, output_parser, read_json, workspace_path, write_json

SOURCES = ("literature", "cod", "mp", "oqmd", "aflow")
SETTINGS = {"ltol": 0.2, "stol": 0.3, "angle_tol": 5, "attempt_supercell": True}


def checked_structure(ref, parse):
    if file_identity(ref["path"]) != ref:
        raise ValueError("Structure differs from its recorded hash")
    return parse(workspace_path(ref["path"]))


def assess(manifest, parse, matcher):
    if manifest["stage"] not in {"original", "relaxed"}:
        raise ValueError("Expected original or relaxed novelty stage")
    candidate = checked_structure(manifest["structure"], parse)
    coverage = {source: manifest["coverage"].get(source, {"status": "missing"}) for source in SOURCES}
    coverage.update({source: manifest["coverage"][source] for source in ("mc3d", "jarvis") if source in manifest["coverage"]})
    gaps = [source for source in SOURCES if coverage[source].get("status") != "complete"]
    matches, unverified = [], []
    for item in manifest["comparisons"]:
        source, identifier = item["source"], item["id"]
        try:
            known = checked_structure(item["structure"], parse)
            if known.composition.reduced_composition == candidate.composition.reduced_composition:
                if matcher.fit(candidate, known, symmetric=True):
                    origin = {"source": source, "id": identifier, "structure": item["structure"]}
                    if item.get("url"):
                        origin["url"] = item["url"]
                    if matches:
                        matches[0]["origins"].append(origin)
                    else:
                        matches.append({**origin, "origins": [origin]})
                elif not known.is_ordered:
                    unverified.append({"source": source, "id": identifier, "reason": "Disordered structure requires review"})
        except (ValueError, KeyError, TypeError, OSError) as exc:
            unverified.append({"source": source, "id": identifier, "reason": str(exc)})
    return {"schema_version": 1, "status": "completed", "candidate_id": manifest["candidate_id"],
            "stage": manifest["stage"], "structure": manifest["structure"], "coverage": coverage,
            "gaps": gaps, "unverified_records": unverified, "matches": matches,
            "novelty_status": "equivalent" if matches else "incomplete" if gaps or unverified else "no_equivalent_found"}


def run():
    parser = output_parser(__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    from pymatgen.analysis.structure_matcher import ElementComparator, StructureMatcher
    from pymatgen.core import Structure
    result = assess(read_json(args.manifest), Structure.from_file,
                    StructureMatcher(comparator=ElementComparator(), **SETTINGS))
    result.update(matcher={"version": version("pymatgen"), **SETTINGS}, manifest=file_identity(args.manifest))
    result["novelty"] = file_identity(write_json(args.out_dir / "novelty.json", result))
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
