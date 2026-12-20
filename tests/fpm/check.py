"""Checks the streamed files of the FPM run: one clean profile per request, nothing mixed up."""
import collections
import glob
import json
import re
import sys

prof, expected, want_oom = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
bad = collections.Counter()
rids = set()
seen = collections.Counter()
oom = 0
symbols = {}
for f in glob.glob(prof + "/stacks.*.ndjson"):
    msgs = [json.loads(l) for l in open(f)]
    for m in msgs:
        if m["type"] == "symbols":
            symbols.update({x["n"]: (x["f"], x["l"]) for x in m["fns"]})
    stacks = [m for m in msgs if m["type"] == "stacks"]
    req = [m for m in msgs if m["type"] == "request"]
    if len(req) != 1:
        bad["requests_per_file"] += 1
        continue
    r = req[0]
    bad["datagrams"] += r["datagrams"] != len(stacks)
    bad["sum"] += sum(n for m in stacks for _, n in m["samples"]) != r["wall_ns"]
    bad["ts"] += len({m["ts_ms"] for m in msgs}) != 1
    rid = (r["host"], r["pid"], r["req"], r["ts_ms"])
    bad["dup"] += rid in rids
    rids.add(rid)
    tl = [m for m in msgs if m["type"] == "timeline"]
    t = r.get("timeline")
    if not t or t["messages"] != len(tl) or t["calls"] != sum(len(m["calls"]) for m in tl):
        bad["timeline_count"] += 1
    elif tl:
        first = tl[0]
        bad["timeline_root"] += first["fns"][first["calls"][0][3]] != "{main}" or first["calls"][0][0] != 0
        starts = [c[0] for m in tl for c in m["calls"]]
        bad["timeline_order"] += starts != sorted(starts)
    h = r.get("http")
    if not h:
        bad["no_http"] += 1
        continue
    seen[(re.sub(r"\d+", "N", h["path"]), h["status"])] += 1
    bad["header"] += h.get("headers", {}).get("x-request-id") != "t-" + h["path"]
    if h["path"].startswith("/orders/"):
        bad["route"] += h["route"] != "/orders/{id}"
    if "error" in r and r["error"]["message"].startswith("Allowed memory size"):
        oom += 1
    bad["mem"] += "mem" not in r
# Each worker reports where `lookup()` is declared (index.php line 4) the first time it runs it.
bad["symbols"] = symbols.get("lookup") != ("/app/index.php", 4)
bad = {k: v for k, v in bad.items() if v}
print("profiles", len(rids), "expected", expected, "problems", bad or "none")
print(dict(seen), "oom flagged", oom)
want = {("/orders/N", 200): 100, ("/boom", 500): 10, ("/slow", 200): 10}
if want_oom:
    want[("/oom", 500)] = want_oom
bad["statuses"] = dict(seen) != want
bad = {k: v for k, v in bad.items() if v}
ok = not bad and len(rids) == expected and oom == want_oom
sys.exit(0 if ok else 1)
