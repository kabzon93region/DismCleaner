#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
parse_data_xml2.py - full inventory of Dism++ Data.xml (cleanup + optimization + filters).
Handles both rule formats:
  CleanCollection4   -> Item/ScanCollection/Scan  (cleanup)
  SystemOptimization -> Group/Item[@Type]/Current|Default/Dropdown  (tweaks)
Logs to console and analysis/logs/parse_data_xml2.log
"""
import io
import json
import os
import sys
import time
import hashlib
from datetime import datetime

from lxml import etree

BASE = r"Y:\DSH\Projects\DISM+++"
SRC = os.path.join(BASE, "vendor", "source", "Dism-Multi-language-10.1.1002.2", "Data.xml")
OUT = os.path.join(BASE, "analysis", "data_inventory.json")
LOG_DIR = os.path.join(BASE, "analysis", "logs")
LOG = os.path.join(LOG_DIR, "parse_data_xml2.log")
os.makedirs(LOG_DIR, exist_ok=True)
_logf = io.open(LOG, "w", encoding="utf-8")

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass


def log(msg, level="INFO"):
    line = "[%s] %-5s %s" % (datetime.now().strftime("%H:%M:%S"), level, msg)
    try:
        print(line, flush=True)
    except Exception:
        print(line.encode("ascii", "replace").decode("ascii"), flush=True)
    _logf.write(line + "\n")
    _logf.flush()


def stage(a, b, t):
    log("")
    log("== STAGE %d/%d: %s ==" % (a, b, t))


def local(el):
    return etree.QName(el).localname


def txt(el, tag):
    if el is None:
        return None
    c = el.find(tag)
    if c is None or c.text is None:
        return None
    v = c.text.strip()
    return v or None


def strip_hash(s):
    if not s:
        return s
    s = s.strip()
    return s[1:] if s.startswith("#") else s


STATS = {"actions": {}, "conditions": {}, "procs": {}, "levels": {}, "types": {}}


def bump(d, k):
    d[k] = d.get(k, 0) + 1


def cond_tree(el):
    if el is None:
        return None
    node = {"op": local(el)}
    if el.attrib:
        node["attrs"] = dict(el.attrib)
    kids = [c for c in el if isinstance(c.tag, str)]
    if kids:
        node["children"] = [cond_tree(c) for c in kids]
    t = (el.text or "").strip()
    if t:
        node["value"] = t
    for sub in ("RegExist", "FileExist", "QueryServiceStart", "OSVersion",
                "ImageFlags", "FileVersion", "Arch", "System"):
        pass
    # count conditions recursively
    def walk(n):
        bump(STATS["conditions"], n["op"])
        for k in n.get("children", []):
            walk(k)
    walk(node)
    return node


def actions_of(activate):
    out = []
    if activate is None:
        return out
    for c in activate:
        if not isinstance(c.tag, str):
            continue
        tag = local(c)
        rec = {"tag": tag}
        if c.attrib:
            rec["attrs"] = dict(c.attrib)
        t = (c.text or "").strip()
        if t:
            rec["text"] = t[:300]
        out.append(rec)
        bump(STATS["actions"], tag)
        if tag in ("Custom", "CScript"):
            bump(STATS["procs"], c.get("ProcName", "?"))
    return out


def parse_cleanup(coll):
    items = []
    for item in coll:
        if not isinstance(item.tag, str) or local(item) != "Item":
            continue
        level = item.get("Level", "2")
        bump(STATS["levels"], level)
        rec = {
            "name_raw": item.get("Name"),
            "name": strip_hash(item.get("Name")),
            "level": int(level) if str(level).isdigit() else level,
            "description": strip_hash(txt(item, "Description")),
            "group": strip_hash(txt(item, "Group")),
            "scans": [],
        }
        scans = item.findall("Scan")
        if not scans:
            sc = item.find("ScanCollection")
            if sc is not None:
                scans = sc.findall("Scan")
        for i, scan in enumerate(scans):
            act = scan.find("Activate")
            s = {
                "i": i,
                "work": scan.get("Work", "1"),
                "name": strip_hash(txt(scan, "Name")),
                "description": strip_hash(txt(scan, "Description")),
                "warning": strip_hash(txt(scan, "Warning")),
                "group": strip_hash(txt(scan, "Group")),
                "applicable": cond_tree(scan.find("Applicable")),
                "rescan": (act.get("Rescan") if act is not None else None),
                "restart": (act.get("Restart") if act is not None else None),
                "activate": actions_of(act),
            }
            rec["scans"].append(s)
        items.append(rec)
    return items


def parse_dropdowns(scope):
    out = []
    if scope is None:
        return out
    for d in scope.findall("Dropdown"):
        act = d.find("Activate")
        out.append({
            "name": strip_hash(d.get("Name")),
            "name_raw": d.get("Name"),
            "applicable": cond_tree(d.find("Applicable")),
            "activate": actions_of(act),
        })
    return out


def parse_optimization(coll):
    groups = []
    for g in coll:
        if not isinstance(g.tag, str):
            continue
        if local(g) == "Group":
            gname = strip_hash(g.get("Name"))
            items = []
            for item in g:
                if not isinstance(item.tag, str) or local(item) != "Item":
                    continue
                itype = item.get("Type", "Check")
                bump(STATS["types"], itype)
                rec = {
                    "name": strip_hash(item.get("Name")),
                    "name_raw": item.get("Name"),
                    "type": itype,
                    "description": strip_hash(txt(item, "Description")),
                    "warning": strip_hash(txt(item, "Warning")),
                    "applicable": cond_tree(item.find("Applicable")),
                    "current": [],
                    "default": [],
                    "activate": actions_of(item.find("Activate")) if local(item) == "Item" else [],
                }
                cur = item.find("Current")
                dfl = item.find("Default")
                if cur is not None:
                    rec["current"] = parse_dropdowns(cur)
                    # Check-type items may hold Activate directly inside Current
                    if not rec["current"] and cur.find("Activate") is not None:
                        rec["activate_cur"] = actions_of(cur.find("Activate"))
                if dfl is not None:
                    rec["default"] = parse_dropdowns(dfl)
                    if not rec["default"] and dfl.find("Activate") is not None:
                        rec["activate_def"] = actions_of(dfl.find("Activate"))
                items.append(rec)
            groups.append({"group": gname, "group_raw": g.get("Name"), "items": items})
        elif local(g) == "Item":
            # group-less item
            groups.append({"group": None, "items": [{"name": strip_hash(g.get("Name")),
                                                     "type": g.get("Type", "Check")}]})
    return groups


def main():
    t0 = time.time()
    log("START parse_data_xml2.py")
    log("src=%s" % SRC)
    raw = io.open(SRC, "rb").read()
    log("size=%d sha256=%s" % (len(raw), hashlib.sha256(raw).hexdigest()[:16]))
    stage(1, 5, "parse")
    root = etree.fromstring(raw, etree.XMLParser(recover=True, huge_tree=True))
    log("root=%s children=%s" % (local(root), ", ".join(local(c) for c in root if isinstance(c.tag, str))))

    out = {"source": SRC, "generated": datetime.now().isoformat(timespec="seconds")}

    stage(2, 5, "cleanup collection")
    clean = root.find("CleanCollection4")
    out["cleanup"] = parse_cleanup(clean) if clean is not None else []
    log("cleanup items=%d" % len(out["cleanup"]))
    grp = {}
    for it in out["cleanup"]:
        g = it.get("group") or "(other)"
        grp[g] = grp.get(g, 0) + 1
    log("cleanup groups(%d): %s" % (len(grp), ", ".join("%s=%d" % kv for kv in sorted(grp.items(), key=lambda x: -x[1]))))

    stage(3, 5, "optimization collection")
    opt = root.find("SystemOptimization")
    out["optimization"] = parse_optimization(opt) if opt is not None else []
    n_opt = sum(len(g["items"]) for g in out["optimization"])
    log("optimization groups=%d items=%d" % (len(out["optimization"]), n_opt))

    stage(4, 5, "auxiliary sections")
    for name in ("DefaultFilterList", "WSUS", "ESDDecryptKey", "TimeZoneMap"):
        el = root.find(name)
        if el is None:
            out[name] = []
            log("%s: absent" % name)
            continue
        recs = []
        for c in el:
            if not isinstance(c.tag, str):
                continue
            r = {"tag": local(c)}
            if c.attrib:
                r["attrs"] = dict(c.attrib)
            t = (c.text or "").strip()
            if t:
                r["text"] = t
            kids = [local(x) for x in c if isinstance(x.tag, str)]
            if kids:
                r["children"] = kids[:10]
                r["child_attrs"] = [dict(x.attrib) for x in c if isinstance(x.tag, str)][:10]
            recs.append(r)
        out[name] = recs
        log("%s: %d records" % (name, len(recs)))

    stage(5, 5, "write")
    out["stats"] = STATS
    log("action freq: %s" % ", ".join("%s=%d" % kv for kv in sorted(STATS["actions"].items(), key=lambda x: -x[1])))
    log("condition freq: %s" % ", ".join("%s=%d" % kv for kv in sorted(STATS["conditions"].items(), key=lambda x: -x[1])))
    log("item types: %s" % ", ".join("%s=%d" % kv for kv in sorted(STATS["types"].items(), key=lambda x: -x[1])))
    log("custom procs(%d): %s" % (len(STATS["procs"]), ", ".join(sorted(STATS["procs"]))))
    with io.open(OUT, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
    log("wrote %s (%d bytes)" % (OUT, os.path.getsize(OUT)))
    log("DONE %.2fs  log=%s" % (time.time() - t0, LOG))
    return 0


if __name__ == "__main__":
    sys.exit(main())
