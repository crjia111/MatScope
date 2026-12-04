from pathlib import Path
import runpy

root = Path(__file__).resolve().parents[1]
shared = root.parent / "thermal-screening" / "scripts" / "runtime.py"
# Keep this skill's local common and runtime_assets modules on the import path.
runpy.run_path(str(shared), init_globals={"SKILL_ROOT": root}, run_name="__main__")
