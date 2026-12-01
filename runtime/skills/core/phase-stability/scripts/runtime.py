from pathlib import Path
import runpy
import sys

root = Path(__file__).resolve().parents[1]
shared = root.parent / "thermal-screening" / "scripts"
sys.path.insert(0, str(shared))
runpy.run_path(str(shared / "runtime.py"), init_globals={"SKILL_ROOT": root}, run_name="__main__")
