from pathlib import Path

from common import execute, file_identity, output_parser, read_json, require_range, workspace_path, write_json, write_text


def run():
    parser = output_parser("Generate candidate CIFs using CrystaLLM")
    parser.add_argument("--formula", required=True)
    parser.add_argument("--num-samples", type=int, default=2)
    parser.add_argument("--max-new-tokens", type=int, default=1200)
    parser.add_argument("--top-k", type=int, default=10)
    parser.add_argument("--seed", type=int, default=1337)
    parser.add_argument("--spacegroup")
    parser.add_argument("--known-structures", type=Path, nargs="+", default=[], help="Exclude structures already present in the retrieved candidate pool")
    parser.add_argument("--known-manifest", type=Path, help="JSON list of hashed reference structures")
    parser.add_argument("--device", choices=["cpu", "cuda"], default="cpu")
    parser.add_argument("--model-dir", type=Path,
                        default=Path(__file__).resolve().parents[1] / "models",
                        help="Override the bundled model location")
    args = parser.parse_args()
    checkpoint = args.model_dir / "ckpt.pt"
    if not checkpoint.is_file():
        raise FileNotFoundError(f"CrystaLLM checkpoint missing: {checkpoint}")
    from pymatgen.core import Composition, Structure
    from pymatgen.analysis.structure_matcher import StructureMatcher
    from pymatgen.symmetry.analyzer import SpacegroupAnalyzer
    from runtime_assets import digest
    from crystal_cif import generated_structure
    from crystallm.inference import samples

    count = require_range(args.num_samples, 1, 100, "num-samples")
    tokens = require_range(args.max_new_tokens, 1, 20000, "max-new-tokens")
    top_k = require_range(args.top_k, 1, 1000, "top-k")
    formula = Composition(args.formula, strict=True)
    if not formula or any(value <= 0 for value in formula.values()):
        raise ValueError("Supply a valid chemical composition")
    accepted, rejected = [], []
    paths = list(args.known_structures)
    if args.known_manifest:
        for ref in read_json(args.known_manifest):
            if file_identity(ref["path"]) != ref:
                raise ValueError("A known structure differs from its recorded hash")
            paths.append(ref["path"])
    seen = [Structure.from_file(workspace_path(path)) for path in paths]
    matcher = StructureMatcher()
    generation = {"model": "CrystaLLM", "checkpoint_sha256": digest(checkpoint), "seed": args.seed,
                  "formula": formula.formula, "max_new_tokens": tokens, "top_k": top_k,
                  "sampling_temperature": 0.8, "requested_spacegroup": args.spacegroup, "device": args.device}
    for index, text in enumerate(samples(checkpoint, formula, args.spacegroup, count, tokens,
                                         top_k, args.device, args.seed), 1):
        try:
            cif, structure = generated_structure(text, formula)
            if not structure.is_ordered:
                raise ValueError("Generated candidate has disordered or partially occupied sites")
            if any(matcher.fit(previous, structure) for previous in seen):
                raise ValueError("Generated structure duplicates a known or earlier generated candidate")
            actual_group = SpacegroupAnalyzer(structure).get_space_group_symbol()
            if args.spacegroup and actual_group.replace(" ", "") != args.spacegroup.replace(" ", ""):
                raise ValueError("Generated structure does not have the requested space group")
        except (ValueError, KeyError, IndexError, TypeError) as exc:
            rejected.append({"sample": index, "reason": str(exc)})
            continue
        name = f"candidates/{index:03d}.cif"
        write_text(args.out_dir / name, cif)
        identity = file_identity(args.out_dir / name)
        accepted.append({"cif": name, "formula": structure.composition.reduced_formula,
                         "sites": len(structure), "volume_A3": structure.volume,
                         "candidate_id": "gen-" + identity["sha256"][:16], "structure": identity,
                         "elements": sorted(element.symbol for element in structure.composition.elements),
                         "origin_type": "generated", "generation": generation, "structure_version": 1,
                         "actual_spacegroup": actual_group, "novelty_status": "unverified",
                         "experimental_structure_record": False, "synthesis_evidence": [], "measurement_evidence": []})
        seen.append(structure)
    status = "completed" if not rejected else "partial" if accepted else "failed"
    summary = {"status": status, "formula": formula.formula, "seed": args.seed,
               "max_new_tokens": tokens, "top_k": top_k, "requested_spacegroup": args.spacegroup,
               "device": args.device, "checkpoint": str(checkpoint.resolve()),
               "structures": accepted, "rejected": rejected}
    result = write_json(args.out_dir / "generation.json", summary)
    return {**summary, "data": str(result.resolve())}


if __name__ == "__main__":
    raise SystemExit(execute(run))
