from common import execute, output_parser, write_json, file_identity
from matter_model import arguments, calculator, read_cif
from relaxation import optimize
from runtime_assets import digest
from math import isfinite


def run():
    parser = output_parser("Relax a CIF structure with MatterSim and ASE BFGS")
    arguments(parser)
    parser.add_argument("--fmax", type=float, default=0.03, help="Force threshold in eV/angstrom")
    parser.add_argument("--max-steps", type=int, default=500)
    parser.add_argument("--relax-cell", action="store_true")
    parser.add_argument("--pressure-gpa", type=float, default=0)
    args = parser.parse_args()
    if not isfinite(args.pressure_gpa) or (args.pressure_gpa and not args.relax_cell):
        raise ValueError("Pressure requires a finite value and variable-cell relaxation")
    from ase.units import GPa
    identity = file_identity(args.input)
    args.out_dir.mkdir(parents=True, exist_ok=True)
    atoms = read_cif(args.input)
    atoms.calc = calculator(args.model_path, args.device)
    info = optimize(atoms, fmax=args.fmax, steps=args.max_steps, relax_cell=args.relax_cell,
                    logfile=str(args.out_dir / "relaxation.log"), pressure=args.pressure_gpa * GPa)
    output = args.out_dir / "relaxed.cif"
    atoms.write(output, format="cif")
    if file_identity(args.input) != identity:
        raise ValueError("Input structure changed during relaxation")
    status = "completed" if info["converged"] else "partial"
    summary = {"status": status, **info, "input": str(args.input.resolve()),
               "structure": str(output.resolve()), "checkpoint": str(args.model_path.resolve()),
               "device": args.device, "input_identity": identity, "pressure_GPa": args.pressure_gpa,
               "model_sha256": digest(args.model_path),
               "structure_identity": file_identity(output)}
    write_json(args.out_dir / "relaxation.json", summary)
    return summary


if __name__ == "__main__":
    raise SystemExit(execute(run))
