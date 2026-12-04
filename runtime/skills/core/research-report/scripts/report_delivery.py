"""Validate and publish the portable files of a research report."""
from hashlib import sha256
from io import BytesIO
import re
from urllib.parse import urlsplit, urlunsplit
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from common import file_identity, read_json, redact, workspace_path, write_bytes, write_json


ATTACHMENT = re.compile(r"(?:figures/[A-Za-z0-9_-]+\.png|structures/[A-Za-z0-9_-]+\.(?:cif|json))")
LOCAL_LINK = re.compile(r"""(!?)\[[^\]\n]*\]\(\s*<?([^\s<>]+?)>?(?:\s+(?:"[^"\n]*"|'[^'\n]*'))?\s*\)""")
INTERNAL = re.compile(
    r"(?im)(?:^\s*(?:```|~~~|Traceback\b|File \"|data_[\w.-]+\s*$|_cell_\w+|_atom_site_\w+|"
    r"think(?:ing)?\s*:|tool calls?\s*:|internal (?:routing|reasoning)\s*:|"
    r"(?:\$ |PS [^>]*>\s*|python\s+-|pip\s+install\b|conda\s+install\b))|"
    r"(?:\b[A-Za-z]:[\\/][^\s<>`]+|\\\\[^\s<>`]+|file://[^\s<>`]+|"
    r"(?<![\w:/])/(?!/)[\w.-]+(?:/[\w.-]+)*))"
)
SECRET = re.compile(r"(?i)\b(?:api[-_ ]?key|access[-_ ]?token|password|authorization)\s*[:=]\s*\S+")
OPERATIONAL = re.compile(
    r"(?im)^\s*(?:[-*]\s+)?(?:run[-_ ]id\s*[:：]|"
    r"#{2,6}\s+(?:\d+[.、]\s*)?(?:run (?:state|log|ledger)|reflection|复盘|反思|运行(?:日志|台账))\s*$)"
    r"|\brun_science_skill\b|\bHTTP\s+(?:[45][0-9]{2})\b"
    r"|`(?:\./)?(?:results|research|candidates|calculations|literature|recommendation)/[^`\n]+`"
)


def public_url(value):
    try:
        url = urlsplit(str(value or ""))
        if url.scheme in {"http", "https"} and url.hostname and not (url.username or url.password):
            return urlunsplit((url.scheme, url.netloc, url.path, "", ""))
    except ValueError:
        pass
    return ""


def clean_text(value):
    """Keep free text readable while dropping leaked paths and credentials."""
    text = SECRET.sub("[redacted]", redact(str(value or "")))
    return INTERNAL.sub("[redacted]", text)


def checked_bytes(identity):
    path = workspace_path(identity["path"])
    if path.relative_to(workspace_path(".")).as_posix() != identity["path"]:
        raise ValueError("Evidence path must be a canonical workspace-relative path")
    data = path.read_bytes()
    if sha256(data).hexdigest() != identity.get("sha256"):
        raise ValueError("Report evidence is missing or changed")
    return data


def attachment_name(name):
    return bool(ATTACHMENT.fullmatch(name)) and (
        not name.endswith(".json") or name.endswith("_pymatgen.json")
    )


def validate_body(text, attachments):
    if not re.match(r"^\s*#\s+\S", text) or INTERNAL.search(text) or SECRET.search(text) or OPERATIONAL.search(text) or re.search(
        r"(?im)^\s*\[[^\]\n]+\]:\s|</?[a-z][a-z0-9-]*(?:\s[^<>]*|/?)>", text
    ):
        raise ValueError("Report contains operational content or unsupported Markdown")
    for image, target in LOCAL_LINK.findall(text):
        if not image and (target.startswith("#") or public_url(target) == target):
            continue
        if target not in attachments or (image and not target.startswith("figures/")):
            raise ValueError("Report links must refer to validated local attachments or public sources")


def archive(out, files):
    buffer = BytesIO()
    with ZipFile(buffer, "w") as bundle:
        for name, data in sorted(files.items()):
            bundle.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
    return file_identity(write_bytes(out / "report.zip", buffer.getvalue()))


def validate_attachments(attachments):
    for name, contents in attachments.items():
        if not attachment_name(name):
            raise ValueError("Unsupported report attachment")
        if name.endswith(".cif") and name[:-4] + "_pymatgen.json" not in attachments:
            raise ValueError("Each CIF requires a Pymatgen structure attachment")
        if name.endswith("_pymatgen.json") and name.removesuffix("_pymatgen.json") + ".cif" not in attachments:
            raise ValueError("Each Pymatgen structure requires a CIF attachment")
        if name.endswith(".png") and not contents.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ValueError("Figure attachments must be PNG files")


def publish(out, text, result, evidence, attachments=None, *, bundle=False):
    attachments = attachments or {}
    validate_attachments(attachments)
    text = redact(text).rstrip() + "\n"
    validate_body(text, attachments)
    files = {"report.md": text.encode("utf-8"), **attachments}
    delivery = [file_identity(write_bytes(out / name, data)) for name, data in files.items()]
    result.setdefault("report", delivery[0])
    result["delivery_files"] = delivery
    result["evidence_chain"] = file_identity(write_json(out / "evidence_chain.json", {
        "schema_version": 1, **evidence,
    }))
    if bundle:
        result["archive"] = archive(out, files)
        delivery.append(result["archive"])
    result["report_json"] = file_identity(write_json(out / "report.json", result))
    return result


def package(report_json, out):
    root = workspace_path(report_json).parent
    result = read_json(report_json)
    files = {}
    for identity in result["delivery_files"]:
        name = workspace_path(identity["path"]).relative_to(root).as_posix()
        if name == "report.zip":
            continue
        if (name != "report.md" and not attachment_name(name)) or name in files:
            raise ValueError("Invalid report delivery manifest")
        files[name] = checked_bytes(identity)
    if "report.md" not in files:
        raise ValueError("Report delivery manifest has no Markdown report")
    attachments = {name: data for name, data in files.items() if name != "report.md"}
    validate_attachments(attachments)
    validate_body(files["report.md"].decode("utf-8"), attachments)
    return archive(out, files)
