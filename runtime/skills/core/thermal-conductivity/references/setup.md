# Environment and service setup

Use the current workspace's .venv. Third-party dependencies belong there, not
inside the skill directory or an agent-wide cache. Obtain the actual skill path
from discovery. Create the environment and install requirements only through an
approved dependency action; the scientific runner never installs automatically.

Windows uses .venv/Scripts/python.exe; macOS/Linux use .venv/bin/python. Run the
skill's scripts/runtime.py from the workspace root, or use run_science_skill with
the current session's workspace and stable workflow/task IDs. doctor checks
readiness without service requests. Missing dependencies or local assets return
a diagnostic; do not substitute a service, key or model silently.

Credentials come from configured application services and OS-store references.
Materials Project uses the permitted connector's MP_API_KEY; configured Tavily
and Google embedding services use their corresponding keys. Remote chat helpers
require a configured OpenAI-compatible provider. These keys are injected only
into the approved trusted operation. Never create a workspace .env, copy a key
into tool arguments, or export it in provenance. Local catalog processing and
deterministic report composition do not need a remote chat key.

New executions use immutable run directories inside workspace results. Query a
submitted run's state before using outputs or retrying. Retain original inputs,
raw outputs and failed logs; use checked artifacts and hashes for resumption.
