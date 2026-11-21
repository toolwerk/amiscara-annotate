"""Prueft eine gespeicherte PDF gegen das Original.

Aufruf: python3 -I tools/check_save.py <original.pdf> <neu.pdf>
Ausgabe (JSON): ob das Original unveraendert vorne steht (inkrementell),
wie viele Bytes angehaengt wurden und ob qpdf --check die Datei akzeptiert.
"""
import json
import subprocess
import sys

orig, new = sys.argv[1], sys.argv[2]
a = open(orig, "rb").read()
b = open(new, "rb").read()
incremental = b.startswith(a)
q = subprocess.run(["qpdf", "--check", new], capture_output=True, text=True)
warnings = [l for l in (q.stdout + q.stderr).splitlines() if "WARNING" in l or l.startswith("qpdf:")]
print(json.dumps({
    "file": new,
    "incremental": incremental,
    "appended_bytes": len(b) - len(a) if incremental else None,
    "size_in": len(a),
    "size_out": len(b),
    "qpdf_exit": q.returncode,
    "qpdf_issues": warnings[:3],
}))
