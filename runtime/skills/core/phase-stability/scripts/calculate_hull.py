"""Evaluate a consistently relaxed phase set on a composition convex hull."""
import math
import os
from pathlib import Path
import sys

CORE = Path(__file__).resolve().parents[2]
sys.path.append(str(CORE / "thermal-screening" / "scripts"))
from common import execute, file_identity, output_parser, read_json, workspace_path, write_json

GPA_A3_TO_EV = 0.006241509074
KJMOL_TO_EV = 1 / 96.4853321233


def read_phase(row, pressure):
    from pymatgen.core import Composition, Structure
    receipt = row["relaxation"]
    if file_identity(receipt["path"]) != receipt:
        raise ValueError("Relaxation artifact changed")
    result = read_json(receipt["path"])
    if result.get("converged") is not True or result.get("cell_relaxed") is not True:
        raise ValueError("Phase requires a converged variable-cell relaxation")
    if result.get("pressure_GPa", 0) != pressure or not result.get("model_sha256"):
        raise ValueError("Phase pressure or model identity is missing or incompatible")
    ref = result["structure_identity"]
    if file_identity(ref["path"]) != ref:
        raise ValueError("Relaxed phase structure changed")
    structure = Structure.from_file(workspace_path(ref["path"]))
    if "formula" in row and structure.composition.reduced_composition != Composition(row["formula"]).reduced_composition:
        raise ValueError(f"Relaxed structure composition differs for {row['id']}")
    energy = result["final_energy_eV"] + pressure * structure.volume * GPA_A3_TO_EV
    if not math.isfinite(energy):
        raise ValueError("Phase energy is nonfinite")
    return structure, ref, result, energy


def vibrational_energy(path, model, temperature):
    sys.path.append(str(CORE / "phonon-analysis" / "scripts"))
    from matter_model import calculator, read_cif
    from phonon_displacements import evaluate
    atoms = read_cif(Path(path))
    phonon, _ = evaluate(atoms, calculator(model, "cpu"), (2, 2, 2), 0.01, band=False)
    phonon.run_mesh([16, 16, 16])
    frequencies = phonon.get_mesh_dict()["frequencies"]
    if (frequencies < -1e-5).any():
        raise ValueError("Harmonic free energy is unresolved for an unstable phase")
    phonon.run_thermal_properties(temperatures=[temperature])
    free_energy = float(phonon.get_thermal_properties_dict()["free_energy"][0])
    return free_energy * KJMOL_TO_EV * len(atoms) / len(phonon.primitive)


def pinned_model(expected):
    from hashlib import file_digest
    model = CORE / "structure-optimization" / "models" / "mattersim-v1.0.0-1M.pth"
    with model.open("rb") as stream:
        if file_digest(stream, "sha256").hexdigest() != expected or expected != "28b0b0b0f13efefee06b47ea4c9105a26bd3e2c8396da193430da96b3b49a8be":
            raise ValueError("Pinned MatterSim checkpoint is unavailable or differs from relaxation")
    return model


def assess(manifest, finite_temperature):
    candidate_id = manifest["candidate"]["id"]
    pressure = manifest.get("pressure_GPa", 0) if finite_temperature else 0
    temperature = manifest["temperature_K"] if finite_temperature else 0
    if not math.isfinite(pressure) or not math.isfinite(temperature) or temperature < 0:
        raise ValueError("Invalid thermodynamic temperature or pressure")
    if manifest.get("reference_coverage") != "complete":
        raise ValueError("The competing phase set is incomplete")
    if query := manifest.get("reference_query"):
        if file_identity(query["path"]) != query:
            raise ValueError("Competing phase search artifact changed")
    rows = [manifest["candidate"], *manifest["references"]]
    if len({row["id"] for row in rows}) != len(rows):
        raise ValueError("Phase IDs must be unique")
    phases = [read_phase(row, pressure) for row in rows]
    settings = {(receipt["model_sha256"], receipt["fmax_eV_A"]) for _, _, receipt, _ in phases}
    if len(settings) != 1:
        raise ValueError("Phases use different MatterSim checkpoints or force thresholds")
    model_hash, _ = next(iter(settings))
    elements = set(phases[0][0].composition.elements)
    reference_elements = [set(structure.composition.elements) for structure, _, _, _ in phases[1:]]
    if any(not symbols <= elements for symbols in reference_elements):
        raise ValueError("Reference phases must belong to the candidate's chemical system")
    endpoints = {element for symbols in reference_elements if len(symbols) == 1 for element in symbols}
    if elements - endpoints:
        missing = ", ".join(sorted(element.symbol for element in elements - endpoints))
        raise ValueError(f"Missing elemental reference endpoints: {missing}")

    from pymatgen.analysis.phase_diagram import PDEntry, PhaseDiagram

    entries, evidence = [], []
    model = pinned_model(model_hash) if finite_temperature else None
    for row, (structure, ref, _, energy) in zip(rows, phases):
        if finite_temperature:
            energy += vibrational_energy(ref["path"], model, temperature)
        if not math.isfinite(energy):
            raise ValueError("Free energy is nonfinite")
        entries.append(PDEntry(structure.composition, energy, name=row["id"]))
        evidence.append({"id": row["id"], "structure": ref, "relaxation": row["relaxation"],
                         "energy_eV": energy})
    hull = PhaseDiagram(entries)
    decomposition, distance = hull.get_decomp_and_e_above_hull(entries[0])
    distance = float(distance)
    return {"schema_version": 1, "status": "completed", "candidate_id": candidate_id,
            "structure": evidence[0]["structure"], "temperature_K": temperature, "pressure_GPa": pressure,
            "method": "harmonic_fixed_volume" if finite_temperature else "static_energy",
            "energy_above_hull_eV_per_atom": distance, "stable_on_hull": distance <= 1e-6,
            "decomposition": [{"id": phase.name, "amount": float(amount)} for phase, amount in decomposition.items()],
            "model_sha256": model_hash, "phases": evidence}


def run():
    parser = output_parser(__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    result = assess(read_json(args.manifest), os.getenv("SCIMESH_OPERATION") == "calculate-free-energy-hull")
    result["manifest"] = file_identity(args.manifest)
    result["stability"] = file_identity(write_json(args.out_dir / "stability.json", result))
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
