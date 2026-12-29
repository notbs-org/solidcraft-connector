"""The whole way with the real SolidCraft and a real NABS test instance. Python's standard library only.

    CONNECTOR_CONFIG  settings file of an API access to a TEST instance (solidcraft-connector connect),
                      with the role Engineering
    SOLIDCRAFT_CLI    solidcraft-cli, when it is not on the PATH

NABS needs examples/suppliers.csv, articles.csv and stock.csv. Every run uses article numbers of its own and
leaves its drafts behind. Never point this at the NABS a company works with.
"""

import json
import os
import pathlib
import subprocess
import tempfile
import uuid

ROOT = pathlib.Path(__file__).resolve().parent.parent
CONFIG = os.environ["CONNECTOR_CONFIG"]
CLI = os.environ.get("SOLIDCRAFT_CLI", "solidcraft-cli")
RUN = f"T{uuid.uuid4().hex[:5].upper()}-"


def connector(*arguments, code=0):
    done = subprocess.run(
        [ROOT / "target/debug/solidcraft-connector", "--config", CONFIG, "--language", "en", "--json", *map(str, arguments)],
        capture_output=True, text=True, timeout=300)
    assert done.returncode == code, f"{arguments}: exit {done.returncode}\n{done.stdout[-2000:]}\n{done.stderr}"
    return json.loads(done.stdout) if done.stdout.strip() else done.stderr


def step(text):
    print(f"ok  {text}", flush=True)


def flat(item, depth=0):
    yield depth, item
    for inner in item["items"]:
        yield from flat(inner, depth + 1)


def main():
    subprocess.run(["cargo", "build", "--locked", "--quiet"], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory() as folder:
        design = pathlib.Path(folder, "conveyor.sc")
        script = pathlib.Path(folder, "conveyor.json")
        # Own numbers for what the company makes; bought parts keep theirs.
        script.write_text((ROOT / "examples/conveyor.json").read_text().replace("CV-", RUN))
        subprocess.run([CLI, "run", script, "--save", design], check=True, capture_output=True, timeout=600)
        short, long = ["--configuration", "2000 mm"], ["--configuration", "3000 mm"]

        plan = connector("read", design, *short)
        parts = [(depth, item["sku"], item["quantity"], item["unit"]) for depth, item in flat(plan["top"])]
        for expected in [
            (0, RUN + "2000", "1", "EA"), (1, RUN + "RL-400", "6", "EA"), (2, "6202", "2", "EA"),
            (1, "BLT-PVC-400", "4.3", "M"), (2, "PR-80X40", "4", "M"), (2, "GBX-050-20", "1", "EA"),
            (2, RUN + "RL-400", "1", "EA"), (1, "ISO-4017-M8X30", "8", "EA"),
        ]:
            assert expected in parts, (expected, parts)
        numbers = {sku for _, sku, _, _ in parts}
        assert not numbers & {"GBX-H", "GBX-S", "CRATE", "SET-LEG"}, numbers
        step("nested, repeated, bought, welded, phantom and reference parts read from SolidCraft")

        planned = connector("preview", design, *short)
        created = {article["sku"] for article in planned["articles"]["created"]}
        assert planned["dry_run"] and RUN + "SB-010" in created and "MOT-037-4P" not in created, planned
        assert connector("preview", design, *short)["articles"] == planned["articles"]
        step("the preview names the missing articles and creates nothing")

        body = {item["sku"]: item for _, item in flat(plan["top"])}
        assert round(body["PR-80X40"]["mass_g"]) == 25120 and body["BLT-PVC-400"]["mass_g"] is None, body["PR-80X40"]
        assert round(body[RUN + "DR-100"]["mass_g"]) == 26061 and body[RUN + "2000"]["mass_g"] is None
        assert [i["skus"] for i in plan["issues"] if i["code"] == "no_weight"] == [["BLT-PVC-400"]], plan["issues"]

        before = {line["sku"]: line["price"] for line in connector("costs", design, *short)["lines"]}
        report = connector("import", design, *short, "--yes")
        assert not report["dry_run"] and {r["outcome"] for r in report["revisions"]} == {"created"}, report
        again = connector("import", design, *short, "--yes")
        assert not again["articles"]["created"] and {r["outcome"] for r in again["revisions"]} == {"unchanged"}, again
        # Articles with a kind have their weight now; the new ones wait until somebody chooses one.
        assert not again["articles"]["updated"], again
        assert "net_weight_kg" not in {conflict["field"] for conflict in again["conflicts"]}, again
        assert RUN + "SB-010" in again["without_kind"] and "MOT-037-4P" not in again["without_kind"], again
        step("imported as drafts with weights; the second time there is nothing to import")

        assert all(a["against"] and not a["changes"] for a in connector("compare", design, *short))
        missing = {a["sku"] for a in connector("compare", design, *long) if not a["against"]}
        assert missing == {RUN + "3000", RUN + "FR-3000"}, missing
        step("the comparison finds the short conveyor in NABS and the long one missing")

        costs = connector("costs", design, *short)
        assert {line["sku"]: line["price"] for line in costs["lines"]} == before, "prices changed"
        assert before["MOT-037-4P"] == "148.00 EUR / 1 EA" and costs["total"] is None
        assert RUN + "SB-010" in costs["without_price"], costs["without_price"]
        impact = connector("costs", design, *short, "--then-configuration", "3000 mm")
        shifts = {s["sku"]: (s["before"], s["after"]) for s in impact["shifts"]}
        assert shifts["BLT-PVC-400"] == ("4.3", "6.3") and shifts["6202"] == ("14", "20"), shifts
        step("costs name the missing prices, leave prices alone and show what a longer conveyor takes")

        used = {usage["sku"] for usage in connector("where-used", RUN + "RL-400")}
        assert used == {RUN + "2000", RUN + "DR-100"}, used
        first = connector("documents", design, *short)
        kept = [entry["nabs"] for entry in first if entry["nabs"]]
        assert kept and set(kept) == {"new"}, first
        second = [entry["nabs"] for entry in connector("documents", design, *short) if entry["nabs"]]
        assert set(second) == {"unchanged"}, second
        made = {pathlib.Path(entry["file"]["path"]).suffix for entry in first}
        assert made == {".pdf", ".png", ".step", ".glb", ".dxf"}, made
        step(f"{len(kept)} documents kept with their articles, unchanged the second time")

        # A number that is on another part already must not slip into an import.
        connector("assign", design, "Sensor bracket", "FT-M12-50")
        connector("read", design, *short, code=2)
        number = connector("next-number", RUN + "SB-")["sku"]
        assert number == RUN + "SB-011" == connector("next-number", RUN + "SB-010")["sku"], number
        connector("create", number, "Sensor bracket, wider")
        taken = connector("create", number, "Sensor bracket, wider", code=1)
        assert "This article number is taken" in taken, taken
        assert connector("next-number", RUN + "SB-")["sku"] == RUN + "SB-012"
        connector("assign", design, "Sensor bracket", number)
        plan = connector("read", design, *short)
        assert RUN + "SB-011" in {i["sku"] for _, i in flat(plan["top"]) if i["component"] == "Sensor bracket"}
        step("the next number proposed, created and assigned in the design; a number used twice is refused")


if __name__ == "__main__":
    main()
