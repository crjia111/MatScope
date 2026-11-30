"""Load and validate a local ASE structure and an explicit MatterSim model."""
import argparse
from math import isfinite, isclose
from pathlib import Path


def arguments(parser):
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--model-path", type=Path,
                        default=Path(__file__).resolve().parents[1] / "models/mattersim-v1.0.0-1M.pth",
                        help="Override the bundled model location")
    parser.add_argument("--device", choices=["cpu", "cuda"], default="cpu")


def read_cif(path):
    from ase.io import read
    from common import workspace_path

    atoms = read(workspace_path(path), format="cif")
    if not len(atoms) or not atoms.pbc.all() or not isfinite(atoms.get_volume()) or atoms.get_volume() <= 0:
        raise ValueError("Expected a nonempty periodic CIF with a finite positive volume")
    if not all(isfinite(value) for row in atoms.positions for value in row):
        raise ValueError("Atomic coordinates must be finite")
    occupancies = atoms.info.get("occupancy", {})
    if any(len(values) != 1 or any(not isclose(float(value), 1.0, abs_tol=1e-8) for value in values.values()) for values in occupancies.values()):
        raise ValueError("Disorder and partial occupancy require an explicit ordered structure")
    if len(atoms) > 1:
        import numpy as np
        distances = atoms.get_all_distances(mic=True)
        np.fill_diagonal(distances, np.inf)
        if float(distances.min()) < 1e-6:
            raise ValueError("Structure contains coincident periodic sites")
    return atoms


def calculator(path, device):
    if not path.is_file():
        raise FileNotFoundError(f"MatterSim checkpoint missing: {path}")
    from mattersim.forcefield import MatterSimCalculator

    return MatterSimCalculator.from_checkpoint(str(path.resolve()), device=device, load_training_state=False)


def validate():
    parser = argparse.ArgumentParser(description="Parse a periodic CIF and report its composition", allow_abbrev=False)
    parser.add_argument("--input", type=Path, required=True)
    args = parser.parse_args()
    atoms = read_cif(args.input)
    from common import file_identity
    return {"status": "completed", "formula": atoms.get_chemical_formula(),
            "sites": len(atoms), "volume_A3": atoms.get_volume(), "ordered": True,
            "elements": sorted(set(atoms.get_chemical_symbols())), "input_identity": file_identity(args.input)}
