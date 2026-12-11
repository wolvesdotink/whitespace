"""Cut the vendored subset of the NIST ACVP vectors.

Usage: python3 -I trim.py <ACVP-Server checkout> <output directory>

The checkout must be at the commit named in README.md. The script reads
gen-val/json-files/<name>/internalProjection.json for each vector set and
writes <name>.json with the same structure, keeping only the groups, tests
and fields that ws-crypto can use. It uses the Python standard library only.
"""

import json
import os
import sys

KEM_SETS = ("ML-KEM-768", "ML-KEM-1024")
DSA_SETS = ("ML-DSA-65", "ML-DSA-87")


def load(root, name):
    path = os.path.join(root, "gen-val", "json-files", name, "internalProjection.json")
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def pick(test, fields):
    return {k: test[k] for k in fields if k in test}


def group(g, meta, tests, fields):
    out = {k: g[k] for k in meta}
    out["tests"] = [pick(t, fields) for t in tests]
    return out


def shortest(tests, n):
    """The n tests with the shortest message, in tcId order."""
    chosen = sorted(tests, key=lambda t: (len(t["message"]), t["tcId"]))[:n]
    return sorted(chosen, key=lambda t: t["tcId"])


def per_reason(tests):
    """For each distinct reason, the tests with the shortest message.

    Two for passing cases, one for each kind of failing case.
    """
    reasons = sorted({t["reason"] for t in tests})
    chosen = []
    for r in reasons:
        same = [t for t in tests if t["reason"] == r]
        chosen += shortest(same, 2 if same[0]["testPassed"] else 1)
    return sorted(chosen, key=lambda t: t["tcId"])


def header(j):
    return {k: j[k] for k in ("vsId", "algorithm", "mode", "revision")}


def kem_keygen(j):
    groups = [
        group(g, ("tgId", "testType", "parameterSet"), g["tests"][:3],
              ("tcId", "d", "z", "ek", "dk"))
        for g in j["testGroups"] if g["parameterSet"] in KEM_SETS
    ]
    return {**header(j), "testGroups": groups}


def kem_encap_decap(j):
    meta = ("tgId", "testType", "parameterSet", "function")
    groups = []
    for g in j["testGroups"]:
        if g["parameterSet"] not in KEM_SETS:
            continue
        f = g["function"]
        if f == "encapsulation":
            groups.append(group(g, meta, g["tests"][:5], ("tcId", "ek", "m", "c", "k")))
        elif f == "decapsulation":
            groups.append(group(g, meta, g["tests"],
                                ("tcId", "testPassed", "reason", "dk", "c", "k")))
        elif f == "encapsulationKeyCheck":
            groups.append(group(g, meta, g["tests"], ("tcId", "testPassed", "reason", "ek")))
        # decapsulationKeyCheck is left out: ws-crypto never imports an
        # expanded decapsulation key, so the check has no input to apply to.
    return {**header(j), "testGroups": groups}


def dsa_keygen(j):
    groups = [
        group(g, ("tgId", "testType", "parameterSet"), g["tests"][:3],
              ("tcId", "seed", "pk", "sk"))
        for g in j["testGroups"] if g["parameterSet"] in DSA_SETS
    ]
    return {**header(j), "testGroups": groups}


def pure_external(g):
    return (g["parameterSet"] in DSA_SETS and g["signatureInterface"] == "external"
            and g["preHash"] == "pure" and not g.get("externalMu", False))


def dsa_siggen(j):
    meta = ("tgId", "testType", "parameterSet", "deterministic", "signatureInterface",
            "preHash", "externalMu")
    groups = [
        group(g, meta, shortest(g["tests"], 3),
              ("tcId", "message", "context", "rnd", "pk", "sk", "signature"))
        for g in j["testGroups"] if pure_external(g)
    ]
    return {**header(j), "testGroups": groups}


def dsa_sigver(j):
    meta = ("tgId", "testType", "parameterSet", "signatureInterface", "preHash", "externalMu")
    groups = [
        group(g, meta, per_reason(g["tests"]),
              ("tcId", "testPassed", "reason", "pk", "message", "context", "signature"))
        for g in j["testGroups"] if pure_external(g)
    ]
    return {**header(j), "testGroups": groups}


SETS = {
    "ML-KEM-keyGen-FIPS203": kem_keygen,
    "ML-KEM-encapDecap-FIPS203": kem_encap_decap,
    "ML-DSA-keyGen-FIPS204": dsa_keygen,
    "ML-DSA-sigGen-FIPS204": dsa_siggen,
    "ML-DSA-sigVer-FIPS204": dsa_sigver,
}


def main():
    root, out_dir = sys.argv[1], sys.argv[2]
    for name, cut in SETS.items():
        data = cut(load(root, name))
        path = os.path.join(out_dir, name + ".json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(data, f, indent=1)
            f.write("\n")
        count = sum(len(g["tests"]) for g in data["testGroups"])
        print(f"{name}: {len(data['testGroups'])} groups, {count} tests, "
              f"{os.path.getsize(path)} bytes")


if __name__ == "__main__":
    main()
