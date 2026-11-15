import json
import sys

meta = json.load(sys.stdin)
ours = {p["name"] for p in meta["packages"]}
allowed = {"axon-kernel", "axon-contracts"}
bad = []
for p in meta["packages"]:
    if "/plugins/" not in p["manifest_path"].replace("\\", "/"):
        continue
    for d in p["dependencies"]:
        name = d["name"]
        if name not in ours or name in allowed:
            continue
        if name == "axon-testkit" and d.get("kind") == "dev":
            continue
        bad.append(p["name"] + " -> " + name)
if bad:
    print("plugins must not depend on each other:\n  " + "\n  ".join(bad))
    sys.exit(1)
print("plugin dependencies ok")
