from pathlib import Path
import json

from common import execute, output_parser, read_json, write_csv, write_json, file_identity, workspace_path, redact


def run():
    parser = output_parser("Predict 300 K conductivity using the AI4Kappa moduli and formulas")
    parser.add_argument("--input", type=Path, nargs="+", required=True)
    parser.add_argument("--model-dir", type=Path,
                        default=Path(__file__).resolve().parents[1] / "models",
                        help="Override the bundled model location")
    parser.add_argument("--atom-init", type=Path, help="Defaults to atom_init.json inside --model-dir")
    parser.add_argument("--device", choices=["cpu", "cuda"], default="cpu")
    parser.add_argument("--method", choices=["kappa_p", "kappa_mtp", "both"], default="both")
    parser.add_argument("--temperature", type=float, default=300)
    args = parser.parse_args()
    if args.temperature != 300:
        raise ValueError("The released AI4Kappa model supports 300 K only")
    import hashlib
    import importlib.metadata
    from pymatgen.core import Structure
    from kappa.conductivity import calculate
    from kappa.features import graph
    from kappa.modulus import CHECKPOINTS, predict

    paths = {name: args.model_dir / file for name, file in CHECKPOINTS.items()}
    feature_file = args.atom_init or args.model_dir / "atom_init.json"
    for path in [*paths.values(), feature_file]:
        if not path.is_file():
            raise FileNotFoundError(f"AI4Kappa model asset missing: {path}")
    features = json.loads(feature_file.read_text(encoding="utf-8-sig"))
    model_identities = {}
    for name, path in {**paths, "atom_features": feature_file}.items():
        with path.open("rb") as stream:
            model_identities[name] = {"name": path.name, "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    methods = ["kappa_p", "kappa_mtp"] if args.method == "both" else [args.method]
    rows, failures = [], []
    for path in args.input:
        try:
            path = workspace_path(path)
            identity = file_identity(path)
            structure = Structure.from_file(path)
            tensors = graph(structure, features, args.device)
            moduli = {key: predict(file, tensors, args.device) for key, file in paths.items()}
            candidate_rows = [{
                "input": str(path.resolve()), "formula": structure.composition.reduced_formula,
                "input_identity": identity, "elements": sorted(element.symbol for element in structure.composition.elements),
                "temperature_K": 300, "method": method, **moduli,
                **calculate(structure, moduli["bulk_GPa"], moduli["shear_GPa"], method),
            } for method in methods]
            if file_identity(path) != identity:
                raise ValueError("Input structure changed during prediction")
            rows.extend(candidate_rows)
        except Exception as exc:
            failures.append({"file": str(path), "message": redact(str(exc))})
    status = "failed" if not rows else "partial" if failures else "completed"
    csv = write_csv(args.out_dir / "thermal_conductivity.csv", rows) if rows else None
    output = write_json(args.out_dir / "thermal_conductivity.json", {
        "status": status, "rows": rows, "failures": failures, "device": args.device,
        "checkpoints": {name: str(file.resolve()) for name, file in paths.items()},
        "model_identities": model_identities, "prediction_type": "model_prediction",
        "versions": {name: importlib.metadata.version(name) for name in ("torch", "pymatgen", "numpy", "scipy")},
    })
    return {"status": status, "results": rows, "failures": failures, "data": str(output.resolve()),
            "csv": str(csv.resolve()) if csv else None}


if __name__ == "__main__":
    raise SystemExit(execute(run))
