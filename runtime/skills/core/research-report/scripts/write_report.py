import json
from pathlib import Path
import re

from chat_model import complete
from citations import validate
from common import execute, file_identity, output_parser, require_range
from evidence import obtain, records
from report_delivery import clean_text, public_url, publish


def run():
    parser = output_parser("Write a research report grounded in an input paper catalog")
    parser.add_argument("--papers", type=Path, required=True)
    parser.add_argument("--paper-id", nargs="+")
    parser.add_argument("--topic", required=True)
    parser.add_argument("--language", default="Chinese")
    parser.add_argument("--max-characters", type=int, default=12000, help="Total evidence budget")
    parser.add_argument("--max-tokens", type=int, default=1400)
    parser.add_argument("--bundle", action="store_true")
    args = parser.parse_args()
    require_range(args.max_characters, 1, 200000, "max-characters")
    selected = records(args.papers, args.paper_id)
    if not selected:
        raise ValueError("Choose at least one paper")
    if args.max_characters < len(selected):
        raise ValueError("Evidence budget is smaller than the number of selected papers")
    width = args.max_characters // len(selected)
    items, warnings, failures = [], [], []
    for row in selected:
        try:
            text, level, source, warning = obtain(row, args.papers)
            items.append({"paper_id": row["paper_id"], "title": row.get("title"),
                          "url": row.get("url"), "evidence": level, "source": source,
                          "truncated": len(text) > width, "text": text[:width]})
            if warning:
                warnings.append({"paper_id": row["paper_id"], "message": warning})
        except Exception as exc:
            failures.append({"paper_id": row["paper_id"], "message": str(exc)})
    if not items:
        raise ValueError("No usable evidence: " + json.dumps(failures, ensure_ascii=False))
    citations = ", ".join("[" + row["paper_id"] + "]" for row in items)
    prompt = (f"Write a concise research report in {args.language} about {clean_text(args.topic)}. "
              "Start with a level-one Markdown title. Use level-two headings in order for the research objective, "
              "key findings, evidence and limitations. Write the headings in the requested language. "
              "The publisher appends the references. Keep operational details, filesystem paths and raw tool output out. "
              f"Cite the evidence by using its exact bracketed paper IDs: {citations}. "
              "Use square brackets only for these IDs. State which evidence is abstract-only. Synthesize in your own words and keep the report under 300 words.\n"
              + json.dumps([{key: value for key, value in row.items() if key != "source"} for row in items], ensure_ascii=False))
    text, inference = complete(prompt, args.max_tokens)
    known = {row["paper_id"] for row in items}
    used = validate(text, known, require_inline=len(known) > 1)
    citation_mode = "inline"
    if len(known) == 1:
        used = [items[0]["paper_id"]]
        citation_mode = "single_source_document"
    chinese = args.language.casefold().startswith(("chinese", "zh")) or "中文" in args.language
    reference_title = "参考文献" if chinese else "References"
    used_items = [row for row in items if row["paper_id"] in used]
    refs = []
    indexes = {row["paper_id"]: index for index, row in enumerate(used_items, 1)}
    text = re.sub(r"(?<!!)\[([^\[\]\n]+)\](?!\()", lambda match: (
        f"[{indexes[match[1]]}]" if match[1] in indexes else match[0]
    ), text).strip()
    if citation_mode == "single_source_document" and "[1]" not in text:
        text += "\n\n[1]"
    for row in used_items:
        label = re.sub(r"[<>\[\]\r\n]", " ", clean_text(row["title"] or row["paper_id"]))
        url = public_url(row["url"] or row["source"])
        if url and not re.search(r"[\s()<>]", url):
            label = f"[{label}]({url})"
        access = ("全文" if row["evidence"] == "fulltext" else "仅摘要") if chinese else (
            "full text" if row["evidence"] == "fulltext" else "abstract only")
        refs.append(f"{indexes[row['paper_id']]}. {label} ({access})")
    text += f"\n\n## {reference_title}\n\n" + "\n".join(refs)
    if inference.get("finish_reason") == "length":
        warnings.append({"message": "Model output reached its token limit"})
    status = "partial" if warnings or failures else "completed"
    result = {"status": status, "citations": used, "citation_mode": citation_mode,
              "evidence": [{key: value for key, value in row.items() if key != "text"} for row in items],
              "inference": inference, "warnings": warnings, "failures": failures,
              "report": str(args.out_dir / "report.md")}
    evidence = {"status": status, "inputs": [file_identity(args.papers)], "citations": used,
                "papers": [{"paper_id": row["paper_id"], "title": clean_text(row.get("title")),
                            "url": public_url(row.get("url")), "abstract": clean_text(row.get("abstract"))}
                           for row in selected],
                "access": [{"paper_id": row["paper_id"], "evidence": row["evidence"], "truncated": row["truncated"]}
                           for row in items],
                "unavailable_paper_ids": [row["paper_id"] for row in failures]}
    return publish(args.out_dir, text, result, evidence, bundle=args.bundle)


if __name__ == "__main__":
    raise SystemExit(execute(run))
