"""Calculate lattice conductivity with MatterSim and Phono3py finite displacements."""
import hashlib
from importlib.metadata import version
import math
from pathlib import Path
import sys

from common import execute, file_identity, output_parser, write_json

sys.path.append(str(Path(__file__).resolve().parents[2] / "structure-optimization" / "scripts"))
from matter_model import arguments, calculator, read_cif


def solve(atoms, potential, cell_repeats, mesh, amplitude, temperature, force_constants=None):
    import numpy as np
    from ase import Atoms
    from phono3py import Phono3py
    from phonopy.structure.atoms import PhonopyAtoms

    unit_cell = PhonopyAtoms(symbols=atoms.get_chemical_symbols(), cell=atoms.cell.array,
                             scaled_positions=atoms.get_scaled_positions(), masses=atoms.get_masses())
    phonon = Phono3py(unit_cell, np.diag(cell_repeats), primitive_matrix="auto", log_level=0)
    phonon.generate_displacements(distance=amplitude)
    forces = []
    for displaced in phonon.supercells_with_displacements:
        if displaced is None:
            forces.append(np.zeros((len(phonon.supercell), 3)))
            continue
        structure = Atoms(symbols=displaced.symbols, cell=displaced.cell, pbc=True,
                          scaled_positions=displaced.scaled_positions)
        structure.calc = potential
        result = structure.get_forces()
        if not np.isfinite(result).all():
            raise ValueError("MatterSim returned nonfinite displacement forces")
        forces.append(result - result.mean(axis=0))
    if not forces:
        raise ValueError("Phono3py generated no finite displacements")
    phonon.forces = forces
    phonon.produce_fc3(symmetrize_fc3r=True, is_compact_fc=True)
    phonon.produce_fc2(symmetrize_fc2=True, is_compact_fc=True)
    phonon.mesh_numbers = mesh
    phonon.init_phph_interaction()
    phonon.run_thermal_conductivity(temperatures=[temperature], is_LBTE=False)
    tensor = np.asarray(phonon.thermal_conductivity.kappa).reshape(-1, 6)[0]
    if not np.isfinite(tensor).all() or (tensor[:3] <= 0).any():
        raise ValueError("Phono3py conductivity tensor is nonfinite or nonpositive")
    if force_constants is not None:
        force_constants.parent.mkdir(parents=True, exist_ok=True)
        np.savez_compressed(force_constants, fc2=phonon.fc2, fc3=phonon.fc3)
    return {"supercell": list(cell_repeats), "mesh": list(mesh), "displacements": len(forces),
            "conductivity_tensor_W_mK": tensor.tolist(),
            "thermal_conductivity_W_mK": float(tensor[:3].mean()),
            "fc2_sha256": hashlib.sha256(phonon.fc2.tobytes()).hexdigest(),
            "fc3_sha256": hashlib.sha256(phonon.fc3.tobytes()).hexdigest(),
            "force_constants": file_identity(force_constants) if force_constants is not None else None}


def run():
    parser = output_parser(__doc__)
    arguments(parser)
    parser.add_argument("--temperature", type=float, required=True)
    args = parser.parse_args()
    if not math.isfinite(args.temperature) or args.temperature <= 0:
        raise ValueError("Transport temperature must be finite and positive")
    identity = file_identity(args.input)
    atoms = read_cif(args.input)
    potential = calculator(args.model_path, args.device)
    coarse = solve(atoms, potential, (2, 2, 2), (9, 9, 9), 0.03, args.temperature)
    refined_mesh = solve(atoms, potential, (2, 2, 2), (13, 13, 13), 0.03, args.temperature)
    refined_cell = solve(atoms, potential, (3, 3, 3), (13, 13, 13), 0.03, args.temperature,
                         args.out_dir / "force_constants.npz")
    value = refined_cell["thermal_conductivity_W_mK"]
    mesh_difference = abs(refined_mesh["thermal_conductivity_W_mK"] - coarse["thermal_conductivity_W_mK"]) / value
    cell_difference = abs(value - refined_mesh["thermal_conductivity_W_mK"]) / value
    converged = max(mesh_difference, cell_difference) <= 0.1
    if file_identity(args.input) != identity:
        raise ValueError("Transport input changed during execution")
    with args.model_path.open("rb") as stream:
        model_hash = hashlib.file_digest(stream, "sha256").hexdigest()
    result = {"schema_version": 1, "status": "completed", "converged": converged,
              "convergence_status": "converged" if converged else "not_converged",
              "temperature_K": args.temperature, "unit": "W/(m K)", "input_identity": identity,
              "method": "phono3py_rta", "software": {"phono3py": version("phono3py"), "mattersim": version("mattersim")},
              "model_sha256": model_hash, "thermal_conductivity_W_mK": value,
              "tensor_order": ["xx", "yy", "zz", "yz", "xz", "xy"],
              "mesh_relative_difference": mesh_difference, "supercell_relative_difference": cell_difference,
              "convergence_tolerance": 0.1, "calculations": [coarse, refined_mesh, refined_cell]}
    result["transport"] = file_identity(write_json(args.out_dir / "transport.json", result))
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
