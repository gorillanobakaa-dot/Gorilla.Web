"""docs/THIRD_PARTY_LICENSES.md lists every crate of Cargo.lock with its declared license.

`python tests/licenses.py` checks, `--write` rewrites the table, `--self-test` proves that the
check fails on a table with a row missing.
"""
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DOC = ROOT / "docs" / "THIRD_PARTY_LICENSES.md"
HEAD = "| Crate | Version | License |\n|-|-|-|\n"


def rows():
    out = subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1"],
                         cwd=ROOT, check=True, capture_output=True).stdout
    found = {(p["name"], p["version"], p["license"] or "NOT DECLARED")
             for p in json.loads(out)["packages"] if p["source"]}
    return "".join(f"| `{n}` | {v} | {lic} |\n" for n, v, lic in sorted(found))


def current(text, table):
    return text.partition(HEAD)[2] == table


def main(args):
    table = rows()
    text = DOC.read_text(encoding="utf-8")
    if "--self-test" in args:
        whole = HEAD + table
        short = HEAD + "".join(table.splitlines(True)[1:])
        ok = current(whole, table) and not current(short, table)
        print("self-test:", "OK" if ok else "FAILED")
        return 0 if ok else 1
    if "--write" in args:
        DOC.write_text(text.partition(HEAD)[0] + HEAD + table, encoding="utf-8", newline="\n")
        return 0
    if current(text, table):
        print(f"OK: {table.count(chr(10))} crates listed")
        return 0
    print("docs/THIRD_PARTY_LICENSES.md does not match Cargo.lock: run python tests/licenses.py --write")
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
